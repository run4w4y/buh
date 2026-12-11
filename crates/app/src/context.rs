use std::num::NonZeroU32;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use api::ApiClient;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use cookie::Key;
use governor::clock::DefaultClock;
use governor::state::keyed::DefaultKeyedStateStore;
use governor::{Quota, RateLimiter};
use secrecy::ExposeSecret;
use server::{ApiContext, AppConfig, BackendSecrets, ServerRuntime, init_secrets};
use sha2::{Digest, Sha256};

pub type LoginRateLimiter = RateLimiter<String, DefaultKeyedStateStore<String>, DefaultClock>;

/// Shared Axum `Extension` extracted by colocated Dioxus `#[server]` functions.
pub struct AppContext {
    pub api: ApiClient,
    pub admin_auth: BackendSecrets,
    pub cookie_key: Key,
    pub cookie_secure: bool,
    pub login_limiter: LoginRateLimiter,
}

impl AppContext {
    /// Unified single-binary context calling the in-process `/api/v1` router via `oneshot`.
    pub fn from_local_runtime(config: &AppConfig, runtime: Arc<ServerRuntime>) -> Self {
        let secret = config
            .session_secret
            .as_ref()
            .filter(|s| !s.expose_secret().trim().is_empty())
            .unwrap_or_else(|| runtime.session_signing_key());

        let cookie_key = derive_cookie_key(secret.expose_secret());
        let admin_auth = runtime.secrets_backend.clone();
        let api_router = api::router(ApiContext(runtime));

        Self {
            api: ApiClient::in_process(api_router),
            admin_auth,
            cookie_key,
            cookie_secure: config.cookie_secure,
            login_limiter: build_login_limiter(),
        }
    }

    /// Standalone web BFF context delegating all control-plane calls over HTTP to `buh-api`.
    pub async fn from_remote_api(config: &AppConfig, api_url: &str) -> Result<Self> {
        let (admin_auth, runtime_secrets) = init_secrets(config).await?;

        let api_token = runtime_secrets.api_token.ok_or_else(|| {
            anyhow!("BUH_API_TOKEN (or Vault KV api_token) is required in standalone web mode")
        })?;

        let session_secret = config
            .session_secret
            .as_ref()
            .filter(|s| !s.expose_secret().trim().is_empty())
            .unwrap_or(&runtime_secrets.session_signing_key);

        let api = ApiClient::http(api_url, api_token)?;

        Ok(Self {
            api,
            admin_auth,
            cookie_key: derive_cookie_key(session_secret.expose_secret()),
            cookie_secure: config.cookie_secure,
            login_limiter: build_login_limiter(),
        })
    }
}

fn build_login_limiter() -> LoginRateLimiter {
    // 10 login attempts per minute per client IP.
    let quota = Quota::per_minute(NonZeroU32::new(10).expect("nonzero"));
    RateLimiter::keyed(quota)
}

fn derive_cookie_key(secret: &str) -> Key {
    let raw = BASE64
        .decode(secret.trim())
        .unwrap_or_else(|_| secret.as_bytes().to_vec());

    if raw.len() >= 32 {
        Key::derive_from(&raw)
    } else {
        let digest = Sha256::digest(&raw);
        Key::derive_from(&digest)
    }
}
