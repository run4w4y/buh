#[cfg(test)]
mod test;

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bon::Builder;
use moka::future::Cache;
use secrecy::{ExposeSecret, SecretString};
use secrets_core::{AdminAuth, EnvelopeCipher, RuntimeSecrets, SecretStore, SecretsError};
use tracing::{instrument, warn};
use vaultrs::{
    auth::userpass,
    client::{VaultClient, VaultClientSettingsBuilder},
    error::ClientError,
    kv2, token, transit,
};

const TOKEN_REFRESH_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Connection settings for [`VaultSecrets`].
#[derive(Debug, Clone, Builder)]
pub struct VaultConfig {
    #[builder(into)]
    pub address: String,
    #[builder(into, default = "secret".to_owned())]
    pub kv_mount: String,
    #[builder(into, default = "buh/config".to_owned())]
    pub kv_path: String,
    #[builder(into, default = "transit".to_owned())]
    pub transit_mount: String,
    #[builder(into, default = "buh-devices".to_owned())]
    pub transit_key: String,
    #[builder(into, default = "buh-userpass".to_owned())]
    pub userpass_mount: String,
    pub token_file: Option<PathBuf>,
    pub static_token: Option<SecretString>,
    pub ca_file: Option<PathBuf>,
}

/// Vault-backed [`SecretStore`], [`EnvelopeCipher`] (Transit), and [`AdminAuth`] (Userpass).
///
/// Reloads the Nomad-managed Vault token file periodically and immediately on 403 responses.
pub struct VaultSecrets {
    config: VaultConfig,
    cached: Cache<(), Arc<VaultClient>>,
}

impl VaultSecrets {
    pub fn new(config: VaultConfig) -> Result<Self, SecretsError> {
        if config.address.trim().is_empty() {
            return Err(SecretsError::Config(
                "vault address cannot be empty".to_owned(),
            ));
        }

        let cached = Cache::builder()
            .max_capacity(1)
            .time_to_live(TOKEN_REFRESH_INTERVAL)
            .build();

        Ok(Self { config, cached })
    }

    async fn with_retry<T, F, Fut>(&self, mut op: F) -> Result<T, SecretsError>
    where
        F: FnMut(Arc<VaultClient>) -> Fut,
        Fut: Future<Output = Result<T, ClientError>>,
    {
        let client = self.client(false).await?;

        match op(client).await {
            Ok(value) => Ok(value),
            Err(err) if is_auth_error(&err) => {
                let refreshed = self.client(true).await?;
                op(refreshed)
                    .await
                    .map_err(|retry_err| SecretsError::Backend(retry_err.to_string()))
            }
            Err(err) => Err(SecretsError::Backend(err.to_string())),
        }
    }

    async fn client(&self, force_refresh: bool) -> Result<Arc<VaultClient>, SecretsError> {
        if force_refresh {
            self.cached.invalidate(&()).await;
        }

        self.cached
            .try_get_with((), async {
                let token = self.read_token().await?;
                let client = self.build_client(token.expose_secret())?;

                Ok(Arc::new(client))
            })
            .await
            .map_err(|err: Arc<SecretsError>| {
                Arc::try_unwrap(err).unwrap_or_else(|shared| SecretsError::Auth(shared.to_string()))
            })
    }

    fn build_client(&self, token: &str) -> Result<VaultClient, SecretsError> {
        let mut settings = VaultClientSettingsBuilder::default();
        settings.address(&self.config.address).token(token);

        if let Some(ca_path) = &self.config.ca_file {
            settings.ca_certs(vec![ca_path.to_string_lossy().into_owned()]);
        }

        let built = settings
            .build()
            .map_err(|err| SecretsError::Config(format!("vault client settings: {err}")))?;

        VaultClient::new(built).map_err(|err| SecretsError::Config(format!("vault client: {err}")))
    }

    async fn read_token(&self) -> Result<SecretString, SecretsError> {
        if let Some(path) = &self.config.token_file {
            match tokio::fs::read_to_string(path).await {
                Ok(raw) => {
                    let trimmed = raw.trim();

                    if !trimmed.is_empty() {
                        return Ok(SecretString::from(trimmed.to_owned()));
                    }
                }
                Err(err) if self.config.static_token.is_none() => {
                    return Err(SecretsError::Auth(format!(
                        "reading Vault token file {}: {err}",
                        path.display()
                    )));
                }
                Err(_) => {}
            }
        }

        if let Some(token) = &self.config.static_token {
            let trimmed = token.expose_secret().trim();

            if !trimmed.is_empty() {
                return Ok(SecretString::from(trimmed.to_owned()));
            }
        }

        Err(SecretsError::Auth(
            "no Vault token available in token file or static token".to_owned(),
        ))
    }
}

impl SecretStore for VaultSecrets {
    #[instrument(skip(self), err)]
    async fn load_runtime_secrets(&self) -> Result<RuntimeSecrets, SecretsError> {
        let mount = self.config.kv_mount.clone();
        let path = self.config.kv_path.clone();

        self.with_retry(|client| {
            let mount = mount.clone();
            let path = path.clone();

            async move { kv2::read(client.as_ref(), &mount, &path).await }
        })
        .await
    }
}

impl EnvelopeCipher for VaultSecrets {
    #[instrument(skip(self, plaintext), err)]
    async fn encrypt(&self, plaintext: &[u8]) -> Result<String, SecretsError> {
        let encoded = BASE64.encode(plaintext);
        let mount = self.config.transit_mount.clone();
        let key = self.config.transit_key.clone();

        let response = self
            .with_retry(|client| {
                let mount = mount.clone();
                let key = key.clone();
                let encoded = encoded.clone();

                async move {
                    transit::data::encrypt(client.as_ref(), &mount, &key, &encoded, None).await
                }
            })
            .await?;

        Ok(response.ciphertext)
    }

    #[instrument(skip(self, ciphertext), err)]
    async fn decrypt(&self, ciphertext: &str) -> Result<Vec<u8>, SecretsError> {
        let mount = self.config.transit_mount.clone();
        let key = self.config.transit_key.clone();
        let ciphertext = ciphertext.to_owned();

        let response = self
            .with_retry(|client| {
                let mount = mount.clone();
                let key = key.clone();
                let ciphertext = ciphertext.clone();

                async move {
                    transit::data::decrypt(client.as_ref(), &mount, &key, &ciphertext, None).await
                }
            })
            .await?;

        BASE64.decode(response.plaintext.trim()).map_err(|err| {
            SecretsError::Cipher(format!("invalid base64 from Vault Transit: {err}"))
        })
    }
}

impl AdminAuth for VaultSecrets {
    #[instrument(skip(self, password), err)]
    async fn verify_admin(&self, username: &str, password: &str) -> Result<bool, SecretsError> {
        let trimmed_user = username.trim();

        if trimmed_user.is_empty() || password.is_empty() {
            return Ok(false);
        }

        let login_client = self.build_client("")?;
        let auth = match userpass::login(
            &login_client,
            &self.config.userpass_mount,
            trimmed_user,
            password,
        )
        .await
        {
            Ok(info) => info,
            Err(err) if is_invalid_credentials(&err) => return Ok(false),
            Err(err) => return Err(SecretsError::Backend(err.to_string())),
        };

        // Immediately revoke the ephemeral login token; buh issues its own session cookie.
        if let Ok(ephemeral) = self.build_client(&auth.client_token)
            && let Err(err) = token::revoke_self(&ephemeral).await
        {
            warn!(error = %err, "failed revoking ephemeral Vault userpass token");
        }

        Ok(true)
    }
}

fn is_auth_error(err: &ClientError) -> bool {
    matches!(
        err,
        ClientError::APIError {
            code: 401 | 403,
            ..
        }
    )
}

fn is_invalid_credentials(err: &ClientError) -> bool {
    matches!(err, ClientError::APIError { code: 400, .. })
}
