mod rules;
mod schema;

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clients_core::{
    ClientBackend, ExportedRules, ImportedRules, RenderContext, RenderError, RenderedFeed,
    RenderedProfile, RuleDialect, RuleImportError, UserAgentPolicy, collect_compatible_nodes,
    sanitize_filename,
};
use domain::{
    ClientCapabilities, ConfigDiagnostic, DiagnosticSeverity, EdgeProtocol, ExprFeature,
    HttpHeaderEntry, MatcherKind, MatcherOption, NodeConfig, RouteAction, Rule, RuleEngine,
    RuleMatcher, RuleSetSupport, SupportLevel,
};
use rules_opt::CompiledRuleSet;

use self::rules::{import_mihomo_rules, lower_rule, render_feed_text};
use self::schema::{
    MihomoDns, MihomoProfile, MihomoProxy, MihomoProxyGroup, MihomoRuleProvider, MihomoTun,
    RealityOpts,
};

pub const PROXY_GROUP_PERSONAL: &str = "PERSONAL";
const PROXY_GROUP_AUTO: &str = "AUTO-BEST";
const DEFAULT_FEED_INTERVAL_SECS: u64 = 3_600;

const PRIMARY_UA_TOKENS: &[&str] = &[
    "clash-verge",
    "clash.meta",
    "clashmeta",
    "mihomo",
    "flclash",
    "stash",
    "clash/",
    "clash ",
    "clashforwindows",
    "clashnyanpasu",
];

const COMPATIBLE_UA_TOKENS: &[&str] = &["hiddify", "nekobox", "karing"];

/// Mihomo / Clash Meta YAML client backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct MihomoClient;

impl RuleDialect for MihomoClient {
    fn id(&self) -> &'static str {
        "mihomo"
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
        let mut lines = Vec::with_capacity(rules.len());
        let mut diagnostics = Vec::new();

        for rule in rules {
            match lower_rule(rule) {
                Ok(line) => lines.push(line),
                Err(err) => diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "unsupported-mihomo-rule".to_owned(),
                    message: err.to_string(),
                }),
            }
        }

        let content = serde_yaml_ng::to_string(&serde_yaml_ng::Mapping::from_iter([(
            serde_yaml_ng::Value::String("rules".to_owned()),
            serde_yaml_ng::Value::Sequence(
                lines
                    .into_iter()
                    .map(serde_yaml_ng::Value::String)
                    .collect(),
            ),
        )]))
        .unwrap_or_default();

        ExportedRules {
            content,
            content_type: "text/yaml; charset=utf-8",
            diagnostics,
        }
    }

    fn import_rules(
        &self,
        input: &str,
        default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError> {
        import_mihomo_rules(input, default_action)
    }
}

impl ClientBackend for MihomoClient {
    fn display_name(&self) -> &'static str {
        "Mihomo / Clash Meta (YAML)"
    }

    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::builder()
            .supported_protocols(vec![EdgeProtocol::Xray, EdgeProtocol::Hysteria2])
            .rules(self.rule_capabilities())
            .supports_preset(true)
            .content_format_label("YAML")
            .install_action_label("Open in Clash client")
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
            "clash://install-config?url={encoded_url}&name={encoded_name}"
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

        let (proxies, proxy_names) = build_proxies(&nodes, ctx);

        if proxies.is_empty() {
            return Err(RenderError::NoCompatibleNodes {
                format: self.id().to_owned(),
                supported_protocols: caps.supported_protocols,
            });
        }

        let mut select_proxies = proxy_names.clone();
        select_proxies.push(PROXY_GROUP_AUTO.to_owned());

        let proxy_groups = vec![
            MihomoProxyGroup::Select {
                name: PROXY_GROUP_PERSONAL,
                proxies: select_proxies,
            },
            MihomoProxyGroup::UrlTest {
                name: PROXY_GROUP_AUTO,
                proxies: proxy_names,
                url: "https://www.gstatic.com/generate_204",
                interval: 300,
                tolerance: 50,
            },
        ];

        let mut providers = BTreeMap::new();

        for (slug, compiled) in ctx.rule_sets {
            let (behavior, _) = render_feed_text(compiled);
            let url = match ctx.feed_base_url {
                Some(base) => format!("{}/{}.txt", base.trim_end_matches('/'), slug),
                None => format!("https://buh.invalid/r/preview/{slug}.txt"),
            };

            providers.insert(
                slug.clone(),
                MihomoRuleProvider {
                    kind: "http",
                    behavior,
                    format: "text",
                    path: format!("./rulesets/{}.txt", sanitize_filename(slug)),
                    url,
                    interval: DEFAULT_FEED_INTERVAL_SECS,
                    proxy: None,
                },
            );
        }

        let mut lowered_rules = Vec::with_capacity(ctx.rules.len() + 1);
        let mut has_explicit_match = false;

        for rule in ctx.rules {
            if matches!(rule.matcher, RuleMatcher::Match) {
                has_explicit_match = true;
            }

            match lower_rule(rule) {
                Ok(line) => lowered_rules.push(line),
                Err(err) => diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "unsupported-mihomo-rule".to_owned(),
                    message: err.to_string(),
                }),
            }
        }

        if !has_explicit_match {
            lowered_rules.push("MATCH,DIRECT".to_owned());
        }

        let profile = MihomoProfile {
            mixed_port: 7890,
            allow_lan: false,
            mode: "rule",
            log_level: "info",
            ipv6: true,
            unified_delay: true,
            tcp_concurrent: true,
            find_process_mode: match ctx.preset {
                domain::DevicePreset::Mobile => "off",
                domain::DevicePreset::Desktop => "strict",
            },
            dns: MihomoDns::for_preset(ctx.preset),
            tun: MihomoTun::for_preset(ctx.preset),
            proxies,
            proxy_groups,
            rule_providers: (!providers.is_empty()).then_some(providers),
            rules: lowered_rules,
        };

        let body = serde_yaml_ng::to_string(&profile)
            .map_err(|err| RenderError::Serialize(err.to_string()))?;

        let profile_title = format!("edge-{}", ctx.device_name);
        let encoded_title = format!("base64:{}", BASE64.encode(profile_title.as_bytes()));

        Ok(RenderedProfile::builder()
            .format_id(self.id())
            .format_label("YAML")
            .body(body)
            .content_type("text/yaml; charset=utf-8")
            .filename(format!("{}.yaml", sanitize_filename(ctx.device_name)))
            .headers(vec![
                HttpHeaderEntry {
                    name: "profile-update-interval".to_owned(),
                    value: "6".to_owned(),
                },
                HttpHeaderEntry {
                    name: "profile-title".to_owned(),
                    value: encoded_title,
                },
            ])
            .diagnostics(diagnostics)
            .build())
    }

    fn render_feed(&self, feed: &CompiledRuleSet) -> Result<Option<RenderedFeed>, RenderError> {
        let (_, body) = render_feed_text(feed);

        Ok(Some(RenderedFeed {
            body,
            content_type: "text/plain; charset=utf-8",
            filename: format!("{}.txt", sanitize_filename(&feed.slug)),
            etag: None,
        }))
    }
}

fn build_proxies(
    nodes: &[&NodeConfig],
    ctx: &RenderContext<'_>,
) -> (Vec<MihomoProxy>, Vec<String>) {
    let mut proxies = Vec::with_capacity(nodes.len() * 2);
    let mut names = Vec::with_capacity(nodes.len() * 2);

    for node in nodes {
        let code = node.code.to_ascii_uppercase();

        if let Some(hysteria) = &node.hysteria {
            let hy2_name = format!("HY2-{code}");

            proxies.push(MihomoProxy::Hysteria2 {
                name: hy2_name.clone(),
                server: node.address.clone(),
                port: hysteria.port,
                password: format!("{}:{}", ctx.device_name, ctx.hysteria_password),
                sni: hysteria.sni.clone(),
                obfs: "salamander",
                obfs_password: ctx.hysteria_obfs_password.to_owned(),
                alpn: vec!["h3"],
                skip_cert_verify: false,
            });
            names.push(hy2_name);
        }

        if let Some(xray) = &node.xray {
            let xray_name = format!("XRAY-{code}");

            proxies.push(MihomoProxy::Vless {
                name: xray_name.clone(),
                server: node.address.clone(),
                port: xray.port,
                uuid: ctx.xray_uuid.to_owned(),
                network: "tcp",
                tls: true,
                udp: true,
                flow: "xtls-rprx-vision",
                servername: xray.sni.clone(),
                client_fingerprint: xray.fingerprint.clone(),
                reality_opts: RealityOpts {
                    public_key: ctx.xray_public_key.to_owned(),
                    short_id: ctx.xray_short_id.to_owned(),
                    support_x25519mlkem768: true,
                },
            });
            names.push(xray_name);
        }
    }

    (proxies, names)
}
