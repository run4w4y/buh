use dioxus::prelude::*;
use domain::{DeviceSummary, NodesOverview};
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use crate::session::{authenticated_context, map_err};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardData {
    pub devices: Vec<DeviceSummary>,
    pub nodes_overview: NodesOverview,
    pub cutoff_24h: String,
}

#[server]
pub async fn get_dashboard_data() -> Result<DashboardData, ServerFnError> {
    let ctx = authenticated_context().await?;
    let (devices, nodes_dto) = tokio::try_join!(
        ctx.api.list_device_summaries(),
        ctx.api.list_nodes_overview()
    )
    .map_err(map_err)?;

    let cutoff_24h = (chrono::Utc::now() - chrono::Duration::hours(24)).to_rfc3339();

    Ok(DashboardData {
        devices,
        nodes_overview: nodes_dto.into(),
        cutoff_24h,
    })
}
