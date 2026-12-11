use std::future::Future;

use ambassador::delegatable_trait;
use auto_impl::auto_impl;
use domain::{DeviceSpec, NodeConfig, NodeOverride, RuleBundle, RuleSetSpec};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
use thiserror::Error;

fn serialize_secret<S: Serializer>(
    secret: &SecretString,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(secret.expose_secret())
}

/// Optimistic concurrency wrapper returned alongside stored records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioned<T> {
    pub value: T,
    pub revision: u64,
}

/// Server-only per-device secret credentials, serialized and encrypted via
/// `EnvelopeCipher` (Vault Transit) before storage in [`StoredDevice`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceCredentials {
    #[serde(serialize_with = "serialize_secret")]
    pub subscription_token: SecretString,
    pub xray_uuid: String,
    #[serde(serialize_with = "serialize_secret")]
    pub hysteria_password: SecretString,
}

/// Server-only persisted device record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredDevice {
    pub id: String,
    #[serde(flatten)]
    pub spec: DeviceSpec,
    /// Hex SHA-256 of `subscription_token` used for constant-time lookup without
    /// decrypting every device on each subscription request.
    pub token_sha256: String,
    /// Ciphertext returned by `EnvelopeCipher` (e.g. `vault:v1:...`).
    pub encrypted_credentials: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("storage backend error: {0}")]
    Backend(String),

    #[error("storage authentication failed: {0}")]
    Auth(String),

    #[error("storage TLS configuration error: {0}")]
    Tls(String),

    #[error("JSON serialization error for `{key}`: {source}")]
    Json {
        key: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("concurrent modification conflict on `{0}`")]
    Conflict(String),
}

/// Sorts manual nodes alphabetically by `(code, id)`.
pub fn sort_nodes(nodes: &mut [NodeConfig]) {
    nodes.sort_by(|a, b| {
        a.code
            .to_ascii_lowercase()
            .cmp(&b.code.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Sorts node overrides alphabetically by `node_id`.
pub fn sort_node_overrides(overrides: &mut [NodeOverride]) {
    overrides.sort_by(|a, b| a.node_id.cmp(&b.node_id));
}

/// Sorts rule-sets alphabetically by slug.
pub fn sort_rule_sets(sets: &mut [RuleSetSpec]) {
    sets.sort_by(|a, b| a.slug.cmp(&b.slug));
}

/// Sorts bundles alphabetically by slug.
pub fn sort_bundles(bundles: &mut [RuleBundle]) {
    bundles.sort_by(|a, b| a.slug.cmp(&b.slug));
}

/// Sorts stored devices alphabetically by case-insensitive device name.
pub fn sort_devices(devices: &mut [StoredDevice]) {
    devices.sort_by_key(|device| device.spec.name.to_ascii_lowercase());
}

/// Persistence boundary for API-managed edge nodes (consumed by `nodes-api`).
#[delegatable_trait]
#[auto_impl(Box, Arc)]
pub trait ManagedNodeStore {
    fn list_managed_nodes(
        &self,
    ) -> impl Future<Output = Result<Vec<NodeConfig>, StoreError>> + Send;

    fn get_managed_node(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<Option<Versioned<NodeConfig>>, StoreError>> + Send;

    fn save_managed_node(
        &self,
        node: &NodeConfig,
        expected: Option<u64>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn delete_managed_node(&self, id: &str) -> impl Future<Output = Result<(), StoreError>> + Send;
}

/// Backend-neutral persistence boundary for node overrides, rule sets, rule bundles, and devices.
#[delegatable_trait]
#[auto_impl(Box, Arc)]
pub trait Store {
    fn ping(&self) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list_node_overrides(
        &self,
    ) -> impl Future<Output = Result<Vec<NodeOverride>, StoreError>> + Send;

    fn get_node_override(
        &self,
        node_id: &str,
    ) -> impl Future<Output = Result<Option<Versioned<NodeOverride>>, StoreError>> + Send;

    fn save_node_override(
        &self,
        override_entry: &NodeOverride,
        expected: Option<u64>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn delete_node_override(
        &self,
        node_id: &str,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list_rule_sets(&self) -> impl Future<Output = Result<Vec<RuleSetSpec>, StoreError>> + Send;

    fn get_rule_set(
        &self,
        slug: &str,
    ) -> impl Future<Output = Result<Option<Versioned<RuleSetSpec>>, StoreError>> + Send;

    fn save_rule_set(
        &self,
        rule_set: &RuleSetSpec,
        expected: Option<u64>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn delete_rule_set(&self, slug: &str) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list_bundles(&self) -> impl Future<Output = Result<Vec<RuleBundle>, StoreError>> + Send;

    fn get_bundle(
        &self,
        slug: &str,
    ) -> impl Future<Output = Result<Option<Versioned<RuleBundle>>, StoreError>> + Send;

    fn save_bundle(
        &self,
        bundle: &RuleBundle,
        expected: Option<u64>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn delete_bundle(&self, slug: &str) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list_devices(&self) -> impl Future<Output = Result<Vec<StoredDevice>, StoreError>> + Send;

    fn get_device(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<Option<Versioned<StoredDevice>>, StoreError>> + Send;

    fn save_device(
        &self,
        device: &StoredDevice,
        expected: Option<u64>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn delete_device(&self, id: &str) -> impl Future<Output = Result<(), StoreError>> + Send;
}
