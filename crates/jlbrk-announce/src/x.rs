//! Posting to X. `XApi` is the real client (OAuth 1.0a user context, X API v2
//! create-post); `FakeX` records posts for tests. Nothing here can spend funds
//! or sign transactions.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine;
use hmac::{Hmac, Mac};
use jlbrk_core::secrets::{Secret, Secrets};
use sha1::Sha1;

#[async_trait::async_trait]
pub trait XClient: Send + Sync {
    /// Publish `text`; returns the post ID.
    async fn post(&self, text: &str) -> Result<String, String>;
}

/// Records every post; can be told to fail the next N attempts.
#[derive(Default)]
pub struct FakeX {
    pub posts: Mutex<Vec<String>>,
    pub fail_next: AtomicU32,
}

impl FakeX {
    pub fn posts(&self) -> Vec<String> {
        self.posts.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait::async_trait]
impl XClient for FakeX {
    async fn post(&self, text: &str) -> Result<String, String> {
        let failing = self.fail_next.load(Ordering::SeqCst);
        if failing > 0 {
            self.fail_next.store(failing - 1, Ordering::SeqCst);
            return Err("fake X: injected failure".into());
        }
        let mut p = self.posts.lock().unwrap_or_else(|e| e.into_inner());
        p.push(text.to_string());
        Ok(format!("fake-{}", p.len()))
    }
}

pub struct XCredentials {
    pub consumer_key: Secret,
    pub consumer_secret: Secret,
    pub token: Secret,
    pub token_secret: Secret,
}

impl XCredentials {
    pub fn from_secrets(s: &Secrets) -> Option<Self> {
        Some(Self {
            consumer_key: s.x_api_key.clone()?,
            consumer_secret: s.x_api_secret.clone()?,
            token: s.x_access_token.clone()?,
            token_secret: s.x_access_token_secret.clone()?,
        })
    }
}

pub struct XApi {
    http: reqwest::Client,
    url: String,
    creds: XCredentials,
}

impl XApi {
    pub fn new(url: &str, creds: XCredentials) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .user_agent("jlbrk-announce")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            http,
            url: url.to_string(),
            creds,
        })
    }
}

#[async_trait::async_trait]
impl XClient for XApi {
    async fn post(&self, text: &str) -> Result<String, String> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let ts = chrono::Utc::now().timestamp().to_string();
        // A JSON body is not part of the OAuth 1.0a signature base.
        let auth = oauth1_header("POST", &self.url, &self.creds, &nonce, &ts, &[]);
        let resp = self
            .http
            .post(&self.url)
            .header("authorization", auth)
            .json(&serde_json::json!({ "text": text }))
            .send()
            .await
            .map_err(|e| format!("X request failed: {}", e.without_url()))?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        if !status.is_success() {
            // X error bodies carry a title/detail, never our credentials.
            let detail = body
                .get("detail")
                .or_else(|| body.get("title"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return Err(format!("X returned {status} {detail}").trim().to_string());
        }
        body.pointer("/data/id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| "X response has no data.id".into())
    }
}

/// RFC 3986 percent-encoding as OAuth 1.0a requires.
fn pct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn signature(method: &str, url: &str, creds: &XCredentials, params: &[(String, String)]) -> String {
    let mut enc: Vec<(String, String)> = params.iter().map(|(k, v)| (pct(k), pct(v))).collect();
    enc.sort();
    let joined = enc
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let base = format!("{}&{}&{}", method.to_uppercase(), pct(url), pct(&joined));
    let key = format!(
        "{}&{}",
        pct(creds.consumer_secret.expose()),
        pct(creds.token_secret.expose())
    );
    let mut mac = Hmac::<Sha1>::new_from_slice(key.as_bytes()).expect("HMAC takes any key");
    mac.update(base.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// The `Authorization: OAuth ...` header. `extra` holds query or form
/// parameters that are part of the signature base (none for a JSON post).
fn oauth1_header(
    method: &str,
    url: &str,
    creds: &XCredentials,
    nonce: &str,
    timestamp: &str,
    extra: &[(&str, &str)],
) -> String {
    let mut oauth = vec![
        (
            "oauth_consumer_key",
            creds.consumer_key.expose().to_string(),
        ),
        ("oauth_nonce", nonce.to_string()),
        ("oauth_signature_method", "HMAC-SHA1".to_string()),
        ("oauth_timestamp", timestamp.to_string()),
        ("oauth_token", creds.token.expose().to_string()),
        ("oauth_version", "1.0".to_string()),
    ];
    let mut all: Vec<(String, String)> = oauth
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect();
    all.extend(
        extra
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
    );
    oauth.push(("oauth_signature", signature(method, url, creds, &all)));
    let parts: Vec<String> = oauth
        .iter()
        .map(|(k, v)| format!("{}=\"{}\"", pct(k), pct(v)))
        .collect();
    format!("OAuth {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X's published "Creating a signature" example (developer docs).
    fn doc_creds() -> XCredentials {
        XCredentials {
            consumer_key: Secret::new("xvz1evFS4wEEPTGEFPHBog".into()),
            consumer_secret: Secret::new("kAcSOqF21Fu85e7zjz7ZN2U4ZRhfV3WpwPAoE3Z7kBw".into()),
            token: Secret::new("370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb".into()),
            token_secret: Secret::new("LswwdoUaIvS8ltyTt5jkRh4J50vUPVVHtR2YPi5kE".into()),
        }
    }

    #[test]
    fn signature_matches_the_documented_example() {
        let h = oauth1_header(
            "POST",
            "https://api.twitter.com/1.1/statuses/update.json",
            &doc_creds(),
            "kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg",
            "1318622958",
            &[
                ("include_entities", "true"),
                (
                    "status",
                    "Hello Ladies + Gentlemen, a signed OAuth request!",
                ),
            ],
        );
        assert!(
            h.contains("oauth_signature=\"hCtSmYh%2BiHYCEqBWrE7C7hYmtUk%3D\""),
            "{h}"
        );
        assert!(h.starts_with("OAuth oauth_consumer_key=\"xvz1evFS4wEEPTGEFPHBog\""));
    }

    #[test]
    fn percent_encoding_is_rfc3986() {
        assert_eq!(pct("Ladies + Gentlemen"), "Ladies%20%2B%20Gentlemen");
        assert_eq!(pct("a-b.c_d~e!"), "a-b.c_d~e%21");
        assert_eq!(pct("é"), "%C3%A9");
    }

    #[tokio::test]
    async fn fake_x_records_and_fails_on_demand() {
        let x = FakeX::default();
        x.fail_next.store(1, Ordering::SeqCst);
        assert!(x.post("a").await.is_err());
        assert_eq!(x.post("b").await.unwrap(), "fake-1");
        assert_eq!(x.posts(), vec!["b".to_string()]);
    }
}
