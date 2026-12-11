use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use domain::{
    ConfigDiagnostic, DiagnosticSeverity, GeoTag, ImportTarget, MatcherOption, PortSpec,
    RuleMatcher, RuleSetItem,
};
use ipnet::IpNet;
use radix_trie::Trie;
use range_set_blaze::RangeSetBlaze;

use crate::algebra::domain::is_catch_all_regex as solver_is_catch_all_regex;
use crate::algebra::{Simplified, simplify_matcher_shrink_only};
use crate::resolver::{CanonicalId, CompiledRuleSet, ResolveError, ResolvedRuleSet, RuleResolver};

/// Reverses a domain into a trailing-dot label-delimited key so `radix_trie`
/// ancestor lookups match exact domains and subdomains without partial-label false positives.
///
/// Example: `"api.openai.com"` -> `"com.openai.api."`.
pub(crate) fn reversed_domain_key(domain: &str) -> String {
    let trimmed = domain.trim().trim_matches('.');
    let mut out = String::with_capacity(trimmed.len() + 1);

    for label in trimmed.rsplit('.') {
        if label.is_empty() {
            continue;
        }

        for ch in label.chars() {
            out.push(ch.to_ascii_lowercase());
        }

        out.push('.');
    }

    out
}

/// Checks whether a regex pattern matches every valid DNS hostname.
pub(crate) fn is_catch_all_regex(pattern: &str) -> bool {
    solver_is_catch_all_regex(pattern)
}

fn flatten_disjunctions(matcher: &RuleMatcher, out: &mut Vec<RuleMatcher>) {
    match matcher {
        RuleMatcher::Any(items) => {
            for item in items {
                flatten_disjunctions(item, out);
            }
        }
        other => out.push(other.clone()),
    }
}

/// Compacts a flat list of headless matchers (flattening top-level `||`, running universal
/// algebraic simplification, deduplicating domains via `radix_trie`, aggregating CIDRs
/// via `ipnet`, and merging port ranges via `range_set_blaze`).
pub fn compact_matchers(
    slug: impl Into<String>,
    geo_alias: Option<GeoTag>,
    raw_matchers: &[RuleMatcher],
) -> CompiledRuleSet {
    let raw_count = raw_matchers.len();
    let empty_sets = BTreeMap::new();

    let mut normalized = Vec::with_capacity(raw_matchers.len());

    for raw in raw_matchers {
        let mut flat = Vec::new();
        flatten_disjunctions(raw, &mut flat);

        for item in flat {
            match simplify_matcher_shrink_only(&item, &empty_sets) {
                Simplified::False | Simplified::True => {}
                Simplified::Expr(RuleMatcher::Any(sub)) => normalized.extend(sub),
                Simplified::Expr(expr) => normalized.push(expr),
            }
        }
    }

    let mut suffixes: Vec<String> = Vec::new();
    let mut exact_domains: Vec<String> = Vec::new();
    let mut ip_cidrs_by_opts: BTreeMap<BTreeSet<MatcherOption>, Vec<IpNet>> = BTreeMap::new();
    let mut src_cidrs: Vec<IpNet> = Vec::new();
    let mut dst_ports = RangeSetBlaze::<u16>::new();
    let mut src_ports = RangeSetBlaze::<u16>::new();
    let mut others_seen: HashSet<RuleMatcher> = HashSet::new();
    let mut others: Vec<RuleMatcher> = Vec::new();

    for matcher in &normalized {
        match matcher {
            RuleMatcher::DomainSuffix(domain) => {
                let norm = domain.trim().trim_matches('.').to_ascii_lowercase();
                if !norm.is_empty() {
                    suffixes.push(norm);
                }
            }
            RuleMatcher::Domain(domain) => {
                let norm = domain.trim().trim_matches('.').to_ascii_lowercase();
                if !norm.is_empty() {
                    exact_domains.push(norm);
                }
            }
            RuleMatcher::IpCidr { cidr, options } => {
                ip_cidrs_by_opts
                    .entry(options.clone())
                    .or_default()
                    .push(*cidr);
            }
            RuleMatcher::SrcIpCidr(cidr) => src_cidrs.push(*cidr),
            RuleMatcher::DstPort(port) => {
                dst_ports.ranges_insert(port.start()..=port.end());
            }
            RuleMatcher::SrcPort(port) => {
                src_ports.ranges_insert(port.start()..=port.end());
            }
            other => {
                if others_seen.insert(other.clone()) {
                    others.push(other.clone());
                }
            }
        }
    }

    // 1. Domain suffix subsumption via reversed-label radix trie (shortest suffixes first).
    suffixes.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    suffixes.dedup();

    let mut suffix_trie: Trie<String, ()> = Trie::new();
    let mut kept_suffixes = Vec::new();

    for suffix in suffixes {
        let key = reversed_domain_key(&suffix);

        if suffix_trie.get_ancestor_value(&key).is_none() {
            suffix_trie.insert(key, ());
            kept_suffixes.push(suffix);
        }
    }

    // 2. Exact domains not already covered by a kept domain-suffix.
    exact_domains.sort();
    exact_domains.dedup();

    let mut kept_domains = Vec::new();

    for domain in exact_domains {
        let key = reversed_domain_key(&domain);

        if suffix_trie.get_ancestor_value(&key).is_none() {
            kept_domains.push(domain);
        }
    }

    // 3. CIDR aggregation via ipnet (collapses overlapping & adjacent subnets per option set).
    let agg_ip_groups: Vec<(BTreeSet<MatcherOption>, Vec<IpNet>)> = ip_cidrs_by_opts
        .into_iter()
        .map(|(opts, cidrs)| (opts, IpNet::aggregate(&cidrs)))
        .collect();
    let agg_src = IpNet::aggregate(&src_cidrs);

    let domain_count = kept_suffixes.len() + kept_domains.len();
    let ip_cidr_count: usize = agg_ip_groups
        .iter()
        .map(|(_, cidrs)| cidrs.len())
        .sum::<usize>()
        + agg_src.len();

    let mut matchers = Vec::with_capacity(
        domain_count
            + ip_cidr_count
            + dst_ports.ranges_len()
            + src_ports.ranges_len()
            + others.len(),
    );

    for suffix in kept_suffixes {
        matchers.push(RuleMatcher::DomainSuffix(suffix));
    }

    for domain in kept_domains {
        matchers.push(RuleMatcher::Domain(domain));
    }

    for (options, cidrs) in agg_ip_groups {
        for cidr in cidrs {
            matchers.push(RuleMatcher::IpCidr {
                cidr,
                options: options.clone(),
            });
        }
    }

    for cidr in agg_src {
        matchers.push(RuleMatcher::SrcIpCidr(cidr));
    }

    for range in dst_ports.ranges() {
        let (start, end) = (*range.start(), *range.end());
        let spec = if start == end {
            PortSpec::Single(start)
        } else {
            PortSpec::Range { start, end }
        };
        matchers.push(RuleMatcher::DstPort(spec));
    }

    for range in src_ports.ranges() {
        let (start, end) = (*range.start(), *range.end());
        let spec = if start == end {
            PortSpec::Single(start)
        } else {
            PortSpec::Range { start, end }
        };
        matchers.push(RuleMatcher::SrcPort(spec));
    }

    let other_count = dst_ports.ranges_len() + src_ports.ranges_len() + others.len();
    matchers.extend(others);

    let compacted_count = matchers.len();

    CompiledRuleSet {
        slug: slug.into(),
        geo_alias,
        matchers,
        raw_count,
        compacted_count,
        domain_count,
        ip_cidr_count,
        other_count,
        hint_kind: None,
        opaque: false,
    }
}

/// Resolves an authored headless `RuleSet` (expanding nested `@set` and `use` references
/// with cycle detection) and compacts all resulting matchers.
pub fn compile_authored_rule_set<R: RuleResolver + ?Sized>(
    slug: &str,
    self_id: Option<&CanonicalId>,
    items: &[RuleSetItem],
    resolver: &R,
) -> (CompiledRuleSet, Vec<ConfigDiagnostic>) {
    let mut visited = HashSet::new();

    if let Some(id) = self_id {
        visited.insert(id.clone());
    }

    let mut flat = Vec::new();
    let mut diagnostics = Vec::new();

    expand_rule_set_items(
        self_id,
        items,
        resolver,
        &mut visited,
        &mut flat,
        &mut diagnostics,
    );

    let compiled = compact_matchers(slug, None, &flat);
    (compiled, diagnostics)
}

struct BoundRuleSetImport {
    target: ImportTarget,
    resolved: bool,
}

fn expand_rule_set_items<R: RuleResolver + ?Sized>(
    from: Option<&CanonicalId>,
    items: &[RuleSetItem],
    resolver: &R,
    visited: &mut HashSet<CanonicalId>,
    out: &mut Vec<RuleMatcher>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    let mut scope: HashMap<String, BoundRuleSetImport> = HashMap::new();

    for item in items {
        match item {
            RuleSetItem::Use(decl) => {
                let Some(name) = decl.bound_name() else {
                    continue;
                };

                let target = decl.target.clone();
                let resolved = match resolver.resolve_rule_set(from, &target) {
                    Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. }) => true,
                    Ok(ResolvedRuleSet::WrongKindBundle { .. }) => {
                        diagnostics.push(ConfigDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: "wrong-module-kind".to_owned(),
                            message: format!(
                                "`{}` refers to a routing bundle (which has actions) and cannot be imported into a headless rule-set",
                                target.display_name()
                            ),
                        });
                        false
                    }
                    Err(err) => {
                        diagnostics.push(resolve_error_diagnostic(target.display_name(), &err));
                        false
                    }
                };

                if scope
                    .insert(name.to_owned(), BoundRuleSetImport { target, resolved })
                    .is_some()
                {
                    diagnostics.push(ConfigDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: "duplicate-import".to_owned(),
                        message: format!("duplicate `use` binding `{name}`"),
                    });
                }
            }
            RuleSetItem::Matcher(RuleMatcher::RuleSet { name, .. }) => {
                let Some(binding) = scope.get(name) else {
                    diagnostics.push(unbound_reference_diagnostic(name));
                    continue;
                };

                if !binding.resolved {
                    continue;
                }

                let target = &binding.target;

                match resolver.resolve_rule_set(from, target) {
                    Ok(ResolvedRuleSet::Loaded { id, set }) => {
                        if !visited.insert(id.clone()) {
                            diagnostics.push(ConfigDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: "cyclic-rule-set".to_owned(),
                                message: format!(
                                    "cyclic rule-set reference detected involving `{}`",
                                    target.display_name()
                                ),
                            });
                            continue;
                        }

                        out.extend(set.matchers.iter().cloned());
                        visited.remove(&id);
                    }
                    Ok(ResolvedRuleSet::Authored { id, items: nested }) => {
                        if !visited.insert(id.clone()) {
                            diagnostics.push(ConfigDiagnostic {
                                severity: DiagnosticSeverity::Error,
                                code: "cyclic-rule-set".to_owned(),
                                message: format!(
                                    "cyclic rule-set reference detected involving `{}`",
                                    target.display_name()
                                ),
                            });
                            continue;
                        }

                        expand_rule_set_items(
                            Some(&id),
                            &nested,
                            resolver,
                            visited,
                            out,
                            diagnostics,
                        );
                        visited.remove(&id);
                    }
                    Ok(ResolvedRuleSet::WrongKindBundle { .. }) => {
                        diagnostics.push(ConfigDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            code: "wrong-module-kind".to_owned(),
                            message: format!(
                                "`@{name}` refers to a routing bundle (which has actions) and cannot be included inside a headless rule-set"
                            ),
                        });
                    }
                    Err(err) => {
                        diagnostics.push(resolve_error_diagnostic(name, &err));
                    }
                }
            }
            RuleSetItem::Matcher(matcher) => out.push(matcher.clone()),
        }
    }
}

pub(crate) fn unbound_reference_diagnostic(name: &str) -> ConfigDiagnostic {
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: "unbound-reference".to_owned(),
        message: format!("`@{name}` is not in scope; add `use {name}`"),
    }
}

pub(crate) fn resolve_error_diagnostic(name: &str, err: &ResolveError) -> ConfigDiagnostic {
    let code = match err {
        ResolveError::NotFound(_) => "unresolved-reference",
        ResolveError::UnsupportedPath(_) => "unsupported-path-import",
        ResolveError::Io { .. } => "import-io-error",
        ResolveError::Parse { .. } => "import-parse-error",
    };

    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: code.to_owned(),
        message: format!("failed resolving `{name}`: {err}"),
    }
}

/// Summarizes matcher-kind counts for quick diagnostics or UI inspection.
pub fn matcher_kind_counts(matchers: &[RuleMatcher]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();

    for matcher in matchers {
        let key = matcher.kind().map_or("compound", |kind| kind.dsl_name());
        *counts.entry(key).or_insert(0) += 1;
    }

    counts
}
