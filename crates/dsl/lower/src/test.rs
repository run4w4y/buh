use std::collections::BTreeSet;

use domain::{
    LeafParseError, MatcherKind, MatcherOption, PortSpec, RouteAction, Rule, RuleMatcher,
};
use dsl_fmt::format_rules;
use dsl_parser::SyntaxError;

use crate::{LowerErrorKind, parse_rules};

#[test]
fn compiles_infix_ipv6_quoted_and_multiline_rules_and_round_trips() {
    let source = "\
# AI tools
(
  domain-suffix:openai.com
  || domain:chatgpt.com
)
  && !ip-cidr:::1/128,no-resolve
  => proxy
process-name:\"My App \\\"v2\\\" #1\" && dst-port:8000-8080 => DIRECT
";
    let rules = parse_rules(source).expect("valid rules");

    assert_eq!(
        rules,
        vec![
            Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::Any(vec![
                        RuleMatcher::DomainSuffix("openai.com".to_owned()),
                        RuleMatcher::Domain("chatgpt.com".to_owned()),
                    ]),
                    RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
                        cidr: "::1/128".parse().unwrap(),
                        options: BTreeSet::from([MatcherOption::NoResolve]),
                    })),
                ]),
                RouteAction::Proxy,
            ),
            Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::ProcessName("My App \"v2\" #1".to_owned()),
                    RuleMatcher::DstPort(PortSpec::Range {
                        start: 8000,
                        end: 8080,
                    }),
                ]),
                RouteAction::Direct,
            ),
        ]
    );

    let canonical = format_rules(&rules);
    assert_eq!(parse_rules(&canonical).expect("canonical reparses"), rules);
}

#[test]
fn rejects_invalid_escapes_syntax_and_semantic_errors_across_lines() {
    let source = "\
domain-regex:\"foo\\d+\" => proxy
host:example.com => block
domain:a.com,no-resolve => allow
ip-cidr:10.0.0.1 => direct
";
    let errors = parse_rules(source).expect_err("must reject invalid rules");

    assert!(
        errors
            .iter()
            .any(|e| e.kind == LowerErrorKind::Syntax(SyntaxError::InvalidStringEscape))
    );
    assert!(errors.iter().any(|e| matches!(
        &e.kind,
        LowerErrorKind::UnknownMatcher { name } if name == "host"
    )));
    assert!(errors.iter().any(|e| matches!(
        &e.kind,
        LowerErrorKind::UnknownAction { raw } if raw == "block"
    )));
    assert!(errors.iter().any(|e| matches!(
        &e.kind,
        LowerErrorKind::Leaf(LeafParseError::UnsupportedOption {
            kind: MatcherKind::Domain,
            ..
        })
    )));
    assert!(errors.iter().any(|e| matches!(
        &e.kind,
        LowerErrorKind::Leaf(LeafParseError::BareIpWithoutPrefix {
            suggested_prefix: 32,
            ..
        })
    )));
}

#[test]
fn rejects_removed_legacy_combinators() {
    assert!(parse_rules("all(domain:a.com; dst-port:443) => proxy").is_err());
}

#[test]
fn parses_catch_all_wildcard_and_preserves_star_in_values() {
    let rules = parse_rules(
        "\
domain-regex:^foo.*\\.example\\.com$ => proxy
process-name:* => direct
* => reject
",
    )
    .expect("valid wildcard and star-containing values");

    assert_eq!(
        rules,
        vec![
            Rule::new(
                RuleMatcher::DomainRegex("^foo.*\\.example\\.com$".to_owned()),
                RouteAction::Proxy,
            ),
            Rule::new(
                RuleMatcher::ProcessName("*".to_owned()),
                RouteAction::Direct
            ),
            Rule::new(RuleMatcher::Match, RouteAction::Reject),
        ]
    );
}

#[test]
fn rejects_catch_all_wildcard_inside_combinators() {
    for source in [
        "!* => proxy",
        "* && domain:example.com => proxy",
        "domain:example.com || * => direct",
    ] {
        let errors = parse_rules(source).expect_err("nested wildcard must fail");
        assert!(
            errors
                .iter()
                .any(|e| e.kind == LowerErrorKind::NestedWildcard),
            "expected NestedWildcard for `{source}`, got {errors:?}"
        );
    }
}

#[test]
fn lowers_and_round_trips_use_aliases_includes_and_set_refs() {
    use domain::{BundleItem, ImportTarget, RuleSetItem, UseDecl};

    let bundle_src = "\
use \"./shared/block-ads.buh\" as block-ads
use metacubex-ads as ads
@direct-lan
@block-ads
@ru-ip,no-resolve => direct
(@ai || domain-suffix:github.com) && !@lan => proxy";

    let items = crate::parse_bundle_items(bundle_src).expect("valid bundle document");
    assert_eq!(
        items,
        vec![
            BundleItem::Use(UseDecl {
                target: ImportTarget::Path("./shared/block-ads.buh".to_owned()),
                alias: Some("block-ads".to_owned()),
            }),
            BundleItem::Use(UseDecl {
                target: ImportTarget::Slug("metacubex-ads".to_owned()),
                alias: Some("ads".to_owned()),
            }),
            BundleItem::Include {
                name: "direct-lan".to_owned(),
            },
            BundleItem::Include {
                name: "block-ads".to_owned(),
            },
            BundleItem::Rule(Rule::new(
                RuleMatcher::RuleSet {
                    name: "ru-ip".to_owned(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RouteAction::Direct,
            )),
            BundleItem::Rule(Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::Any(vec![
                        RuleMatcher::RuleSet {
                            name: "ai".to_owned(),
                            options: BTreeSet::new(),
                        },
                        RuleMatcher::DomainSuffix("github.com".to_owned()),
                    ]),
                    RuleMatcher::Not(Box::new(RuleMatcher::RuleSet {
                        name: "lan".to_owned(),
                        options: BTreeSet::new(),
                    })),
                ]),
                RouteAction::Proxy,
            )),
        ]
    );

    let formatted = dsl_fmt::format_bundle_items(&items);
    assert_eq!(crate::parse_bundle_items(&formatted).unwrap(), items);

    let set_src = "\
use \"./openai.buh\" as openai
@openai
domain-suffix:anthropic.com";
    let set_items = crate::parse_rule_set_items(set_src).expect("valid headless rule-set");
    assert_eq!(
        set_items,
        vec![
            RuleSetItem::Use(UseDecl {
                target: ImportTarget::Path("./openai.buh".to_owned()),
                alias: Some("openai".to_owned()),
            }),
            RuleSetItem::Matcher(RuleMatcher::RuleSet {
                name: "openai".to_owned(),
                options: BTreeSet::new(),
            }),
            RuleSetItem::Matcher(RuleMatcher::DomainSuffix("anthropic.com".to_owned())),
        ]
    );

    let formatted_set = dsl_fmt::format_rule_set_items(&set_items);
    assert_eq!(
        crate::parse_rule_set_items(&formatted_set).unwrap(),
        set_items
    );
}

#[test]
fn rejects_legacy_rule_set_syntax_and_mixed_documents() {
    let legacy = crate::parse_bundle_items("rule-set:ads => reject").unwrap_err();
    assert!(legacy.iter().any(|e| matches!(
        &e.kind,
        LowerErrorKind::LegacyRuleSetSyntax { name } if name == "ads"
    )));

    let action_in_set = crate::parse_rule_set_items("domain:a.com => proxy").unwrap_err();
    assert!(
        action_in_set
            .iter()
            .any(|e| e.kind == LowerErrorKind::ActionInRuleSet)
    );

    let mixed = crate::parse_auto_document("domain:a.com\ndomain:b.com => proxy").unwrap_err();
    assert!(
        mixed
            .iter()
            .any(|e| e.kind == LowerErrorKind::MixedDocument)
    );
}
