use std::collections::BTreeSet;

use garde::Validate;

use crate::{
    BundleItem, DevicePreset, DeviceSpec, DeviceView, DomainError, FeedFormat, GeoTag, GeoTagKind,
    HysteriaEndpoint, ImportTarget, MatcherOption, NodeConfig, NodeOverride, PortParseError,
    PortSpec, RouteAction, Rule, RuleBundle, RuleMatcher, RuleSetItem, RuleSetSource, RuleSetSpec,
    RuleSetStatus, RuleSetView, UseDecl, XrayEndpoint, XrayOverride,
    validate::{validate_node, validate_rule},
};

#[test]
fn port_spec_parses_single_and_ranges_and_rejects_invalid() {
    assert_eq!("443".parse::<PortSpec>().unwrap(), PortSpec::Single(443));
    assert_eq!(
        "8000-8080".parse::<PortSpec>().unwrap(),
        PortSpec::Range {
            start: 8000,
            end: 8080,
        }
    );
    assert_eq!("0".parse::<PortSpec>(), Err(PortParseError::Zero));
    assert_eq!(
        "70000".parse::<PortSpec>(),
        Err(PortParseError::OutOfRange("70000".to_owned()))
    );
    assert_eq!(
        "9000-8000".parse::<PortSpec>(),
        Err(PortParseError::ReversedRange {
            start: 9000,
            end: 8000,
        })
    );
    assert!("abc".parse::<PortSpec>().is_err());
}

#[test]
fn validates_bundle_items_and_rejects_invalid_regex() {
    let valid = RuleBundle::builder()
        .slug("ru-direct")
        .name("Russia Direct")
        .items(vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("metacubex-geoip-ru".to_owned()),
                alias: Some("ru".to_owned()),
            }),
            BundleItem::Include {
                name: "direct-lan".to_owned(),
            },
            BundleItem::Rule(Rule::new(
                RuleMatcher::RuleSet {
                    name: "ru".to_owned(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RouteAction::Direct,
            )),
        ])
        .build();

    assert_eq!(valid.validate().map_err(DomainError::from), Ok(()));

    let bad_bundle = RuleBundle::builder()
        .slug("bad-regex")
        .name("Bad Regex")
        .items(vec![BundleItem::Rule(Rule::new(
            RuleMatcher::DomainRegex("[unclosed".to_owned()),
            RouteAction::Proxy,
        ))])
        .build();

    let err = DomainError::from(bad_bundle.validate().unwrap_err());
    match err {
        DomainError::Validation(fields) => {
            assert!(fields.has_field("items"));
            assert!(fields.to_string().contains("[unclosed"));
        }
        other => panic!("expected validation error, got {other:?}"),
    }
}

#[test]
fn validates_authored_and_synced_rule_sets() {
    let authored = RuleSetSpec::builder()
        .slug("ai-sites")
        .name("AI Sites")
        .source(RuleSetSource::Authored {
            items: vec![
                RuleSetItem::Matcher(RuleMatcher::DomainSuffix("openai.com".to_owned())),
                RuleSetItem::Matcher(RuleMatcher::RuleSet {
                    name: "anthropic".to_owned(),
                    options: BTreeSet::new(),
                }),
            ],
        })
        .build();

    assert_eq!(authored.validate().map_err(DomainError::from), Ok(()));

    let bad_authored = RuleSetSpec::builder()
        .slug("bad-set")
        .name("Bad Set")
        .source(RuleSetSource::Authored {
            items: vec![RuleSetItem::Matcher(RuleMatcher::Match)],
        })
        .build();

    let err = DomainError::from(bad_authored.validate().unwrap_err());
    match err {
        DomainError::Validation(fields) => {
            assert!(fields.has_field("source.items"));
        }
        other => panic!("expected validation error, got {other:?}"),
    }

    let synced = RuleSetSpec::builder()
        .slug("ads")
        .name("Ads")
        .source(RuleSetSource::Synced {
            url: "https://example.com/ads.list".to_owned(),
            format: FeedFormat::PlainList,
            refresh_interval_secs: 86_400,
            geo_alias: Some(GeoTag {
                kind: GeoTagKind::Geosite,
                tag: "category-ads-all".to_owned(),
            }),
        })
        .build();

    assert_eq!(synced.validate().map_err(DomainError::from), Ok(()));

    let bad_url = RuleSetSpec::builder()
        .slug("bad-url")
        .name("Bad URL")
        .source(RuleSetSource::Synced {
            url: "ftp://example.com/ads.list".to_owned(),
            format: FeedFormat::Auto,
            refresh_interval_secs: 3600,
            geo_alias: None,
        })
        .build();

    let err = DomainError::from(bad_url.validate().unwrap_err());
    match err {
        DomainError::Validation(fields) => {
            assert!(fields.has_field("source.url"));
        }
        other => panic!("expected validation error, got {other:?}"),
    }
}

#[test]
fn node_validation_allows_single_protocol_and_rejects_none() {
    let xray_only = NodeConfig::builder()
        .id("edge-de-1")
        .code("de")
        .label("Frankfurt")
        .address("203.0.113.10")
        .xray(XrayEndpoint::builder().sni("www.example.com").build())
        .build();
    assert!(validate_node(&xray_only).is_ok());

    let hy2_only = NodeConfig::builder()
        .id("edge-nl-1")
        .code("nl")
        .label("Amsterdam")
        .address("203.0.113.11")
        .hysteria(HysteriaEndpoint::builder().sni("sync.example.com").build())
        .build();
    assert!(validate_node(&hy2_only).is_ok());

    let no_protocols = NodeConfig::builder()
        .id("edge-empty")
        .code("xx")
        .label("Empty")
        .address("203.0.113.12")
        .build();
    match validate_node(&no_protocols).unwrap_err() {
        DomainError::Validation(fields) => {
            assert!(fields.fields.is_empty());
            assert!(
                fields
                    .root
                    .iter()
                    .any(|m| m.contains("at least one protocol"))
            );
        }
        other => panic!("expected validation error, got {other:?}"),
    }

    let multi_invalid = NodeConfig::builder()
        .id("bad id!")
        .code("")
        .label("Broken")
        .address("")
        .xray(XrayEndpoint::builder().port(0).sni("").build())
        .build();
    match validate_node(&multi_invalid).unwrap_err() {
        DomainError::Validation(fields) => {
            assert!(fields.has_field("id"));
            assert!(fields.has_field("code"));
            assert!(fields.has_field("address"));
            assert!(fields.has_field("xray.port"));
            assert!(fields.has_field("xray.sni"));
        }
        other => panic!("expected validation error, got {other:?}"),
    }

    let ov = NodeOverride::builder()
        .node_id("edge-de-1")
        .label("Frankfurt Custom")
        .xray(XrayOverride::builder().port(8443).build())
        .build();
    assert!(ov.validate().is_ok());

    let merged = ov.apply_to(&xray_only);
    assert_eq!(merged.label, "Frankfurt Custom");
    assert_eq!(merged.xray.as_ref().unwrap().port, 8443);
    assert_eq!(merged.xray.as_ref().unwrap().sni, "www.example.com");
}

#[test]
fn legacy_windows_desktop_preset_deserializes_as_desktop() {
    let legacy: DevicePreset = serde_json::from_str(r#""windows-desktop""#).unwrap();
    assert_eq!(legacy, DevicePreset::Desktop);
}

#[test]
fn catch_all_matcher_is_valid_at_top_level_and_rejected_inside_combinators() {
    let top_level = Rule::new(RuleMatcher::Match, RouteAction::Proxy);
    assert_eq!(validate_rule(&top_level), Ok(()));

    let negated = Rule::new(
        RuleMatcher::Not(Box::new(RuleMatcher::Match)),
        RouteAction::Proxy,
    );
    assert_eq!(
        validate_rule(&negated),
        Err(DomainError::NestedCatchAllMatcher)
    );

    let combined = Rule::new(
        RuleMatcher::All(vec![
            RuleMatcher::Domain("example.com".to_owned()),
            RuleMatcher::Match,
        ]),
        RouteAction::Direct,
    );
    assert_eq!(
        validate_rule(&combined),
        Err(DomainError::NestedCatchAllMatcher)
    );
}

#[test]
fn cbor_and_json_round_trip_internally_tagged_and_flattened_cidr_types() {
    let v4_cidr = "192.168.0.0/16".parse().expect("valid v4 cidr");
    let v6_cidr = "::1/128".parse().expect("valid v6 cidr");

    let bundle = RuleBundle::builder()
        .slug("lan")
        .name("LAN")
        .items(vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("ads".to_owned()),
                alias: None,
            }),
            BundleItem::Include {
                name: "base".to_owned(),
            },
            BundleItem::Rule(Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::IpCidr {
                        cidr: v4_cidr,
                        options: BTreeSet::from([MatcherOption::NoResolve]),
                    },
                    RuleMatcher::Not(Box::new(RuleMatcher::SrcIpCidr(v6_cidr))),
                ]),
                RouteAction::Direct,
            )),
        ])
        .build();

    let rule_set = RuleSetView::builder()
        .spec(
            RuleSetSpec::builder()
                .slug("cidrs")
                .name("CIDRs")
                .source(RuleSetSource::Authored {
                    items: vec![
                        RuleSetItem::Matcher(RuleMatcher::IpCidr {
                            cidr: v4_cidr,
                            options: BTreeSet::new(),
                        }),
                        RuleSetItem::Matcher(RuleMatcher::SrcIpCidr(v6_cidr)),
                    ],
                })
                .build(),
        )
        .status(RuleSetStatus::default())
        .build();

    let device = DeviceView::builder()
        .id("dev-1")
        .spec(
            DeviceSpec::builder()
                .name("laptop")
                .rules(vec![BundleItem::Rule(Rule::new(
                    RuleMatcher::IpCidr {
                        cidr: v6_cidr,
                        options: BTreeSet::from([MatcherOption::NoResolve]),
                    },
                    RouteAction::Reject,
                ))])
                .build(),
        )
        .created_at("2026-01-01T00:00:00Z")
        .updated_at("2026-01-01T00:00:00Z")
        .subscription_url("https://buh.example/p/tok")
        .build();

    let payload = (bundle, rule_set, device);

    // CBOR (non-human-readable, used by Dioxus SSR hydration)
    let mut cbor_bytes = Vec::new();
    ciborium::into_writer(&payload, &mut cbor_bytes).expect("cbor serialize");
    let from_cbor: (RuleBundle, RuleSetView, DeviceView) =
        ciborium::from_reader(cbor_bytes.as_slice()).expect("cbor deserialize");
    assert_eq!(from_cbor, payload);

    // JSON (human-readable, used by REST API and Consul store)
    let json = serde_json::to_string(&payload).expect("json serialize");
    assert!(json.contains("\"192.168.0.0/16\""));
    assert!(json.contains("\"::1/128\""));
    let from_json: (RuleBundle, RuleSetView, DeviceView) =
        serde_json::from_str(&json).expect("json deserialize");
    assert_eq!(from_json, payload);
}

#[test]
fn rule_capabilities_distinguishes_ignored_options_from_skipped_rules() {
    use crate::{
        ActionCapabilities, CapabilityEffect, ExprFeature, FeatureSupport, MatcherKind,
        RuleCapabilities, RuleEngine, RuleSetSupport, SupportLevel,
    };

    let caps = RuleCapabilities::builder()
        .engine(RuleEngine::Bucketed)
        .matchers(vec![
            FeatureSupport::new(MatcherKind::IpCidr, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DstPort, SupportLevel::Unsupported),
        ])
        .options(vec![FeatureSupport::new(
            MatcherOption::NoResolve,
            SupportLevel::Ignored,
        )])
        .expressions(vec![
            FeatureSupport::new(ExprFeature::And, SupportLevel::Unsupported),
            FeatureSupport::new(ExprFeature::Wildcard, SupportLevel::Supported),
        ])
        .actions(
            ActionCapabilities::builder()
                .rules(vec![
                    FeatureSupport::new(RouteAction::Proxy, SupportLevel::Supported),
                    FeatureSupport::new(RouteAction::Direct, SupportLevel::Supported),
                    FeatureSupport::new(RouteAction::Reject, SupportLevel::Supported),
                ])
                .catchall(vec![
                    FeatureSupport::new(RouteAction::Proxy, SupportLevel::Supported),
                    FeatureSupport::new(RouteAction::Direct, SupportLevel::Supported),
                    FeatureSupport::new(RouteAction::Reject, SupportLevel::Unsupported),
                ])
                .build(),
        )
        .rule_sets(RuleSetSupport::Inline {
            max_entries: Some(500),
            supports_geo_alias: true,
        })
        .build();

    // Ignored option warns without skipping the rule.
    let ignored_rule = Rule::new(
        RuleMatcher::IpCidr {
            cidr: "10.0.0.0/8".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        },
        RouteAction::Direct,
    );
    let ignored_res = caps.diagnose_rule(&ignored_rule);
    assert!(!ignored_res.skipped);
    assert_eq!(ignored_res.diagnostics.len(), 1);
    assert_eq!(
        ignored_res.diagnostics[0].effect,
        CapabilityEffect::IgnoreModifier
    );

    // Unsupported catch-all action skips the rule.
    let catchall_reject = Rule::new(RuleMatcher::Match, RouteAction::Reject);
    let reject_res = caps.diagnose_rule(&catchall_reject);
    assert!(reject_res.skipped);
    assert_eq!(
        reject_res.diagnostics[0].code,
        "unsupported-catchall-action"
    );

    // Unsupported matcher skips the rule.
    let port_rule = Rule::new(
        RuleMatcher::DstPort(PortSpec::Single(443)),
        RouteAction::Proxy,
    );
    let port_res = caps.diagnose_rule(&port_rule);
    assert!(port_res.skipped);
    assert_eq!(port_res.diagnostics[0].code, "unsupported-matcher");
}

#[test]
fn device_summary_counts_includes_rules_and_resolves_aliases() {
    let spec = DeviceSpec::builder()
        .name("work-laptop")
        .preset(DevicePreset::Desktop)
        .client_format("mihomo")
        .node_ids(vec!["de-1".to_owned()])
        .note("Primary")
        .rules(vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("metacubex-ads".to_owned()),
                alias: Some("ads".to_owned()),
            }),
            BundleItem::Include {
                name: "ai-dev".to_owned(),
            },
            BundleItem::Rule(Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::RuleSet {
                        name: "ads".to_owned(),
                        options: BTreeSet::new(),
                    },
                    RuleMatcher::Not(Box::new(RuleMatcher::RuleSet {
                        name: "direct-lan".to_owned(),
                        options: BTreeSet::new(),
                    })),
                ]),
                RouteAction::Reject,
            )),
        ])
        .build();

    let summary = crate::DeviceSummary::from_spec_parts(
        "dev-1".to_owned(),
        &spec,
        "2026-01-01T00:00:00Z".to_owned(),
        "2026-01-02T00:00:00Z".to_owned(),
        Some("2026-01-03T00:00:00Z".to_owned()),
        Some("mihomo/1.19".to_owned()),
    );

    assert_eq!(summary.include_count, 1);
    assert_eq!(summary.rule_count, 1);
    assert_eq!(
        summary.included_refs,
        vec![
            "metacubex-ads".to_owned(),
            "ai-dev".to_owned(),
            "direct-lan".to_owned(),
        ]
    );
}
