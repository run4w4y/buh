use std::future::Future;

use ambassador::delegatable_trait;
use auto_impl::auto_impl;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bon::Builder;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use thiserror::Error;

/// Runtime control-plane secrets fetched at boot.
///
/// Notice: encryption keys and admin passwords are never held here; they live
/// inside Vault Transit and Vault Userpass respectively.
#[derive(Clone, Debug, Deserialize, Builder)]
pub struct RuntimeSecrets {
    pub session_signing_key: SecretString,
    pub hy2_auth_secret: SecretString,
    #[serde(default)]
    pub hy2_traffic_stats_secret: Option<SecretString>,
    #[serde(default)]
    pub api_token: Option<SecretString>,
    #[builder(into)]
    pub xray_public_key: String,
    #[builder(into)]
    pub xray_short_id: String,
    pub hysteria_obfs_password: SecretString,
}

#[derive(Debug, Error)]
pub enum SecretsError {
    #[error("secrets backend configuration error: {0}")]
    Config(String),

    #[error("secrets backend authentication error: {0}")]
    Auth(String),

    #[error("secrets backend error: {0}")]
    Backend(String),

    #[error("ciphertext envelope error: {0}")]
    Cipher(String),
}

/// Constant-time UTF-8 string comparison for tokens and credentials.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// Loads static control-plane secrets needed at runtime.
#[delegatable_trait]
pub trait SecretStore {
    fn load_runtime_secrets(
        &self,
    ) -> impl Future<Output = Result<RuntimeSecrets, SecretsError>> + Send;
}

/// Encrypts and decrypts opaque credential payloads (backed by Vault Transit in production).
#[delegatable_trait]
#[auto_impl(Arc)]
pub trait EnvelopeCipher {
    fn encrypt(
        &self,
        plaintext: &[u8],
    ) -> impl Future<Output = Result<String, SecretsError>> + Send;

    fn decrypt(
        &self,
        ciphertext: &str,
    ) -> impl Future<Output = Result<Vec<u8>, SecretsError>> + Send;
}

/// Verifies console administrator credentials (backed by Vault Userpass in production).
#[delegatable_trait]
#[auto_impl(Arc)]
pub trait AdminAuth {
    fn verify_admin(
        &self,
        username: &str,
        password: &str,
    ) -> impl Future<Output = Result<bool, SecretsError>> + Send;
}

/// In-memory implementation of [`SecretStore`], [`EnvelopeCipher`], and [`AdminAuth`]
/// for local development and automated tests.
#[derive(Clone, Debug, Builder)]
pub struct MemorySecrets {
    pub runtime: RuntimeSecrets,
    #[builder(into, default = "admin".to_owned())]
    pub admin_username: String,
    #[builder(default = SecretString::from("dev-password".to_owned()))]
    pub admin_password: SecretString,
}

impl Default for MemorySecrets {
    fn default() -> Self {
        Self::builder()
            .runtime(
                RuntimeSecrets::builder()
                    .session_signing_key(SecretString::from(BASE64.encode([7u8; 64])))
                    .hy2_auth_secret(SecretString::from("dev-hy2-secret".to_owned()))
                    .hy2_traffic_stats_secret(SecretString::from("dev-hy2-stats-secret".to_owned()))
                    .api_token(SecretString::from("dev-api-token".to_owned()))
                    .xray_public_key("dev-xray-public-key")
                    .xray_short_id("0123456789abcdef")
                    .hysteria_obfs_password(SecretString::from("dev-obfs-password".to_owned()))
                    .build(),
            )
            .build()
    }
}

impl SecretStore for MemorySecrets {
    async fn load_runtime_secrets(&self) -> Result<RuntimeSecrets, SecretsError> {
        Ok(self.runtime.clone())
    }
}

impl EnvelopeCipher for MemorySecrets {
    async fn encrypt(&self, plaintext: &[u8]) -> Result<String, SecretsError> {
        Ok(format!("mem:v1:{}", BASE64.encode(plaintext)))
    }

    async fn decrypt(&self, ciphertext: &str) -> Result<Vec<u8>, SecretsError> {
        let encoded = ciphertext
            .strip_prefix("mem:v1:")
            .ok_or_else(|| SecretsError::Cipher("invalid memory envelope prefix".to_owned()))?;

        BASE64
            .decode(encoded)
            .map_err(|err| SecretsError::Cipher(err.to_string()))
    }
}

impl AdminAuth for MemorySecrets {
    async fn verify_admin(&self, username: &str, password: &str) -> Result<bool, SecretsError> {
        let user_ok = username.as_bytes().ct_eq(self.admin_username.as_bytes());
        let pass_ok = password
            .as_bytes()
            .ct_eq(self.admin_password.expose_secret().as_bytes());

        Ok(bool::from(user_ok & pass_ok))
    }
}
