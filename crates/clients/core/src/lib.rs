mod catalog;
mod plain;
mod share_uri;

use std::collections::BTreeMap;

use bon::Builder;
use domain::{
    ActionCapabilities, ClientCapabilities, ConfigDiagnostic, DevicePreset, DevicePreview,
    DiagnosticSeverity, EdgeProtocol, ExprFeature, FeatureSupport, HttpHeaderEntry, LoweringPlan,
    MatcherKind, MatcherOption, NodeConfig, PreviewSection, RouteAction, Rule, RuleCapabilities,
    RuleEngine, RuleMatcher, RuleSetSupport, SupportLevel,
};
use rules_opt::{BucketPlan, CompiledRuleSet};
use strum::VariantArray;
use thiserror::Error;

pub use catalog::ClientCatalog;
pub use plain::{is_valid_domain_token, parse_plain_entry, parse_plain_list, strip_inline_comment};
pub use share_uri::build_share_uris;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("unsupported client format: {0}")]
    UnsupportedFormat(String),

    #[error("no enabled server nodes configured")]
    NoEnabledNodes,

    #[error("no enabled server nodes support any protocol required by `{format}`")]
    NoCompatibleNodes {
        format: String,
        supported_protocols: Vec<EdgeProtocol>,
    },

    #[error("unsupported rule in target format: {0}")]
    UnsupportedRule(String),

    #[error("serialization failed: {0}")]
    Serialize(String),
}

#[derive(Debug, Error)]
pub enum RuleImportError {
    #[error("unsupported rule import dialect: {0}")]
    UnsupportedFormat(String),

    #[error("failed parsing rule payload: {0}")]
    Parse(String),
}

/// Strict User-Agent whitelist policy declared by each VPN client backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserAgentPolicy {
    /// Unambiguous tokens identifying this client (used for auto-detection and exact match).
    pub primary_tokens: &'static [&'static str],
    /// Multi-format clients accepted when this format is explicitly configured or requested.
    pub compatible_tokens: &'static [&'static str],
}

impl UserAgentPolicy {
    pub fn matches_primary(&self, user_agent: &str) -> bool {
        let lower = user_agent.trim().to_ascii_lowercase();
        !lower.is_empty() && self.primary_tokens.iter().any(|tok| lower.contains(tok))
    }

    pub fn matches_any(&self, user_agent: &str) -> bool {
        let lower = user_agent.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }

        self.primary_tokens.iter().any(|tok| lower.contains(tok))
            || self.compatible_tokens.iter().any(|tok| lower.contains(tok))
    }
}

/// Result of exporting canonical [`Rule`]s to a client's native rule syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedRules {
    pub content: String,
    pub content_type: &'static str,
    pub diagnostics: Vec<ConfigDiagnostic>,
}

/// Result of lifting client-native rules/lists into canonical [`Rule`]s and headless matchers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportedRules {
    pub rules: Vec<Rule>,
    pub matchers: Vec<RuleMatcher>,
    pub skipped_lines: usize,
    pub diagnostics: Vec<ConfigDiagnostic>,
}

/// Rendered remote rule-set payload served via `/r/{token}/{slug}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFeed {
    pub body: String,
    pub content_type: &'static str,
    pub filename: String,
    pub etag: Option<String>,
}

/// Rendered full client profile plus HTTP metadata, preview sections, and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Builder)]
pub struct RenderedProfile {
    pub format_id: &'static str,
    pub format_label: &'static str,
    #[builder(into)]
    pub body: String,
    pub content_type: &'static str,
    #[builder(into)]
    pub filename: Option<String>,
    #[builder(default)]
    pub headers: Vec<HttpHeaderEntry>,
    #[builder(default)]
    pub preview_sections: Vec<PreviewSection>,
    #[builder(default)]
    pub diagnostics: Vec<ConfigDiagnostic>,
}

impl RenderedProfile {
    pub fn into_device_preview(self) -> DevicePreview {
        DevicePreview {
            format_id: self.format_id.to_owned(),
            format_label: self.format_label.to_owned(),
            content_type: self.content_type.to_owned(),
            filename: self.filename,
            body: self.body,
            headers: self.headers,
            preview_sections: self.preview_sections,
            diagnostics: self.diagnostics,
        }
    }
}

/// Inputs required to render one device's VPN client subscription profile.
#[derive(Builder)]
pub struct RenderContext<'a> {
    pub device_name: &'a str,
    pub preset: DevicePreset,
    pub rules: &'a [Rule],
    pub rule_sets: &'a BTreeMap<String, CompiledRuleSet>,
    pub bucket_plan: Option<&'a BucketPlan>,
    pub feed_base_url: Option<&'a str>,
    pub xray_uuid: &'a str,
    pub hysteria_password: &'a str,
    pub nodes: &'a [NodeConfig],
    pub xray_public_key: &'a str,
    pub xray_short_id: &'a str,
    pub hysteria_obfs_password: &'a str,
}

/// Pure two-way rule dialect codec shared by profile rendering, CLI compilation,
/// and rule import.
///
/// Each backend declares its DSL support via exhaustive per-axis queries so
/// adding a new matcher, option, expression construct, or action triggers a
/// compile-time check across every client implementation.
pub trait RuleDialect {
    fn id(&self) -> &'static str;

    fn rule_engine(&self) -> RuleEngine;

    fn matcher_support(&self, kind: MatcherKind) -> SupportLevel;

    fn option_support(&self, option: MatcherOption) -> SupportLevel;

    fn expr_support(&self, feature: ExprFeature) -> SupportLevel;

    fn action_support(&self, action: RouteAction, catchall: bool) -> SupportLevel;

    fn rule_set_support(&self) -> RuleSetSupport;

    /// Opt-in lowering middlewares executed by `rules-opt` before backend codegen.
    /// Defaults to an empty plan (universal simplification & dead-branch pruning still run).
    fn lowering_plan(&self) -> LoweringPlan {
        LoweringPlan::default()
    }

    fn rule_capabilities(&self) -> RuleCapabilities {
        RuleCapabilities::builder()
            .engine(self.rule_engine())
            .matchers(
                MatcherKind::VARIANTS
                    .iter()
                    .map(|&kind| FeatureSupport::new(kind, self.matcher_support(kind)))
                    .collect(),
            )
            .options(
                MatcherOption::VARIANTS
                    .iter()
                    .map(|&opt| FeatureSupport::new(opt, self.option_support(opt)))
                    .collect(),
            )
            .expressions(
                ExprFeature::VARIANTS
                    .iter()
                    .map(|&feat| FeatureSupport::new(feat, self.expr_support(feat)))
                    .collect(),
            )
            .actions(
                ActionCapabilities::builder()
                    .rules(
                        RouteAction::VARIANTS
                            .iter()
                            .map(|&act| FeatureSupport::new(act, self.action_support(act, false)))
                            .collect(),
                    )
                    .catchall(
                        RouteAction::VARIANTS
                            .iter()
                            .map(|&act| FeatureSupport::new(act, self.action_support(act, true)))
                            .collect(),
                    )
                    .build(),
            )
            .rule_sets(self.rule_set_support())
            .lowering(self.lowering_plan())
            .build()
    }

    fn export_rules(
        &self,
        rules: &[Rule],
        rule_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> ExportedRules;

    fn import_rules(
        &self,
        input: &str,
        default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError>;
}

/// Full VPN client target boundary combining two-way rule conversion, UA whitelisting,
/// capability declaration, deep links, profile rendering, and optional feed serving.
pub trait ClientBackend: RuleDialect + Send + Sync {
    fn display_name(&self) -> &'static str;

    fn capabilities(&self) -> ClientCapabilities;

    fn user_agent_policy(&self) -> UserAgentPolicy;

    fn install_uri(&self, subscription_url: &str, device_name: &str) -> Option<String>;

    fn render_profile(&self, ctx: &RenderContext<'_>) -> Result<RenderedProfile, RenderError>;

    fn render_feed(&self, _feed: &CompiledRuleSet) -> Result<Option<RenderedFeed>, RenderError> {
        Ok(None)
    }
}

/// Sanitizes an arbitrary display name or slug into a safe filename stem.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();

    if cleaned.is_empty() {
        "device".to_owned()
    } else {
        cleaned
    }
}

/// Selects enabled endpoints compatible with `supported_protocols`, recording
/// structured warnings whenever an enabled node protocol is skipped.
pub fn collect_compatible_nodes<'a>(
    format_id: &str,
    nodes: &'a [NodeConfig],
    supported_protocols: &[EdgeProtocol],
    diagnostics: &mut Vec<ConfigDiagnostic>,
) -> Result<Vec<&'a NodeConfig>, RenderError> {
    let enabled: Vec<&'a NodeConfig> = nodes.iter().filter(|n| n.enabled).collect();

    if enabled.is_empty() {
        return Err(RenderError::NoEnabledNodes);
    }

    let supports_xray = supported_protocols.contains(&EdgeProtocol::Xray);
    let supports_hy2 = supported_protocols.contains(&EdgeProtocol::Hysteria2);

    let mut compatible = Vec::new();

    for node in enabled {
        if node.xray.is_some() && !supports_xray {
            diagnostics.push(ConfigDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "unsupported-protocol".to_owned(),
                message: format!(
                    "node `{}` Xray VLESS-REALITY endpoint skipped (not supported by `{format_id}`)",
                    node.label
                ),
            });
        }

        if node.hysteria.is_some() && !supports_hy2 {
            diagnostics.push(ConfigDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "unsupported-protocol".to_owned(),
                message: format!(
                    "node `{}` Hysteria 2 endpoint skipped (not supported by `{format_id}`)",
                    node.label
                ),
            });
        }

        let has_supported =
            (node.xray.is_some() && supports_xray) || (node.hysteria.is_some() && supports_hy2);

        if has_supported {
            compatible.push(node);
        }
    }

    if compatible.is_empty() {
        return Err(RenderError::NoCompatibleNodes {
            format: format_id.to_owned(),
            supported_protocols: supported_protocols.to_vec(),
        });
    }

    Ok(compatible)
}
