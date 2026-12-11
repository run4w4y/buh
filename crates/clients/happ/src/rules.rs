use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use clients_core::{ImportedRules, RuleImportError, is_valid_domain_token};
use domain::{
    BucketRouteOrder, ConfigDiagnostic, DiagnosticSeverity, DomainStrategyHint, GeoTagKind,
    MatcherOption, RouteAction, Rule, RuleMatcher, parse_ip_or_cidr,
};
use rules_opt::{BucketPlan, CompiledRuleSet};
use serde::{Deserialize, Serialize};

/// Maximum number of compacted entries inlined from a single `RuleSet` into Happ's routing JSON.
pub(crate) const HAPP_INLINE_LIMIT: usize = 500;

/// Happ routing profile JSON schema (carried via `happ://routing/onadd/<base64>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct HappRoutingProfile {
    pub name: String,
    pub global_proxy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_order: Option<String>,
    #[serde(default = "default_domain_strategy")]
    pub domain_strategy: String,
    #[serde(default)]
    pub direct_sites: Vec<String>,
    #[serde(default)]
    pub direct_ip: Vec<String>,
    #[serde(default)]
    pub proxy_sites: Vec<String>,
    #[serde(default)]
    pub proxy_ip: Vec<String>,
    #[serde(default)]
    pub block_sites: Vec<String>,
    #[serde(default)]
    pub block_ip: Vec<String>,
}

fn default_domain_strategy() -> String {
    "IPIfNonMatch".to_owned()
}

impl HappRoutingProfile {
    pub(crate) fn is_non_empty(&self) -> bool {
        self.global_proxy == "true"
            || !self.direct_sites.is_empty()
            || !self.direct_ip.is_empty()
            || !self.proxy_sites.is_empty()
            || !self.proxy_ip.is_empty()
            || !self.block_sites.is_empty()
            || !self.block_ip.is_empty()
    }
}

pub(crate) fn lower_rules_to_happ(
    profile_name: &str,
    rules: &[Rule],
    rule_sets: &BTreeMap<String, CompiledRuleSet>,
    bucket_plan: Option<&BucketPlan>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) -> HappRoutingProfile {
    let route_order = bucket_plan.map(|plan| plan.route_order.as_ref().to_owned());
    let domain_strategy = match bucket_plan.map(|plan| plan.domain_strategy) {
        Some(DomainStrategyHint::AsIs) => "AsIs".to_owned(),
        Some(DomainStrategyHint::IpIfNonMatch) | None => default_domain_strategy(),
    };
    let global_proxy = match bucket_plan.map(|plan| plan.fallback_action) {
        Some(RouteAction::Proxy) => "true".to_owned(),
        _ => "false".to_owned(),
    };

    let mut routing = HappRoutingProfile {
        name: profile_name.to_owned(),
        global_proxy,
        route_order,
        domain_strategy,
        direct_sites: Vec::new(),
        direct_ip: Vec::new(),
        proxy_sites: Vec::new(),
        proxy_ip: Vec::new(),
        block_sites: Vec::new(),
        block_ip: Vec::new(),
    };

    for rule in rules {
        match &rule.matcher {
            RuleMatcher::Match => match rule.action {
                RouteAction::Proxy => routing.global_proxy = "true".to_owned(),
                RouteAction::Direct => routing.global_proxy = "false".to_owned(),
                RouteAction::Reject => diagnostics.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "unsupported-happ-catchall".to_owned(),
                    message: "Happ does not support `* => reject` catch-all action; skipped"
                        .to_owned(),
                }),
            },
            RuleMatcher::RuleSet { name, .. } => {
                lower_rule_set_into_happ(name, rule.action, rule_sets, &mut routing, diagnostics);
            }
            other => {
                push_leaf_matcher(other, rule.action, &mut routing, Some(diagnostics));
            }
        }
    }

    routing
}

fn lower_rule_set_into_happ(
    slug: &str,
    action: RouteAction,
    rule_sets: &BTreeMap<String, CompiledRuleSet>,
    routing: &mut HappRoutingProfile,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    let Some(feed) = rule_sets.get(slug) else {
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: "unresolved-rule-set".to_owned(),
            message: format!("rule-set `@{slug}` could not be expanded for Happ"),
        });
        return;
    };

    // Prefer compact native `geosite:<tag>` / `geoip:<tag>` when geo_alias is present
    // and the feed is either large or not materialized locally.
    if let Some(geo) = &feed.geo_alias
        && (feed.matchers.is_empty() || feed.matchers.len() > HAPP_INLINE_LIMIT)
    {
        let token = geo.to_string();

        match geo.kind {
            GeoTagKind::Geosite => push_site(routing, action, token),
            GeoTagKind::Geoip => push_ip(routing, action, token),
        }

        return;
    }

    if feed.opaque || feed.matchers.len() > HAPP_INLINE_LIMIT {
        return;
    }

    for matcher in &feed.matchers {
        push_leaf_matcher(matcher, action, routing, None);
    }
}

fn push_leaf_matcher(
    matcher: &RuleMatcher,
    action: RouteAction,
    routing: &mut HappRoutingProfile,
    diagnostics: Option<&mut Vec<ConfigDiagnostic>>,
) {
    match matcher {
        RuleMatcher::Domain(d) => push_site(routing, action, format!("full:{d}")),
        RuleMatcher::DomainSuffix(s) => push_site(routing, action, format!("domain:{s}")),
        RuleMatcher::DomainKeyword(k) => push_site(routing, action, k.clone()),
        RuleMatcher::DomainRegex(r) => push_site(routing, action, format!("regexp:{r}")),
        RuleMatcher::IpCidr { cidr, .. } => push_ip(routing, action, cidr.to_string()),
        other => {
            if let Some(diags) = diagnostics {
                let label = other.kind().map_or("compound expression", |k| k.dsl_name());
                diags.push(ConfigDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "unsupported-happ-matcher".to_owned(),
                    message: format!("Happ routing does not support `{label}`; skipped"),
                });
            }
        }
    }
}

fn push_site(routing: &mut HappRoutingProfile, action: RouteAction, entry: String) {
    let bucket = match action {
        RouteAction::Direct => &mut routing.direct_sites,
        RouteAction::Proxy => &mut routing.proxy_sites,
        RouteAction::Reject => &mut routing.block_sites,
    };

    if !bucket.contains(&entry) {
        bucket.push(entry);
    }
}

fn push_ip(routing: &mut HappRoutingProfile, action: RouteAction, entry: String) {
    let bucket = match action {
        RouteAction::Direct => &mut routing.direct_ip,
        RouteAction::Proxy => &mut routing.proxy_ip,
        RouteAction::Reject => &mut routing.block_ip,
    };

    if !bucket.contains(&entry) {
        bucket.push(entry);
    }
}

// ---------------------------------------------------------------------------
// Inbound: Happ routing JSON or `happ://routing/<mode>/<base64>` -> IR
// ---------------------------------------------------------------------------

pub(crate) fn import_happ_rules(
    input: &str,
    _default_action: RouteAction,
) -> Result<ImportedRules, RuleImportError> {
    let trimmed = input.trim();
    let json_text = if let Some(rest) = trimmed
        .strip_prefix("happ://routing/onadd/")
        .or_else(|| trimmed.strip_prefix("happ://routing/add/"))
        .or_else(|| trimmed.strip_prefix("#routing: happ://routing/onadd/"))
    {
        let decoded = BASE64
            .decode(rest.trim())
            .map_err(|err| RuleImportError::Parse(format!("invalid base64 routing URI: {err}")))?;
        String::from_utf8(decoded)
            .map_err(|err| RuleImportError::Parse(format!("invalid UTF-8 routing JSON: {err}")))?
    } else {
        trimmed.to_owned()
    };

    let profile: HappRoutingProfile =
        serde_json::from_str(&json_text).map_err(|err| RuleImportError::Parse(err.to_string()))?;

    let mut rules = Vec::new();
    let mut matchers = Vec::new();
    let mut skipped_lines = 0usize;
    let mut diagnostics = Vec::new();

    let order = profile
        .route_order
        .as_deref()
        .and_then(|raw| {
            raw.trim()
                .to_ascii_lowercase()
                .parse::<BucketRouteOrder>()
                .ok()
        })
        .unwrap_or(BucketRouteOrder::BlockProxyDirect);

    let ordered_buckets: [(&[String], RouteAction, bool); 6] = match order {
        BucketRouteOrder::BlockDirectProxy => [
            (&profile.block_sites, RouteAction::Reject, false),
            (&profile.block_ip, RouteAction::Reject, true),
            (&profile.direct_sites, RouteAction::Direct, false),
            (&profile.direct_ip, RouteAction::Direct, true),
            (&profile.proxy_sites, RouteAction::Proxy, false),
            (&profile.proxy_ip, RouteAction::Proxy, true),
        ],
        BucketRouteOrder::BlockProxyDirect => [
            (&profile.block_sites, RouteAction::Reject, false),
            (&profile.block_ip, RouteAction::Reject, true),
            (&profile.proxy_sites, RouteAction::Proxy, false),
            (&profile.proxy_ip, RouteAction::Proxy, true),
            (&profile.direct_sites, RouteAction::Direct, false),
            (&profile.direct_ip, RouteAction::Direct, true),
        ],
    };

    for (entries, action, is_ip) in ordered_buckets {
        for raw in entries {
            match parse_happ_entry(raw, is_ip) {
                Some(matcher) => {
                    matchers.push(matcher.clone());
                    rules.push(Rule::new(matcher, action));
                }
                None => {
                    skipped_lines += 1;
                    diagnostics.push(ConfigDiagnostic {
                        severity: DiagnosticSeverity::Warning,
                        code: "skipped-happ-entry".to_owned(),
                        message: format!("skipped unsupported Happ routing entry `{raw}`"),
                    });
                }
            }
        }
    }

    if profile.global_proxy.eq_ignore_ascii_case("true") {
        rules.push(Rule::new(RuleMatcher::Match, RouteAction::Proxy));
    }

    Ok(ImportedRules {
        rules,
        matchers,
        skipped_lines,
        diagnostics,
    })
}

fn parse_happ_entry(raw: &str, is_ip: bool) -> Option<RuleMatcher> {
    let trimmed = raw.trim();

    if trimmed.is_empty() {
        return None;
    }

    if let Some(tag) = trimmed.strip_prefix("geosite:") {
        return (!tag.is_empty()).then(|| RuleMatcher::RuleSet {
            name: format!("geosite-{tag}"),
            options: BTreeSet::new(),
        });
    }

    if let Some(tag) = trimmed.strip_prefix("geoip:") {
        return (!tag.is_empty()).then(|| RuleMatcher::RuleSet {
            name: format!("geoip-{tag}"),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        });
    }

    if is_ip {
        return parse_ip_or_cidr(trimmed).map(|cidr| RuleMatcher::IpCidr {
            cidr,
            options: BTreeSet::from([MatcherOption::NoResolve]),
        });
    }

    if let Some(full) = trimmed.strip_prefix("full:") {
        return is_valid_domain_token(full).then(|| RuleMatcher::Domain(full.to_ascii_lowercase()));
    }

    if let Some(domain) = trimmed.strip_prefix("domain:") {
        return is_valid_domain_token(domain)
            .then(|| RuleMatcher::DomainSuffix(domain.to_ascii_lowercase()));
    }

    if let Some(pattern) = trimmed.strip_prefix("regexp:") {
        return (!pattern.is_empty()).then(|| RuleMatcher::DomainRegex(pattern.to_owned()));
    }

    if is_valid_domain_token(trimmed) {
        return Some(RuleMatcher::DomainSuffix(trimmed.to_ascii_lowercase()));
    }

    Some(RuleMatcher::DomainKeyword(trimmed.to_owned()))
}

#[cfg(test)]
mod test {
    use clients_core::RuleDialect;
    use regex::Regex;

    use crate::HappClient;

    use super::*;

    fn eval_happ_site_entry(entry: &str, host: &str) -> bool {
        let lower = host.to_ascii_lowercase();

        if let Some(full) = entry.strip_prefix("full:") {
            return lower == full.to_ascii_lowercase();
        }

        if let Some(suffix) = entry.strip_prefix("domain:") {
            let s = suffix.to_ascii_lowercase();
            return lower == s
                || (lower.len() > s.len()
                    && lower.ends_with(&s)
                    && lower.as_bytes()[lower.len() - s.len() - 1] == b'.');
        }

        if let Some(pattern) = entry.strip_prefix("regexp:") {
            return Regex::new(pattern).expect("valid RE2 regex").is_match(host);
        }

        lower.contains(&entry.to_ascii_lowercase())
    }

    fn eval_happ_profile_domain(profile: &HappRoutingProfile, host: &str) -> RouteAction {
        let order = profile
            .route_order
            .as_deref()
            .and_then(|raw| raw.parse::<BucketRouteOrder>().ok())
            .unwrap_or(BucketRouteOrder::BlockProxyDirect);

        for action in order.precedence() {
            let bucket = match action {
                RouteAction::Reject => &profile.block_sites,
                RouteAction::Proxy => &profile.proxy_sites,
                RouteAction::Direct => &profile.direct_sites,
            };

            if bucket.iter().any(|entry| eval_happ_site_entry(entry, host)) {
                return action;
            }
        }

        if profile.global_proxy.eq_ignore_ascii_case("true") {
            RouteAction::Proxy
        } else {
            RouteAction::Direct
        }
    }

    #[test]
    fn lowers_three_level_interleaved_domain_policy_with_exact_equivalence() {
        let rules = vec![
            Rule::new(
                RuleMatcher::Domain("x.y.z.com".to_owned()),
                RouteAction::Direct,
            ),
            Rule::new(
                RuleMatcher::DomainSuffix("y.z.com".to_owned()),
                RouteAction::Proxy,
            ),
            Rule::new(
                RuleMatcher::DomainSuffix("z.com".to_owned()),
                RouteAction::Direct,
            ),
            Rule::new(RuleMatcher::Match, RouteAction::Proxy),
        ];

        let exported = HappClient.export_rules(&rules, &BTreeMap::new());
        let profile: HappRoutingProfile =
            serde_json::from_str(&exported.content).expect("valid Happ JSON");

        // Both orders tie at 1 resolvable subtraction and produce an exact bucket lowering.
        assert!(profile.route_order.is_some());
        assert_eq!(profile.global_proxy, "true");

        let cases = [
            ("x.y.z.com", RouteAction::Direct),
            ("other.y.z.com", RouteAction::Proxy),
            ("y.z.com", RouteAction::Proxy),
            ("a.z.com", RouteAction::Direct),
            ("z.com", RouteAction::Direct),
            ("example.org", RouteAction::Proxy),
        ];

        for (host, expected) in cases {
            assert_eq!(
                eval_happ_profile_domain(&profile, host),
                expected,
                "mismatch on `{host}` with profile {profile:?}"
            );
        }

        // Unambiguous two-level Direct-before-Proxy selects `block-direct-proxy` with zero regexes.
        let two_level = vec![
            Rule::new(
                RuleMatcher::Domain("api.openai.com".to_owned()),
                RouteAction::Direct,
            ),
            Rule::new(
                RuleMatcher::DomainSuffix("openai.com".to_owned()),
                RouteAction::Proxy,
            ),
        ];
        let two_exported = HappClient.export_rules(&two_level, &BTreeMap::new());
        let two_profile: HappRoutingProfile =
            serde_json::from_str(&two_exported.content).expect("valid Happ JSON");
        assert_eq!(
            two_profile.route_order.as_deref(),
            Some("block-direct-proxy")
        );
        assert_eq!(
            eval_happ_profile_domain(&two_profile, "api.openai.com"),
            RouteAction::Direct
        );
        assert_eq!(
            eval_happ_profile_domain(&two_profile, "chat.openai.com"),
            RouteAction::Proxy
        );
    }

    #[test]
    fn lowers_or_tail_negation_and_imports_route_order_faithfully() {
        let rules = vec![
            Rule::new(
                RuleMatcher::Any(vec![
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RuleMatcher::Domain("chatgpt.com".to_owned()),
                ]),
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
                RuleMatcher::Not(Box::new(RuleMatcher::DomainSuffix("ru".to_owned()))),
                RouteAction::Proxy,
            ),
        ];

        let exported = HappClient.export_rules(&rules, &BTreeMap::new());
        let profile: HappRoutingProfile =
            serde_json::from_str(&exported.content).expect("valid Happ JSON");

        assert_eq!(profile.global_proxy, "true");
        assert_eq!(profile.domain_strategy, "AsIs");
        assert!(profile.direct_sites.contains(&"domain:ru".to_owned()));
        assert!(profile.direct_ip.contains(&"192.168.0.0/16".to_owned()));
        assert!(
            !exported
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Warning)
        );

        // Verify `import_happ_rules` respects `RouteOrder: "block-direct-proxy"`.
        let ordered_json = serde_json::to_string(&HappRoutingProfile {
            name: "test".to_owned(),
            global_proxy: "false".to_owned(),
            route_order: Some("block-direct-proxy".to_owned()),
            domain_strategy: "AsIs".to_owned(),
            direct_sites: vec!["full:api.openai.com".to_owned()],
            direct_ip: Vec::new(),
            proxy_sites: vec!["domain:openai.com".to_owned()],
            proxy_ip: Vec::new(),
            block_sites: vec!["domain:doubleclick.net".to_owned()],
            block_ip: Vec::new(),
        })
        .unwrap();

        let imported = HappClient
            .import_rules(&ordered_json, RouteAction::Proxy)
            .expect("import");
        assert_eq!(imported.rules[0].action, RouteAction::Reject);
        assert_eq!(imported.rules[1].action, RouteAction::Direct);
        assert_eq!(imported.rules[2].action, RouteAction::Proxy);
    }
}
