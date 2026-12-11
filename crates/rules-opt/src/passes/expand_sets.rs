//! Expands locally materialized `@rule-set` references when nested inside `&&`/`||`/`!`.

use std::collections::{BTreeMap, BTreeSet};

use domain::{DiagnosticSeverity, ExpandRuleSetsInCombinators, MatcherOption, RuleMatcher};

use crate::CompiledRuleSet;
use crate::ir::{PolicyDiagnostic, PolicyIr, RuleOrigin};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for ExpandRuleSetsInCombinators {
    fn id(&self) -> &'static str {
        "expand-rule-sets-in-combinators"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Expand
    }

    fn run(&self, ir: &mut PolicyIr, _ctx: &PassContext<'_>) -> PassOutcome {
        let mut changed = false;
        let mut new_diags = Vec::new();

        for rule in &mut ir.rules {
            // Leave standalone top-level `@rule-set => action` intact so backends can
            // emit compact native references (`geosite:`, `geoip:`, remote rule-providers).
            if !matches!(
                rule.matcher,
                RuleMatcher::All(_) | RuleMatcher::Any(_) | RuleMatcher::Not(_)
            ) {
                continue;
            }

            if let Some(rewritten) = expand_nested_sets(
                &rule.matcher,
                &ir.referenced_sets,
                self.max_entries,
                &rule.origin,
                &mut new_diags,
            ) {
                rule.matcher = rewritten;
                changed = true;
            }
        }

        for diag in new_diags {
            ir.push_diagnostic(diag);
        }

        if changed {
            PassOutcome::Changed
        } else {
            PassOutcome::Unchanged
        }
    }
}

fn expand_nested_sets(
    matcher: &RuleMatcher,
    sets: &BTreeMap<String, CompiledRuleSet>,
    max_entries: usize,
    origin: &Option<RuleOrigin>,
    diagnostics: &mut Vec<PolicyDiagnostic>,
) -> Option<RuleMatcher> {
    match matcher {
        RuleMatcher::RuleSet { name, options } => {
            let feed = sets.get(name)?;

            if feed.opaque {
                return None;
            }

            if feed.matchers.is_empty() {
                return None;
            }

            if feed.matchers.len() > max_entries {
                diagnostics.push(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("lowering-budget-exceeded")
                        .message(format!(
                            "rule-set `@{name}` inside compound expression has {} entries (limit {max_entries}) and could not be expanded",
                            feed.matchers.len()
                        ))
                        .maybe_origin(origin.clone())
                        .build(),
                );
                return None;
            }

            let mut expanded: Vec<RuleMatcher> = feed
                .matchers
                .iter()
                .map(|entry| propagate_set_options(entry, options))
                .collect();

            diagnostics.push(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("rule-lowered")
                    .message(format!(
                        "expanded rule-set `@{name}` ({} entries) inside compound expression",
                        expanded.len()
                    ))
                    .maybe_origin(origin.clone())
                    .build(),
            );

            if expanded.len() == 1 {
                Some(expanded.pop().unwrap())
            } else {
                Some(RuleMatcher::Any(expanded))
            }
        }
        RuleMatcher::All(children) => {
            let mut any_changed = false;
            let next: Vec<RuleMatcher> = children
                .iter()
                .map(|c| {
                    if let Some(rewritten) =
                        expand_nested_sets(c, sets, max_entries, origin, diagnostics)
                    {
                        any_changed = true;
                        rewritten
                    } else {
                        c.clone()
                    }
                })
                .collect();

            any_changed.then_some(RuleMatcher::All(next))
        }
        RuleMatcher::Any(children) => {
            let mut any_changed = false;
            let next: Vec<RuleMatcher> = children
                .iter()
                .map(|c| {
                    if let Some(rewritten) =
                        expand_nested_sets(c, sets, max_entries, origin, diagnostics)
                    {
                        any_changed = true;
                        rewritten
                    } else {
                        c.clone()
                    }
                })
                .collect();

            any_changed.then_some(RuleMatcher::Any(next))
        }
        RuleMatcher::Not(inner) => {
            expand_nested_sets(inner, sets, max_entries, origin, diagnostics)
                .map(|rewritten| RuleMatcher::Not(Box::new(rewritten)))
        }
        _ => None,
    }
}

fn propagate_set_options(entry: &RuleMatcher, options: &BTreeSet<MatcherOption>) -> RuleMatcher {
    if !options.contains(&MatcherOption::NoResolve) {
        return entry.clone();
    }

    match entry {
        RuleMatcher::IpCidr {
            cidr,
            options: existing,
        } => {
            let mut merged = existing.clone();
            merged.insert(MatcherOption::NoResolve);
            RuleMatcher::IpCidr {
                cidr: *cidr,
                options: merged,
            }
        }
        RuleMatcher::RuleSet {
            name,
            options: existing,
        } => {
            let mut merged = existing.clone();
            merged.insert(MatcherOption::NoResolve);
            RuleMatcher::RuleSet {
                name: name.clone(),
                options: merged,
            }
        }
        other => other.clone(),
    }
}
