mod rules;

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clients_core::{
    ClientBackend, ExportedRules, ImportedRules, RenderContext, RenderError, RenderedProfile,
    RuleDialect, RuleImportError, UserAgentPolicy, build_share_uris, collect_compatible_nodes,
};
use domain::{
    BucketRouteOrder, ClientCapabilities, CompileBuckets, ConfigDiagnostic, ContextSimplify,
    DiagnosticSeverity, EdgeProtocol, ExpandIntraDimension, ExpandRuleSetsInCombinators,
    ExprFeature, HttpHeaderEntry, InvertTailNegation, LoweringPlan, MatcherKind, MatcherOption,
    PreviewSection, RouteAction, Rule, RuleEngine, RuleSetSupport, SplitDisjunctions, SupportLevel,
};
use rules_opt::{CompiledRuleSet, lower_rules};

use self::rules::{HAPP_INLINE_LIMIT, import_happ_rules, lower_rules_to_happ};

/// Happ enforces a 25-character limit on `profile-title`.
const MAX_PROFILE_TITLE_CHARS: usize = 25;

/// Threshold above which the `routing` directive is embedded in the subscription body
/// instead of an HTTP header to avoid reverse-proxy header-size limits.
const MAX_ROUTING_HEADER_BYTES: usize = 6_144;

const PRIMARY_UA_TOKENS: &[&str] = &["happ/", "happ "];
const COMPATIBLE_UA_TOKENS: &[&str] = &[];

/// Happ (happ.su) subscription backend supporting VLESS-REALITY, Hysteria 2 (Salamander),
/// and bucketed `routing` JSON via HTTP headers / body directives.
#[derive(Debug, Clone, Copy, Default)]
pub struct HappClient;

impl RuleDialect for HappClient {
    fn id(&self) -> &'static str {
        "happ"
    }

    fn rule_engine(&self) -> RuleEngine {
        RuleEngine::Bucketed
    }

    fn matcher_support(&self, kind: MatcherKind) -> SupportLevel {
        match kind {
            MatcherKind::Domain
            | MatcherKind::DomainSuffix
            | MatcherKind::DomainKeyword
            | MatcherKind::DomainRegex
            | MatcherKind::IpCidr
            | MatcherKind::RuleSet => SupportLevel::Supported,
            MatcherKind::SrcIpCidr
            | MatcherKind::DstPort
            | MatcherKind::SrcPort
            | MatcherKind::Network
            | MatcherKind::ProcessName => SupportLevel::Unsupported,
        }
    }

    fn option_support(&self, option: MatcherOption) -> SupportLevel {
        match option {
            // Happ uses `domain_strategy: "IPIfNonMatch"` and has no per-rule no-resolve flag.
            MatcherOption::NoResolve => SupportLevel::Ignored,
        }
    }

    fn expr_support(&self, feature: ExprFeature) -> SupportLevel {
        match feature {
            ExprFeature::Wildcard => SupportLevel::Supported,
            ExprFeature::And | ExprFeature::Or | ExprFeature::Negation => SupportLevel::Unsupported,
        }
    }

    fn action_support(&self, action: RouteAction, catchall: bool) -> SupportLevel {
        match (action, catchall) {
            (RouteAction::Reject, true) => SupportLevel::Unsupported,
            (RouteAction::Proxy | RouteAction::Direct | RouteAction::Reject, _) => {
                SupportLevel::Supported
            }
        }
    }

    fn rule_set_support(&self) -> RuleSetSupport {
        RuleSetSupport::Inline {
            max_entries: Some(HAPP_INLINE_LIMIT),
            supports_geo_alias: true,
        }
    }

    fn lowering_plan(&self) -> LoweringPlan {
        LoweringPlan::default()
            .with(InvertTailNegation {})
            .with(ContextSimplify {})
            .with(
                ExpandRuleSetsInCombinators::builder()
                    .max_entries(HAPP_INLINE_LIMIT)
                    .build(),
            )
            .with(SplitDisjunctions::builder().build())
            .with(
                ExpandIntraDimension::builder()
                    .ip_cidrs(true)
                    .ignore_no_resolve(true)
                    .domains_to_regex(true)
                    .build(),
            )
            .with(
                CompileBuckets::builder()
                    .allowed_orders(vec![
                        BucketRouteOrder::BlockProxyDirect,
                        BucketRouteOrder::BlockDirectProxy,
                    ])
                    .inline_limit(HAPP_INLINE_LIMIT)
                    .build(),
            )
    }

    fn export_rules(
        &self,
        rules: &[Rule],
        rule_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> ExportedRules {
        let caps = self.rule_capabilities();
        let compiled = lower_rules(rules, rule_sets, Some(&caps));
        let mut diagnostics = compiled.config_diagnostics();
        let routing = lower_rules_to_happ(
            "buh",
            &compiled.rules,
            &compiled.referenced_sets,
            compiled.bucket_plan.as_ref(),
            &mut diagnostics,
        );
        let content = serde_json::to_string_pretty(&routing).unwrap_or_default();

        ExportedRules {
            content,
            content_type: "application/json; charset=utf-8",
            diagnostics,
        }
    }

    fn import_rules(
        &self,
        input: &str,
        default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError> {
        import_happ_rules(input, default_action)
    }
}

impl ClientBackend for HappClient {
    fn display_name(&self) -> &'static str {
        "Happ (URI + Routing)"
    }

    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::builder()
            .supported_protocols(vec![EdgeProtocol::Xray, EdgeProtocol::Hysteria2])
            .rules(self.rule_capabilities())
            .supports_preset(false)
            .content_format_label("Happ subscription")
            .install_action_label("Open in Happ")
            .build()
    }

    fn user_agent_policy(&self) -> UserAgentPolicy {
        UserAgentPolicy {
            primary_tokens: PRIMARY_UA_TOKENS,
            compatible_tokens: COMPATIBLE_UA_TOKENS,
        }
    }

    fn install_uri(&self, subscription_url: &str, _device_name: &str) -> Option<String> {
        Some(format!("happ://add/{subscription_url}"))
    }

    fn render_profile(&self, ctx: &RenderContext<'_>) -> Result<RenderedProfile, RenderError> {
        let caps = self.capabilities();
        let mut diagnostics = Vec::new();
        let nodes = collect_compatible_nodes(
            self.id(),
            ctx.nodes,
            &caps.supported_protocols,
            &mut diagnostics,
        )?;

        let links = build_share_uris(&nodes, ctx, "hy2");

        if links.is_empty() {
            return Err(RenderError::NoCompatibleNodes {
                format: self.id().to_owned(),
                supported_protocols: caps.supported_protocols,
            });
        }

        let title = truncate_title(&format!("edge-{}", ctx.device_name));
        let routing = if let Some(plan) = ctx.bucket_plan {
            lower_rules_to_happ(
                &title,
                ctx.rules,
                ctx.rule_sets,
                Some(plan),
                &mut diagnostics,
            )
        } else {
            let compiled = lower_rules(ctx.rules, ctx.rule_sets, Some(&caps.rules));
            diagnostics.extend(compiled.config_diagnostics());
            lower_rules_to_happ(
                &title,
                &compiled.rules,
                &compiled.referenced_sets,
                compiled.bucket_plan.as_ref(),
                &mut diagnostics,
            )
        };

        let mut headers = vec![
            HttpHeaderEntry {
                name: "profile-title".to_owned(),
                value: title,
            },
            HttpHeaderEntry {
                name: "profile-update-interval".to_owned(),
                value: "6".to_owned(),
            },
        ];

        let mut body_lines = Vec::new();
        let mut preview_sections = Vec::new();

        if routing.is_non_empty() {
            let compact_json = serde_json::to_string(&routing)
                .map_err(|err| RenderError::Serialize(err.to_string()))?;
            let pretty_json = serde_json::to_string_pretty(&routing)
                .map_err(|err| RenderError::Serialize(err.to_string()))?;
            let routing_uri = format!(
                "happ://routing/onadd/{}",
                BASE64.encode(compact_json.as_bytes())
            );

            if routing_uri.len() <= MAX_ROUTING_HEADER_BYTES {
                headers.push(HttpHeaderEntry {
                    name: "routing".to_owned(),
                    value: routing_uri,
                });
            } else {
                body_lines.push(format!("#routing: {routing_uri}"));
                diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Info,
                    code: "happ-routing-in-body".to_owned(),
                    message: "routing payload exceeded HTTP header threshold and was embedded as a `#routing:` body directive".to_owned(),
                });
            }

            preview_sections.push(PreviewSection {
                title: "Decoded Happ routing JSON".to_owned(),
                language: "json".to_owned(),
                content: pretty_json,
            });
        }

        body_lines.extend(links);

        Ok(RenderedProfile::builder()
            .format_id(self.id())
            .format_label("Happ subscription")
            .body(body_lines.join("\n"))
            .content_type("text/plain; charset=utf-8")
            .headers(headers)
            .preview_sections(preview_sections)
            .diagnostics(diagnostics)
            .build())
    }
}

fn truncate_title(raw: &str) -> String {
    raw.chars().take(MAX_PROFILE_TITLE_CHARS).collect()
}
