use std::collections::BTreeSet;

use domain::{MatcherOption, PortSpec, RouteAction, Rule, RuleMatcher, TransportProtocol};

use crate::{FormatOptions, format_rules, format_rules_with};

#[test]
fn formats_short_rules_single_line_and_wraps_long_rules_with_indentation() {
    let rules = vec![
        Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Network(TransportProtocol::Udp),
                RuleMatcher::DstPort(PortSpec::Single(443)),
            ]),
            RouteAction::Reject,
        ),
        Rule::new(
            RuleMatcher::All(vec![
                RuleMatcher::Any(vec![
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RuleMatcher::Domain("chatgpt.com".to_owned()),
                    RuleMatcher::DomainSuffix("oaistatic.com".to_owned()),
                ]),
                RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
                    cidr: "10.0.0.0/8".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                })),
            ]),
            RouteAction::Proxy,
        ),
    ];

    let formatted = format_rules(&rules);
    assert_eq!(
        formatted,
        "\
network:udp && dst-port:443 => reject
(domain-suffix:openai.com || domain:chatgpt.com || domain-suffix:oaistatic.com)
  && !ip-cidr:10.0.0.0/8,no-resolve
  => proxy"
    );

    // Narrower width wraps inside parentheses too.
    let narrow = format_rules_with(&rules[1..], FormatOptions::builder().width(50).build());
    assert_eq!(
        narrow,
        "\
(
  domain-suffix:openai.com
  || domain:chatgpt.com
  || domain-suffix:oaistatic.com
)
  && !ip-cidr:10.0.0.0/8,no-resolve
  => proxy"
    );

    #[cfg(feature = "cst")]
    {
        let parsed = dsl_parser::Parser::new(dsl_cst::CstBackend)
            .recovering()
            .parse(&narrow);
        assert!(parsed.diagnostics().is_empty());

        let root = parsed.syntax().unwrap().root();
        assert_eq!(
            crate::format_cst_with(&narrow, root, FormatOptions::builder().width(50).build()),
            narrow
        );
    }
}

#[cfg(feature = "cst")]
#[test]
fn formats_cst_preserving_comments_blank_lines_and_broken_blocks() {
    let source = "\
# Header
(domain:a.com && dst-port:443) => proxy # inline

broken & line
network:udp
  # internal comment
  && dst-port:443
  => reject # drop quic";

    let parsed = dsl_parser::Parser::new(dsl_cst::CstBackend)
        .recovering()
        .parse(source);
    let root = parsed.syntax().unwrap().root();
    let formatted = crate::format_cst(source, root);

    assert_eq!(
        formatted,
        "\
# Header
domain:a.com && dst-port:443 => proxy # inline

broken & line
# internal comment
network:udp && dst-port:443 => reject # drop quic"
    );
}

#[test]
fn formats_catch_all_wildcard_rules() {
    let rules = vec![
        Rule::new(
            RuleMatcher::DomainSuffix("local".to_owned()),
            RouteAction::Direct,
        ),
        Rule::new(RuleMatcher::Match, RouteAction::Proxy),
    ];

    assert_eq!(
        format_rules(&rules),
        "domain-suffix:local => direct\n* => proxy"
    );

    #[cfg(feature = "cst")]
    {
        let source = "(*)\n  => proxy # fallback";
        let parsed = dsl_parser::Parser::new(dsl_cst::CstBackend)
            .recovering()
            .parse(source);
        let root = parsed.syntax().unwrap().root();
        assert_eq!(crate::format_cst(source, root), "* => proxy # fallback");
    }
}
