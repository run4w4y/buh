mod rules;
mod schema;

use std::collections::BTreeMap;

use clients_core::{
    ClientBackend, ExportedRules, ImportedRules, RenderContext, RenderError, RenderedFeed,
    RenderedProfile, RuleDialect, RuleImportError, UserAgentPolicy, collect_compatible_nodes,
    sanitize_filename,
};
use domain::{
    ClientCapabilities, ConfigDiagnostic, DevicePreset, DiagnosticSeverity, EdgeProtocol,
    ExprFeature, HttpHeaderEntry, MatcherKind, MatcherOption, NodeConfig, RouteAction, Rule,
    RuleEngine, RuleMatcher, RuleSetSupport, SupportLevel,
};
use rules_opt::CompiledRuleSet;
use serde_json::{Value, json};

use self::rules::{import_singbox_rules, lower_rule_to_json, render_source_rule_set};
use self::schema::{SingBoxDns, SingBoxLog, SingBoxProfile, SingBoxRemoteRuleSet, SingBoxRoute};

pub const OUTBOUND_PERSONAL: &str = "PERSONAL";
const OUTBOUND_AUTO: &str = "AUTO-BEST";

const DEFAULT_FEED_UPDATE_INTERVAL: &str = "1h";

const PRIMARY_UA_TOKENS: &[&str] = &[
    "sing-box", "sfi/", "sfm/", "sfa/", "sfi ", "sfm ", "sfa ", "nekobox", "nekoray", "throne",
];

const COMPATIBLE_UA_TOKENS: &[&str] = &["hiddify", "karing"];

/// Official sing-box / SFI / SFM / SFA / Hiddify / Karing JSON client backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct SingBoxClient;

impl RuleDialect for SingBoxClient {
    fn id(&self) -> &'static str {
        "sing-box"
    }

    fn rule_engine(&self) -> RuleEngine {
        RuleEngine::Ordered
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
            | MatcherKind::RuleSet => SupportLevel::Supported,
        }
    }

    fn option_support(&self, option: MatcherOption) -> SupportLevel {
        match option {
            // `buh` omits `{ "action": "resolve" }` in sing-box `route.rules`, so
            // `ip_cidr` and `rule_set` rules already evaluate without DNS resolution.
            MatcherOption::NoResolve => SupportLevel::Supported,
        }
    }

    fn expr_support(&self, feature: ExprFeature) -> SupportLevel {
        match feature {
            ExprFeature::And | ExprFeature::Or | ExprFeature::Negation | ExprFeature::Wildcard => {
                SupportLevel::Supported
            }
        }
    }

    fn action_support(&self, action: RouteAction, _catchall: bool) -> SupportLevel {
        match action {
            RouteAction::Proxy | RouteAction::Direct | RouteAction::Reject => {
                SupportLevel::Supported
            }
        }
    }

    fn rule_set_support(&self) -> RuleSetSupport {
        RuleSetSupport::Remote
    }

    fn export_rules(
        &self,
        rules: &[Rule],
        _rule_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> ExportedRules {
        let mut out_rules = Vec::new();
        let mut final_outbound = "direct";
        let diagnostics = Vec::new();

        for rule in rules {
            if matches!(rule.matcher, RuleMatcher::Match) {
                final_outbound = match rule.action {
                    RouteAction::Proxy => OUTBOUND_PERSONAL,
                    RouteAction::Direct => "direct",
                    RouteAction::Reject => "block",
                };
                continue;
            }

            if let Some(val) = lower_rule_to_json(rule) {
                out_rules.push(val);
            }
        }

        let content = serde_json::to_string_pretty(&json!({
            "route": {
                "final": final_outbound,
                "rules": out_rules,
            }
        }))
        .unwrap_or_default();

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
        import_singbox_rules(input, default_action)
    }
}

impl ClientBackend for SingBoxClient {
    fn display_name(&self) -> &'static str {
        "sing-box (JSON)"
    }

    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::builder()
            .supported_protocols(vec![EdgeProtocol::Xray, EdgeProtocol::Hysteria2])
            .rules(self.rule_capabilities())
            .supports_preset(true)
            .content_format_label("JSON")
            .install_action_label("Open in sing-box")
            .build()
    }

    fn user_agent_policy(&self) -> UserAgentPolicy {
        UserAgentPolicy {
            primary_tokens: PRIMARY_UA_TOKENS,
            compatible_tokens: COMPATIBLE_UA_TOKENS,
        }
    }

    fn install_uri(&self, subscription_url: &str, device_name: &str) -> Option<String> {
        let encoded_url = urlencoding::encode(subscription_url);
        let profile_name = format!("edge-{device_name}");
        let encoded_name = urlencoding::encode(&profile_name);

        Some(format!(
            "sing-box://import-remote-profile?url={encoded_url}#{encoded_name}"
        ))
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

        let (mut node_outbounds, node_tags) = build_outbounds(&nodes, ctx);

        if node_outbounds.is_empty() {
            return Err(RenderError::NoCompatibleNodes {
                format: self.id().to_owned(),
                supported_protocols: caps.supported_protocols,
            });
        }

        let mut selector_members = node_tags.clone();
        selector_members.push(OUTBOUND_AUTO.to_owned());

        let mut outbounds = vec![
            json!({
                "type": "selector",
                "tag": OUTBOUND_PERSONAL,
                "outbounds": selector_members,
            }),
            json!({
                "type": "urltest",
                "tag": OUTBOUND_AUTO,
                "outbounds": node_tags,
                "url": "https://www.gstatic.com/generate_204",
                "interval": "5m",
                "tolerance": 50,
            }),
        ];
        outbounds.append(&mut node_outbounds);
        outbounds.push(json!({ "type": "direct", "tag": "direct" }));
        outbounds.push(json!({ "type": "block", "tag": "block" }));

        let mut rule_sets = Vec::new();

        for slug in ctx.rule_sets.keys() {
            let url = match ctx.feed_base_url {
                Some(base) => format!("{}/{}.json", base.trim_end_matches('/'), slug),
                None => format!("https://buh.invalid/r/preview/{slug}.json"),
            };

            rule_sets.push(SingBoxRemoteRuleSet {
                kind: "remote",
                tag: slug.clone(),
                format: "source",
                url,
                update_interval: Some(DEFAULT_FEED_UPDATE_INTERVAL),
                download_detour: None,
            });
        }

        let mut route_rules = vec![json!({ "protocol": "dns", "action": "hijack-dns" })];
        let mut final_outbound = "direct";

        for rule in ctx.rules {
            if matches!(rule.matcher, RuleMatcher::Match) {
                final_outbound = match rule.action {
                    RouteAction::Proxy => OUTBOUND_PERSONAL,
                    RouteAction::Direct => "direct",
                    RouteAction::Reject => "block",
                };
                continue;
            }

            match lower_rule_to_json(rule) {
                Some(val) => route_rules.push(val),
                None => diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "unsupported-singbox-rule".to_owned(),
                    message: "skipped rule that could not be lowered to sing-box JSON".to_owned(),
                }),
            }
        }

        let mut inbounds = vec![json!({
            "type": "tun",
            "tag": "tun-in",
            "address": ["172.19.0.1/30", "fdfe:dcba:9876::1/126"],
            "auto_route": true,
            "strict_route": true,
            "stack": match ctx.preset {
                DevicePreset::Desktop => "system",
                DevicePreset::Mobile => "gvisor",
            },
        })];

        if ctx.preset == DevicePreset::Desktop {
            inbounds.push(json!({
                "type": "mixed",
                "tag": "mixed-in",
                "listen": "127.0.0.1",
                "listen_port": 7890,
            }));
        }

        let profile = SingBoxProfile {
            log: SingBoxLog {
                level: "info",
                timestamp: true,
            },
            dns: SingBoxDns {
                servers: vec![
                    json!({
                        "tag": "cloudflare",
                        "type": "https",
                        "server": "1.1.1.1",
                    }),
                    json!({
                        "tag": "local",
                        "type": "local",
                    }),
                ],
                final_server: "cloudflare",
            },
            inbounds,
            outbounds,
            route: SingBoxRoute {
                auto_detect_interface: true,
                final_outbound,
                rule_set: rule_sets,
                rules: route_rules,
            },
        };

        let body = serde_json::to_string_pretty(&profile)
            .map_err(|err| RenderError::Serialize(err.to_string()))?;

        Ok(RenderedProfile::builder()
            .format_id(self.id())
            .format_label("JSON")
            .body(body)
            .content_type("application/json; charset=utf-8")
            .filename(format!("{}.json", sanitize_filename(ctx.device_name)))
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
            .diagnostics(diagnostics)
            .build())
    }

    fn render_feed(&self, feed: &CompiledRuleSet) -> Result<Option<RenderedFeed>, RenderError> {
        let body =
            render_source_rule_set(feed).map_err(|err| RenderError::Serialize(err.to_string()))?;

        Ok(Some(RenderedFeed {
            body,
            content_type: "application/json; charset=utf-8",
            filename: format!("{}.json", sanitize_filename(&feed.slug)),
            etag: None,
        }))
    }
}

fn build_outbounds(nodes: &[&NodeConfig], ctx: &RenderContext<'_>) -> (Vec<Value>, Vec<String>) {
    let mut outbounds = Vec::with_capacity(nodes.len() * 2);
    let mut tags = Vec::with_capacity(nodes.len() * 2);

    for node in nodes {
        let code = node.code.to_ascii_uppercase();

        if let Some(hysteria) = &node.hysteria {
            let tag = format!("HY2-{code}");
            outbounds.push(json!({
                "type": "hysteria2",
                "tag": tag,
                "server": node.address,
                "server_port": hysteria.port,
                "password": format!("{}:{}", ctx.device_name, ctx.hysteria_password),
                "obfs": {
                    "type": "salamander",
                    "password": ctx.hysteria_obfs_password,
                },
                "tls": {
                    "enabled": true,
                    "server_name": hysteria.sni,
                    "alpn": ["h3"],
                },
            }));
            tags.push(tag);
        }

        if let Some(xray) = &node.xray {
            let tag = format!("XRAY-{code}");
            outbounds.push(json!({
                "type": "vless",
                "tag": tag,
                "server": node.address,
                "server_port": xray.port,
                "uuid": ctx.xray_uuid,
                "flow": "xtls-rprx-vision",
                "tls": {
                    "enabled": true,
                    "server_name": xray.sni,
                    "utls": {
                        "enabled": true,
                        "fingerprint": xray.fingerprint,
                    },
                    "reality": {
                        "enabled": true,
                        "public_key": ctx.xray_public_key,
                        "short_id": ctx.xray_short_id,
                    },
                },
            }));
            tags.push(tag);
        }
    }

    (outbounds, tags)
}
