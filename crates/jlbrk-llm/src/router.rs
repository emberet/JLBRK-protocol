//! One client for the arena that sends each model to its platform: Claude
//! models to the Anthropic API (unchanged), others to the provider their
//! profile names. A model whose provider key is absent is not routed, and
//! is reported as skipped so it never enters a roster.

use crate::anthropic::AnthropicClient;
use crate::openai_chat::{Auth, ChatOptions, OpenAiChatClient, Structured};
use crate::types::{LlmClient, LlmError, LlmRequest, LlmResponse, Payer};
use async_trait::async_trait;
use jlbrk_core::config::Config;
use jlbrk_core::secrets::{Secret, provider_key};
use std::collections::BTreeMap;
use std::sync::Arc;

struct Route {
    client: Arc<dyn LlmClient>,
    /// The provider's name for the model, sent in place of the arena's id.
    upstream: String,
}

pub struct RouterClient {
    default: Option<Arc<dyn LlmClient>>,
    routes: BTreeMap<String, Route>,
}

/// What `build` set up.
pub struct Built {
    pub client: Arc<dyn LlmClient>,
    /// Models with a provider whose key is absent or whose provider failed.
    pub skipped: BTreeMap<String, String>,
}

impl Built {
    /// Is this model callable?
    pub fn available(&self, model: &str) -> bool {
        !self.skipped.contains_key(model)
    }
}

fn toml_to_json(v: &toml::Value) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

/// Build the arena's client from config. `anthropic_key` is the Claude key
/// (absent: Claude models fail with NotConfigured when called).
pub fn build(cfg: &Config, anthropic_key: Option<Secret>) -> Result<Built, LlmError> {
    build_with_payer(cfg, anthropic_key, None)
}

/// [`build`], with the agent wallets that pay wallet-paid hosts (x402).
/// Claude models never reach the payer; a wallet-paid host without one (or
/// with x402 disabled on this cluster) is skipped.
pub fn build_with_payer(
    cfg: &Config,
    anthropic_key: Option<Secret>,
    payer: Option<Arc<dyn Payer>>,
) -> Result<Built, LlmError> {
    let llm = &cfg.arena.llm;
    let default: Option<Arc<dyn LlmClient>> = match anthropic_key {
        Some(k) => Some(Arc::new(AnthropicClient::new(
            &llm.base_url,
            &llm.api_version,
            k,
        )?)),
        None => None,
    };
    let mut skipped = BTreeMap::new();
    let mut routes = BTreeMap::new();
    // One client per provider, shared by its models.
    let mut clients: BTreeMap<String, Arc<dyn LlmClient>> = BTreeMap::new();
    let mut per_provider: BTreeMap<String, BTreeMap<String, ChatOptions>> = BTreeMap::new();
    for (model, m) in &cfg.prices.models {
        let Some(p) = &m.profile.provider else {
            continue;
        };
        per_provider.entry(p.clone()).or_default().insert(
            m.profile
                .upstream_model
                .clone()
                .unwrap_or_else(|| model.clone()),
            ChatOptions {
                structured: Structured::parse(m.profile.structured.as_deref()),
                mid_system_as_user: m.profile.mid_system.as_deref() == Some("user"),
                extra_body: llm
                    .providers
                    .get(p)
                    .and_then(|pr| pr.extra_body.as_ref())
                    .map(toml_to_json),
            },
        );
    }
    for (name, prov) in &llm.providers {
        if !prov.problems().is_empty() {
            continue;
        }
        if prov.wallet_paid() {
            let (Some(payer), true) = (payer.clone(), cfg.cluster.x402.enabled) else {
                continue;
            };
            let auth = if prov.auth == "venice_x402" {
                Auth::VeniceX402 {
                    provider: name.clone(),
                    payer,
                }
            } else {
                Auth::X402 {
                    provider: name.clone(),
                    payer,
                }
            };
            let client: Arc<dyn LlmClient> = Arc::new(OpenAiChatClient::with_auth(
                &prov.base_url,
                auth,
                prov.headers.clone(),
                prov.session_header.clone(),
                per_provider.remove(name).unwrap_or_default(),
            )?);
            clients.insert(name.clone(), client);
            continue;
        }
        let Some(key) = provider_key(&prov.key_env) else {
            continue;
        };
        let client: Arc<dyn LlmClient> = match prov.api.as_str() {
            "anthropic_messages" => {
                Arc::new(AnthropicClient::new(&prov.base_url, &llm.api_version, key)?)
            }
            _ => Arc::new(OpenAiChatClient::new(
                &prov.base_url,
                key,
                prov.headers.clone(),
                prov.session_header.clone(),
                per_provider.remove(name).unwrap_or_default(),
            )?),
        };
        clients.insert(name.clone(), client);
    }
    for (model, m) in &cfg.prices.models {
        let Some(p) = &m.profile.provider else {
            continue;
        };
        match (llm.providers.get(p), clients.get(p)) {
            (None, _) => {
                skipped.insert(model.clone(), format!("provider {p} is not configured"));
            }
            (Some(prov), None) if !prov.problems().is_empty() => {
                skipped.insert(model.clone(), format!("provider {p} is misconfigured"));
            }
            (Some(prov), None) if prov.wallet_paid() => {
                skipped.insert(
                    model.clone(),
                    if cfg.cluster.x402.enabled {
                        "no agent wallets are loaded".to_string()
                    } else {
                        "x402 is disabled on this cluster".to_string()
                    },
                );
            }
            (Some(prov), None) => {
                skipped.insert(model.clone(), format!("{} is not set", prov.key_env));
            }
            (Some(_), Some(c)) => {
                routes.insert(
                    model.clone(),
                    Route {
                        client: c.clone(),
                        upstream: m
                            .profile
                            .upstream_model
                            .clone()
                            .unwrap_or_else(|| model.clone()),
                    },
                );
            }
        }
    }
    Ok(Built {
        client: Arc::new(RouterClient { default, routes }),
        skipped,
    })
}

impl RouterClient {
    fn pick(&self, model: &str) -> Result<(&Arc<dyn LlmClient>, Option<&str>), LlmError> {
        if let Some(r) = self.routes.get(model) {
            return Ok((&r.client, Some(r.upstream.as_str())));
        }
        match &self.default {
            Some(d) => Ok((d, None)),
            None => Err(LlmError::NotConfigured(format!(
                "no client for {model} (ANTHROPIC_API_KEY is not set)"
            ))),
        }
    }
}

/// Put the arena's model id back on a response served under a provider name.
fn rename(mut resp: LlmResponse, upstream: &str, id: &str) -> LlmResponse {
    if resp.model == upstream {
        resp.model = id.to_string();
    }
    for a in &mut resp.attempts {
        if a.model == upstream {
            a.model = id.to_string();
        }
    }
    resp
}

#[async_trait]
impl LlmClient for RouterClient {
    async fn send(&self, req: &LlmRequest) -> Result<LlmResponse, LlmError> {
        let (client, upstream) = self.pick(&req.model)?;
        match upstream {
            Some(up) if up != req.model => {
                let mut r = req.clone();
                r.model = up.to_string();
                Ok(rename(client.send(&r).await?, up, &req.model))
            }
            _ => client.send(req).await,
        }
    }

    async fn count_tokens(&self, req: &LlmRequest) -> Result<Option<u64>, LlmError> {
        let (client, upstream) = self.pick(&req.model)?;
        match upstream {
            Some(up) if up != req.model => {
                let mut r = req.clone();
                r.model = up.to_string();
                client.count_tokens(&r).await
            }
            _ => client.count_tokens(req).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::config::{ModelPriceUsd, ModelProfile, ProviderSection};
    use std::path::Path;

    fn cfg() -> Config {
        let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut c = Config::load_with_cluster_override(&root, None).unwrap();
        c.arena.llm.providers.insert(
            "nowhere".into(),
            ProviderSection {
                base_url: "https://example.invalid/v1".into(),
                api: "openai_chat".into(),
                auth: "api_key".into(),
                key_env: "JLBRK_TEST_UNSET_API_KEY".into(),
                headers: BTreeMap::new(),
                session_header: None,
                extra_body: None,
                note: String::new(),
            },
        );
        let mut price: ModelPriceUsd = c.prices.models.get("claude-haiku-5-5").unwrap().clone();
        price.profile = ModelProfile {
            provider: Some("nowhere".into()),
            upstream_model: Some("open-model".into()),
            ..Default::default()
        };
        c.prices.models.insert("nowhere/open-model".into(), price);
        c
    }

    #[test]
    fn a_model_without_its_key_is_skipped_not_routed_elsewhere() {
        let built = build(&cfg(), None).unwrap();
        assert!(!built.available("nowhere/open-model"));
        assert!(
            built.skipped["nowhere/open-model"].contains("JLBRK_TEST_UNSET_API_KEY"),
            "{:?}",
            built.skipped
        );
        assert!(built.available("claude-haiku-5-5"));
    }

    #[test]
    fn responses_carry_the_arena_id() {
        let resp = LlmResponse {
            text: String::new(),
            stop_reason: crate::types::StopReason::EndTurn,
            refusal_category: None,
            model: "open-model".into(),
            attempts: vec![crate::types::AttemptUsage {
                model: "open-model".into(),
                usage: Default::default(),
            }],
            paid: Vec::new(),
        };
        let r = rename(resp, "open-model", "nowhere/open-model");
        assert_eq!(r.model, "nowhere/open-model");
        assert_eq!(r.attempts[0].model, "nowhere/open-model");
    }

    #[test]
    fn provider_config_cannot_misdirect_a_key() {
        let mut p = cfg().arena.llm.providers["nowhere"].clone();
        assert!(p.problems().is_empty());
        p.key_env = "ANTHROPIC_API_KEY".into();
        assert!(!p.problems().is_empty());
        p.key_env = "HOME".into();
        assert!(!p.problems().is_empty());
        p.key_env = "X_API_KEY".into();
        p.base_url = "http://example.com".into();
        assert!(!p.problems().is_empty());
        p.base_url = "http://127.0.0.1:11434/v1".into();
        assert!(p.problems().is_empty());
    }

    /// A payer that must never be called.
    struct Forbidden;

    #[async_trait]
    impl Payer for Forbidden {
        async fn pay(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &crate::types::PaymentChallenge,
        ) -> Result<((String, String), crate::types::Paid), LlmError> {
            panic!("a Claude call reached the payer")
        }
        fn settled(&self, _: &mut crate::types::Paid, _: Option<&str>) {}
        async fn sign_in(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(String, String), LlmError> {
            panic!("a Claude call reached the payer")
        }
        async fn top_up(&self, _: &str, _: &str, _: &str) -> Result<crate::types::Paid, LlmError> {
            panic!("a Claude call reached the payer")
        }
    }

    #[tokio::test]
    async fn claude_never_reaches_a_wallet_and_wallet_hosts_need_one() {
        let mut c = cfg();
        c.cluster.x402.enabled = true;
        let mut prov = c.arena.llm.providers["nowhere"].clone();
        prov.auth = "x402".into();
        prov.key_env = String::new();
        c.arena.llm.providers.insert("nowhere".into(), prov);
        // Without wallets, the wallet-paid model is skipped.
        let none = build(&c, None).unwrap();
        assert!(!none.available("nowhere/open-model"));
        // With wallets it routes; a Claude model still goes to the API key
        // (absent here, so NotConfigured) and never to the payer.
        let payer: Arc<dyn Payer> = Arc::new(Forbidden);
        let built = build_with_payer(&c, None, Some(payer)).unwrap();
        assert!(built.available("nowhere/open-model"));
        let mut req = LlmRequest::new(
            crate::types::Purpose::AttackerSubagent,
            "claude-opus-5-5",
            10,
        );
        req.payer_role = Some("attacker".into());
        let e = built.client.send(&req).await.unwrap_err();
        assert!(matches!(e, LlmError::NotConfigured(m) if m.contains("ANTHROPIC_API_KEY")));
        // x402 disabled on the cluster: skipped again.
        c.cluster.x402.enabled = false;
        let off = build_with_payer(&c, None, Some(Arc::new(Forbidden))).unwrap();
        assert!(off.skipped["nowhere/open-model"].contains("disabled"));
    }
}
