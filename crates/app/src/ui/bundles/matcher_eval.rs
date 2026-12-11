use std::borrow::Cow;
use std::net::IpAddr;

use domain::{BundleItem, PortSpec, RouteAction, Rule, RuleBundle, RuleMatcher, TransportProtocol};
use dsl_fmt::{FormatOptions, RuleDoc, expr_from_matcher, format_rule_doc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Probe {
    pub host: Option<String>,
    pub ip: Option<IpAddr>,
    pub port: Option<u16>,
    pub proto: Option<TransportProtocol>,
}

impl Probe {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            return None;
        }

        let mut rest = trimmed;
        let mut proto = None;
        let mut default_port = None;

        if let Some((scheme, after)) = rest.split_once("://") {
            match scheme.to_ascii_lowercase().as_str() {
                "tcp" => proto = Some(TransportProtocol::Tcp),
                "udp" => proto = Some(TransportProtocol::Udp),
                "http" => default_port = Some(80),
                "https" => default_port = Some(443),
                _ => {}
            }
            rest = after;
        }

        let authority = rest.split('/').next().unwrap_or(rest).trim();

        if authority.is_empty() {
            return None;
        }

        if let Ok(port_only) = authority.parse::<u16>()
            && port_only > 0
        {
            return Some(Self {
                host: None,
                ip: None,
                port: Some(port_only),
                proto,
            });
        }

        let (host_part, explicit_port) = split_host_port(authority);
        let port = explicit_port.or(default_port);

        if let Ok(ip) = host_part.parse::<IpAddr>() {
            return Some(Self {
                host: None,
                ip: Some(ip),
                port,
                proto,
            });
        }

        let clean_host = host_part.trim_end_matches('.').to_ascii_lowercase();

        if clean_host.is_empty() {
            return None;
        }

        Some(Self {
            host: Some(clean_host),
            ip: None,
            port,
            proto,
        })
    }
}

fn split_host_port(authority: &str) -> (&str, Option<u16>) {
    if let Some(bracketed) = authority.strip_prefix('[')
        && let Some((ipv6, tail)) = bracketed.split_once(']')
    {
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0);
        return (ipv6, port);
    }

    if authority.matches(':').count() == 1
        && let Some((host, port_str)) = authority.rsplit_once(':')
        && let Ok(port) = port_str.parse::<u16>()
        && port > 0
    {
        return (host, Some(port));
    }

    (authority, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EvalOutcome {
    Matched,
    Unmatched,
    Indeterminate,
}

fn eval_matcher(matcher: &RuleMatcher, probe: &Probe, skipped_sets: &mut usize) -> EvalOutcome {
    match matcher {
        RuleMatcher::Domain(expected) => match probe.host.as_deref() {
            Some(host) if host.eq_ignore_ascii_case(expected.trim_end_matches('.')) => {
                EvalOutcome::Matched
            }
            Some(_) => EvalOutcome::Unmatched,
            None => EvalOutcome::Unmatched,
        },
        RuleMatcher::DomainSuffix(suffix) => {
            let clean = suffix.trim().trim_start_matches('.').trim_end_matches('.');

            if clean.is_empty() {
                return EvalOutcome::Unmatched;
            }

            let Some(host) = probe.host.as_deref() else {
                return EvalOutcome::Unmatched;
            };

            let lower_suffix = clean.to_ascii_lowercase();

            if host == lower_suffix
                || (host.len() > lower_suffix.len()
                    && host.ends_with(&lower_suffix)
                    && host.as_bytes()[host.len() - lower_suffix.len() - 1] == b'.')
            {
                EvalOutcome::Matched
            } else {
                EvalOutcome::Unmatched
            }
        }
        RuleMatcher::DomainKeyword(keyword) => {
            let needle = keyword.trim().to_ascii_lowercase();

            if needle.is_empty() {
                return EvalOutcome::Unmatched;
            }

            match probe.host.as_deref() {
                Some(host) if host.contains(&needle) => EvalOutcome::Matched,
                _ => EvalOutcome::Unmatched,
            }
        }
        RuleMatcher::IpCidr { cidr, .. } => match probe.ip {
            Some(ip) if cidr.contains(&ip) => EvalOutcome::Matched,
            _ => EvalOutcome::Unmatched,
        },
        RuleMatcher::DstPort(spec) => match probe.port {
            Some(port) if port_matches(*spec, port) => EvalOutcome::Matched,
            _ => EvalOutcome::Unmatched,
        },
        RuleMatcher::Network(expected) => match probe.proto {
            Some(actual) if actual == *expected => EvalOutcome::Matched,
            _ => EvalOutcome::Unmatched,
        },
        RuleMatcher::Match => EvalOutcome::Matched,
        RuleMatcher::RuleSet { .. } => {
            *skipped_sets += 1;
            EvalOutcome::Indeterminate
        }
        RuleMatcher::DomainRegex(_)
        | RuleMatcher::SrcIpCidr(_)
        | RuleMatcher::SrcPort(_)
        | RuleMatcher::ProcessName(_) => EvalOutcome::Indeterminate,
        RuleMatcher::Not(inner) => match eval_matcher(inner, probe, skipped_sets) {
            EvalOutcome::Matched => EvalOutcome::Unmatched,
            EvalOutcome::Unmatched => EvalOutcome::Matched,
            EvalOutcome::Indeterminate => EvalOutcome::Indeterminate,
        },
        RuleMatcher::All(children) => {
            let mut saw_indeterminate = false;

            for child in children {
                match eval_matcher(child, probe, skipped_sets) {
                    EvalOutcome::Matched => {}
                    EvalOutcome::Unmatched => return EvalOutcome::Unmatched,
                    EvalOutcome::Indeterminate => saw_indeterminate = true,
                }
            }

            if saw_indeterminate {
                EvalOutcome::Indeterminate
            } else {
                EvalOutcome::Matched
            }
        }
        RuleMatcher::Any(children) => {
            let mut saw_indeterminate = false;

            for child in children {
                match eval_matcher(child, probe, skipped_sets) {
                    EvalOutcome::Matched => return EvalOutcome::Matched,
                    EvalOutcome::Unmatched => {}
                    EvalOutcome::Indeterminate => saw_indeterminate = true,
                }
            }

            if saw_indeterminate {
                EvalOutcome::Indeterminate
            } else {
                EvalOutcome::Unmatched
            }
        }
    }
}

fn port_matches(spec: PortSpec, port: u16) -> bool {
    match spec {
        PortSpec::Single(target) => target == port,
        PortSpec::Range { start, end } => (start..=end).contains(&port),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PipelineHit {
    pub bundle_slug: String,
    pub bundle_name: String,
    pub bundle_position: usize,
    pub rule_position: usize,
    pub action: RouteAction,
    pub rule_preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PipelineTrace {
    pub query: String,
    pub hit: Option<PipelineHit>,
    pub skipped_rule_sets: usize,
    pub bundles_checked: usize,
}

pub(super) fn evaluate_pipeline(bundles: &[RuleBundle], raw_query: &str) -> Option<PipelineTrace> {
    let probe = Probe::parse(raw_query)?;
    let mut skipped_rule_sets = 0;

    for (bundle_idx, bundle) in bundles.iter().enumerate() {
        let mut rule_idx = 0usize;

        for item in &bundle.items {
            let BundleItem::Rule(rule) = item else {
                continue;
            };

            if eval_matcher(&rule.matcher, &probe, &mut skipped_rule_sets) == EvalOutcome::Matched {
                let preview = format_single_rule(rule);

                return Some(PipelineTrace {
                    query: raw_query.trim().to_owned(),
                    hit: Some(PipelineHit {
                        bundle_slug: bundle.slug.clone(),
                        bundle_name: bundle.name.clone(),
                        bundle_position: bundle_idx + 1,
                        rule_position: rule_idx + 1,
                        action: rule.action,
                        rule_preview: preview,
                    }),
                    skipped_rule_sets,
                    bundles_checked: bundle_idx + 1,
                });
            }

            rule_idx += 1;
        }
    }

    Some(PipelineTrace {
        query: raw_query.trim().to_owned(),
        hit: None,
        skipped_rule_sets,
        bundles_checked: bundles.len(),
    })
}

pub(super) fn format_single_rule(rule: &Rule) -> String {
    let doc = RuleDoc {
        expr: expr_from_matcher(&rule.matcher),
        action: Cow::Borrowed(rule.action.as_ref()),
        comment: None,
    };

    format_rule_doc(&doc, FormatOptions::single_line())
}

pub(crate) fn action_counts(items: &[BundleItem]) -> (usize, usize, usize) {
    let mut proxy = 0;
    let mut direct = 0;
    let mut reject = 0;

    for item in items {
        let BundleItem::Rule(rule) = item else {
            continue;
        };

        match rule.action {
            RouteAction::Proxy => proxy += 1,
            RouteAction::Direct => direct += 1,
            RouteAction::Reject => reject += 1,
        }
    }

    (proxy, direct, reject)
}

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;

    use domain::MatcherOption;

    use super::*;

    fn bundle(slug: &str, rules: Vec<Rule>) -> RuleBundle {
        RuleBundle::builder()
            .slug(slug)
            .name(slug.to_uppercase())
            .items(rules.into_iter().map(BundleItem::Rule).collect())
            .build()
    }

    #[test]
    fn domain_suffix_respects_label_boundary() {
        let bundles = vec![bundle(
            "ai",
            vec![Rule::new(
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RouteAction::Proxy,
            )],
        )];

        let hit = evaluate_pipeline(&bundles, "api.openai.com").expect("trace");
        assert_eq!(hit.hit.as_ref().map(|h| h.bundle_slug.as_str()), Some("ai"));

        let miss = evaluate_pipeline(&bundles, "notopenai.com").expect("trace");
        assert!(miss.hit.is_none());
    }

    #[test]
    fn compound_ip_cidr_and_port_with_scheme() {
        let bundles = vec![bundle(
            "lan",
            vec![Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::IpCidr {
                        cidr: "10.0.0.0/8".parse().expect("valid cidr"),
                        options: BTreeSet::from([MatcherOption::NoResolve]),
                    },
                    RuleMatcher::DstPort(PortSpec::Single(443)),
                ]),
                RouteAction::Direct,
            )],
        )];

        let hit = evaluate_pipeline(&bundles, "https://10.1.2.3/status").expect("trace");
        assert_eq!(
            hit.hit.as_ref().map(|h| h.action),
            Some(RouteAction::Direct)
        );

        let wrong_port = evaluate_pipeline(&bundles, "http://10.1.2.3/status").expect("trace");
        assert!(wrong_port.hit.is_none());
    }

    #[test]
    fn first_match_wins_and_counts_skipped_rule_sets() {
        let bundles = vec![
            bundle(
                "first",
                vec![Rule::new(
                    RuleMatcher::RuleSet {
                        name: "remote-list".to_owned(),
                        options: BTreeSet::new(),
                    },
                    RouteAction::Reject,
                )],
            ),
            bundle(
                "second",
                vec![Rule::new(
                    RuleMatcher::Domain("example.com".to_owned()),
                    RouteAction::Proxy,
                )],
            ),
            bundle(
                "third",
                vec![Rule::new(
                    RuleMatcher::DomainSuffix("example.com".to_owned()),
                    RouteAction::Direct,
                )],
            ),
        ];

        let trace = evaluate_pipeline(&bundles, "example.com").expect("trace");
        let hit = trace.hit.expect("should match second bundle");

        assert_eq!(hit.bundle_slug, "second");
        assert_eq!(hit.bundle_position, 2);
        assert_eq!(trace.skipped_rule_sets, 1);
        assert_eq!(trace.bundles_checked, 2);
    }
}
