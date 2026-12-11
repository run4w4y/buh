use domain::{NodeConfig, NodeHealth};
use nodes_core::{DiscoveredNode, NodeSource, NodeSourceError};
use store_core::{ManagedNodeStore, StoreError};
use tracing::instrument;

/// Store-backed writable [`NodeSource`] for API- and Terraform-managed edge nodes.
#[derive(Debug, Clone)]
pub struct ApiNodeSource<S> {
    store: S,
}

impl<S> ApiNodeSource<S> {
    pub fn new(store: S) -> Self {
        Self { store }
    }
}

fn map_store_err(err: StoreError) -> NodeSourceError {
    match err {
        StoreError::Conflict(detail) => NodeSourceError::Conflict(detail),
        other => NodeSourceError::Api(other.to_string()),
    }
}

impl<S> NodeSource for ApiNodeSource<S>
where
    S: ManagedNodeStore + Sync,
{
    fn id(&self) -> &'static str {
        "api"
    }

    fn label(&self) -> &'static str {
        "API"
    }

    fn writable(&self) -> bool {
        true
    }

    #[instrument(skip(self), err)]
    async fn discover(&self) -> Result<Vec<DiscoveredNode>, NodeSourceError> {
        let nodes = self
            .store
            .list_managed_nodes()
            .await
            .map_err(map_store_err)?;

        Ok(nodes
            .into_iter()
            .map(|config| {
                let external_id = config.id.clone();

                DiscoveredNode::builder()
                    .external_id(external_id)
                    .config(config)
                    .health(NodeHealth::Manual)
                    .build()
            })
            .collect())
    }

    #[instrument(skip(self, node), fields(node_id = %node.id), err)]
    async fn create_node(&self, node: &NodeConfig) -> Result<(), NodeSourceError> {
        self.store
            .save_managed_node(node, Some(0))
            .await
            .map_err(map_store_err)
    }

    #[instrument(skip(self, node), fields(node_id = %node.id), err)]
    async fn update_node(&self, node: &NodeConfig) -> Result<(), NodeSourceError> {
        let existing = self
            .store
            .get_managed_node(&node.id)
            .await
            .map_err(map_store_err)?
            .ok_or_else(|| NodeSourceError::NotFound(node.id.clone()))?;

        self.store
            .save_managed_node(node, Some(existing.revision))
            .await
            .map_err(map_store_err)
    }

    #[instrument(skip(self), fields(node_id = %id), err)]
    async fn delete_node(&self, id: &str) -> Result<(), NodeSourceError> {
        let exists = self
            .store
            .get_managed_node(id)
            .await
            .map_err(map_store_err)?
            .is_some();

        if !exists {
            return Err(NodeSourceError::NotFound(id.to_owned()));
        }

        self.store
            .delete_managed_node(id)
            .await
            .map_err(map_store_err)
    }

    #[instrument(skip(self), fields(node_id = %id, enabled), err)]
    async fn set_node_enabled(&self, id: &str, enabled: bool) -> Result<bool, NodeSourceError> {
        let Some(existing) = self
            .store
            .get_managed_node(id)
            .await
            .map_err(map_store_err)?
        else {
            return Ok(false);
        };

        let mut node = existing.value;
        node.enabled = enabled;

        self.store
            .save_managed_node(&node, Some(existing.revision))
            .await
            .map_err(map_store_err)?;

        Ok(true)
    }
}

#[cfg(test)]
mod test {
    use domain::{NodeConfig, XrayEndpoint};
    use nodes_core::{NodeSource, NodeSourceError};
    use store_memory::MemoryStore;

    use crate::ApiNodeSource;

    fn sample_node(id: &str) -> NodeConfig {
        NodeConfig::builder()
            .id(id)
            .code("de")
            .label("Frankfurt")
            .address("198.51.100.10")
            .xray(XrayEndpoint::builder().sni("www.example.com").build())
            .build()
    }

    #[tokio::test]
    async fn api_node_source_crud_and_not_found_contracts() {
        let source = ApiNodeSource::new(MemoryStore::new());
        assert!(source.writable());
        assert!(source.discover().await.unwrap().is_empty());

        let node = sample_node("eu-fra-1");
        source.create_node(&node).await.unwrap();

        let duplicate = source.create_node(&node).await;
        assert!(matches!(duplicate, Err(NodeSourceError::Conflict(_))));

        let discovered = source.discover().await.unwrap();
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].config, node);

        let mut updated = node.clone();
        updated.label = "Frankfurt 2".to_owned();
        source.update_node(&updated).await.unwrap();

        assert!(source.set_node_enabled("eu-fra-1", false).await.unwrap());
        assert!(!source.set_node_enabled("missing", false).await.unwrap());

        let discovered = source.discover().await.unwrap();
        assert_eq!(discovered[0].config.label, "Frankfurt 2");
        assert!(!discovered[0].config.enabled);

        source.delete_node("eu-fra-1").await.unwrap();
        let missing_delete = source.delete_node("eu-fra-1").await;
        assert!(matches!(missing_delete, Err(NodeSourceError::NotFound(_))));
    }
}
