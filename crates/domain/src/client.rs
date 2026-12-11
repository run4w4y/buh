use bon::Builder;
use serde::{Deserialize, Serialize};
use strum::{
    AsRefStr, Display as StrumDisplay, EnumMessage, EnumString, IntoStaticStr, VariantArray,
};

use crate::{
    EdgeProtocol, LoweringPlan, MatcherKind, MatcherOption, RouteAction, Rule, RuleMatcher,
};

/// Evaluation model of a VPN client's routing rule engine.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum RuleEngine {
    /// First-match-wins ordered routing engine (for example Mihomo, sing-box).
    Ordered,
    /// Action-bucketed site/IP lists without rule ordering (for example Happ).
    Bucketed,
    /// Nodes-only format (no client-side routing rules emitted).
    None,
}

/// How a target client backend handles a specific DSL feature.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum SupportLevel {
    /// Lowered natively with full semantics.
    Supported,
    /// Stripped or ignored during lowering; the enclosing rule still applies.
    Ignored,
    /// Cannot be represented; the enclosing rule or entry is skipped.
    Unsupported,
}

/// Expression-level DSL syntax constructs.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    EnumMessage,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ExprFeature {
    #[strum(message = "logical AND combinator (`&&`)")]
    And,
    #[strum(message = "logical OR combinator (`||`)")]
    Or,
    #[strum(message = "negation (`!`)")]
    Negation,
    #[strum(message = "catch-all wildcard (`*`)")]
    Wildcard,
}

/// Single feature-to-support entry for schema-friendly capability lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FeatureSupport<T> {
    pub feature: T,
    pub support: SupportLevel,
}

impl<T> FeatureSupport<T> {
    pub const fn new(feature: T, support: SupportLevel) -> Self {
        Self { feature, support }
    }
}

/// Supported routing actions for normal rules and catch-all (`* => action`) rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ActionCapabilities {
    #[builder(default)]
    pub rules: Vec<FeatureSupport<RouteAction>>,
    #[builder(default)]
    pub catchall: Vec<FeatureSupport<RouteAction>>,
}

/// How `@rule-set` references are delivered to a target client backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum RuleSetSupport {
    /// Client fetches remote rule-provider / rule_set URLs natively.
    Remote,
    /// Server inlines entries up to `max_entries` (or uses `geo_alias` when configured).
    Inline {
        max_entries: Option<usize>,
        supports_geo_alias: bool,
    },
    /// Rule-sets are not supported by this client format.
    None,
}

/// Behavioral impact of a capability mismatch on the enclosing rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilityEffect {
    /// The enclosing rule cannot be lowered and will be skipped.
    SkipRule,
    /// A modifier or option is ignored, while the enclosing rule still applies.
    IgnoreModifier,
}

/// Single capability compatibility finding shared across `rules-opt`, `dsl-ide`, and the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityDiagnostic {
    pub effect: CapabilityEffect,
    pub severity: DiagnosticSeverity,
    pub code: &'static str,
    pub message: String,
    pub help: &'static str,
}

impl CapabilityDiagnostic {
    pub fn into_config_diagnostic(self) -> ConfigDiagnostic {
        ConfigDiagnostic {
            severity: self.severity,
            code: self.code.to_owned(),
            message: self.message,
        }
    }
}

/// Aggregate compatibility result for a single [`Rule`] against [`RuleCapabilities`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleCompatibility {
    pub skipped: bool,
    pub diagnostics: Vec<CapabilityDiagnostic>,
}

/// Declarative, grammar-axis rule-lowering capabilities advertised by a client backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RuleCapabilities {
    pub engine: RuleEngine,
    #[builder(default)]
    pub matchers: Vec<FeatureSupport<MatcherKind>>,
    #[builder(default)]
    pub options: Vec<FeatureSupport<MatcherOption>>,
    #[builder(default)]
    pub expressions: Vec<FeatureSupport<ExprFeature>>,
    pub actions: ActionCapabilities,
    pub rule_sets: RuleSetSupport,
    #[serde(default, skip_serializing_if = "LoweringPlan::is_empty")]
    #[builder(default)]
    pub lowering: LoweringPlan,
}

impl RuleCapabilities {
    pub fn support_for_matcher(&self, kind: MatcherKind) -> SupportLevel {
        lookup_support(&self.matchers, kind)
    }

    pub fn support_for_option(&self, option: MatcherOption) -> SupportLevel {
        lookup_support(&self.options, option)
    }

    pub fn support_for_expr(&self, feature: ExprFeature) -> SupportLevel {
        lookup_support(&self.expressions, feature)
    }

    pub fn support_for_action(&self, action: RouteAction, catchall: bool) -> SupportLevel {
        let table = if catchall {
            &self.actions.catchall
        } else {
            &self.actions.rules
        };

        lookup_support(table, action)
    }

    pub fn supports_matcher(&self, kind: MatcherKind) -> bool {
        self.engine != RuleEngine::None
            && self.support_for_matcher(kind) != SupportLevel::Unsupported
    }

    pub fn check_matcher(&self, kind: MatcherKind) -> Option<CapabilityDiagnostic> {
        match self.support_for_matcher(kind) {
            SupportLevel::Supported => None,
            SupportLevel::Ignored => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::IgnoreModifier,
                severity: DiagnosticSeverity::Warning,
                code: "ignored-matcher",
                message: format!(
                    "matcher `{}` is ignored by the target client format",
                    kind.dsl_name()
                ),
                help: "the rule still applies without this matcher",
            }),
            SupportLevel::Unsupported => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::SkipRule,
                severity: DiagnosticSeverity::Warning,
                code: "unsupported-matcher",
                message: format!(
                    "matcher `{}` is not supported by the target client format",
                    kind.dsl_name()
                ),
                help: "this rule will be skipped when rendering for this client",
            }),
        }
    }

    pub fn check_option(&self, option: MatcherOption) -> Option<CapabilityDiagnostic> {
        match self.support_for_option(option) {
            SupportLevel::Supported => None,
            SupportLevel::Ignored => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::IgnoreModifier,
                severity: DiagnosticSeverity::Warning,
                code: "ignored-option",
                message: format!(
                    "option `,{}` is ignored by the target client format",
                    option.dsl_name()
                ),
                help: "the rule still applies without this option",
            }),
            SupportLevel::Unsupported => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::SkipRule,
                severity: DiagnosticSeverity::Warning,
                code: "unsupported-option",
                message: format!(
                    "option `,{}` is not supported by the target client format",
                    option.dsl_name()
                ),
                help: "this rule will be skipped when rendering for this client",
            }),
        }
    }

    pub fn check_expr(&self, feature: ExprFeature) -> Option<CapabilityDiagnostic> {
        match self.support_for_expr(feature) {
            SupportLevel::Supported => None,
            SupportLevel::Ignored => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::IgnoreModifier,
                severity: DiagnosticSeverity::Warning,
                code: "ignored-expr",
                message: format!("{} is ignored by the target client format", feature.label()),
                help: "the rule still applies without this construct",
            }),
            SupportLevel::Unsupported => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::SkipRule,
                severity: DiagnosticSeverity::Warning,
                code: "unsupported-expr",
                message: format!("target client format does not support {}", feature.label()),
                help: "this rule will be skipped when rendering for this client",
            }),
        }
    }

    pub fn check_action(
        &self,
        action: RouteAction,
        catchall: bool,
    ) -> Option<CapabilityDiagnostic> {
        let subject = if catchall {
            format!("catch-all `* => {action}`")
        } else {
            format!("routing action `{action}`")
        };

        match self.support_for_action(action, catchall) {
            SupportLevel::Supported => None,
            SupportLevel::Ignored => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::IgnoreModifier,
                severity: DiagnosticSeverity::Warning,
                code: "ignored-action",
                message: format!("{subject} is ignored by the target client format"),
                help: "the target client will fall back to its default behavior",
            }),
            SupportLevel::Unsupported => Some(CapabilityDiagnostic {
                effect: CapabilityEffect::SkipRule,
                severity: DiagnosticSeverity::Warning,
                code: if catchall {
                    "unsupported-catchall-action"
                } else {
                    "unsupported-action"
                },
                message: format!("target client format does not support {subject}"),
                help: "this rule will be skipped when rendering for this client",
            }),
        }
    }

    /// Evaluates a lowered [`Rule`] against this capability matrix.
    pub fn diagnose_rule(&self, rule: &Rule) -> RuleCompatibility {
        if self.engine == RuleEngine::None {
            return RuleCompatibility {
                skipped: true,
                diagnostics: vec![CapabilityDiagnostic {
                    effect: CapabilityEffect::SkipRule,
                    severity: DiagnosticSeverity::Warning,
                    code: "routing-not-supported",
                    message: "target client format does not support routing rules".to_owned(),
                    help: "this rule will be ignored for the selected client format",
                }],
            };
        }

        let mut diagnostics = Vec::new();
        let is_catchall = matches!(rule.matcher, RuleMatcher::Match);

        if let Some(diag) = self.check_action(rule.action, is_catchall) {
            push_unique_diagnostic(&mut diagnostics, diag);
        }

        self.collect_matcher_diagnostics(&rule.matcher, &mut diagnostics);

        let skipped = diagnostics
            .iter()
            .any(|diag| diag.effect == CapabilityEffect::SkipRule);

        RuleCompatibility {
            skipped,
            diagnostics,
        }
    }

    fn collect_matcher_diagnostics(
        &self,
        matcher: &RuleMatcher,
        out: &mut Vec<CapabilityDiagnostic>,
    ) {
        match matcher {
            RuleMatcher::Match => {
                if let Some(diag) = self.check_expr(ExprFeature::Wildcard) {
                    push_unique_diagnostic(out, diag);
                }
            }
            RuleMatcher::All(children) => {
                if let Some(diag) = self.check_expr(ExprFeature::And) {
                    let skip = diag.effect == CapabilityEffect::SkipRule;
                    push_unique_diagnostic(out, diag);

                    if skip {
                        return;
                    }
                }

                for child in children {
                    self.collect_matcher_diagnostics(child, out);
                }
            }
            RuleMatcher::Any(children) => {
                if let Some(diag) = self.check_expr(ExprFeature::Or) {
                    let skip = diag.effect == CapabilityEffect::SkipRule;
                    push_unique_diagnostic(out, diag);

                    if skip {
                        return;
                    }
                }

                for child in children {
                    self.collect_matcher_diagnostics(child, out);
                }
            }
            RuleMatcher::Not(inner) => {
                if let Some(diag) = self.check_expr(ExprFeature::Negation) {
                    let skip = diag.effect == CapabilityEffect::SkipRule;
                    push_unique_diagnostic(out, diag);

                    if skip {
                        return;
                    }
                }

                self.collect_matcher_diagnostics(inner, out);
            }
            leaf => {
                if let Some(kind) = leaf.kind()
                    && let Some(diag) = self.check_matcher(kind)
                {
                    let skip = diag.effect == CapabilityEffect::SkipRule;
                    push_unique_diagnostic(out, diag);

                    if skip {
                        return;
                    }
                }

                for &opt in leaf.options() {
                    if let Some(diag) = self.check_option(opt) {
                        push_unique_diagnostic(out, diag);
                    }
                }
            }
        }
    }
}

fn lookup_support<T: PartialEq>(table: &[FeatureSupport<T>], target: T) -> SupportLevel {
    table
        .iter()
        .find(|entry| entry.feature == target)
        .map_or(SupportLevel::Unsupported, |entry| entry.support)
}

fn push_unique_diagnostic(out: &mut Vec<CapabilityDiagnostic>, diag: CapabilityDiagnostic) {
    if !out
        .iter()
        .any(|existing| existing.code == diag.code && existing.message == diag.message)
    {
        out.push(diag);
    }
}

/// Declarative client format capabilities surfaced to the API, UI, and IDE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClientCapabilities {
    pub supported_protocols: Vec<EdgeProtocol>,
    pub rules: RuleCapabilities,
    #[builder(default)]
    pub supports_preset: bool,
    #[builder(into)]
    pub content_format_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub install_action_label: Option<String>,
}

impl ClientCapabilities {
    pub fn supports_protocol(&self, protocol: EdgeProtocol) -> bool {
        self.supported_protocols.contains(&protocol)
    }
}

/// Metadata about an available VPN client configuration format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClientFormatInfo {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub display_name: String,
    pub capabilities: ClientCapabilities,
}

/// Diagnostic severity for static analysis and client conversion messages.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, StrumDisplay, EnumString, AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

/// Structured diagnostic returned by rule analysis or client conversion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigDiagnostic {
    pub severity: DiagnosticSeverity,
    #[builder(into)]
    pub code: String,
    #[builder(into)]
    pub message: String,
}

/// Additional decoded preview section (for example Happ's decoded routing JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PreviewSection {
    #[builder(into)]
    pub title: String,
    #[builder(into)]
    pub language: String,
    #[builder(into)]
    pub content: String,
}

/// Single HTTP response header emitted alongside a rendered client subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HttpHeaderEntry {
    #[builder(into)]
    pub name: String,
    #[builder(into)]
    pub value: String,
}

/// Full rendered preview payload for a device configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DevicePreview {
    #[builder(into)]
    pub format_id: String,
    #[builder(into)]
    pub format_label: String,
    #[builder(into)]
    pub content_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub filename: Option<String>,
    #[builder(into)]
    pub body: String,
    #[serde(default)]
    #[builder(default)]
    pub headers: Vec<HttpHeaderEntry>,
    #[serde(default)]
    #[builder(default)]
    pub preview_sections: Vec<PreviewSection>,
    #[serde(default)]
    #[builder(default)]
    pub diagnostics: Vec<ConfigDiagnostic>,
}
