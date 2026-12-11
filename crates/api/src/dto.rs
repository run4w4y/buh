use std::collections::BTreeMap;

use domain::validate::{http_scheme, ident_chars, not_whitespace_only};
use domain::{
    BundleItem, CompiledRuleSetFormat, ConfigDiagnostic, DEFAULT_CLIENT_FORMAT,
    DEFAULT_REFRESH_INTERVAL_SECS, DevicePreset, DevicePreview, DeviceSpec, DeviceSummary,
    DeviceView, EdgeSyncStatus, FeedFormat, GeoTag, HysteriaOverride, NodeConfig, NodeHealth,
    NodeOrigin, NodeOverride, NodeSourceStatus, NodeView, NodesOverview, RouteAction, RuleBundle,
    RuleSetItem, RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView, XrayOverride,
};
use garde::Validate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use service::{CompiledRuleSetContent, ImportedRulesView, RuleSetEntriesPage};

use crate::{ApiError, ApiResult};

fn default_true() -> bool {
    true
}

fn default_client_format() -> String {
    DEFAULT_CLIENT_FORMAT.to_owned()
}

fn parse_dsl_items<T>(
    source: &str,
    label: &str,
    parse: impl FnOnce(&str) -> Result<Vec<T>, Vec<dsl_lower::LowerError>>,
) -> ApiResult<Vec<T>> {
    if source.trim().is_empty() {
        return Ok(Vec::new());
    }

    parse(source).map_err(|errors| {
        let summary = errors
            .into_iter()
            .map(|err| err.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        let message = format!("invalid {label} DSL: {summary}");

        ApiError::validation(
            message.clone(),
            BTreeMap::from([("rules_dsl".to_owned(), vec![message])]),
        )
    })
}

/// Parses a `buh` routing bundle DSL document into typed [`BundleItem`] statements.
pub fn parse_bundle_items_dsl(source: &str) -> ApiResult<Vec<BundleItem>> {
    parse_dsl_items(source, "rules", dsl_lower::parse_bundle_items)
}

/// Formats typed [`BundleItem`] statements into canonical `buh` DSL text.
pub fn format_bundle_items_dsl(items: &[BundleItem]) -> String {
    if items.is_empty() {
        return String::new();
    }

    dsl_fmt::format_bundle_items(items)
}

/// Parses a headless `.buh` rule-set document into typed [`RuleSetItem`] statements.
pub fn parse_rule_set_items_dsl(source: &str) -> ApiResult<Vec<RuleSetItem>> {
    parse_dsl_items(source, "rule-set", dsl_lower::parse_rule_set_items)
}

/// Formats typed [`RuleSetItem`] statements into canonical headless `.buh` DSL text.
pub fn format_rule_set_items_dsl(items: &[RuleSetItem]) -> String {
    if items.is_empty() {
        return String::new();
    }

    dsl_fmt::format_rule_set_items(items)
}

/// Resolved edge node view returned by `/api/v1/nodes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NodeViewDto {
    pub config: NodeConfig,
    pub origin: NodeOrigin,
    pub health: NodeHealth,
    pub customized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered: Option<NodeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<NodeOverride>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub sync_statuses: Vec<EdgeSyncStatus>,
}

impl From<NodeView> for NodeViewDto {
    fn from(view: NodeView) -> Self {
        Self {
            config: view.config,
            origin: view.origin,
            health: view.health,
            customized: view.customized,
            discovered: view.discovered,
            overrides: view.overrides,
            metadata: view.metadata,
            sync_statuses: view.sync_statuses,
        }
    }
}

impl From<NodeViewDto> for NodeView {
    fn from(dto: NodeViewDto) -> Self {
        Self {
            config: dto.config,
            origin: dto.origin,
            health: dto.health,
            customized: dto.customized,
            discovered: dto.discovered,
            overrides: dto.overrides,
            metadata: dto.metadata,
            sync_statuses: dto.sync_statuses,
        }
    }
}

/// Full nodes overview returned by `GET /api/v1/nodes/overview` and `POST /api/v1/nodes/refresh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NodesOverviewDto {
    pub sources: Vec<NodeSourceStatus>,
    pub nodes: Vec<NodeViewDto>,
    pub edge_statuses: Vec<EdgeSyncStatus>,
    pub can_manage_nodes: bool,
}

impl From<NodesOverview> for NodesOverviewDto {
    fn from(overview: NodesOverview) -> Self {
        Self {
            sources: overview.sources,
            nodes: overview.nodes.into_iter().map(Into::into).collect(),
            edge_statuses: overview.edge_statuses,
            can_manage_nodes: overview.can_manage_nodes,
        }
    }
}

impl From<NodesOverviewDto> for NodesOverview {
    fn from(dto: NodesOverviewDto) -> Self {
        Self {
            sources: dto.sources,
            nodes: dto.nodes.into_iter().map(Into::into).collect(),
            edge_statuses: dto.edge_statuses,
            can_manage_nodes: dto.can_manage_nodes,
        }
    }
}

/// Request body for `PUT /api/v1/node-overrides/{node_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema, Validate)]
pub struct NodeOverrideInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(chars, min = 1), custom(not_whitespace_only)))]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub xray: Option<XrayOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub hysteria: Option<HysteriaOverride>,
}

impl NodeOverrideInput {
    pub fn into_domain(self, node_id: String) -> NodeOverride {
        NodeOverride {
            node_id,
            enabled: self.enabled,
            code: self.code,
            label: self.label,
            address: self.address,
            xray: self.xray,
            hysteria: self.hysteria,
        }
    }
}

impl From<NodeOverride> for NodeOverrideInput {
    fn from(override_entry: NodeOverride) -> Self {
        Self {
            enabled: override_entry.enabled,
            code: override_entry.code,
            label: override_entry.label,
            address: override_entry.address,
            xray: override_entry.xray,
            hysteria: override_entry.hysteria,
        }
    }
}

/// Origin kind for a [`RuleSetSourceDto`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RuleSetSourceKindDto {
    Authored,
    Synced,
}

/// API representation of a global rule-set's origin (authored headless `.buh` or synced HTTPS feed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Validate)]
pub struct RuleSetSourceDto {
    #[garde(skip)]
    pub kind: RuleSetSourceKindDto,
    /// Headless `.buh` matcher DSL when `kind == "authored"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub rules_dsl: Option<String>,
    /// Upstream HTTPS feed URL when `kind == "synced"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(url, custom(http_scheme)))]
    pub url: Option<String>,
    /// Feed format hint when `kind == "synced"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub format: Option<FeedFormat>,
    /// Background refresh interval in seconds when `kind == "synced"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = 1)))]
    pub refresh_interval_secs: Option<u64>,
    /// Optional `geosite:<tag>` / `geoip:<tag>` alias for compact client-native references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(dive)]
    pub geo_alias: Option<GeoTag>,
}

impl From<RuleSetSource> for RuleSetSourceDto {
    fn from(source: RuleSetSource) -> Self {
        match source {
            RuleSetSource::Authored { items } => Self {
                kind: RuleSetSourceKindDto::Authored,
                rules_dsl: Some(format_rule_set_items_dsl(&items)),
                url: None,
                format: None,
                refresh_interval_secs: None,
                geo_alias: None,
            },
            RuleSetSource::Synced {
                url,
                format,
                refresh_interval_secs,
                geo_alias,
            } => Self {
                kind: RuleSetSourceKindDto::Synced,
                rules_dsl: None,
                url: Some(url),
                format: Some(format),
                refresh_interval_secs: Some(refresh_interval_secs),
                geo_alias,
            },
        }
    }
}

impl TryFrom<RuleSetSourceDto> for RuleSetSource {
    type Error = ApiError;

    fn try_from(dto: RuleSetSourceDto) -> ApiResult<Self> {
        match dto.kind {
            RuleSetSourceKindDto::Authored => {
                let dsl = dto.rules_dsl.unwrap_or_default();
                let items = parse_rule_set_items_dsl(&dsl)?;
                Ok(Self::Authored { items })
            }
            RuleSetSourceKindDto::Synced => {
                let url = dto.url.unwrap_or_default();
                Ok(Self::Synced {
                    url,
                    format: dto.format.unwrap_or_default(),
                    refresh_interval_secs: dto
                        .refresh_interval_secs
                        .unwrap_or(DEFAULT_REFRESH_INTERVAL_SECS),
                    geo_alias: dto.geo_alias,
                })
            }
        }
    }
}

/// Request body for `PUT /api/v1/rule-sets/{slug}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Validate)]
pub struct RuleSetInput {
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub name: String,
    #[serde(default)]
    #[garde(skip)]
    pub description: String,
    #[garde(dive)]
    pub source: RuleSetSourceDto,
}

impl RuleSetInput {
    pub fn into_domain(self, slug: String) -> ApiResult<RuleSetSpec> {
        Ok(RuleSetSpec {
            slug,
            name: self.name,
            description: self.description,
            source: self.source.try_into()?,
        })
    }
}

impl From<&RuleSetSpec> for RuleSetInput {
    fn from(spec: &RuleSetSpec) -> Self {
        Self {
            name: spec.name.clone(),
            description: spec.description.clone(),
            source: spec.source.clone().into(),
        }
    }
}

/// Global headless rule-set representation returned by `/api/v1/rule-sets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleSetDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub source: RuleSetSourceDto,
    pub status: RuleSetStatus,
}

impl From<RuleSetView> for RuleSetDto {
    fn from(view: RuleSetView) -> Self {
        Self {
            slug: view.spec.slug,
            name: view.spec.name,
            description: view.spec.description,
            source: view.spec.source.into(),
            status: view.status,
        }
    }
}

impl TryFrom<RuleSetDto> for RuleSetView {
    type Error = ApiError;

    fn try_from(dto: RuleSetDto) -> ApiResult<Self> {
        Ok(Self {
            spec: RuleSetSpec {
                slug: dto.slug,
                name: dto.name,
                description: dto.description,
                source: dto.source.try_into()?,
            },
            status: dto.status,
        })
    }
}

/// Paginated canonical matchers returned by `GET /api/v1/rule-sets/{slug}/entries`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleSetEntriesDto {
    pub slug: String,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub entries: Vec<String>,
}

impl From<RuleSetEntriesPage> for RuleSetEntriesDto {
    fn from(page: RuleSetEntriesPage) -> Self {
        Self {
            slug: page.slug,
            total: page.total,
            offset: page.offset,
            limit: page.limit,
            entries: page.entries,
        }
    }
}

/// Full compiled rule-set content returned by `GET /api/v1/rule-sets/{slug}/compiled`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CompiledRuleSetDto {
    pub slug: String,
    pub format: CompiledRuleSetFormat,
    pub content_type: String,
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    pub raw_count: usize,
    pub compacted_count: usize,
    pub synced: bool,
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<String>,
    pub content: String,
}

impl From<CompiledRuleSetContent> for CompiledRuleSetDto {
    fn from(view: CompiledRuleSetContent) -> Self {
        Self {
            slug: view.slug,
            format: view.format,
            content_type: view.content_type,
            filename: view.filename,
            content_sha256: view.content_sha256,
            raw_count: view.raw_count,
            compacted_count: view.compacted_count,
            synced: view.synced,
            stale: view.stale,
            last_synced_at: view.last_synced_at,
            content: view.content,
        }
    }
}

/// Request body for `POST /api/v1/rules/import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Validate)]
pub struct ImportRulesInput {
    #[serde(default)]
    #[garde(skip)]
    pub format: FeedFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(url, custom(http_scheme)))]
    pub url: Option<String>,
    /// When set, imports full bundle rules with this default action; when omitted, imports headless matchers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub action: Option<RouteAction>,
}

/// Response body for `POST /api/v1/rules/import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportRulesDto {
    pub dsl: String,
    pub raw_count: usize,
    pub compacted_count: usize,
    #[serde(default)]
    pub diagnostics: Vec<ConfigDiagnostic>,
}

impl From<ImportedRulesView> for ImportRulesDto {
    fn from(view: ImportedRulesView) -> Self {
        Self {
            dsl: view.dsl,
            raw_count: view.raw_count,
            compacted_count: view.compacted_count,
            diagnostics: view.diagnostics,
        }
    }
}

/// Request body for `PUT /api/v1/bundles/{slug}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Validate)]
pub struct RuleBundleInput {
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub name: String,
    #[serde(default)]
    #[garde(skip)]
    pub description: String,
    /// Routing rules formatted in canonical `buh` DSL syntax.
    #[serde(default)]
    #[garde(skip)]
    pub rules_dsl: String,
}

impl RuleBundleInput {
    pub fn into_domain(self, slug: String) -> ApiResult<RuleBundle> {
        let items = parse_bundle_items_dsl(&self.rules_dsl)?;

        Ok(RuleBundle {
            slug,
            name: self.name,
            description: self.description,
            items,
        })
    }
}

impl From<&RuleBundle> for RuleBundleInput {
    fn from(bundle: &RuleBundle) -> Self {
        Self {
            name: bundle.name.clone(),
            description: bundle.description.clone(),
            rules_dsl: format_bundle_items_dsl(&bundle.items),
        }
    }
}

/// Rule bundle representation returned by `/api/v1/bundles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleBundleDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    /// Routing rules formatted in canonical `buh` DSL syntax.
    pub rules_dsl: String,
}

impl From<RuleBundle> for RuleBundleDto {
    fn from(bundle: RuleBundle) -> Self {
        Self {
            slug: bundle.slug,
            name: bundle.name,
            description: bundle.description,
            rules_dsl: format_bundle_items_dsl(&bundle.items),
        }
    }
}

impl TryFrom<RuleBundleDto> for RuleBundle {
    type Error = ApiError;

    fn try_from(dto: RuleBundleDto) -> ApiResult<Self> {
        let items = parse_bundle_items_dsl(&dto.rules_dsl)?;

        Ok(Self {
            slug: dto.slug,
            name: dto.name,
            description: dto.description,
            items,
        })
    }
}

/// Request body for `POST /api/v1/devices` and `PUT /api/v1/devices/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Validate)]
pub struct DeviceInput {
    #[garde(length(min = 1, max = 48), custom(ident_chars))]
    #[schemars(regex(pattern = r"^[A-Za-z0-9._-]+$"))]
    pub name: String,
    #[serde(default = "default_true")]
    #[garde(skip)]
    pub enabled: bool,
    #[serde(default)]
    #[garde(skip)]
    pub preset: DevicePreset,
    #[serde(default = "default_client_format")]
    #[garde(skip)]
    pub client_format: String,
    #[serde(default)]
    #[garde(skip)]
    pub node_ids: Vec<String>,
    /// Routing rules, `use` imports, and `@bundle` includes in canonical `buh` DSL syntax.
    #[serde(default)]
    #[garde(skip)]
    pub rules_dsl: String,
    #[serde(default)]
    #[garde(skip)]
    pub note: String,
}

impl DeviceInput {
    pub fn into_domain(self) -> ApiResult<DeviceSpec> {
        let rules = parse_bundle_items_dsl(&self.rules_dsl)?;

        Ok(DeviceSpec {
            name: self.name,
            enabled: self.enabled,
            preset: self.preset,
            client_format: self.client_format,
            node_ids: self.node_ids,
            rules,
            note: self.note,
        })
    }
}

impl From<&DeviceSpec> for DeviceInput {
    fn from(spec: &DeviceSpec) -> Self {
        Self {
            name: spec.name.clone(),
            enabled: spec.enabled,
            preset: spec.preset,
            client_format: spec.client_format.clone(),
            node_ids: spec.node_ids.clone(),
            rules_dsl: format_bundle_items_dsl(&spec.rules),
            note: spec.note.clone(),
        }
    }
}

/// Device representation returned by `/api/v1/devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceDto {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub preset: DevicePreset,
    pub client_format: String,
    pub node_ids: Vec<String>,
    /// Routing rules, `use` imports, and `@bundle` includes in canonical `buh` DSL syntax.
    pub rules_dsl: String,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
    pub subscription_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_action_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_ua: Option<String>,
}

impl From<DeviceView> for DeviceDto {
    fn from(view: DeviceView) -> Self {
        Self {
            id: view.id,
            name: view.spec.name,
            enabled: view.spec.enabled,
            preset: view.spec.preset,
            client_format: view.spec.client_format,
            node_ids: view.spec.node_ids,
            rules_dsl: format_bundle_items_dsl(&view.spec.rules),
            note: view.spec.note,
            created_at: view.created_at,
            updated_at: view.updated_at,
            subscription_url: view.subscription_url,
            install_uri: view.install_uri,
            install_action_label: view.install_action_label,
            last_seen_at: view.last_seen_at,
            last_seen_ua: view.last_seen_ua,
        }
    }
}

impl TryFrom<DeviceDto> for DeviceView {
    type Error = ApiError;

    fn try_from(dto: DeviceDto) -> ApiResult<Self> {
        let rules = parse_bundle_items_dsl(&dto.rules_dsl)?;

        Ok(Self {
            id: dto.id,
            spec: DeviceSpec {
                name: dto.name,
                enabled: dto.enabled,
                preset: dto.preset,
                client_format: dto.client_format,
                node_ids: dto.node_ids,
                rules,
                note: dto.note,
            },
            created_at: dto.created_at,
            updated_at: dto.updated_at,
            subscription_url: dto.subscription_url,
            install_uri: dto.install_uri,
            install_action_label: dto.install_action_label,
            last_seen_at: dto.last_seen_at,
            last_seen_ua: dto.last_seen_ua,
        })
    }
}

/// Rendered client configuration preview returned by `GET /api/v1/devices/{id}/preview`.
pub type DevicePreviewDto = DevicePreview;

/// Lightweight device summary returned by `GET /api/v1/devices/summaries`.
pub type DeviceSummaryDto = DeviceSummary;
