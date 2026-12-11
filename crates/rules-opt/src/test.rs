use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use domain::{
    ActionCapabilities, BucketRouteOrder, BundleItem, CompileBuckets, ContextSimplify,
    DiagnosticSeverity, DomainStrategyHint, ExpandIntraDimension, ExpandRuleSetsInCombinators,
    ExprFeature, FeatureSupport, ImportTarget, InvertTailNegation, LoweringPlan, MatcherKind,
    MatcherOption, PortSpec, RouteAction, Rule, RuleCapabilities, RuleEngine, RuleMatcher,
    RuleSetItem, RuleSetSupport, SplitDisjunctions, SupportLevel, TransportProtocol, UseDecl,
};

use crate::{
    CanonicalId, CompiledRuleSet, EmptyResolver, IrRule, PassContext, PassRegistry, PolicyIr,
    ResolveError, ResolvedBundle, ResolvedRuleSet, RuleResolver, compact_matchers,
    compile_authored_rule_set, compile_policy,
};

#[derive(Default)]
struct MapResolver {
    bundles: HashMap<String, Vec<BundleItem>>,
    compiled_sets: HashMap<String, CompiledRuleSet>,
    authored_sets: HashMap<String, Vec<RuleSetItem>>,
}

impl RuleResolver for MapResolver {
    fn resolve_bundle<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError> {
        let ImportTarget::Slug(slug) = target else {
            return Err(ResolveError::UnsupportedPath(
                target.display_name().to_owned(),
            ));
        };

        if let Some(items) = self.bundles.get(slug) {
            return Ok(ResolvedBundle::Loaded {
                id: CanonicalId(format!("bundle:{slug}")),
                items: Cow::Borrowed(items),
            });
        }

        if self.compiled_sets.contains_key(slug) || self.authored_sets.contains_key(slug) {
            return Ok(ResolvedBundle::WrongKindRuleSet {
                id: CanonicalId(format!("set:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }

    fn resolve_rule_set<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError> {
        let ImportTarget::Slug(slug) = target else {
            return Err(ResolveError::UnsupportedPath(
                target.display_name().to_owned(),
            ));
        };

        if let Some(set) = self.compiled_sets.get(slug) {
            return Ok(ResolvedRuleSet::Loaded {
                id: CanonicalId(format!("set:{slug}")),
                set: Cow::Borrowed(set),
            });
        }

        if let Some(items) = self.authored_sets.get(slug) {
            return Ok(ResolvedRuleSet::Authored {
                id: CanonicalId(format!("set:{slug}")),
                items: Cow::Borrowed(items),
            });
        }

        if self.bundles.contains_key(slug) {
            return Ok(ResolvedRuleSet::WrongKindBundle {
                id: CanonicalId(format!("bundle:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }
}

#[test]
fn stage1_compacts_domains_cidrs_and_port_ranges() {
    let raw = vec![
        RuleMatcher::DomainSuffix("openai.com".to_owned()),
        RuleMatcher::DomainSuffix("api.openai.com".to_owned()),
        RuleMatcher::Domain("chat.openai.com".to_owned()),
        RuleMatcher::Domain("notopenai.com".to_owned()),
        RuleMatcher::IpCidr {
            cidr: "10.0.0.0/24".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        },
        RuleMatcher::IpCidr {
            cidr: "10.0.1.0/24".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        },
        RuleMatcher::IpCidr {
            cidr: "10.0.0.128/25".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        },
        RuleMatcher::DstPort(PortSpec::Single(80)),
        RuleMatcher::DstPort(PortSpec::Single(81)),
        RuleMatcher::DstPort(PortSpec::Range { start: 82, end: 85 }),
    ];

    let compiled = compact_matchers("test", None, &raw);
    assert_eq!(compiled.raw_count, 10);
    assert_eq!(compiled.domain_count, 2);
    assert_eq!(compiled.ip_cidr_count, 1);
    assert_eq!(
        compiled.matchers,
        vec![
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RuleMatcher::Domain("notopenai.com".to_owned()),
            RuleMatcher::IpCidr {
                cidr: "10.0.0.0/23".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
            RuleMatcher::DstPort(PortSpec::Range { start: 80, end: 85 }),
        ]
    );
}

#[test]
fn bdd_eliminates_contradictions_domain_subsumption_and_multi_rule_shadowing() {
    let items = vec![
        // Contradiction: tcp && udp is unsatisfiable
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Network(TransportProtocol::Tcp),
                RuleMatcher::Network(TransportProtocol::Udp),
            ]),
            RouteAction::Reject,
        )),
        // Domain suffix covers subsequent exact subdomain
        BundleItem::Rule(Rule::new(
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RouteAction::Proxy,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::Domain("api.openai.com".to_owned()),
            RouteAction::Direct,
        )),
        // Multi-rule exhaustiveness: tcp + udp covers all traffic, so later port rule is dead
        BundleItem::Rule(Rule::new(
            RuleMatcher::Network(TransportProtocol::Tcp),
            RouteAction::Proxy,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::Network(TransportProtocol::Udp),
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::DstPort(PortSpec::Single(443)),
            RouteAction::Reject,
        )),
    ];

    let compiled = compile_policy(None, &items, &EmptyResolver, None);
    assert_eq!(compiled.eliminated_rules, 3);
    assert_eq!(compiled.rules.len(), 3);
    assert!(compiled.diagnostics.iter().any(|d| d.code == "dead-rule"));
    assert!(
        compiled
            .diagnostics
            .iter()
            .filter(|d| d.code == "shadowed-rule")
            .count()
            == 2
    );
}

#[test]
fn respects_no_resolve_monotonicity_for_cidr_shadowing() {
    // `ip-cidr:10.0.0.0/8,no-resolve` does NOT shadow `ip-cidr:10.1.0.0/16` (which resolves domains),
    // whereas `ip-cidr:10.0.0.0/8` DOES shadow `ip-cidr:10.1.0.0/16,no-resolve`.
    let non_shadowed = vec![
        BundleItem::Rule(Rule::new(
            RuleMatcher::IpCidr {
                cidr: "10.0.0.0/8".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::IpCidr {
                cidr: "10.1.0.0/16".parse().unwrap(),
                options: BTreeSet::new(),
            },
            RouteAction::Proxy,
        )),
    ];

    let compiled_a = compile_policy(None, &non_shadowed, &EmptyResolver, None);
    assert_eq!(compiled_a.rules.len(), 2);
    assert_eq!(compiled_a.eliminated_rules, 0);

    let shadowed = vec![
        BundleItem::Rule(Rule::new(
            RuleMatcher::IpCidr {
                cidr: "10.0.0.0/8".parse().unwrap(),
                options: BTreeSet::new(),
            },
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::IpCidr {
                cidr: "10.1.0.0/16".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
            RouteAction::Proxy,
        )),
    ];

    let compiled_b = compile_policy(None, &shadowed, &EmptyResolver, None);
    assert_eq!(compiled_b.rules.len(), 1);
    assert_eq!(compiled_b.eliminated_rules, 1);
}

#[test]
fn resolves_use_aliases_nested_bundles_and_catches_cycles_and_wrong_kinds() {
    let mut resolver = MapResolver::default();
    resolver.compiled_sets.insert(
        "metacubex-ads".to_owned(),
        compact_matchers(
            "metacubex-ads",
            None,
            &[RuleMatcher::DomainSuffix("doubleclick.net".to_owned())],
        ),
    );
    resolver.bundles.insert(
        "cycle-a".to_owned(),
        vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("cycle-b".to_owned()),
                alias: None,
            }),
            BundleItem::Include {
                name: "cycle-b".to_owned(),
            },
        ],
    );
    resolver.bundles.insert(
        "cycle-b".to_owned(),
        vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("cycle-a".to_owned()),
                alias: None,
            }),
            BundleItem::Include {
                name: "cycle-a".to_owned(),
            },
        ],
    );

    let items = vec![
        BundleItem::Use(UseDecl {
            target: ImportTarget::Slug("metacubex-ads".to_owned()),
            alias: Some("ads".to_owned()),
        }),
        BundleItem::Use(UseDecl {
            target: ImportTarget::Slug("cycle-a".to_owned()),
            alias: None,
        }),
        BundleItem::Rule(Rule::new(
            RuleMatcher::RuleSet {
                name: "ads".to_owned(),
                options: BTreeSet::new(),
            },
            RouteAction::Reject,
        )),
        // Wrong kind: using a rule-set as a standalone bundle include
        BundleItem::Include {
            name: "ads".to_owned(),
        },
        // Cycle
        BundleItem::Include {
            name: "cycle-a".to_owned(),
        },
    ];

    let compiled = compile_policy(None, &items, &resolver, None);
    assert_eq!(compiled.rules.len(), 1);
    assert!(compiled.referenced_sets.contains_key("metacubex-ads"));
    assert_eq!(
        compiled.rules[0].matcher,
        RuleMatcher::RuleSet {
            name: "metacubex-ads".to_owned(),
            options: BTreeSet::new(),
        }
    );
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "wrong-module-kind")
    );
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "cyclic-bundle")
    );
}

#[test]
fn prunes_unsupported_matchers_keeps_ignored_options_and_detects_cycles() {
    let happ_caps = RuleCapabilities::builder()
        .engine(RuleEngine::Bucketed)
        .matchers(vec![
            FeatureSupport::new(MatcherKind::Domain, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DomainSuffix, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DomainRegex, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::IpCidr, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::RuleSet, SupportLevel::Supported),
        ])
        .options(vec![FeatureSupport::new(
            MatcherOption::NoResolve,
            SupportLevel::Ignored,
        )])
        .expressions(vec![
            FeatureSupport::new(ExprFeature::And, SupportLevel::Unsupported),
            FeatureSupport::new(ExprFeature::Or, SupportLevel::Unsupported),
            FeatureSupport::new(ExprFeature::Negation, SupportLevel::Unsupported),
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
            max_entries: Some(2),
            supports_geo_alias: true,
        })
        .build();

    let items = vec![
        BundleItem::Rule(Rule::new(
            RuleMatcher::IpCidr {
                cidr: "10.0.0.0/8".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::ProcessName("curl".to_owned()),
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(RuleMatcher::Match, RouteAction::Reject)),
    ];

    let compiled = compile_policy(None, &items, &EmptyResolver, Some(&happ_caps));
    assert_eq!(compiled.rules.len(), 1);
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "ignored-option")
    );
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "unsupported-matcher")
    );
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "unsupported-catchall-action")
    );

    let mut resolver = MapResolver::default();
    resolver.authored_sets.insert(
        "set-a".to_owned(),
        vec![
            RuleSetItem::Use(UseDecl {
                target: ImportTarget::Slug("set-a".to_owned()),
                alias: None,
            }),
            RuleSetItem::Matcher(RuleMatcher::RuleSet {
                name: "set-a".to_owned(),
                options: BTreeSet::new(),
            }),
        ],
    );

    let (_, diags) = compile_authored_rule_set(
        "set-a",
        Some(&CanonicalId("set:set-a".to_owned())),
        &resolver.authored_sets["set-a"],
        &resolver,
    );
    assert!(diags.iter().any(|d| d.code == "cyclic-rule-set"));
}

#[test]
fn rejects_unbound_references_and_unknown_use_targets() {
    let mut resolver = MapResolver::default();
    resolver.bundles.insert(
        "ai-dev".to_owned(),
        vec![BundleItem::Rule(Rule::new(
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RouteAction::Proxy,
        ))],
    );
    resolver.compiled_sets.insert(
        "ads".to_owned(),
        compact_matchers(
            "ads",
            None,
            &[RuleMatcher::DomainSuffix("doubleclick.net".to_owned())],
        ),
    );

    let items = vec![
        BundleItem::Use(UseDecl {
            target: ImportTarget::Slug("missing-mod".to_owned()),
            alias: None,
        }),
        BundleItem::Include {
            name: "ai-dev".to_owned(),
        },
        BundleItem::Rule(Rule::new(
            RuleMatcher::RuleSet {
                name: "ads".to_owned(),
                options: BTreeSet::new(),
            },
            RouteAction::Reject,
        )),
    ];

    let compiled = compile_policy(None, &items, &resolver, None);
    let unbound_count = compiled
        .diagnostics
        .iter()
        .filter(|d| d.code == "unbound-reference")
        .count();
    assert_eq!(unbound_count, 2);
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "unresolved-reference")
    );
}

fn happ_caps_with_lowering() -> RuleCapabilities {
    RuleCapabilities::builder()
        .engine(RuleEngine::Bucketed)
        .matchers(vec![
            FeatureSupport::new(MatcherKind::Domain, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DomainSuffix, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DomainKeyword, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::DomainRegex, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::IpCidr, SupportLevel::Supported),
            FeatureSupport::new(MatcherKind::RuleSet, SupportLevel::Supported),
        ])
        .options(vec![FeatureSupport::new(
            MatcherOption::NoResolve,
            SupportLevel::Ignored,
        )])
        .expressions(vec![
            FeatureSupport::new(ExprFeature::And, SupportLevel::Unsupported),
            FeatureSupport::new(ExprFeature::Or, SupportLevel::Unsupported),
            FeatureSupport::new(ExprFeature::Negation, SupportLevel::Unsupported),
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
        .lowering(
            LoweringPlan::default()
                .with(InvertTailNegation {})
                .with(ContextSimplify {})
                .with(ExpandRuleSetsInCombinators::default())
                .with(SplitDisjunctions::default())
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
                        .inline_limit(500)
                        .build(),
                ),
        )
        .build()
}

#[test]
fn lowers_or_tail_negation_cidr_diff_domain_exclusion_and_nested_sets_for_happ() {
    let mut resolver = MapResolver::default();
    resolver.compiled_sets.insert(
        "ai-hosts".to_owned(),
        compact_matchers(
            "ai-hosts",
            None,
            &[
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::Domain("chatgpt.com".to_owned()),
            ],
        ),
    );

    let caps = happ_caps_with_lowering();
    let items = vec![
        BundleItem::Use(UseDecl {
            target: ImportTarget::Slug("ai-hosts".to_owned()),
            alias: None,
        }),
        // Small materialized @set && !domain => expands, distributes, lowers to RE2 + exact domain
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::RuleSet {
                    name: "ai-hosts".to_owned(),
                    options: BTreeSet::new(),
                },
                RuleMatcher::Not(Box::new(RuleMatcher::Domain(
                    "status.openai.com".to_owned(),
                ))),
            ]),
            RouteAction::Proxy,
        )),
        // IP CIDR subtraction => 8 minimal prefixes
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::IpCidr {
                    cidr: "10.0.0.0/8".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
                    cidr: "10.0.0.0/16".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                })),
            ]),
            RouteAction::Direct,
        )),
        // Tail De Morgan negation => inverted to direct exception + `* => proxy`
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Not(Box::new(RuleMatcher::DomainSuffix("ru".to_owned()))),
                RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
                    cidr: "192.168.0.0/16".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                })),
            ]),
            RouteAction::Proxy,
        )),
    ];

    let compiled = compile_policy(None, &items, &resolver, Some(&caps));
    let warnings: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .collect();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

    let plan = compiled.bucket_plan.expect("bucket plan");
    assert_eq!(plan.fallback_action, RouteAction::Proxy);
    assert_eq!(plan.domain_strategy, DomainStrategyHint::AsIs);
    assert!(plan.honors_no_resolve);

    assert!(compiled.rules.iter().any(|r| r.matcher
        == RuleMatcher::Domain("chatgpt.com".to_owned())
        && r.action == RouteAction::Proxy));
    assert!(
        compiled
            .rules
            .iter()
            .any(|r| r.matcher == RuleMatcher::DomainSuffix("ru".to_owned())
                && r.action == RouteAction::Direct)
    );
    assert!(compiled.rules.iter().any(
        |r| matches!(r.matcher, RuleMatcher::DomainRegex(_)) && r.action == RouteAction::Proxy
    ));
}

#[test]
fn preserves_supported_branch_of_mixed_or_and_omits_tail_redundant_unsupported_rules() {
    let caps = happ_caps_with_lowering();
    let items = vec![
        // Mixed OR: supported domain branch survives while unsupported process-name warns.
        BundleItem::Rule(Rule::new(
            RuleMatcher::Any(vec![
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::ProcessName("Cursor".to_owned()),
            ]),
            RouteAction::Proxy,
        )),
        // Unsupported trailing rule with action == implicit Direct fallback -> Info no-op!
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Network(TransportProtocol::Udp),
                RuleMatcher::DstPort(PortSpec::Single(5353)),
            ]),
            RouteAction::Direct,
        )),
    ];

    let compiled = compile_policy(None, &items, &EmptyResolver, Some(&caps));
    assert_eq!(
        compiled.rules,
        vec![Rule::new(
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RouteAction::Proxy,
        )]
    );

    let warnings: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "unsupported-matcher");
    assert!(warnings[0].message.contains("process-name"));
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == "redundant-rule" && d.severity == DiagnosticSeverity::Info)
    );
}

#[test]
fn context_simplify_never_conditions_on_unsupported_earlier_rules() {
    let caps = happ_caps_with_lowering();
    let items = vec![
        // Unsupported on Happ (must NOT be assumed to have handled UDP!).
        BundleItem::Rule(Rule::new(
            RuleMatcher::Network(TransportProtocol::Udp),
            RouteAction::Direct,
        )),
        BundleItem::Rule(Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Network(TransportProtocol::Tcp),
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
            ]),
            RouteAction::Proxy,
        )),
        BundleItem::Rule(Rule::new(RuleMatcher::Match, RouteAction::Proxy)),
    ];

    let compiled = compile_policy(None, &items, &EmptyResolver, Some(&caps));
    // Rule 2 MUST NOT be simplified to `domain-suffix:openai.com => proxy` because Rule 1 was skipped!
    assert_eq!(
        compiled.rules,
        vec![Rule::new(RuleMatcher::Match, RouteAction::Proxy)]
    );
}

#[test]
fn pass_registry_phase_sorts_by_default_and_respects_preserve_order_and_pipeline() {
    let tail_neg = RuleMatcher::All(vec![
        RuleMatcher::Not(Box::new(RuleMatcher::DomainSuffix("ru".to_owned()))),
        RuleMatcher::Not(Box::new(RuleMatcher::Domain("example.org".to_owned()))),
    ]);

    // Declared intentionally out of phase order (`SplitDisjunctions` before `InvertTailNegation`):
    // default phase sorting runs `InvertTailNegation` first, producing clean flat rules!
    let sorted_plan = LoweringPlan::default()
        .with(SplitDisjunctions::default())
        .with(InvertTailNegation {});
    let mut ir_sorted = PolicyIr {
        rules: vec![IrRule::new(tail_neg.clone(), RouteAction::Proxy, None)],
        ..PolicyIr::default()
    };
    PassRegistry::run_plan(&sorted_plan, &mut ir_sorted, &PassContext::default());
    assert_eq!(ir_sorted.rules.len(), 3);
    assert_eq!(ir_sorted.rules[2].matcher, RuleMatcher::Match);

    // With `preserve_order(true)` and an already-wrapped `!(a || b)` where De Morgan runs first,
    // `SplitDisjunctions` turns `!(a || b)` into `!a && !b`, and `InvertTailNegation` still handles it;
    // whereas for `!(a && b)`: `SplitDisjunctions` first turns it into `!a || !b` -> 2 rules, so
    // `InvertTailNegation` only sees the second rule instead of inverting `!(a && b)` as a unit!
    let not_and = RuleMatcher::Not(Box::new(RuleMatcher::All(vec![
        RuleMatcher::DomainSuffix("a.com".to_owned()),
        RuleMatcher::DomainKeyword("api".to_owned()),
    ])));

    let mut ir_phase_sorted = PolicyIr {
        rules: vec![IrRule::new(not_and.clone(), RouteAction::Proxy, None)],
        ..PolicyIr::default()
    };
    PassRegistry::run_plan(&sorted_plan, &mut ir_phase_sorted, &PassContext::default());
    assert_eq!(ir_phase_sorted.rules.len(), 2);
    assert_eq!(ir_phase_sorted.rules[0].action, RouteAction::Direct);
    assert!(matches!(
        ir_phase_sorted.rules[0].matcher,
        RuleMatcher::All(_)
    ));

    let preserved_plan = sorted_plan.preserve_order(true);
    let mut ir_preserved = PolicyIr {
        rules: vec![IrRule::new(not_and, RouteAction::Proxy, None)],
        ..PolicyIr::default()
    };
    PassRegistry::run_plan(&preserved_plan, &mut ir_preserved, &PassContext::default());
    // Split ran first: `!a.com => proxy` followed by `!api => proxy` -> tail inverted only `!api`.
    assert_eq!(ir_preserved.rules.len(), 3);
    assert!(matches!(ir_preserved.rules[0].matcher, RuleMatcher::Not(_)));
}

#[test]
fn authored_rule_set_flattens_top_level_or_and_simplifies_matchers() {
    let compiled = compact_matchers(
        "flattened",
        None,
        &[
            RuleMatcher::Any(vec![
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::Domain("api.openai.com".to_owned()),
                RuleMatcher::Domain("chatgpt.com".to_owned()),
            ]),
            RuleMatcher::All(vec![
                RuleMatcher::IpCidr {
                    cidr: "10.0.0.0/8".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RuleMatcher::IpCidr {
                    cidr: "10.1.0.0/16".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
            ]),
        ],
    );

    assert_eq!(compiled.domain_count, 2);
    assert_eq!(compiled.ip_cidr_count, 1);
    assert_eq!(compiled.other_count, 0);
    assert_eq!(
        compiled.matchers,
        vec![
            RuleMatcher::DomainSuffix("openai.com".to_owned()),
            RuleMatcher::Domain("chatgpt.com".to_owned()),
            RuleMatcher::IpCidr {
                cidr: "10.1.0.0/16".parse().unwrap(),
                options: BTreeSet::from([MatcherOption::NoResolve]),
            },
        ]
    );
}
