mod bundles;
mod devices;
mod nodes;
mod rule_sets;
mod subscriptions;

#[cfg(test)]
mod test;

pub use rule_sets::{
    CompiledRuleSetContent, ImportedRulesView, RuleSetEntriesPage, StoreSnapshotResolver,
};
pub use subscriptions::SubscriptionResult;

use std::collections::HashMap;
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bon::Builder;
use bytes::Bytes;
use catalog::{CatalogClient, CatalogError};
use clients_core::{ClientCatalog, RenderError, RuleImportError};
use domain::{ClientFormatInfo, DomainError, EdgeSyncStatus, NodeSourceStatus};
use edge_core::{EdgeTarget, NoopEdgeDispatcher};
use moka::sync::Cache;
use nodes_core::{CompositeNodeSource, DiscoveredNode, NodeSourceError};
use rand::RngCore;
use secrecy::{ExposeSecret, SecretString};
use secrets_core::{EnvelopeCipher, RuntimeSecrets, SecretsError};
use sha2::{Digest, Sha256};
use store_core::{DeviceCredentials, StoreError};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};

use crate::rule_sets::{CachedRuleSet, RuleSetSchedulerChannel};

const MAX_LAST_SEEN_ENTRIES: u64 = 4_096;
const MAX_SYNC_LOCK_ENTRIES: u64 = 1_024;
const MAX_FEED_RENDER_CACHE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("{0}")]
    Domain(#[from] DomainError),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("node source error: {0}")]
    NodeSource(#[from] NodeSourceError),

    #[error("storage error: {0}")]
    Store(#[from] StoreError),

    #[error("secrets error: {0}")]
    Secrets(#[from] SecretsError),

    #[error("render error: {0}")]
    Render(#[from] RenderError),

    #[error("rule catalog error: {0}")]
    Catalog(#[from] CatalogError),

    #[error("rule import error: {0}")]
    Import(#[from] RuleImportError),

    #[error("internal error: {0}")]
    Internal(String),
}

impl From<garde::Report> for ServiceError {
    fn from(report: garde::Report) -> Self {
        Self::Domain(DomainError::from(report))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LastSeen {
    pub at: String,
    pub user_agent: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceSnapshot {
    pub status: NodeSourceStatus,
    pub writable: bool,
    pub nodes: Vec<DiscoveredNode>,
}

fn new_feed_render_cache() -> Cache<(String, String, String), Bytes> {
    Cache::builder()
        .max_capacity(MAX_FEED_RENDER_CACHE_BYTES)
        .weigher(|_key, value: &Bytes| u32::try_from(value.len().max(1)).unwrap_or(u32::MAX))
        .build()
}

/// Framework-agnostic control-plane service for devices, rule sets, rule bundles,
/// nodes, multi-client subscriptions, Hysteria 2 auth, and live edge reconciliation.
#[derive(Builder)]
pub struct BuhService<S, C, N = CompositeNodeSource, D = NoopEdgeDispatcher> {
    pub(crate) store: S,
    pub(crate) cipher: C,
    #[builder(default)]
    pub(crate) fallback_edge_targets: Vec<EdgeTarget>,
    pub(crate) edge_dispatcher: D,
    pub(crate) node_source: N,
    #[builder(default)]
    pub(crate) clients: ClientCatalog,
    #[builder(default = CatalogClient::new(None))]
    pub(crate) catalog: CatalogClient,
    pub(crate) secrets: RuntimeSecrets,
    #[builder(into)]
    pub(crate) public_base_url: String,
    #[builder(skip = Cache::new(MAX_LAST_SEEN_ENTRIES))]
    pub(crate) last_seen: Cache<String, LastSeen>,
    #[builder(skip)]
    pub(crate) edge_statuses: RwLock<Vec<EdgeSyncStatus>>,
    #[builder(skip)]
    pub(crate) source_snapshots: RwLock<Vec<SourceSnapshot>>,
    #[builder(skip)]
    pub(crate) rule_set_cache: RwLock<HashMap<String, CachedRuleSet>>,
    #[builder(skip = Cache::new(MAX_SYNC_LOCK_ENTRIES))]
    pub(crate) rule_set_sync_locks: Cache<String, Arc<Mutex<()>>>,
    #[builder(skip = new_feed_render_cache())]
    pub(crate) feed_render_cache: Cache<(String, String, String), Bytes>,
    #[builder(skip)]
    pub(crate) rule_set_scheduler: RuleSetSchedulerChannel,
}

impl<S, C, N, D> BuhService<S, C, N, D> {
    pub fn verify_api_token(&self, candidate: &str) -> bool {
        let Some(expected) = self
            .secrets
            .api_token
            .as_ref()
            .map(ExposeSecret::expose_secret)
            .filter(|token| !token.trim().is_empty())
        else {
            return false;
        };

        secrets_core::constant_time_eq(candidate, expected)
    }

    pub fn client_formats(&self) -> Vec<ClientFormatInfo> {
        self.clients.formats()
    }

    pub(crate) fn install_uri(
        &self,
        format_id: &str,
        url: &str,
        device_name: &str,
    ) -> Option<String> {
        self.clients.install_uri(format_id, url, device_name)
    }

    pub(crate) fn install_action_label(&self, format_id: &str) -> Option<String> {
        self.clients
            .capabilities(format_id)
            .and_then(|caps| caps.install_action_label)
    }

    pub(crate) fn subscription_url(&self, token: &str) -> String {
        format!("{}/p/{token}", self.public_base_url.trim_end_matches('/'))
    }

    pub(crate) fn feed_base_url(&self, token: &str) -> String {
        format!("{}/r/{token}", self.public_base_url.trim_end_matches('/'))
    }

    pub(crate) fn generate_credentials() -> DeviceCredentials {
        DeviceCredentials {
            subscription_token: random_urlsafe_token(32),
            xray_uuid: uuid::Uuid::new_v4().to_string(),
            hysteria_password: random_urlsafe_token(24),
        }
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    C: EnvelopeCipher,
{
    pub(crate) async fn encrypt_credentials(
        &self,
        creds: &DeviceCredentials,
    ) -> Result<String, ServiceError> {
        let json = serde_json::to_vec(creds)
            .map_err(|err| ServiceError::Internal(format!("serialize credentials: {err}")))?;

        Ok(self.cipher.encrypt(&json).await?)
    }

    pub(crate) async fn decrypt_credentials(
        &self,
        ciphertext: &str,
    ) -> Result<DeviceCredentials, ServiceError> {
        let bytes = self.cipher.decrypt(ciphertext).await?;

        serde_json::from_slice(&bytes)
            .map_err(|err| ServiceError::Internal(format!("parse decrypted credentials: {err}")))
    }
}

pub(crate) fn random_urlsafe_token(num_bytes: usize) -> SecretString {
    let mut bytes = vec![0u8; num_bytes];
    rand::rng().fill_bytes(&mut bytes);

    SecretString::from(URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());

    hex::encode(hasher.finalize())
}

pub(crate) fn credentials_token_hash(creds: &DeviceCredentials) -> String {
    sha256_hex(creds.subscription_token.expose_secret())
}
