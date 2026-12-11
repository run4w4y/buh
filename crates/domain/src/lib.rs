pub mod catalog;
pub mod client;
pub mod graph;
pub mod lowering;
pub mod matcher;
pub mod node;
pub mod rule;
pub mod validate;

#[cfg(test)]
mod test;

use std::collections::BTreeMap;

use bon::Builder;
use garde::Validate;
use serde::{Deserialize, Serialize};
use strum::{AsRefStr, Display, EnumMessage, EnumString, IntoStaticStr, VariantArray};

pub use catalog::{CatalogEntry, CatalogSourceKind, CatalogSourceSpec, default_catalog_sources};
pub use client::{
    ActionCapabilities, CapabilityDiagnostic, CapabilityEffect, ClientCapabilities,
    ClientFormatInfo, ConfigDiagnostic, DevicePreview, DiagnosticSeverity, ExprFeature,
    FeatureSupport, HttpHeaderEntry, PreviewSection, RuleCapabilities, RuleCompatibility,
    RuleEngine, RuleSetSupport, SupportLevel,
};
pub use graph::{
    Backlinks, DeviceGraphRef, DirectDependent, PolicyGraph, PolicyNode, RefKind, RefSite,
    TransitiveDependent,
};
pub use lowering::{
    BucketRouteOrder, CompileBuckets, ContextSimplify, DomainStrategyHint, ExpandIntraDimension,
    ExpandRuleSetsInCombinators, InvertTailNegation, LoweringPassSpec, LoweringPlan,
    PeelOrderedNegation, PeelUnivariateCrossDimension, SplitDisjunctions,
};
pub use matcher::{
    LeafParseError, MatcherDescriptor, MatcherKind, MatcherOption, MatcherOptionDescriptor,
    MatcherValueKind, parse_ip_or_cidr,
};
pub use node::{
    EdgeProtocol, HysteriaEndpoint, HysteriaOverride, NodeConfig, NodeHealth, NodeOrigin,
    NodeOverride, NodeSourceStatus, NodeView, NodesOverview, XrayEndpoint, XrayOverride,
};
pub use rule::{
    BundleItem, CompiledRuleSetFormat, DEFAULT_REFRESH_INTERVAL_SECS, FeedFormat, GeoTag,
    GeoTagKind, ImportTarget, PortParseError, PortSpec, RouteAction, Rule, RuleMatcher,
    RuleSetItem, RuleSetKind, RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView,
    TransportProtocol, UseDecl,
};
pub use validate::{DomainError, FieldErrors};

/// Default client format ID applied when a device does not explicitly specify one.
pub const DEFAULT_CLIENT_FORMAT: &str = "mihomo";

macro_rules! impl_enum_label {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl $ty {
                pub fn label(self) -> &'static str {
                    self.get_message().unwrap_or_else(|| self.into())
                }
            }
        )+
    };
}

impl_enum_label!(
    DevicePreset,
    RouteAction,
    FeedFormat,
    CompiledRuleSetFormat,
    CatalogSourceKind,
    EdgeProtocol,
    NodeHealth,
    ExprFeature
);

/// Device platform preset controlling client-level networking defaults
/// (such as TUN settings and DNS behavior) without hardcoding OS-specific paths.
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
pub enum DevicePreset {
    #[default]
    #[serde(alias = "windows-desktop")]
    #[strum(message = "Desktop")]
    Desktop,
    #[strum(message = "Mobile")]
    Mobile,
}

/// Editable device configuration shared between persistence, RPC inputs, and views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
pub struct DeviceSpec {
    #[builder(into)]
    #[garde(length(min = 1, max = 48), custom(validate::ident_chars))]
    pub name: String,
    #[builder(default = true)]
    #[garde(skip)]
    pub enabled: bool,
    #[builder(default)]
    #[garde(skip)]
    pub preset: DevicePreset,
    #[builder(into, default = DEFAULT_CLIENT_FORMAT.to_owned())]
    #[garde(skip)]
    pub client_format: String,
    /// Optional subset of edge node IDs included in this device's profile.
    /// Empty means all enabled nodes.
    #[serde(default)]
    #[builder(default)]
    #[garde(skip)]
    pub node_ids: Vec<String>,
    /// Ordered routing rules, `use` declarations, and `@bundle` includes.
    #[serde(default)]
    #[builder(default)]
    #[garde(custom(validate::bundle_items_rule))]
    pub rules: Vec<BundleItem>,
    #[builder(into, default)]
    #[garde(skip)]
    pub note: String,
}

/// Named, composable routing policy containing ordered `.buh` statements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
pub struct RuleBundle {
    #[builder(into)]
    #[garde(length(min = 1, max = 48), custom(validate::slug_chars))]
    pub slug: String,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(validate::not_whitespace_only))]
    pub name: String,
    #[builder(into, default)]
    #[garde(skip)]
    pub description: String,
    #[serde(default)]
    #[builder(default)]
    #[garde(custom(validate::bundle_items_rule))]
    pub items: Vec<BundleItem>,
}

/// Safe device representation returned to the authenticated console UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
pub struct DeviceView {
    #[builder(into)]
    pub id: String,
    #[serde(flatten)]
    pub spec: DeviceSpec,
    #[builder(into)]
    pub created_at: String,
    #[builder(into)]
    pub updated_at: String,
    #[builder(into)]
    pub subscription_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub install_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub install_action_label: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_seen_ua: Option<String>,
}

/// Lightweight device projection for list views, dashboard metrics, sidebar, and Quick Jump.
///
/// Omits credentials, subscription URLs, and full rule ASTs so listing devices does not
/// require decrypting per-device secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeviceSummary {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub name: String,
    #[builder(default = true)]
    pub enabled: bool,
    #[builder(default)]
    pub preset: DevicePreset,
    #[builder(into, default = DEFAULT_CLIENT_FORMAT.to_owned())]
    pub client_format: String,
    #[serde(default)]
    #[builder(default)]
    pub node_ids: Vec<String>,
    #[serde(default)]
    #[builder(into, default)]
    pub note: String,
    #[serde(default)]
    #[builder(default)]
    pub include_count: usize,
    #[serde(default)]
    #[builder(default)]
    pub rule_count: usize,
    #[serde(default)]
    #[builder(default)]
    pub included_refs: Vec<String>,
    #[builder(into)]
    pub created_at: String,
    #[builder(into)]
    pub updated_at: String,
    pub last_seen_at: Option<String>,
    pub last_seen_ua: Option<String>,
}

impl DeviceSummary {
    pub fn from_spec_parts(
        id: String,
        spec: &DeviceSpec,
        created_at: String,
        updated_at: String,
        last_seen_at: Option<String>,
        last_seen_ua: Option<String>,
    ) -> Self {
        let include_count = spec
            .rules
            .iter()
            .filter(|item| matches!(item, BundleItem::Include { .. }))
            .count();
        let rule_count = spec
            .rules
            .iter()
            .filter(|item| matches!(item, BundleItem::Rule(_)))
            .count();
        let included_refs = referenced_module_names(&spec.rules);

        Self {
            id,
            name: spec.name.clone(),
            enabled: spec.enabled,
            preset: spec.preset,
            client_format: spec.client_format.clone(),
            node_ids: spec.node_ids.clone(),
            note: spec.note.clone(),
            include_count,
            rule_count,
            included_refs,
            created_at,
            updated_at,
            last_seen_at,
            last_seen_ua,
        }
    }
}

impl From<&DeviceView> for DeviceSummary {
    fn from(view: &DeviceView) -> Self {
        Self::from_spec_parts(
            view.id.clone(),
            &view.spec,
            view.created_at.clone(),
            view.updated_at.clone(),
            view.last_seen_at.clone(),
            view.last_seen_ua.clone(),
        )
    }
}

/// Collects deduplicated bundle and rule-set slugs referenced by a `.buh` item list,
/// resolving `use <slug> as <alias>` bindings back to their target slug.
pub fn referenced_module_names(items: &[BundleItem]) -> Vec<String> {
    let mut aliases = BTreeMap::<&str, &str>::new();
    let mut refs = Vec::new();

    for item in items {
        if let BundleItem::Use(decl) = item
            && let ImportTarget::Slug(slug) = &decl.target
        {
            push_unique(&mut refs, slug);

            if let Some(alias) = &decl.alias {
                aliases.insert(alias.as_str(), slug.as_str());
            }
        }
    }

    for item in items {
        match item {
            BundleItem::Use(_) => {}
            BundleItem::Include { name } => {
                let target = aliases.get(name.as_str()).copied().unwrap_or(name.as_str());
                push_unique(&mut refs, target);
            }
            BundleItem::Rule(rule) => {
                let mut names = Vec::new();
                collect_rule_set_names(&rule.matcher, &mut names);

                for name in names {
                    let target = aliases.get(name).copied().unwrap_or(name);
                    push_unique(&mut refs, target);
                }
            }
        }
    }

    refs
}

pub(crate) fn collect_rule_set_names<'a>(matcher: &'a RuleMatcher, out: &mut Vec<&'a str>) {
    match matcher {
        RuleMatcher::RuleSet { name, .. } => {
            if !out.contains(&name.as_str()) {
                out.push(name.as_str());
            }
        }
        RuleMatcher::All(children) | RuleMatcher::Any(children) => {
            for child in children {
                collect_rule_set_names(child, out);
            }
        }
        RuleMatcher::Not(inner) => collect_rule_set_names(inner, out),
        _ => {}
    }
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_owned());
    }
}

/// Live runtime synchronization status for an edge proxy backend shown in `/console`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EdgeSyncStatus {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<EdgeProtocol>,
    #[builder(default)]
    pub healthy: bool,
    #[builder(into)]
    pub last_sync_at: Option<String>,
    #[builder(default)]
    pub active_users: usize,
    #[builder(into)]
    pub detail: Option<String>,
    #[builder(into)]
    pub last_error: Option<String>,
}

/// Authenticated console session info.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub authenticated: bool,
    pub username: Option<String>,
    pub csrf_token: Option<String>,
}

/// Device subscription QR code and copyable links payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
pub struct DeviceShareInfo {
    #[builder(into)]
    pub device_id: String,
    #[builder(into)]
    pub device_name: String,
    #[builder(into)]
    pub subscription_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub install_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub install_action_label: Option<String>,
    #[builder(into)]
    pub qr_svg: String,
}
