use std::collections::BTreeMap;

use bon::Builder;
use garde::Validate;
use serde::{Deserialize, Serialize};
use strum::{AsRefStr, Display, EnumMessage, EnumString, IntoStaticStr, VariantArray};

use crate::EdgeSyncStatus;
use crate::validate::{ident_chars, not_whitespace_only};

/// Edge proxy protocol supported on a VPN node.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumMessage,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum EdgeProtocol {
    #[strum(message = "Xray VLESS-REALITY")]
    Xray,
    #[strum(message = "Hysteria 2")]
    Hysteria2,
}

/// Xray VLESS-REALITY endpoint configuration on an edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct XrayEndpoint {
    #[builder(default = 443)]
    #[garde(range(min = 1))]
    pub port: u16,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub sni: String,
    #[builder(into, default = "chrome".to_owned())]
    #[garde(skip)]
    pub fingerprint: String,
    /// Optional internal gRPC `HandlerService` endpoint for live user reconciliation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub api_addr: Option<String>,
    /// Optional Xray inbound tag override (defaults to `vless-reality`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub inbound_tag: Option<String>,
}

/// Hysteria 2 endpoint configuration on an edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HysteriaEndpoint {
    #[builder(default = 443)]
    #[garde(range(min = 1))]
    pub port: u16,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub sni: String,
    /// Optional internal Traffic Stats HTTP API endpoint for online status and session kick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub api_addr: Option<String>,
}

/// An edge VPN server node advertised in generated client configurations.
///
/// A node may expose Xray VLESS-REALITY, Hysteria 2, or both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NodeConfig {
    #[builder(into)]
    #[garde(length(min = 1, max = 64), custom(ident_chars))]
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[A-Za-z0-9._-]+$")))]
    pub id: String,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub code: String,
    #[builder(into)]
    #[garde(skip)]
    pub label: String,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub address: String,
    #[builder(default = true)]
    #[garde(skip)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub xray: Option<XrayEndpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub hysteria: Option<HysteriaEndpoint>,
}

/// Operator overrides applied on top of a discovered node's Xray endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct XrayOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = 1)))]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub sni: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub api_addr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub inbound_tag: Option<String>,
}

impl XrayOverride {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.port.is_none()
            && self.sni.is_none()
            && self.fingerprint.is_none()
            && self.api_addr.is_none()
            && self.inbound_tag.is_none()
    }
}

/// Operator overrides applied on top of a discovered node's Hysteria 2 endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HysteriaOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = 1)))]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub sni: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(skip)]
    pub api_addr: Option<String>,
}

impl HysteriaOverride {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.port.is_none()
            && self.sni.is_none()
            && self.api_addr.is_none()
    }
}

/// Persisted operator overrides applied on top of a discovered edge node.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NodeOverride {
    #[builder(into)]
    #[garde(length(min = 1, max = 64), custom(ident_chars))]
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[A-Za-z0-9._-]+$")))]
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub xray: Option<XrayOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub hysteria: Option<HysteriaOverride>,
}

impl NodeOverride {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.code.is_none()
            && self.label.is_none()
            && self.address.is_none()
            && self.xray.as_ref().is_none_or(XrayOverride::is_empty)
            && self
                .hysteria
                .as_ref()
                .is_none_or(HysteriaOverride::is_empty)
    }

    /// Merges these overrides onto a discovered [`NodeConfig`].
    pub fn apply_to(&self, base: &NodeConfig) -> NodeConfig {
        let xray = apply_xray_override(base.xray.as_ref(), self.xray.as_ref());
        let hysteria = apply_hysteria_override(base.hysteria.as_ref(), self.hysteria.as_ref());

        NodeConfig {
            id: base.id.clone(),
            code: self.code.clone().unwrap_or_else(|| base.code.clone()),
            label: self.label.clone().unwrap_or_else(|| base.label.clone()),
            address: self.address.clone().unwrap_or_else(|| base.address.clone()),
            enabled: self.enabled.unwrap_or(base.enabled),
            xray,
            hysteria,
        }
    }
}

fn apply_xray_override(
    base: Option<&XrayEndpoint>,
    ov: Option<&XrayOverride>,
) -> Option<XrayEndpoint> {
    let Some(ov) = ov else {
        return base.cloned();
    };

    if ov.enabled == Some(false) {
        return None;
    }

    let base = base?;

    Some(XrayEndpoint {
        port: ov.port.unwrap_or(base.port),
        sni: ov.sni.clone().unwrap_or_else(|| base.sni.clone()),
        fingerprint: ov
            .fingerprint
            .clone()
            .unwrap_or_else(|| base.fingerprint.clone()),
        api_addr: ov.api_addr.clone().or_else(|| base.api_addr.clone()),
        inbound_tag: ov.inbound_tag.clone().or_else(|| base.inbound_tag.clone()),
    })
}

fn apply_hysteria_override(
    base: Option<&HysteriaEndpoint>,
    ov: Option<&HysteriaOverride>,
) -> Option<HysteriaEndpoint> {
    let Some(ov) = ov else {
        return base.cloned();
    };

    if ov.enabled == Some(false) {
        return None;
    }

    let base = base?;

    Some(HysteriaEndpoint {
        port: ov.port.unwrap_or(base.port),
        sni: ov.sni.clone().unwrap_or_else(|| base.sni.clone()),
        api_addr: ov.api_addr.clone().or_else(|| base.api_addr.clone()),
    })
}

/// Provenance of an edge node in the control plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum NodeOrigin {
    Manual,
    Discovered {
        source_id: String,
        source_label: String,
        external_id: String,
    },
}

/// Live operational health of an edge node reported by its discovery source.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumMessage,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum NodeHealth {
    #[default]
    #[strum(message = "Online")]
    Online,
    #[strum(message = "Degraded")]
    Degraded,
    #[strum(message = "Draining")]
    Draining,
    #[strum(message = "Missing")]
    Missing,
    #[strum(message = "Manual")]
    Manual,
}

/// Resolved edge node view returned to the authenticated console UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
pub struct NodeView {
    #[serde(flatten)]
    pub config: NodeConfig,
    pub origin: NodeOrigin,
    #[builder(default)]
    pub health: NodeHealth,
    /// True when persisted operator overrides are applied to a discovered node.
    #[builder(default)]
    pub customized: bool,
    /// Raw discovered defaults prior to operator overrides (present for live discovered nodes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered: Option<NodeConfig>,
    /// Active override record when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<NodeOverride>,
    /// Read-only infrastructure diagnostics (Nomad node name, datacenter, alloc IDs, etc.).
    #[serde(default)]
    #[builder(default)]
    pub metadata: BTreeMap<String, String>,
    /// Live edge reconciliation statuses for this node.
    #[serde(default)]
    #[builder(default)]
    pub sync_statuses: Vec<EdgeSyncStatus>,
}

/// Health and freshness telemetry for a configured node discovery source.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NodeSourceStatus {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub label: String,
    #[builder(default)]
    pub healthy: bool,
    #[serde(default)]
    #[builder(default)]
    pub writable: bool,
    #[builder(default)]
    pub discovered_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub last_refresh_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub last_error: Option<String>,
}

/// Combined node discovery, resolved nodes, and edge sync payload for `/console/nodes`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, Builder)]
pub struct NodesOverview {
    #[builder(default)]
    pub sources: Vec<NodeSourceStatus>,
    #[builder(default)]
    pub nodes: Vec<NodeView>,
    #[builder(default)]
    pub edge_statuses: Vec<EdgeSyncStatus>,
    #[serde(default)]
    #[builder(default)]
    pub can_manage_nodes: bool,
}
