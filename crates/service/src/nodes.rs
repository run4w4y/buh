use std::collections::{HashMap, HashSet};

use chrono::Utc;
use domain::validate::{validate_node, validate_node_id};
use domain::{
    EdgeProtocol, EdgeSyncStatus, NodeConfig, NodeHealth, NodeOrigin, NodeOverride,
    NodeSourceStatus, NodeView, NodesOverview,
};
use edge_core::EdgeTarget;
use garde::Validate;
use nodes_core::{NodeSourceCatalog, NodeSourceError};
use store_core::Store;
use tracing::{instrument, warn};

use crate::{BuhService, ServiceError, SourceSnapshot};

impl<S, C, N, D> BuhService<S, C, N, D>
where
    N: NodeSourceCatalog,
{
    pub fn can_manage_nodes(&self) -> bool {
        self.node_source.can_manage_nodes()
    }

    pub async fn node_source_statuses(&self) -> Vec<NodeSourceStatus> {
        let guard = self.source_snapshots.read().await;

        if !guard.is_empty() {
            return guard.iter().map(|snap| snap.status.clone()).collect();
        }

        self.node_source.initial_statuses()
    }

    #[instrument(skip(self))]
    pub async fn discover_nodes(&self) -> Vec<NodeSourceStatus> {
        let now = Utc::now().to_rfc3339();
        let results = self.node_source.discover_all().await;

        let previous: HashMap<String, SourceSnapshot> = self
            .source_snapshots
            .read()
            .await
            .iter()
            .map(|snap| (snap.status.id.clone(), snap.clone()))
            .collect();

        let mut next_snapshots = Vec::with_capacity(results.len());
        let mut statuses = Vec::with_capacity(results.len());

        for discovery in results {
            let snapshot = match discovery.outcome {
                Ok(nodes) => {
                    let count = nodes.len();
                    let status = NodeSourceStatus::builder()
                        .id(discovery.source_id)
                        .label(discovery.source_label)
                        .healthy(true)
                        .writable(discovery.writable)
                        .discovered_count(count)
                        .last_refresh_at(now.clone())
                        .build();

                    SourceSnapshot {
                        status,
                        writable: discovery.writable,
                        nodes,
                    }
                }
                Err(err) => {
                    warn!(
                        source = discovery.source_id,
                        error = %err,
                        "node discovery failed; keeping previous snapshot"
                    );

                    let prev = previous.get(discovery.source_id);
                    let cached_nodes = prev.map(|s| s.nodes.clone()).unwrap_or_default();
                    let last_refresh_at = prev.and_then(|s| s.status.last_refresh_at.clone());

                    let status = NodeSourceStatus::builder()
                        .id(discovery.source_id)
                        .label(discovery.source_label)
                        .healthy(false)
                        .writable(discovery.writable)
                        .discovered_count(cached_nodes.len())
                        .maybe_last_refresh_at(last_refresh_at)
                        .last_error(err.to_string())
                        .build();

                    SourceSnapshot {
                        status,
                        writable: discovery.writable,
                        nodes: cached_nodes,
                    }
                }
            };

            statuses.push(snapshot.status.clone());
            next_snapshots.push(snapshot);
        }

        *self.source_snapshots.write().await = next_snapshots;

        statuses
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    N: NodeSourceCatalog,
{
    #[instrument(skip(self), err)]
    pub async fn list_node_views(&self) -> Result<Vec<NodeView>, ServiceError> {
        let snapshots = self.source_snapshots.read().await.clone();
        let overrides = self.store.list_node_overrides().await?;
        let edge_statuses = self.edge_statuses.read().await.clone();

        Ok(merge_nodes(&snapshots, overrides, &edge_statuses))
    }

    #[instrument(skip(self), fields(node_id = %id), err)]
    pub async fn get_node(&self, id: &str) -> Result<NodeView, ServiceError> {
        let id = id.trim();
        validate_node_id(id)?;

        self.find_node_view(id).await
    }

    pub(crate) async fn active_edge_targets(&self) -> Result<Vec<EdgeTarget>, ServiceError> {
        let views = self.list_node_views().await?;
        let mut targets = Vec::new();

        for view in views {
            if view.health == NodeHealth::Missing {
                continue;
            }

            if let Some(xray) = &view.config.xray
                && let Some(api_addr) = non_empty(xray.api_addr.as_deref())
            {
                targets.push(
                    EdgeTarget::builder()
                        .node_id(view.config.id.clone())
                        .node_label(view.config.label.clone())
                        .protocol(EdgeProtocol::Xray)
                        .api_addr(api_addr.to_owned())
                        .maybe_inbound_tag(xray.inbound_tag.clone())
                        .build(),
                );
            }

            if let Some(hysteria) = &view.config.hysteria
                && let Some(api_addr) = non_empty(hysteria.api_addr.as_deref())
            {
                targets.push(
                    EdgeTarget::builder()
                        .node_id(view.config.id.clone())
                        .node_label(view.config.label.clone())
                        .protocol(EdgeProtocol::Hysteria2)
                        .api_addr(api_addr.to_owned())
                        .build(),
                );
            }
        }

        for fallback in &self.fallback_edge_targets {
            if !targets.iter().any(|t| t.protocol == fallback.protocol) {
                targets.push(fallback.clone());
            }
        }

        Ok(targets)
    }

    #[instrument(skip(self, input), fields(node_id = %input.id), err)]
    pub async fn create_manual_node(&self, input: NodeConfig) -> Result<NodeView, ServiceError> {
        self.require_writable_node_source()?;

        let node = normalize_node(input);
        validate_node(&node)?;

        let existing = self.list_node_views().await?;

        if existing
            .iter()
            .any(|view| view.config.id.eq_ignore_ascii_case(&node.id))
        {
            return Err(domain::DomainError::DuplicateNodeId(node.id).into());
        }

        self.node_source
            .create_node(&node)
            .await
            .map_err(map_node_source_err)?;

        let _ = self.discover_nodes().await;

        self.find_node_view(&node.id).await
    }

    #[instrument(skip(self, input), fields(node_id = %id), err)]
    pub async fn update_manual_node(
        &self,
        id: &str,
        input: NodeConfig,
    ) -> Result<NodeView, ServiceError> {
        self.require_writable_node_source()?;

        let mut node = normalize_node(input);
        node.id = id.trim().to_owned();
        validate_node(&node)?;

        self.node_source
            .update_node(&node)
            .await
            .map_err(map_node_source_err)?;

        let _ = self.discover_nodes().await;

        self.find_node_view(&node.id).await
    }

    #[instrument(skip(self), fields(node_id = %id), err)]
    pub async fn delete_manual_node(&self, id: &str) -> Result<(), ServiceError> {
        self.require_writable_node_source()?;

        let id = id.trim();
        validate_node_id(id)?;

        self.node_source
            .delete_node(id)
            .await
            .map_err(map_node_source_err)?;

        let _ = self.discover_nodes().await;

        Ok(())
    }

    #[instrument(skip(self), err)]
    pub async fn list_node_overrides(&self) -> Result<Vec<NodeOverride>, ServiceError> {
        Ok(self.store.list_node_overrides().await?)
    }

    #[instrument(skip(self), fields(node_id = %node_id), err)]
    pub async fn get_node_override(&self, node_id: &str) -> Result<NodeOverride, ServiceError> {
        let id = node_id.trim();
        validate_node_id(id)?;

        self.store
            .get_node_override(id)
            .await?
            .map(|entry| entry.value)
            .ok_or_else(|| ServiceError::NotFound(format!("node override `{id}`")))
    }

    #[instrument(skip(self, input), fields(node_id = %node_id), err)]
    pub async fn save_node_override(
        &self,
        node_id: &str,
        input: NodeOverride,
    ) -> Result<NodeView, ServiceError> {
        let mut ov = normalize_override(input);
        ov.node_id = node_id.trim().to_owned();
        ov.validate()?;

        let base = self.find_readonly_discovered_node(&ov.node_id).await;

        if let Some(base_cfg) = &base {
            let effective = ov.apply_to(base_cfg);
            validate_node(&effective)?;
        } else if self.store.get_node_override(&ov.node_id).await?.is_none() {
            return Err(ServiceError::NotFound(format!(
                "discovered node `{}`",
                ov.node_id
            )));
        }

        if ov.is_empty() {
            self.store.delete_node_override(&ov.node_id).await?;
        } else {
            let expected = self
                .store
                .get_node_override(&ov.node_id)
                .await?
                .map_or(0, |entry| entry.revision);
            self.store.save_node_override(&ov, Some(expected)).await?;
        }

        self.find_node_view(&ov.node_id).await
    }

    #[instrument(skip(self), fields(node_id = %node_id), err)]
    pub async fn reset_node_override(
        &self,
        node_id: &str,
    ) -> Result<Option<NodeView>, ServiceError> {
        let id = node_id.trim();
        validate_node_id(id)?;
        self.store.delete_node_override(id).await?;

        let views = self.list_node_views().await?;

        Ok(views.into_iter().find(|view| view.config.id == id))
    }

    #[instrument(skip(self), fields(node_id = %node_id, enabled), err)]
    pub async fn toggle_node(
        &self,
        node_id: &str,
        enabled: bool,
    ) -> Result<NodeView, ServiceError> {
        let id = node_id.trim();
        validate_node_id(id)?;

        if self.node_source.can_manage_nodes() {
            match self.node_source.set_node_enabled(id, enabled).await {
                Ok(true) => {
                    let _ = self.discover_nodes().await;
                    return self.find_node_view(id).await;
                }

                Ok(false) | Err(NodeSourceError::ReadOnly) => {}

                Err(err) => return Err(map_node_source_err(err)),
            }
        }

        let discovered_default = self
            .find_readonly_discovered_node(id)
            .await
            .map(|cfg| cfg.enabled);

        let existing_ov = self.store.get_node_override(id).await?;

        if discovered_default.is_none() && existing_ov.is_none() {
            return Err(ServiceError::NotFound(format!("node `{id}`")));
        }

        let expected = existing_ov.as_ref().map_or(0, |v| v.revision);
        let mut ov = existing_ov
            .map(|v| v.value)
            .unwrap_or_else(|| NodeOverride::builder().node_id(id).build());

        ov.enabled = if discovered_default == Some(enabled) {
            None
        } else {
            Some(enabled)
        };

        if ov.is_empty() {
            self.store.delete_node_override(id).await?;
        } else {
            self.store.save_node_override(&ov, Some(expected)).await?;
        }

        self.find_node_view(id).await
    }

    fn require_writable_node_source(&self) -> Result<(), ServiceError> {
        if !self.node_source.can_manage_nodes() {
            return Err(ServiceError::Forbidden(
                "node management requires the API node source to be enabled".to_owned(),
            ));
        }

        Ok(())
    }

    async fn find_readonly_discovered_node(&self, node_id: &str) -> Option<NodeConfig> {
        let snapshots = self.source_snapshots.read().await;

        snapshots
            .iter()
            .filter(|snap| !snap.writable)
            .flat_map(|snap| snap.nodes.iter())
            .find(|entry| entry.config.id == node_id)
            .map(|entry| entry.config.clone())
    }

    async fn find_node_view(&self, id: &str) -> Result<NodeView, ServiceError> {
        self.list_node_views()
            .await?
            .into_iter()
            .find(|view| view.config.id == id)
            .ok_or_else(|| ServiceError::NotFound(format!("node `{id}`")))
    }
    #[instrument(skip(self), err)]
    pub async fn list_nodes_overview(&self) -> Result<NodesOverview, ServiceError> {
        let sources = self.node_source_statuses().await;
        let nodes = self.list_node_views().await?;
        let edge_statuses = self.edge_statuses().await;

        Ok(NodesOverview::builder()
            .sources(sources)
            .nodes(nodes)
            .edge_statuses(edge_statuses)
            .can_manage_nodes(self.can_manage_nodes())
            .build())
    }

    #[instrument(skip(self), err)]
    pub async fn refresh_nodes(&self) -> Result<NodesOverview, ServiceError> {
        let _ = self.discover_nodes().await;
        self.list_nodes_overview().await
    }
}

fn map_node_source_err(err: NodeSourceError) -> ServiceError {
    match err {
        NodeSourceError::ReadOnly => ServiceError::Forbidden(
            "node management requires the API node source to be enabled".to_owned(),
        ),
        NodeSourceError::NotFound(id) => ServiceError::NotFound(format!("node `{id}`")),
        NodeSourceError::Conflict(detail) => ServiceError::Conflict(detail),
        other => ServiceError::NodeSource(other),
    }
}

fn merge_nodes(
    snapshots: &[SourceSnapshot],
    overrides: Vec<NodeOverride>,
    edge_statuses: &[EdgeSyncStatus],
) -> Vec<NodeView> {
    let mut overrides_by_id: HashMap<String, NodeOverride> = overrides
        .into_iter()
        .map(|ov| (ov.node_id.clone(), ov))
        .collect();

    let total_nodes: usize = snapshots.iter().map(|s| s.nodes.len()).sum();
    let mut views = Vec::with_capacity(total_nodes + overrides_by_id.len());
    let mut seen_ids = HashSet::new();

    // First process read-only discovery sources (e.g. Nomad) so operator overrides apply to them.
    let mut fallback_discovered_source: Option<(&str, &str)> = None;

    for snap in snapshots.iter().filter(|s| !s.writable) {
        if fallback_discovered_source.is_none() {
            fallback_discovered_source =
                Some((snap.status.id.as_str(), snap.status.label.as_str()));
        }

        for entry in &snap.nodes {
            let node_id = entry.config.id.clone();

            if !seen_ids.insert(node_id.clone()) {
                continue;
            }

            let active_override = overrides_by_id.remove(&node_id).filter(|ov| !ov.is_empty());
            let customized = active_override.is_some();

            let effective = match &active_override {
                Some(ov) => ov.apply_to(&entry.config),
                None => entry.config.clone(),
            };

            let sync_statuses = statuses_for_node(edge_statuses, &node_id);

            views.push(
                NodeView::builder()
                    .config(effective)
                    .origin(NodeOrigin::Discovered {
                        source_id: snap.status.id.clone(),
                        source_label: snap.status.label.clone(),
                        external_id: entry.external_id.clone(),
                    })
                    .health(entry.health)
                    .customized(customized)
                    .discovered(entry.config.clone())
                    .maybe_overrides(active_override)
                    .metadata(entry.metadata.clone())
                    .sync_statuses(sync_statuses)
                    .build(),
            );
        }
    }

    // Surface stale overrides whose discovered node is no longer reported by any read-only source.
    let (stale_source_id, stale_source_label) =
        fallback_discovered_source.unwrap_or(("discovered", "Discovered"));

    for (node_id, ov) in overrides_by_id {
        if ov.is_empty() {
            continue;
        }

        seen_ids.insert(node_id.clone());

        let placeholder = NodeConfig::builder()
            .id(node_id.clone())
            .code(ov.code.clone().unwrap_or_else(|| node_id.clone()))
            .label(ov.label.clone().unwrap_or_else(|| node_id.clone()))
            .address(ov.address.clone().unwrap_or_default())
            .enabled(ov.enabled.unwrap_or(false))
            .build();

        views.push(
            NodeView::builder()
                .config(placeholder)
                .origin(NodeOrigin::Discovered {
                    source_id: stale_source_id.to_owned(),
                    source_label: stale_source_label.to_owned(),
                    external_id: String::new(),
                })
                .health(NodeHealth::Missing)
                .customized(true)
                .overrides(ov)
                .sync_statuses(statuses_for_node(edge_statuses, &node_id))
                .build(),
        );
    }

    // Finally merge API-managed writable source nodes.
    for snap in snapshots.iter().filter(|s| s.writable) {
        for entry in &snap.nodes {
            if !seen_ids.insert(entry.config.id.clone()) {
                continue;
            }

            let sync_statuses = statuses_for_node(edge_statuses, &entry.config.id);

            views.push(
                NodeView::builder()
                    .config(entry.config.clone())
                    .origin(NodeOrigin::Manual)
                    .health(NodeHealth::Manual)
                    .customized(false)
                    .sync_statuses(sync_statuses)
                    .build(),
            );
        }
    }

    views.sort_by(|a, b| {
        a.config
            .code
            .to_ascii_lowercase()
            .cmp(&b.config.code.to_ascii_lowercase())
            .then_with(|| a.config.id.cmp(&b.config.id))
    });

    views
}

fn statuses_for_node(statuses: &[EdgeSyncStatus], node_id: &str) -> Vec<EdgeSyncStatus> {
    statuses
        .iter()
        .filter(|st| st.node_id.as_deref() == Some(node_id))
        .cloned()
        .collect()
}

fn normalize_node(mut node: NodeConfig) -> NodeConfig {
    node.id = node.id.trim().to_owned();
    node.code = node.code.trim().to_owned();
    node.label = node.label.trim().to_owned();
    node.address = node.address.trim().to_owned();

    if node.label.is_empty() {
        node.label = node.code.clone();
    }

    if let Some(xray) = &mut node.xray {
        xray.sni = xray.sni.trim().to_owned();
        xray.fingerprint = xray.fingerprint.trim().to_owned();

        if xray.fingerprint.is_empty() {
            xray.fingerprint = "chrome".to_owned();
        }

        xray.api_addr = non_empty(xray.api_addr.as_deref()).map(str::to_owned);
        xray.inbound_tag = non_empty(xray.inbound_tag.as_deref()).map(str::to_owned);
    }

    if let Some(hysteria) = &mut node.hysteria {
        hysteria.sni = hysteria.sni.trim().to_owned();
        hysteria.api_addr = non_empty(hysteria.api_addr.as_deref()).map(str::to_owned);
    }

    node
}

fn normalize_override(mut ov: NodeOverride) -> NodeOverride {
    ov.node_id = ov.node_id.trim().to_owned();
    ov.code = trim_opt(ov.code);
    ov.label = trim_opt(ov.label);
    ov.address = trim_opt(ov.address);

    if let Some(mut xray) = ov.xray.take() {
        xray.sni = trim_opt(xray.sni);
        xray.fingerprint = trim_opt(xray.fingerprint);
        xray.api_addr = trim_opt(xray.api_addr);
        xray.inbound_tag = trim_opt(xray.inbound_tag);

        if !xray.is_empty() {
            ov.xray = Some(xray);
        }
    }

    if let Some(mut hysteria) = ov.hysteria.take() {
        hysteria.sni = trim_opt(hysteria.sni);
        hysteria.api_addr = trim_opt(hysteria.api_addr);

        if !hysteria.is_empty() {
            ov.hysteria = Some(hysteria);
        }
    }

    ov
}

fn trim_opt(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}
