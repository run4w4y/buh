use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clients_core::{
    ClientBackend, ExportedRules, ImportedRules, RenderContext, RenderError, RenderedProfile,
    RuleDialect, RuleImportError, UserAgentPolicy, build_share_uris, collect_compatible_nodes,
};
use domain::{
    ClientCapabilities, ConfigDiagnostic, DiagnosticSeverity, EdgeProtocol, ExprFeature,
    HttpHeaderEntry, MatcherKind, MatcherOption, PreviewSection, RouteAction, Rule, RuleEngine,
    RuleSetSupport, SupportLevel,
};
use rules_opt::CompiledRuleSet;

const PRIMARY_UA_TOKENS: &[&str] = &[
    "v2rayng",
    "v2rayn",
    "v2raytun",
    "shadowrocket",
    "streisand",
    "v2box",
    "foxray",
    "v2ray",
];

const COMPATIBLE_UA_TOKENS: &[&str] = &["hiddify", "karing"];

/// Generic Base64 share-URI list backend (`vless://` + `hysteria2://`) for v2rayNG,
/// v2rayN, v2RayTun, Shadowrocket, Streisand, V2Box, and FoXray.
#[derive(Debug, Clone, Copy, Default)]
pub struct UriClient;

impl RuleDialect for UriClient {
    fn id(&self) -> &'static str {
        "uri"
    }

    fn rule_engine(&self) -> RuleEngine {
        RuleEngine::None
    }

    fn matcher_support(&self, kind: MatcherKind) -> SupportLevel {
        match kind {
            MatcherKind::DomainSuffix
            | MatcherKind::Domain
            | MatcherKind::DomainKeyword
            | MatcherKind::DomainRegex
            | MatcherKind::IpCidr
            | MatcherKind::SrcIpCidr
            | MatcherKind::DstPort
            | MatcherKind::SrcPort
            | MatcherKind::Network
            | MatcherKind::ProcessName
            | MatcherKind::RuleSet => SupportLevel::Unsupported,
        }
    }

    fn option_support(&self, option: MatcherOption) -> SupportLevel {
        match option {
            MatcherOption::NoResolve => SupportLevel::Unsupported,
        }
    }

    fn expr_support(&self, feature: ExprFeature) -> SupportLevel {
        match feature {
            ExprFeature::And | ExprFeature::Or | ExprFeature::Negation | ExprFeature::Wildcard => {
                SupportLevel::Unsupported
            }
        }
    }

    fn action_support(&self, action: RouteAction, _catchall: bool) -> SupportLevel {
        match action {
            RouteAction::Proxy | RouteAction::Direct | RouteAction::Reject => {
                SupportLevel::Unsupported
            }
        }
    }

    fn rule_set_support(&self) -> RuleSetSupport {
        RuleSetSupport::None
    }

    fn export_rules(
        &self,
        rules: &[Rule],
        _rule_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> ExportedRules {
        let mut diagnostics = Vec::new();

        if !rules.is_empty() {
            diagnostics.push(ConfigDiagnostic {
                severity: DiagnosticSeverity::Info,
                code: "routing-not-supported".to_owned(),
                message: "generic URI subscriptions only carry server endpoints, not routing rules"
                    .to_owned(),
            });
        }

        ExportedRules {
            content: String::new(),
            content_type: "text/plain; charset=utf-8",
            diagnostics,
        }
    }

    fn import_rules(
        &self,
        _input: &str,
        _default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError> {
        Err(RuleImportError::UnsupportedFormat(self.id().to_owned()))
    }
}

impl ClientBackend for UriClient {
    fn display_name(&self) -> &'static str {
        "Universal URI List (Base64)"
    }

    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::builder()
            .supported_protocols(vec![EdgeProtocol::Xray, EdgeProtocol::Hysteria2])
            .rules(self.rule_capabilities())
            .supports_preset(false)
            .content_format_label("URI list")
            .build()
    }

    fn user_agent_policy(&self) -> UserAgentPolicy {
        UserAgentPolicy {
            primary_tokens: PRIMARY_UA_TOKENS,
            compatible_tokens: COMPATIBLE_UA_TOKENS,
        }
    }

    fn install_uri(&self, _subscription_url: &str, _device_name: &str) -> Option<String> {
        None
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

        let links = build_share_uris(&nodes, ctx, "hysteria2");

        if links.is_empty() {
            return Err(RenderError::NoCompatibleNodes {
                format: self.id().to_owned(),
                supported_protocols: caps.supported_protocols,
            });
        }

        let plain = links.join("\n");
        let encoded = BASE64.encode(plain.as_bytes());

        Ok(RenderedProfile::builder()
            .format_id(self.id())
            .format_label("URI list")
            .body(encoded)
            .content_type("text/plain; charset=utf-8")
            .headers(vec![
                HttpHeaderEntry {
                    name: "profile-update-interval".to_owned(),
                    value: "6".to_owned(),
                },
                HttpHeaderEntry {
                    name: "profile-title".to_owned(),
                    value: format!("edge-{}", ctx.device_name),
                },
            ])
            .preview_sections(vec![PreviewSection {
                title: "Decoded share URIs".to_owned(),
                language: "text".to_owned(),
                content: plain,
            }])
            .diagnostics(diagnostics)
            .build())
    }
}
