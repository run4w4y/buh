use std::collections::BTreeMap;
use std::future::Future;

use ambassador::delegatable_trait;
use auto_impl::auto_impl;
use bon::Builder;
use domain::{NodeConfig, NodeHealth, NodeSourceStatus};
use futures::future::join_all;
use thiserror::Error;

/// Failure returned by a [`NodeSource`] during node discovery or mutation.
#[derive(Debug, Error)]
pub enum NodeSourceError {
    #[error("node source configuration error: {0}")]
    Config(String),

    #[error("node source authentication error: {0}")]
    Auth(String),

    #[error("node source transport error: {0}")]
    Transport(String),

    #[error("node source API error: {0}")]
    Api(String),

    #[error("node source parse error: {0}")]
    Parse(String),

    #[error("node source is read-only")]
    ReadOnly,

    #[error("node `{0}` not found")]
    NotFound(String),

    #[error("node conflict: {0}")]
    Conflict(String),
}

/// Edge VPN node discovered from an infrastructure or API source.
#[derive(Debug, Clone, PartialEq, Eq, Builder)]
pub struct DiscoveredNode {
    /// Source-native identifier (for example a Nomad node UUID or managed node ID).
    #[builder(into)]
    pub external_id: String,
    /// Discovered endpoint configuration using the node's stable canonical `id`.
    pub config: NodeConfig,
    /// Current operational health reported by the discovery backend.
    #[builder(default)]
    pub health: NodeHealth,
    /// Read-only infrastructure diagnostics displayed in the console.
    #[builder(default)]
    pub metadata: BTreeMap<String, String>,
}

/// Outcome of polling one configured [`NodeSource`].
#[derive(Debug)]
pub struct SourceDiscovery {
    pub source_id: &'static str,
    pub source_label: &'static str,
    pub writable: bool,
    pub outcome: Result<Vec<DiscoveredNode>, NodeSourceError>,
}

/// Pluggable boundary for edge VPN node discovery and optional write management.
#[delegatable_trait]
#[auto_impl(Box)]
pub trait NodeSource {
    fn id(&self) -> &'static str;

    fn label(&self) -> &'static str;

    fn writable(&self) -> bool {
        false
    }

    fn discover(&self)
    -> impl Future<Output = Result<Vec<DiscoveredNode>, NodeSourceError>> + Send;

    fn create_node(
        &self,
        _node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        async { Err(NodeSourceError::ReadOnly) }
    }

    fn update_node(
        &self,
        _node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        async { Err(NodeSourceError::ReadOnly) }
    }

    fn delete_node(&self, _id: &str) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        async { Err(NodeSourceError::ReadOnly) }
    }

    /// Updates `enabled` on a writable source if the node belongs to it.
    /// Returns `Ok(true)` if updated, `Ok(false)` if not owned by this source.
    fn set_node_enabled(
        &self,
        _id: &str,
        _enabled: bool,
    ) -> impl Future<Output = Result<bool, NodeSourceError>> + Send {
        async { Err(NodeSourceError::ReadOnly) }
    }
}

/// Multi-source node catalog consumed by the control-plane service.
pub trait NodeSourceCatalog {
    fn can_manage_nodes(&self) -> bool;

    fn initial_statuses(&self) -> Vec<NodeSourceStatus>;

    fn discover_all(&self) -> impl Future<Output = Vec<SourceDiscovery>> + Send;

    fn create_node(
        &self,
        node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send;

    fn update_node(
        &self,
        node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send;

    fn delete_node(&self, id: &str) -> impl Future<Output = Result<(), NodeSourceError>> + Send;

    fn set_node_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> impl Future<Output = Result<bool, NodeSourceError>> + Send;
}

impl<T> NodeSourceCatalog for T
where
    T: NodeSource + Sync,
{
    fn can_manage_nodes(&self) -> bool {
        self.writable()
    }

    fn initial_statuses(&self) -> Vec<NodeSourceStatus> {
        vec![
            NodeSourceStatus::builder()
                .id(self.id())
                .label(self.label())
                .healthy(true)
                .writable(self.writable())
                .discovered_count(0)
                .build(),
        ]
    }

    async fn discover_all(&self) -> Vec<SourceDiscovery> {
        vec![SourceDiscovery {
            source_id: self.id(),
            source_label: self.label(),
            writable: self.writable(),
            outcome: self.discover().await,
        }]
    }

    fn create_node(
        &self,
        node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        NodeSource::create_node(self, node)
    }

    fn update_node(
        &self,
        node: &NodeConfig,
    ) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        NodeSource::update_node(self, node)
    }

    fn delete_node(&self, id: &str) -> impl Future<Output = Result<(), NodeSourceError>> + Send {
        NodeSource::delete_node(self, id)
    }

    fn set_node_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> impl Future<Output = Result<bool, NodeSourceError>> + Send {
        NodeSource::set_node_enabled(self, id, enabled)
    }
}

/// Composes zero or more [`NodeSource`] implementations into a single [`NodeSourceCatalog`].
#[derive(Debug, Clone)]
pub struct CompositeNodeSource<T = StaticNodeSource> {
    sources: Vec<T>,
}

impl<T> Default for CompositeNodeSource<T> {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
        }
    }
}

impl CompositeNodeSource<StaticNodeSource> {
    pub fn empty() -> Self {
        Self::default()
    }
}

impl<T> CompositeNodeSource<T> {
    pub fn new(sources: Vec<T>) -> Self {
        Self { sources }
    }

    pub fn sources(&self) -> &[T] {
        &self.sources
    }
}

impl<T> CompositeNodeSource<T>
where
    T: NodeSource,
{
    fn writable_source(&self) -> Option<&T> {
        self.sources.iter().find(|source| source.writable())
    }
}

impl<T> NodeSourceCatalog for CompositeNodeSource<T>
where
    T: NodeSource + Sync,
{
    fn can_manage_nodes(&self) -> bool {
        self.writable_source().is_some()
    }

    fn initial_statuses(&self) -> Vec<NodeSourceStatus> {
        self.sources
            .iter()
            .map(|source| {
                NodeSourceStatus::builder()
                    .id(source.id())
                    .label(source.label())
                    .healthy(true)
                    .writable(source.writable())
                    .discovered_count(0)
                    .build()
            })
            .collect()
    }

    async fn discover_all(&self) -> Vec<SourceDiscovery> {
        let futures = self.sources.iter().map(|source| async move {
            SourceDiscovery {
                source_id: source.id(),
                source_label: source.label(),
                writable: source.writable(),
                outcome: source.discover().await,
            }
        });

        join_all(futures).await
    }

    async fn create_node(&self, node: &NodeConfig) -> Result<(), NodeSourceError> {
        let source = self.writable_source().ok_or(NodeSourceError::ReadOnly)?;
        source.create_node(node).await
    }

    async fn update_node(&self, node: &NodeConfig) -> Result<(), NodeSourceError> {
        let source = self.writable_source().ok_or(NodeSourceError::ReadOnly)?;
        source.update_node(node).await
    }

    async fn delete_node(&self, id: &str) -> Result<(), NodeSourceError> {
        let source = self.writable_source().ok_or(NodeSourceError::ReadOnly)?;
        source.delete_node(id).await
    }

    async fn set_node_enabled(&self, id: &str, enabled: bool) -> Result<bool, NodeSourceError> {
        let Some(source) = self.writable_source() else {
            return Ok(false);
        };

        source.set_node_enabled(id, enabled).await
    }
}

/// Static in-memory [`NodeSource`] useful for unit tests.
#[derive(Debug, Clone)]
pub struct StaticNodeSource {
    id: &'static str,
    label: &'static str,
    nodes: Vec<DiscoveredNode>,
}

impl StaticNodeSource {
    pub fn new(id: &'static str, label: &'static str, nodes: Vec<DiscoveredNode>) -> Self {
        Self { id, label, nodes }
    }
}

impl NodeSource for StaticNodeSource {
    fn id(&self) -> &'static str {
        self.id
    }

    fn label(&self) -> &'static str {
        self.label
    }

    async fn discover(&self) -> Result<Vec<DiscoveredNode>, NodeSourceError> {
        Ok(self.nodes.clone())
    }
}
