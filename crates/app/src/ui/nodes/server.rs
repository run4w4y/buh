use dioxus::prelude::*;
use domain::{EdgeSyncStatus, NodeConfig, NodeOverride, NodeView, NodesOverview};

#[cfg(feature = "server")]
use api::NodeOverrideInput;
#[cfg(feature = "server")]
use domain::NodeOrigin;

#[cfg(feature = "server")]
use crate::session::{authenticated_context, csrf_context, map_api_err};

#[server]
pub async fn list_nodes_overview() -> Result<NodesOverview, ServerFnError> {
    let ctx = authenticated_context().await?;
    let dto = ctx.api.list_nodes_overview().await.map_err(map_api_err)?;

    Ok(dto.into())
}

#[server]
pub async fn refresh_nodes(csrf_token: String) -> Result<NodesOverview, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx.api.refresh_nodes().await.map_err(map_api_err)?;

    Ok(dto.into())
}

#[server]
pub async fn create_manual_node(
    csrf_token: String,
    node: NodeConfig,
) -> Result<NodeView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx.api.create_node(&node).await.map_err(map_api_err)?;

    Ok(dto.into())
}

#[server]
pub async fn update_manual_node(
    csrf_token: String,
    node_id: String,
    node: NodeConfig,
) -> Result<NodeView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .update_node(&node_id, &node)
        .await
        .map_err(map_api_err)?;

    Ok(dto.into())
}

#[server]
pub async fn delete_manual_node(csrf_token: String, node_id: String) -> Result<(), ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    ctx.api.delete_node(&node_id).await.map_err(map_api_err)
}

#[server]
pub async fn save_node_override(
    csrf_token: String,
    node_id: String,
    node_override: NodeOverride,
) -> Result<NodeView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .upsert_node_override(&node_id, &NodeOverrideInput::from(node_override))
        .await
        .map_err(map_api_err)?;

    Ok(dto.into())
}

#[server]
pub async fn reset_node_override(
    csrf_token: String,
    node_id: String,
) -> Result<Option<NodeView>, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    ctx.api
        .delete_node_override(&node_id)
        .await
        .map_err(map_api_err)?;

    let overview: NodesOverview = ctx
        .api
        .list_nodes_overview()
        .await
        .map_err(map_api_err)?
        .into();

    Ok(overview
        .nodes
        .into_iter()
        .find(|node| node.config.id == node_id))
}

#[server]
pub async fn toggle_node(
    csrf_token: String,
    node_id: String,
    enabled: bool,
) -> Result<NodeView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let overview: NodesOverview = ctx
        .api
        .list_nodes_overview()
        .await
        .map_err(map_api_err)?
        .into();

    let current = overview
        .nodes
        .into_iter()
        .find(|node| node.config.id == node_id)
        .ok_or_else(|| ServerFnError::new(format!("not found: node `{node_id}`")))?;

    let updated = match current.origin {
        NodeOrigin::Manual => {
            let mut config = current.config;
            config.enabled = enabled;
            ctx.api
                .update_node(&node_id, &config)
                .await
                .map_err(map_api_err)?
        }
        NodeOrigin::Discovered { .. } => {
            let mut entry = current.overrides.unwrap_or_else(|| NodeOverride {
                node_id: node_id.clone(),
                ..NodeOverride::default()
            });
            entry.enabled = Some(enabled);
            ctx.api
                .upsert_node_override(&node_id, &NodeOverrideInput::from(entry))
                .await
                .map_err(map_api_err)?
        }
    };

    Ok(updated.into())
}

#[server]
pub async fn trigger_edge_reconcile(
    csrf_token: String,
) -> Result<Vec<EdgeSyncStatus>, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    ctx.api.reconcile_edges().await.map_err(map_api_err)
}
