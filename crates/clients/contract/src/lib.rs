//! Shared conformance and two-way rule round-trip contract suite for [`ClientBackend`]s.

use std::collections::{BTreeMap, BTreeSet};

use clients_core::{ClientBackend, RenderContext, RenderError};
use domain::{
    DevicePreset, GeoTag, GeoTagKind, HysteriaEndpoint, MatcherOption, NodeConfig, PortSpec,
    RouteAction, Rule, RuleEngine, RuleMatcher, RuleSetSupport, TransportProtocol, XrayEndpoint,
};
use rules_opt::compact_matchers;

pub fn sample_nodes() -> Vec<NodeConfig> {
    vec![
        NodeConfig::builder()
            .id("edge-de-1")
            .code("de")
            .label("Frankfurt")
            .address("203.0.113.10")
            .xray(XrayEndpoint::builder().sni("www.example.com").build())
            .hysteria(HysteriaEndpoint::builder().sni("hy2.example.com").build())
            .build(),
    ]
}

pub fn sample_rules() -> Vec<Rule> {
    vec![
        Rule::new(
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RouteAction::Proxy,
        ),
        Rule::new(
            RuleMatcher::Domain("chatgpt.com".to_owned()),
            RouteAction::Proxy,
        ),
        Rule::new(
            RuleMatcher::IpCidr {
                cidr: "192.168.0.0/16".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
            RouteAction::Direct,
        ),
        Rule::new(
            RuleMatcher::RuleSet {
                name: "ads".to_owned(),
                options: BTreeSet::new(),
            },
            RouteAction::Reject,
        ),
        Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Network(TransportProtocol::Udp),
                RuleMatcher::DstPort(PortSpec::Single(5353)),
            ]),
            RouteAction::Direct,
        ),
    ]
}

pub fn sample_rule_sets() -> BTreeMap<String, rules_opt::CompiledRuleSet> {
    let mut map = BTreeMap::new();
    map.insert(
        "ads".to_owned(),
        compact_matchers(
            "ads",
            Some(GeoTag {
                kind: GeoTagKind::Geosite,
                tag: "category-ads-all".to_owned(),
            }),
            &[
                RuleMatcher::DomainSuffix("doubleclick.net".to_owned()),
                RuleMatcher::Domain("ads.example.com".to_owned()),
            ],
        ),
    );
    map
}

/// Verifies baseline rendering, strict UA whitelisting, capability metadata,
/// and 2-way rule round-tripping for any [`ClientBackend`].
pub fn assert_client_backend_contract<B: ClientBackend>(backend: &B) {
    let caps = backend.capabilities();
    assert!(!backend.id().is_empty());
    assert!(!backend.display_name().is_empty());
    assert!(!caps.supported_protocols.is_empty());

    // Strict UA whitelist must reject empty and ordinary browser user-agents.
    let ua = backend.user_agent_policy();
    assert!(!ua.matches_any(""));
    assert!(!ua.matches_any("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36"));
    assert!(!ua.matches_any("TelegramBot (like TwitterBot)"));
    assert!(!ua.primary_tokens.is_empty());
    assert!(ua.matches_primary(ua.primary_tokens[0]));
    assert!(ua.matches_any(ua.primary_tokens[0]));

    // Empty enabled nodes must return NoEnabledNodes.
    let rule_sets = sample_rule_sets();
    let rules = sample_rules();
    let empty_ctx = RenderContext::builder()
        .device_name("macbook")
        .preset(DevicePreset::Desktop)
        .rules(&rules)
        .rule_sets(&rule_sets)
        .xray_uuid("11111111-1111-4111-8111-111111111111")
        .hysteria_password("secret-hy2")
        .nodes(&[])
        .xray_public_key("pubkey")
        .xray_short_id("abcd")
        .hysteria_obfs_password("obfs-pw")
        .build();
    assert!(matches!(
        backend.render_profile(&empty_ctx),
        Err(RenderError::NoEnabledNodes)
    ));

    // Valid dual-stack node renders cleanly.
    let nodes = sample_nodes();
    let ctx = RenderContext::builder()
        .device_name("macbook-pro")
        .preset(DevicePreset::Desktop)
        .rules(&rules)
        .rule_sets(&rule_sets)
        .feed_base_url("https://buh.example/r/tok123")
        .xray_uuid("11111111-1111-4111-8111-111111111111")
        .hysteria_password("secret-hy2")
        .nodes(&nodes)
        .xray_public_key("pubkey")
        .xray_short_id("abcd")
        .hysteria_obfs_password("obfs-pw")
        .build();

    let rendered = backend.render_profile(&ctx).expect("render valid profile");
    assert_eq!(rendered.format_id, backend.id());
    assert!(!rendered.body.is_empty());

    // Deep-link consistency with install_action_label.
    let install = backend.install_uri("https://buh.example/p/tok123", "macbook-pro");
    assert_eq!(install.is_some(), caps.install_action_label.is_some());

    // Two-way rule round-trip for dialects that support routing rules.
    if caps.rules.engine != RuleEngine::None {
        let simple_rules = vec![
            Rule::new(
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RouteAction::Proxy,
            ),
            Rule::new(
                RuleMatcher::Domain("chatgpt.com".to_owned()),
                RouteAction::Proxy,
            ),
            Rule::new(
                RuleMatcher::IpCidr {
                    cidr: "192.168.0.0/16".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RouteAction::Direct,
            ),
        ];

        let exported = backend.export_rules(&simple_rules, &rule_sets);
        assert!(!exported.content.is_empty());

        let imported = backend
            .import_rules(&exported.content, RouteAction::Proxy)
            .expect("re-import exported rules");
        assert!(
            imported.rules.iter().any(|r| r.matcher
                == RuleMatcher::DomainSuffix("openai.com".to_owned())
                && r.action == RouteAction::Proxy),
            "backend `{}` failed round-tripping DomainSuffix: {:?}",
            backend.id(),
            imported.rules
        );
        assert!(
            imported.rules.iter().any(|r| r.matcher
                == RuleMatcher::Domain("chatgpt.com".to_owned())
                && r.action == RouteAction::Proxy),
            "backend `{}` failed round-tripping Domain: {:?}",
            backend.id(),
            imported.rules
        );
        assert!(
            imported.rules.iter().any(|r| matches!(
                r.matcher,
                RuleMatcher::IpCidr { cidr, .. } if cidr == "192.168.0.0/16".parse().unwrap()
            ) && r.action == RouteAction::Direct),
            "backend `{}` failed round-tripping IpCidr: {:?}",
            backend.id(),
            imported.rules
        );
    }

    if matches!(caps.rules.rule_sets, RuleSetSupport::Remote) {
        let feed = backend
            .render_feed(&rule_sets["ads"])
            .expect("render feed")
            .expect("remote-feed backend must render feed");
        assert!(!feed.body.is_empty());
    }
}

#[cfg(test)]
mod test {
    use clients_core::ClientCatalog;
    use clients_happ::HappClient;
    use clients_mihomo::MihomoClient;
    use clients_singbox::SingBoxClient;
    use clients_uri::UriClient;

    use super::assert_client_backend_contract;

    #[test]
    fn all_builtin_clients_satisfy_contract_and_catalog_resolves_formats() {
        assert_client_backend_contract(&MihomoClient);
        assert_client_backend_contract(&SingBoxClient);
        assert_client_backend_contract(&HappClient);
        assert_client_backend_contract(&UriClient);

        let catalog = ClientCatalog::new(&[&MihomoClient, &SingBoxClient, &HappClient, &UriClient]);
        assert_eq!(catalog.formats().len(), 4);

        // Multi-format client (`Hiddify`) respects device's configured default!
        assert_eq!(
            catalog.resolve_format(None, "sing-box", "Hiddify/2.0"),
            Some("sing-box")
        );
        assert_eq!(
            catalog.resolve_format(None, "mihomo", "Hiddify/2.0"),
            Some("mihomo")
        );

        // Primary UA detection works across all four targets.
        assert_eq!(
            catalog.resolve_format(None, "mihomo", "Happ/3.1/ios/abc"),
            Some("happ")
        );
        assert_eq!(
            catalog.resolve_format(None, "happ", "SFI/1.11.0"),
            Some("sing-box")
        );
        assert_eq!(
            catalog.resolve_format(None, "mihomo", "v2RayTun/3.2"),
            Some("uri")
        );

        // Browsers and unknown UAs are strictly rejected even with explicit ?format=.
        assert_eq!(
            catalog.resolve_format(Some("happ"), "happ", "Mozilla/5.0"),
            None
        );
    }
}
