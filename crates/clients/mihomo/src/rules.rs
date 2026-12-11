use std::borrow::Cow;
use std::collections::BTreeSet;

use clients_core::{
    ImportedRules, RenderError, RuleImportError, parse_plain_entry, strip_inline_comment,
};
use domain::{
    ConfigDiagnostic, DiagnosticSeverity, GeoTagKind, MatcherKind, MatcherOption, RouteAction,
    Rule, RuleMatcher, RuleSetKind,
};
use ipnet::IpNet;
use rules_opt::CompiledRuleSet;
use serde::Deserialize;

use crate::PROXY_GROUP_PERSONAL;

const MAX_IMPORT_WARNINGS: usize = 12;

/// Maps a canonical leaf matcher to its Mihomo/Clash rule directive tag.
pub(crate) fn mihomo_directive(matcher: &RuleMatcher) -> Option<&'static str> {
    match matcher {
        RuleMatcher::Domain(_) => Some("DOMAIN"),
        RuleMatcher::DomainSuffix(_) => Some("DOMAIN-SUFFIX"),
        RuleMatcher::DomainKeyword(_) => Some("DOMAIN-KEYWORD"),
        RuleMatcher::DomainRegex(_) => Some("DOMAIN-REGEX"),
        RuleMatcher::IpCidr {
            cidr: IpNet::V4(_), ..
        } => Some("IP-CIDR"),
        RuleMatcher::IpCidr {
            cidr: IpNet::V6(_), ..
        } => Some("IP-CIDR6"),
        RuleMatcher::SrcIpCidr(_) => Some("SRC-IP-CIDR"),
        RuleMatcher::DstPort(_) => Some("DST-PORT"),
        RuleMatcher::SrcPort(_) => Some("SRC-PORT"),
        RuleMatcher::Network(_) => Some("NETWORK"),
        RuleMatcher::ProcessName(_) => Some("PROCESS-NAME"),
        RuleMatcher::RuleSet { .. } => Some("RULE-SET"),
        RuleMatcher::Match | RuleMatcher::All(_) | RuleMatcher::Any(_) | RuleMatcher::Not(_) => {
            None
        }
    }
}

pub(crate) fn matcher_kind_from_mihomo(directive: &str) -> Option<MatcherKind> {
    match directive.trim().to_ascii_uppercase().as_str() {
        "DOMAIN" => Some(MatcherKind::Domain),
        "DOMAIN-SUFFIX" => Some(MatcherKind::DomainSuffix),
        "DOMAIN-KEYWORD" => Some(MatcherKind::DomainKeyword),
        "DOMAIN-REGEX" => Some(MatcherKind::DomainRegex),
        "IP-CIDR" | "IP-CIDR6" => Some(MatcherKind::IpCidr),
        "SRC-IP-CIDR" => Some(MatcherKind::SrcIpCidr),
        "DST-PORT" => Some(MatcherKind::DstPort),
        "SRC-PORT" => Some(MatcherKind::SrcPort),
        "NETWORK" => Some(MatcherKind::Network),
        "PROCESS-NAME" => Some(MatcherKind::ProcessName),
        "RULE-SET" => Some(MatcherKind::RuleSet),
        _ => None,
    }
}

pub(crate) fn lower_rule(rule: &Rule) -> Result<String, RenderError> {
    let target = lower_action(rule.action);

    if let Some((kind, value, no_resolve)) = leaf_parts(&rule.matcher) {
        return Ok(if no_resolve {
            format!(
                "{kind},{value},{target},{}",
                MatcherOption::NoResolve.dsl_name()
            )
        } else {
            format!("{kind},{value},{target}")
        });
    }

    match &rule.matcher {
        RuleMatcher::Match => Ok(format!("MATCH,{target}")),
        RuleMatcher::All(items) => {
            let expr = lower_combinator_items("AND", items)?;
            Ok(format!("{expr},{target}"))
        }
        RuleMatcher::Any(items) => {
            let expr = lower_combinator_items("OR", items)?;
            Ok(format!("{expr},{target}"))
        }
        RuleMatcher::Not(inner) => {
            let clause = lower_clause(inner)?;
            Ok(format!("NOT,({clause}),{target}"))
        }
        _ => unreachable!("all leaf matchers handled by leaf_parts"),
    }
}

/// Classifies a compiled rule-set into Mihomo's optimal `rule-providers` `behavior`
/// (`domain`, `ipcidr`, or `classical`) and formats it as `format: text`.
pub(crate) fn render_feed_text(feed: &CompiledRuleSet) -> (&'static str, String) {
    if feed.opaque && feed.matchers.is_empty() {
        let inferred = feed.hint_kind.or_else(|| {
            feed.geo_alias.as_ref().map(|tag| match tag.kind {
                GeoTagKind::Geosite => RuleSetKind::Domain,
                GeoTagKind::Geoip => RuleSetKind::IpCidr,
            })
        });

        let behavior = match inferred {
            Some(RuleSetKind::Domain) => "domain",
            Some(RuleSetKind::IpCidr) => "ipcidr",
            None => "classical",
        };

        return (behavior, String::new());
    }

    let all_domain = !feed.matchers.is_empty()
        && feed
            .matchers
            .iter()
            .all(|m| matches!(m, RuleMatcher::Domain(_) | RuleMatcher::DomainSuffix(_)));

    if all_domain {
        let mut lines = Vec::with_capacity(feed.matchers.len());

        for m in &feed.matchers {
            match m {
                RuleMatcher::Domain(d) => lines.push(d.clone()),
                RuleMatcher::DomainSuffix(s) => lines.push(format!("+.{s}")),
                _ => {}
            }
        }

        return ("domain", lines.join("\n"));
    }

    let all_ip = !feed.matchers.is_empty()
        && feed
            .matchers
            .iter()
            .all(|m| matches!(m, RuleMatcher::IpCidr { .. }));

    if all_ip {
        let lines: Vec<String> = feed
            .matchers
            .iter()
            .filter_map(|m| match m {
                RuleMatcher::IpCidr { cidr, .. } => Some(cidr.to_string()),
                _ => None,
            })
            .collect();

        return ("ipcidr", lines.join("\n"));
    }

    let mut lines = Vec::new();

    for m in &feed.matchers {
        if let Some((kind, value, no_resolve)) = leaf_parts(m) {
            if no_resolve {
                lines.push(format!(
                    "{kind},{value},{}",
                    MatcherOption::NoResolve.dsl_name()
                ));
            } else {
                lines.push(format!("{kind},{value}"));
            }
        } else if let Ok(expr) = lower_headless_combinator(m) {
            lines.push(expr);
        }
    }

    ("classical", lines.join("\n"))
}

fn lower_headless_combinator(matcher: &RuleMatcher) -> Result<String, RenderError> {
    match matcher {
        RuleMatcher::All(items) => lower_combinator_items("AND", items),
        RuleMatcher::Any(items) => lower_combinator_items("OR", items),
        RuleMatcher::Not(inner) => Ok(format!("NOT,({})", lower_clause(inner)?)),
        _ => Err(RenderError::UnsupportedRule(
            "unsupported matcher inside classical rule-provider".to_owned(),
        )),
    }
}

fn leaf_parts(matcher: &RuleMatcher) -> Option<(&'static str, Cow<'_, str>, bool)> {
    let kind = mihomo_directive(matcher)?;
    let (_, value, options) = matcher.as_leaf()?;

    Some((kind, value, options.contains(&MatcherOption::NoResolve)))
}

fn lower_action(action: RouteAction) -> &'static str {
    match action {
        RouteAction::Proxy => PROXY_GROUP_PERSONAL,
        RouteAction::Direct => "DIRECT",
        RouteAction::Reject => "REJECT",
    }
}

fn lower_combinator_items(op: &str, items: &[RuleMatcher]) -> Result<String, RenderError> {
    if items.is_empty() {
        return Err(RenderError::UnsupportedRule(format!(
            "empty {op} matcher list"
        )));
    }

    let clauses: Result<Vec<String>, RenderError> = items.iter().map(lower_clause).collect();

    Ok(format!("{op},({})", clauses?.join(",")))
}

fn lower_clause(matcher: &RuleMatcher) -> Result<String, RenderError> {
    if let Some((kind, value, no_resolve)) = leaf_parts(matcher) {
        return Ok(if no_resolve {
            format!("({kind},{value},{})", MatcherOption::NoResolve.dsl_name())
        } else {
            format!("({kind},{value})")
        });
    }

    match matcher {
        RuleMatcher::Match => Err(RenderError::UnsupportedRule(
            "catch-all `*` cannot be used inside a combinator".to_owned(),
        )),
        RuleMatcher::All(items) => Ok(format!("({})", lower_combinator_items("AND", items)?)),
        RuleMatcher::Any(items) => Ok(format!("({})", lower_combinator_items("OR", items)?)),
        RuleMatcher::Not(inner) => Ok(format!("(NOT,({}))", lower_clause(inner)?)),
        _ => unreachable!("all leaf matchers handled by leaf_parts"),
    }
}

// ---------------------------------------------------------------------------
// Inbound: Mihomo YAML / classical rules / rule-provider payload -> IR
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct MihomoYamlDoc {
    #[serde(default)]
    payload: Vec<String>,
    #[serde(default)]
    rules: Vec<String>,
}

pub(crate) fn import_mihomo_rules(
    input: &str,
    default_action: RouteAction,
) -> Result<ImportedRules, RuleImportError> {
    let lines: Vec<String> = match serde_yaml_ng::from_str::<MihomoYamlDoc>(input) {
        Ok(doc) if !doc.rules.is_empty() => doc.rules,
        Ok(doc) if !doc.payload.is_empty() => doc.payload,
        _ => input.lines().map(str::to_owned).collect(),
    };

    let mut rules = Vec::new();
    let mut matchers = Vec::new();
    let mut skipped_lines = 0usize;
    let mut diagnostics = Vec::new();

    for raw in lines {
        let trimmed = raw.trim();

        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("//")
            || trimmed.starts_with(';')
        {
            continue;
        }

        let cleaned = strip_inline_comment(trimmed);
        if cleaned.is_empty() {
            continue;
        }

        if let Some(rule) = parse_mihomo_line(cleaned, default_action) {
            matchers.push(rule.matcher.clone());
            rules.push(rule);
        } else {
            skipped_lines += 1;

            if diagnostics.len() < MAX_IMPORT_WARNINGS {
                diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "skipped-mihomo-rule".to_owned(),
                    message: format!("skipped unsupported Mihomo rule `{cleaned}`"),
                });
            }
        }
    }

    if skipped_lines > MAX_IMPORT_WARNINGS {
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: "skipped-entries-truncated".to_owned(),
            message: format!(
                "... and {} more skipped Mihomo entries",
                skipped_lines - MAX_IMPORT_WARNINGS
            ),
        });
    }

    Ok(ImportedRules {
        rules,
        matchers,
        skipped_lines,
        diagnostics,
    })
}

fn parse_mihomo_line(line: &str, default_action: RouteAction) -> Option<Rule> {
    // 1. Compound combinators: `AND,(...),TARGET`, `OR,(...),TARGET`, `NOT,(...),TARGET`
    if let Some((prefix, rest)) = line.split_once(',') {
        let upper = prefix.trim().to_ascii_uppercase();

        if matches!(upper.as_str(), "AND" | "OR" | "NOT") && rest.trim_start().starts_with('(') {
            return parse_combinator_rule(&upper, rest.trim(), default_action);
        }

        if upper == "MATCH" {
            let action = parse_mihomo_action(rest.trim()).unwrap_or(default_action);
            return Some(Rule::new(RuleMatcher::Match, action));
        }

        if let Some(kind) = matcher_kind_from_mihomo(&upper) {
            let parts: Vec<&str> = rest.split(',').map(str::trim).collect();
            let value = parts.first().copied().unwrap_or_default();
            let tail = &parts[1..];

            let options: BTreeSet<MatcherOption> = tail
                .iter()
                .filter_map(|opt| MatcherOption::from_dsl_name(opt))
                .filter(|&opt| kind.supports_option(opt))
                .collect();
            let action = tail
                .iter()
                .find(|opt| MatcherOption::from_dsl_name(opt).is_none())
                .and_then(|target| parse_mihomo_action(target))
                .unwrap_or(default_action);

            let matcher = kind.parse_upstream_matcher(value, options).ok()?;

            return Some(Rule::new(matcher, action));
        }
    }

    // 2. Fallback: plain domain / wildcard / CIDR entry (as used in Mihomo `domain`/`ipcidr` providers).
    let matcher = parse_plain_entry(line, RuleSetKind::Domain)?;
    Some(Rule::new(matcher, default_action))
}

fn parse_mihomo_action(target: &str) -> Option<RouteAction> {
    match target.trim().to_ascii_uppercase().as_str() {
        "DIRECT" => Some(RouteAction::Direct),
        "REJECT" | "REJECT-DROP" | "PASS" => Some(RouteAction::Reject),
        "" => None,
        // Any named proxy group (PROXY, PERSONAL, AUTO-BEST, etc.) maps to Proxy.
        _ => Some(RouteAction::Proxy),
    }
}

fn parse_combinator_rule(op: &str, body: &str, default_action: RouteAction) -> Option<Rule> {
    let (inner, after) = split_balanced_parens(body)?;
    let action = after
        .trim()
        .strip_prefix(',')
        .and_then(|rest| parse_mihomo_action(rest.split(',').next().unwrap_or("")))
        .unwrap_or(default_action);

    let matcher = parse_combinator_expr(op, inner)?;
    Some(Rule::new(matcher, action))
}

fn parse_combinator_expr(op: &str, inner: &str) -> Option<RuleMatcher> {
    let clauses = split_top_level_clauses(inner)?;

    match op {
        "NOT" => {
            if clauses.len() != 1 {
                return None;
            }

            Some(RuleMatcher::Not(Box::new(parse_clause(clauses[0])?)))
        }
        "AND" => {
            let items: Option<Vec<RuleMatcher>> = clauses.into_iter().map(parse_clause).collect();
            let items = items?;
            (!items.is_empty()).then_some(RuleMatcher::All(items))
        }
        "OR" => {
            let items: Option<Vec<RuleMatcher>> = clauses.into_iter().map(parse_clause).collect();
            let items = items?;
            (!items.is_empty()).then_some(RuleMatcher::Any(items))
        }
        _ => None,
    }
}

fn parse_clause(raw: &str) -> Option<RuleMatcher> {
    let trimmed = raw.trim();
    let unwrapped = trimmed
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(trimmed)
        .trim();

    let (directive, rest) = unwrapped.split_once(',')?;
    let upper = directive.trim().to_ascii_uppercase();

    if matches!(upper.as_str(), "AND" | "OR" | "NOT") {
        let (inner, _) = split_balanced_parens(rest.trim())?;
        return parse_combinator_expr(&upper, inner);
    }

    let kind = matcher_kind_from_mihomo(&upper)?;
    let parts: Vec<&str> = rest.split(',').map(str::trim).collect();
    let value = parts.first().copied().unwrap_or_default();
    let options: BTreeSet<MatcherOption> = parts
        .iter()
        .skip(1)
        .filter_map(|opt| MatcherOption::from_dsl_name(opt))
        .filter(|&opt| kind.supports_option(opt))
        .collect();

    kind.parse_upstream_matcher(value, options).ok()
}

fn split_balanced_parens(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'(') {
        return None;
    }

    let mut depth = 0usize;

    for (idx, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&input[1..idx], &input[idx + 1..]));
                }
            }
            _ => {}
        }
    }

    None
}

fn split_top_level_clauses(input: &str) -> Option<Vec<&str>> {
    let mut clauses = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;

    for (idx, b) in input.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    return None;
                }

                depth -= 1;
            }
            b',' if depth == 0 => {
                let part = input[start..idx].trim();
                if !part.is_empty() {
                    clauses.push(part);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }

    if depth != 0 {
        return None;
    }

    let tail = input[start..].trim();
    if !tail.is_empty() {
        clauses.push(tail);
    }

    Some(clauses)
}

#[cfg(test)]
mod test {
    use rules_opt::compact_matchers;

    use super::*;

    #[test]
    fn preserves_no_resolve_inside_logical_combinators_and_round_trips() {
        let rule = Rule::new(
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
        );

        let line = lower_rule(&rule).expect("lower Mihomo rule");
        assert_eq!(
            line,
            "AND,((OR,((DOMAIN-SUFFIX,openai.com),(DOMAIN,chatgpt.com))),(NOT,((IP-CIDR6,::1/128,no-resolve)))),PERSONAL"
        );

        let imported = import_mihomo_rules(&line, RouteAction::Direct).expect("re-import");
        assert_eq!(imported.rules, vec![rule]);
    }

    #[test]
    fn classical_feed_emits_compound_matchers_without_trailing_target() {
        let compiled = compact_matchers(
            "mixed",
            None,
            &[
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RuleMatcher::All(vec![
                    RuleMatcher::Network(domain::TransportProtocol::Udp),
                    RuleMatcher::DstPort(domain::PortSpec::Single(5353)),
                ]),
            ],
        );

        let (behavior, body) = render_feed_text(&compiled);
        assert_eq!(behavior, "classical");
        assert!(body.contains("DOMAIN-SUFFIX,openai.com"));
        assert!(body.contains("AND,((NETWORK,udp),(DST-PORT,5353))"));
    }
}
