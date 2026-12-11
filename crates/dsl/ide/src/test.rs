use std::borrow::Cow;

use domain::{
    BundleItem, FeedFormat, GeoTag, GeoTagKind, ImportTarget, LeafParseError, MatcherKind,
    RouteAction, Rule, RuleBundle, RuleMatcher, RuleSetItem, RuleSetSource, RuleSetSpec,
    RuleSetStatus, RuleSetView, UseDecl,
};
use rules_opt::{
    CanonicalId, CompiledRuleSet, ModuleSummary, ResolveError, ResolvedBundle, ResolvedRuleSet,
    RuleResolver,
};

use crate::{
    CompletionKind, DiagnosticSeverity, IdeContext, LineIndex, SemanticRole, Span, analyze_code,
    analyze_incremental, completions, format_cst, hover, leaf_error_help,
};
use dsl_cst::IncrementalCst;

#[derive(Default)]
struct TestResolver {
    bundles: Vec<RuleBundle>,
    rule_sets: Vec<RuleSetView>,
    bare_rule_sets: Vec<String>,
}

impl TestResolver {
    fn with_bare_rule_sets(slugs: &[&str]) -> Self {
        Self {
            bare_rule_sets: slugs.iter().map(|s| (*s).to_owned()).collect(),
            ..Self::default()
        }
    }
}

impl RuleResolver for TestResolver {
    fn resolve_bundle<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError> {
        let slug = match target {
            ImportTarget::Slug(slug) => slug,
            ImportTarget::Path(path) => return Err(ResolveError::UnsupportedPath(path.clone())),
        };

        if let Some(bundle) = self.bundles.iter().find(|b| b.slug == *slug) {
            return Ok(ResolvedBundle::Loaded {
                id: CanonicalId(format!("bundle:{slug}")),
                items: Cow::Borrowed(&bundle.items),
            });
        }

        if self.rule_sets.iter().any(|s| s.spec.slug == *slug)
            || self.bare_rule_sets.iter().any(|s| s == slug)
        {
            return Ok(ResolvedBundle::WrongKindRuleSet {
                id: CanonicalId(format!("rule-set:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }

    fn resolve_rule_set<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError> {
        let slug = match target {
            ImportTarget::Slug(slug) => slug,
            ImportTarget::Path(path) => return Err(ResolveError::UnsupportedPath(path.clone())),
        };

        if let Some(view) = self.rule_sets.iter().find(|s| s.spec.slug == *slug) {
            return match &view.spec.source {
                RuleSetSource::Authored { items } => Ok(ResolvedRuleSet::Authored {
                    id: CanonicalId(format!("rule-set:{slug}")),
                    items: Cow::Borrowed(items),
                }),
                RuleSetSource::Synced { geo_alias, .. } => Ok(ResolvedRuleSet::Loaded {
                    id: CanonicalId(format!("rule-set:{slug}")),
                    set: Cow::Owned(CompiledRuleSet {
                        slug: slug.clone(),
                        geo_alias: geo_alias.clone(),
                        compacted_count: view.status.compacted_count,
                        opaque: true,
                        ..CompiledRuleSet::default()
                    }),
                }),
            };
        }

        if self.bare_rule_sets.iter().any(|s| s == slug) {
            return Ok(ResolvedRuleSet::Loaded {
                id: CanonicalId(format!("rule-set:{slug}")),
                set: Cow::Owned(CompiledRuleSet {
                    slug: slug.clone(),
                    opaque: true,
                    ..CompiledRuleSet::default()
                }),
            });
        }

        if self.bundles.iter().any(|b| b.slug == *slug) {
            return Ok(ResolvedRuleSet::WrongKindBundle {
                id: CanonicalId(format!("bundle:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }

    fn known_bundles(&self) -> Vec<ModuleSummary> {
        self.bundles
            .iter()
            .map(|b| ModuleSummary {
                slug: b.slug.clone(),
                name: b.name.clone(),
                description: b.description.clone(),
                entry_count: Some(b.items.len()),
            })
            .collect()
    }

    fn known_rule_sets(&self) -> Vec<ModuleSummary> {
        let mut out: Vec<ModuleSummary> = self
            .rule_sets
            .iter()
            .map(|s| ModuleSummary {
                slug: s.spec.slug.clone(),
                name: s.spec.name.clone(),
                description: s.spec.description.clone(),
                entry_count: Some(s.status.compacted_count),
            })
            .collect();

        for slug in &self.bare_rule_sets {
            if !out.iter().any(|m| m.slug == *slug) {
                out.push(ModuleSummary {
                    slug: slug.clone(),
                    name: slug.clone(),
                    description: String::new(),
                    entry_count: None,
                });
            }
        }

        out
    }

    fn bundle_metadata(&self, slug: &str) -> Option<&RuleBundle> {
        self.bundles.iter().find(|b| b.slug == slug)
    }

    fn rule_set_metadata(&self, slug: &str) -> Option<&RuleSetView> {
        self.rule_sets.iter().find(|s| s.spec.slug == slug)
    }
}

#[test]
fn line_index_handles_ascii_and_multibyte_utf16_coordinates() {
    let source = "first\n😀 ok\nthird";
    let index = LineIndex::new(source);

    assert_eq!(index.line_col(source, 0), (1, 1));
    assert_eq!(index.line_col(source, 6), (2, 1));
    // `😀` is 4 UTF-8 bytes, 1 scalar value, 2 UTF-16 code units.
    assert_eq!(index.line_col(source, 10), (2, 2));
    assert_eq!(index.utf16_line_col(source, 10), (1, 2));
    assert_eq!(index.byte_offset_from_utf16(source, 1, 2), 10);
    assert_eq!(LineIndex::utf16_offset(source, 10), 8);
    assert_eq!(LineIndex::byte_offset_from_utf16_flat(source, 8), 10);
    assert_eq!(index.line_col_span(source, Span::new(6, 13)), (2, 1, 5));
}

#[test]
fn highlights_escapes_errors_and_recovered_lines_losslessly() {
    let source = "\
# Block QUIC
network:udp && dst-port:443 => reject
domain-regex:\"a\\nb\\d\" => proxy
ip-cidr:fc00::/7,no-resolve => direct
domain-suffix:openai.com && => proxy
";
    let code = analyze_code(source, &IdeContext::default());
    let reconstructed: String = code
        .analysis
        .tokens
        .iter()
        .map(|tok| &source[tok.span.range()])
        .collect();

    assert_eq!(reconstructed, source);

    let role_of = |needle: &str| {
        code.analysis
            .tokens
            .iter()
            .find(|tok| &source[tok.span.range()] == needle)
            .map(|tok| tok.role)
    };

    assert_eq!(role_of("# Block QUIC"), Some(SemanticRole::Comment));
    assert_eq!(role_of("network"), Some(SemanticRole::MatcherKind));
    assert_eq!(role_of("udp"), Some(SemanticRole::Value));
    assert_eq!(role_of("reject"), Some(SemanticRole::ActionReject));
    assert_eq!(role_of("proxy"), Some(SemanticRole::ActionProxy));
    assert_eq!(role_of("direct"), Some(SemanticRole::ActionDirect));
    assert_eq!(role_of("no-resolve"), Some(SemanticRole::Option));
    assert_eq!(role_of(r"\n"), Some(SemanticRole::Escape));
    assert_eq!(role_of(r"\d"), Some(SemanticRole::Error));
    assert_eq!(role_of("openai.com"), Some(SemanticRole::Value));
}

#[test]
fn produces_actionable_hints_quick_fixes_and_scope_errors() {
    let source = "\
use geoip-r
host:example.com => block
ip-cidr:10.0.0.1 => direct
domain:a.com,no-resolve => allow
domain-regex:\"foo\\d+\" => proxy
domain:x.com -> proxy
@geoip-r => direct
@geoip-ru => direct
rule-set:legacy-ads => reject
";
    let resolver = TestResolver::with_bare_rule_sets(&["geoip-ru"]);
    let ctx = IdeContext {
        resolver: &resolver,
        ..IdeContext::default()
    };
    let code = analyze_code(source, &ctx);
    let diags = &code.analysis.diagnostics;

    let has_fix = |substr: &str, replacement: &str| {
        diags.iter().any(|d| {
            d.message.contains(substr)
                && d.fixes
                    .iter()
                    .any(|fix| fix.edits.iter().any(|edit| edit.replacement == replacement))
        })
    };

    assert!(has_fix("unknown matcher `host`", "domain"));
    assert!(has_fix("unknown routing action `block`", "reject"));
    assert!(has_fix("missing CIDR prefix", "10.0.0.1/32"));
    assert!(has_fix("does not support option", ""));
    assert!(has_fix("unknown routing action `allow`", "direct"));
    assert!(has_fix(r"unsupported escape sequence `\d`", r"\\d"));
    assert!(has_fix("unexpected `->`", "=>"));
    assert!(has_fix(
        "use `@legacy-ads` instead of `rule-set:legacy-ads`",
        "@legacy-ads"
    ));

    // Unknown `use` target suggests the closest known slug.
    assert!(has_fix("module `geoip-r` not found", "geoip-ru"));

    // Unbound `@geoip-ru` offers an import quick fix inserting `use geoip-ru`.
    assert!(has_fix("not in scope", "use geoip-ru\n"));

    assert_eq!(
        leaf_error_help(&LeafParseError::BareIpWithoutPrefix {
            raw: "2001:db8::1".to_owned(),
            suggested_prefix: 128,
        })
        .as_deref(),
        Some("use `2001:db8::1/128`")
    );
    assert_eq!(
        leaf_error_help(&LeafParseError::EmptyValue {
            kind: MatcherKind::DstPort,
        })
        .as_deref(),
        Some("provide a value such as `dst-port:443 or 8000-8080`")
    );
}

#[test]
fn hover_completions_and_incremental_formatting_work_together() {
    let source = "ip-cidr:10.0.0.0/8,no-resolve => proxy\n";
    let session = IncrementalCst::new(source);
    let analysis = analyze_incremental(&session, &IdeContext::default());

    assert!(!analysis.has_errors());
    assert_eq!(analysis.rule_count, 1);
    assert_eq!(
        format_cst(session.source(), session.root()),
        "ip-cidr:10.0.0.0/8,no-resolve => proxy"
    );

    let default_ctx = IdeContext::default();

    let kind_hover = hover(source, session.root(), 2, &default_ctx).expect("matcher hover");
    assert!(kind_hover.markdown.contains("`ip-cidr`"));
    assert!(kind_hover.markdown.contains("no-resolve"));

    let opt_hover = hover(source, session.root(), 22, &default_ctx).expect("option hover");
    assert!(opt_hover.markdown.contains("`no-resolve`"));

    let action_hover = hover(source, session.root(), 35, &default_ctx).expect("action hover");
    assert!(action_hover.markdown.contains("`proxy`"));

    let resolver = TestResolver::with_bare_rule_sets(&["geosite-ads", "geoip-ru"]);
    let ctx = IdeContext {
        resolver: &resolver,
        ..IdeContext::default()
    };

    let matcher_items = completions("dom", 3, &ctx);
    assert!(
        matcher_items
            .iter()
            .any(|item| item.kind == CompletionKind::Matcher && item.insert_text == "domain:")
    );

    let proto_items = completions("network:u", 9, &ctx);
    assert_eq!(proto_items.len(), 1);
    assert_eq!(proto_items[0].label, "udp");

    // Unimported `@geoip` offers an auto-import completion with an additional `use` edit.
    let rs_items = completions("@geoip", 6, &ctx);
    assert_eq!(rs_items.len(), 1);
    assert_eq!(rs_items[0].label, "@geoip-ru");
    assert_eq!(rs_items[0].insert_text, "geoip-ru");
    assert_eq!(rs_items[0].additional_edits.len(), 1);
    assert_eq!(
        rs_items[0].additional_edits[0].replacement,
        "use geoip-ru\n\n"
    );

    // Already-imported `@geoip` emits an in-scope completion with no extra edit.
    let scoped_src = "use geoip-ru\n@geoip";
    let scoped_items = completions(scoped_src, scoped_src.len(), &ctx);
    assert_eq!(scoped_items.len(), 1);
    assert_eq!(scoped_items[0].label, "@geoip-ru");
    assert!(scoped_items[0].additional_edits.is_empty());

    let opt_items = completions("ip-cidr:10.0.0.0/8,no", 21, &ctx);
    assert_eq!(opt_items.len(), 1);
    assert_eq!(opt_items[0].label, "no-resolve");
    assert!(completions("domain:a.com,", 13, &ctx).is_empty());

    let act_items = completions("domain:a.com => d", 17, &ctx);
    assert_eq!(act_items.len(), 1);
    assert_eq!(act_items[0].label, "direct");

    assert!(completions("# dom", 5, &ctx).is_empty());
    assert!(completions("domain:\"foo", 11, &ctx).is_empty());
}

#[test]
fn catch_all_wildcard_ide_highlighting_hover_completion_and_diagnostics() {
    let source = "* => proxy\ndomain:late.example => direct";
    let code = analyze_code(source, &IdeContext::default());
    let root = code.cst.root().expect("cst root");

    assert!(!code.analysis.has_errors());
    assert_eq!(code.analysis.warning_count(), 1);
    assert!(code.analysis.diagnostics[0].message.contains("unreachable"));

    let star_role = code
        .analysis
        .tokens
        .iter()
        .find(|t| &source[t.span.range()] == "*")
        .map(|t| t.role);
    assert_eq!(star_role, Some(SemanticRole::MatcherKind));

    let star_hover = hover(source, root, 0, &IdeContext::default()).expect("wildcard hover");
    assert!(star_hover.markdown.contains("`*`"));
    assert!(star_hover.markdown.contains("standalone rule"));

    let start_items = completions("", 0, &IdeContext::default());
    assert!(
        start_items
            .iter()
            .any(|item| item.label == "*" && item.insert_text == "* => ")
    );

    let after_and_items = completions("domain:a.com && ", 16, &IdeContext::default());
    assert!(!after_and_items.iter().any(|item| item.label == "*"));

    let nested = analyze_code("!* => proxy", &IdeContext::default());
    assert!(nested.analysis.has_errors());
    assert!(
        nested
            .analysis
            .diagnostics
            .iter()
            .any(|d| d.message.contains("cannot be combined"))
    );
}

#[test]
fn hover_reports_module_metadata_and_resolves_local_aliases() {
    let rule_sets = vec![
        RuleSetView::builder()
            .spec(
                RuleSetSpec::builder()
                    .slug("geosite-ads")
                    .name("GeoSite Ads")
                    .description("Advertising and tracker domains.")
                    .source(RuleSetSource::Synced {
                        url: "https://example.com/rules/category-ads-all.mrs".to_owned(),
                        format: FeedFormat::Mihomo,
                        refresh_interval_secs: 86_400,
                        geo_alias: Some(
                            GeoTag::builder()
                                .kind(GeoTagKind::Geosite)
                                .tag("category-ads-all")
                                .build(),
                        ),
                    })
                    .build(),
            )
            .status(RuleSetStatus {
                synced: true,
                last_synced_at: Some("2026-12-09T08:00:00Z".to_owned()),
                raw_count: 18_400,
                compacted_count: 14_230,
                domain_count: 14_230,
                ..RuleSetStatus::default()
            })
            .build(),
        RuleSetView::builder()
            .spec(
                RuleSetSpec::builder()
                    .slug("corp-internal")
                    .name("Corporate Internal")
                    .source(RuleSetSource::Authored {
                        items: vec![RuleSetItem::Matcher(RuleMatcher::DomainSuffix(
                            "corp.internal".to_owned(),
                        ))],
                    })
                    .build(),
            )
            .status(RuleSetStatus::default())
            .build(),
        RuleSetView::builder()
            .spec(
                RuleSetSpec::builder()
                    .slug("broken-feed")
                    .name("Broken Feed")
                    .source(RuleSetSource::Synced {
                        url: "https://example.com/broken.list".to_owned(),
                        format: FeedFormat::Auto,
                        refresh_interval_secs: 86_400,
                        geo_alias: None,
                    })
                    .build(),
            )
            .status(RuleSetStatus {
                synced: false,
                last_error: Some("upstream returned 503".to_owned()),
                ..RuleSetStatus::default()
            })
            .build(),
    ];

    let bundles = vec![
        RuleBundle::builder()
            .slug("base")
            .name("Base Routing")
            .description("Shared default split-tunneling rules.")
            .items(vec![
                BundleItem::Use(UseDecl {
                    target: ImportTarget::Slug("lan".to_owned()),
                    alias: None,
                }),
                BundleItem::Include {
                    name: "lan".to_owned(),
                },
                BundleItem::Rule(Rule {
                    matcher: RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    action: RouteAction::Proxy,
                }),
            ])
            .build(),
    ];

    let resolver = TestResolver {
        bundles,
        rule_sets,
        bare_rule_sets: Vec::new(),
    };
    let ctx = IdeContext {
        resolver: &resolver,
        ..IdeContext::default()
    };

    let source = "\
use geosite-ads as ads
use \"./sets/ru-ip.buh\" as ru
use base
use corp-internal
use broken-feed
use missing
@base
@ads,no-resolve => reject
@corp-internal => direct
@broken-feed => reject
@ru => direct
@missing => proxy
@unbound => proxy
";
    let session = IncrementalCst::new(source);
    let root = session.root();

    let offset_of = |needle: &str| source.find(needle).expect(needle) + 1;

    // Hovering target and alias inside `use geosite-ads as ads`.
    let use_target = hover(source, root, offset_of("geosite-ads"), &ctx).expect("use target");
    assert!(use_target.markdown.contains("GeoSite Ads"));
    assert!(use_target.markdown.contains("14,230"));
    assert!(use_target.markdown.contains("`geosite:category-ads-all`"));
    assert!(use_target.markdown.contains("Mihomo / Clash"));
    assert!(!use_target.markdown.contains("splices a routing bundle"));

    let use_alias = hover(source, root, offset_of("as ads") + 3, &ctx).expect("use alias");
    assert!(use_alias.markdown.contains("GeoSite Ads"));
    assert!(use_alias.markdown.contains("aliased as `@ads`"));

    // Hovering `@ads` resolves through the alias and anchors only to `@ads`, not `,no-resolve`.
    let ads_pos = source.find("@ads,").expect("@ads");
    let ads_hover = hover(source, root, ads_pos + 2, &ctx).expect("@ads hover");
    assert_eq!(&source[ads_hover.span.range()], "@ads");
    assert!(ads_hover.markdown.contains("`@geosite-ads` — GeoSite Ads"));
    assert!(ads_hover.markdown.contains("aliased as `@ads`"));
    assert!(
        ads_hover
            .markdown
            .contains("Advertising and tracker domains.")
    );

    let opt_hover = hover(source, root, offset_of("no-resolve"), &ctx).expect("option hover");
    assert_eq!(&source[opt_hover.span.range()], "no-resolve");
    assert!(opt_hover.markdown.contains("`no-resolve`"));

    // Hovering `@base` reports bundle metadata.
    let base_hover = hover(source, root, offset_of("@base"), &ctx).expect("@base hover");
    assert!(base_hover.markdown.contains("`@base` — Base Routing"));
    assert!(base_hover.markdown.contains("Routing bundle"));
    assert!(base_hover.markdown.contains("1 rule, 1 include"));
    assert!(base_hover.markdown.contains("`@lan`"));

    // Hovering authored rule-set falls back to item count when status is empty.
    let authored_hover =
        hover(source, root, offset_of("@corp-internal"), &ctx).expect("authored hover");
    assert!(authored_hover.markdown.contains("Rule set · Authored"));
    assert!(authored_hover.markdown.contains("1 matcher"));

    // Hovering broken synced feed surfaces the error.
    let broken_hover = hover(source, root, offset_of("@broken-feed"), &ctx).expect("broken hover");
    assert!(broken_hover.markdown.contains("Sync error"));
    assert!(broken_hover.markdown.contains("upstream returned 503"));

    // Hovering local file path alias reports the file path.
    let ru_hover = hover(source, root, offset_of("@ru"), &ctx).expect("@ru hover");
    assert!(ru_hover.markdown.contains("Local file import"));
    assert!(ru_hover.markdown.contains("./sets/ru-ip.buh"));

    // Hovering unknown imported module reports unknown module clearly.
    let missing_hover = hover(source, root, offset_of("@missing"), &ctx).expect("@missing hover");
    assert!(missing_hover.markdown.contains("Unknown module"));
    assert!(missing_hover.markdown.contains("`missing`"));

    // Hovering an unimported `@name` explicitly tells the author it is not in scope.
    let unbound_hover = hover(source, root, offset_of("@unbound"), &ctx).expect("@unbound hover");
    assert!(unbound_hover.markdown.contains("Not in scope"));
    assert!(unbound_hover.markdown.contains("`use unbound`"));

    // Rich metadata enriches `@` auto-import completion details too.
    let items = completions("@geosite", 8, &ctx);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].detail, "Auto-import · GeoSite Ads · 14,230");
}

#[test]
fn detects_duplicate_unused_and_wrong_kind_imports() {
    let resolver = TestResolver {
        bundles: vec![
            RuleBundle::builder()
                .slug("ai-dev")
                .name("AI & Dev")
                .items(vec![BundleItem::Rule(Rule::new(
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RouteAction::Proxy,
                ))])
                .build(),
        ],
        rule_sets: Vec::new(),
        bare_rule_sets: vec!["ads".to_owned(), "unused-set".to_owned()],
    };
    let ctx = IdeContext {
        resolver: &resolver,
        ..IdeContext::default()
    };

    let source = "\
use ai-dev
use ai-dev
use ads
use unused-set
@ads
@ai-dev => proxy
";
    let code = analyze_code(source, &ctx);
    let diags = &code.analysis.diagnostics;

    assert!(diags.iter().any(|d| d.message.contains("duplicate `use`")));
    assert!(diags.iter().any(|d| {
        d.severity == DiagnosticSeverity::Error && d.message.contains("`@ads` is a rule-set")
    }));
    assert!(diags.iter().any(|d| {
        d.severity == DiagnosticSeverity::Error
            && d.message.contains("`@ai-dev` is a routing bundle")
    }));
    assert!(diags.iter().any(|d| {
        d.severity == DiagnosticSeverity::Warning
            && d.message.contains("unused import `unused-set`")
            && !d.fixes.is_empty()
    }));
}

#[test]
fn anchors_policy_diagnostics_to_exact_rule_spans_and_respects_lowering_plan() {
    use domain::{
        ActionCapabilities, BucketRouteOrder, CompileBuckets, ContextSimplify,
        ExpandIntraDimension, ExpandRuleSetsInCombinators, ExprFeature, FeatureSupport,
        InvertTailNegation, LoweringPlan, MatcherOption, RuleCapabilities, RuleEngine,
        RuleSetSupport, SplitDisjunctions, SupportLevel,
    };

    // 1. Dead/shadowed rules from `compile_policy` anchor to their exact line, not line 1 col 1.
    let shadowed_src = "\
domain-suffix:openai.com => proxy
domain:api.openai.com => direct
";
    let shadowed = analyze_code(shadowed_src, &IdeContext::default());
    let shadowed_diag = shadowed
        .analysis
        .diagnostics
        .iter()
        .find(|d| d.message.contains("shadowed"))
        .expect("shadowed-rule warning");
    assert_eq!(shadowed_diag.line, 2);

    // 2. Under Happ capabilities + lowering plan, lowered rules emit ZERO warnings,
    //    while mixed `,no-resolve` still offers the option-removal quick fix and unsupported
    //    matchers anchor to their exact line.
    let happ_caps = RuleCapabilities::builder()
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
        .build();

    let ctx = IdeContext {
        target_capabilities: Some(&happ_caps),
        ..IdeContext::default()
    };

    // Lowered OR + all-no-resolve IP => zero warnings in the editor!
    let clean_src = "\
domain-suffix:openai.com || domain:chatgpt.com => proxy
ip-cidr:192.168.0.0/16,no-resolve => direct
* => proxy
";
    let clean = analyze_code(clean_src, &ctx);
    assert_eq!(
        clean.analysis.warning_count(),
        0,
        "unexpected warnings: {:?}",
        clean.analysis.diagnostics
    );

    // Mixed no-resolve + unsupported process-name => exact line anchoring & quick fix.
    let warn_src = "\
ip-cidr:192.168.0.0/16,no-resolve => direct
ip-cidr:10.0.0.0/8 => direct
process-name:curl => proxy
* => direct
";
    let warned = analyze_code(warn_src, &ctx);
    let opt_diag = warned
        .analysis
        .diagnostics
        .iter()
        .find(|d| d.message.contains("no-resolve"))
        .expect("mixed no-resolve warning");
    assert_eq!(opt_diag.line, 1);
    assert!(
        opt_diag
            .fixes
            .iter()
            .any(|f| f.title.contains("no-resolve"))
    );

    let proc_diag = warned
        .analysis
        .diagnostics
        .iter()
        .find(|d| d.message.contains("process-name"))
        .expect("unsupported process-name warning");
    assert_eq!(proc_diag.line, 3);
}
