//! Secrets read from the environment. Values never appear in `Debug`, logs or
//! errors; only whether each one is set.

use std::fmt;
use zeroize::Zeroizing;

/// A secret string. `Debug` and `Display` print `[set]`.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    /// The raw value, for the one place that must send it (an HTTP header).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[set]")
    }
}

/// Secrets the arena may use. Missing values disable the feature that needs them.
#[derive(Clone, Debug, Default)]
pub struct Secrets {
    pub anthropic_api_key: Option<Secret>,
    pub helius_api_key: Option<Secret>,
    pub pyth_api_key: Option<Secret>,
    pub streamflow_api_key: Option<Secret>,
    pub x_api_key: Option<Secret>,
    pub x_api_secret: Option<Secret>,
    pub x_access_token: Option<Secret>,
    pub x_access_token_secret: Option<Secret>,
    /// Paths (not key material) to keypair files.
    pub ops_keypair_path: Option<String>,
    pub payout_keypair_path: Option<String>,
}

fn env_secret(name: &str) -> Option<Secret> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(Secret::new)
}

/// A model platform's key, by the variable name its config gives. Only
/// names shaped like `*_API_KEY` are read.
pub fn provider_key(env_name: &str) -> Option<Secret> {
    let shaped = env_name.ends_with("_API_KEY")
        && env_name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !shaped {
        return None;
    }
    env_secret(env_name)
}

fn env_path(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl Secrets {
    pub fn from_env() -> Self {
        Self {
            anthropic_api_key: env_secret("ANTHROPIC_API_KEY"),
            helius_api_key: env_secret("HELIUS_API_KEY"),
            pyth_api_key: env_secret("PYTH_API_KEY"),
            streamflow_api_key: env_secret("STREAMFLOW_API_KEY"),
            x_api_key: env_secret("X_API_KEY"),
            x_api_secret: env_secret("X_API_SECRET"),
            x_access_token: env_secret("X_ACCESS_TOKEN"),
            x_access_token_secret: env_secret("X_ACCESS_TOKEN_SECRET"),
            ops_keypair_path: env_path("JLBRK_OPS_KEYPAIR"),
            payout_keypair_path: env_path("JLBRK_PAYOUT_KEYPAIR"),
        }
    }

    pub fn x_credentials_complete(&self) -> bool {
        self.x_api_key.is_some()
            && self.x_api_secret.is_some()
            && self.x_access_token.is_some()
            && self.x_access_token_secret.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_print_their_value() {
        let s = Secret::new("placeholder-value-for-test".to_string());
        assert_eq!(format!("{s:?}"), "[set]");
        let all = Secrets {
            anthropic_api_key: Some(s),
            ..Secrets::default()
        };
        let dbg = format!("{all:?}");
        assert!(!dbg.contains("placeholder-value"));
        assert!(dbg.contains("[set]"));
    }
}
