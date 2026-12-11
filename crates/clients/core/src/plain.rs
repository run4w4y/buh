use std::collections::BTreeSet;

use domain::{
    ConfigDiagnostic, DiagnosticSeverity, MatcherOption, RouteAction, Rule, RuleMatcher,
    RuleSetKind, parse_ip_or_cidr,
};

use crate::ImportedRules;

const MAX_WARNINGS: usize = 12;

/// Parses a plain line-oriented domain/wildcard/CIDR list (such as `.list`, `.txt`,
/// or bare `+.example.com` / `10.0.0.0/8` entries) into canonical matchers and rules.
pub fn parse_plain_list(
    content: &str,
    default_kind: RuleSetKind,
    default_action: RouteAction,
) -> ImportedRules {
    let mut rules = Vec::new();
    let mut matchers = Vec::new();
    let mut skipped_lines = 0usize;
    let mut diagnostics = Vec::new();

    for raw in content.lines() {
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

        match parse_plain_entry(cleaned, default_kind) {
            Some(matcher) => {
                rules.push(Rule::new(matcher.clone(), default_action));
                matchers.push(matcher);
            }
            None => {
                skipped_lines += 1;

                if diagnostics.len() < MAX_WARNINGS {
                    diagnostics.push(ConfigDiagnostic {
                        severity: DiagnosticSeverity::Warning,
                        code: "skipped-entry".to_owned(),
                        message: format!("skipped unsupported list entry `{cleaned}`"),
                    });
                }
            }
        }
    }

    if skipped_lines > MAX_WARNINGS {
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: "skipped-entries-truncated".to_owned(),
            message: format!(
                "... and {} more skipped entries",
                skipped_lines - MAX_WARNINGS
            ),
        });
    }

    ImportedRules {
        rules,
        matchers,
        skipped_lines,
        diagnostics,
    }
}

pub fn parse_plain_entry(line: &str, default_kind: RuleSetKind) -> Option<RuleMatcher> {
    if let Some(cidr) = parse_ip_or_cidr(line) {
        return Some(RuleMatcher::IpCidr {
            cidr,
            options: BTreeSet::from([MatcherOption::NoResolve]),
        });
    }

    if default_kind == RuleSetKind::IpCidr {
        return None;
    }

    let stripped = line.trim_matches('\'').trim_matches('"');

    if let Some(suffix) = stripped
        .strip_prefix("+.")
        .or_else(|| stripped.strip_prefix("*."))
        .or_else(|| stripped.strip_prefix('.'))
    {
        return is_valid_domain_token(suffix)
            .then(|| RuleMatcher::DomainSuffix(suffix.to_ascii_lowercase()));
    }

    if let Some(full) = stripped.strip_prefix("full:") {
        return is_valid_domain_token(full).then(|| RuleMatcher::Domain(full.to_ascii_lowercase()));
    }

    if let Some(domain) = stripped.strip_prefix("domain:") {
        return is_valid_domain_token(domain)
            .then(|| RuleMatcher::DomainSuffix(domain.to_ascii_lowercase()));
    }

    if let Some(keyword) = stripped.strip_prefix("keyword:") {
        let trimmed = keyword.trim();
        return (!trimmed.is_empty()).then(|| RuleMatcher::DomainKeyword(trimmed.to_owned()));
    }

    if let Some(regex) = stripped.strip_prefix("regexp:") {
        let trimmed = regex.trim();
        return (!trimmed.is_empty()).then(|| RuleMatcher::DomainRegex(trimmed.to_owned()));
    }

    is_valid_domain_token(stripped).then(|| RuleMatcher::Domain(stripped.to_ascii_lowercase()))
}

pub fn strip_inline_comment(line: &str) -> &str {
    if line.starts_with("DOMAIN-REGEX,") || line.starts_with("regexp:") {
        return line.trim();
    }

    line.split(" #")
        .next()
        .unwrap_or(line)
        .split(" //")
        .next()
        .unwrap_or(line)
        .trim()
}

pub fn is_valid_domain_token(candidate: &str) -> bool {
    !candidate.is_empty()
        && candidate.contains('.')
        && !candidate.starts_with('.')
        && !candidate.ends_with('.')
        && candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
