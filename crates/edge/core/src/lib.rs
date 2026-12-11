use std::future::Future;

use ambassador::delegatable_trait;
use auto_impl::auto_impl;
use bon::Builder;
use domain::EdgeProtocol;
use thiserror::Error;

/// Protocol-neutral projection of an enabled device for edge runtime reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Builder)]
pub struct ActiveDevice {
    #[builder(into)]
    pub name: String,
    #[builder(into)]
    pub xray_uuid: String,
}

/// Concrete per-node edge control target discovered from infrastructure or manual configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Builder)]
pub struct EdgeTarget {
    #[builder(into)]
    pub node_id: String,
    #[builder(into)]
    pub node_label: String,
    pub protocol: EdgeProtocol,
    #[builder(into)]
    pub api_addr: String,
    #[builder(into)]
    pub inbound_tag: Option<String>,
}

/// Summary returned by an edge backend after reconciling live state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EdgeSyncReport {
    pub active_users: usize,
    pub detail: Option<String>,
}

#[derive(Debug, Error)]
pub enum EdgeError {
    #[error("invalid edge API endpoint `{0}`")]
    InvalidEndpoint(String),

    #[error("edge transport error: {0}")]
    Transport(String),

    #[error("edge API error: {0}")]
    Api(String),
}

/// Outbound runtime control boundary for a live edge proxy backend (e.g. Xray gRPC,
/// Hysteria 2 Traffic Stats API).
#[delegatable_trait]
pub trait EdgeControl {
    fn id(&self) -> &'static str;

    fn label(&self) -> &'static str;

    /// Reconcile live runtime state against the currently enabled devices.
    fn reconcile(
        &self,
        desired: &[ActiveDevice],
    ) -> impl Future<Output = Result<EdgeSyncReport, EdgeError>> + Send;

    /// Immediately disconnect or remove active sessions for specific device names
    /// (for example on credential rotation, rename, disable, or deletion).
    fn revoke(&self, device_names: &[&str]) -> impl Future<Output = Result<(), EdgeError>> + Send;
}

/// Dynamic multi-node dispatcher for reconciling and revoking devices across discovered
/// per-node edge control endpoints.
#[delegatable_trait]
#[auto_impl(Box)]
pub trait EdgeDispatcher {
    fn reconcile_target(
        &self,
        target: &EdgeTarget,
        desired: &[ActiveDevice],
    ) -> impl Future<Output = Result<EdgeSyncReport, EdgeError>> + Send;

    fn revoke_target(
        &self,
        target: &EdgeTarget,
        device_names: &[&str],
    ) -> impl Future<Output = Result<(), EdgeError>> + Send;
}

/// No-op [`EdgeDispatcher`] for local development and tests.
#[derive(Debug, Clone, Default)]
pub struct NoopEdgeDispatcher;

impl EdgeDispatcher for NoopEdgeDispatcher {
    async fn reconcile_target(
        &self,
        _target: &EdgeTarget,
        desired: &[ActiveDevice],
    ) -> Result<EdgeSyncReport, EdgeError> {
        let count = desired.len();

        Ok(EdgeSyncReport {
            active_users: count,
            detail: Some(format!("{count} synced (no-op)")),
        })
    }

    async fn revoke_target(
        &self,
        _target: &EdgeTarget,
        _device_names: &[&str],
    ) -> Result<(), EdgeError> {
        Ok(())
    }
}
