//! Pushes `!` inward (NNF), optionally distributes `&&` over `||` (bounded DNF),
//! and splits top-level `||` disjunctions into consecutive rules.

use std::mem;

use domain::{DiagnosticSeverity, RuleMatcher, SplitDisjunctions};

use crate::algebra::to_nnf;
use crate::ir::{IrRule, PolicyDiagnostic, PolicyIr};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for SplitDisjunctions {
    fn id(&self) -> &'static str {
        "split-disjunctions"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Split
    }

    fn run(&self, ir: &mut PolicyIr, _ctx: &PassContext<'_>) -> PassOutcome {
        let mut changed = false;
        let mut out = Vec::with_capacity(ir.rules.len());
        let mut new_diags = Vec::new();

        for rule in mem::take(&mut ir.rules) {
            if !needs_split_or_nnf(&rule.matcher) {
                out.push(rule);
                continue;
            }

            let nnf = to_nnf(&rule.matcher);

            let clauses = if self.distribute_and_over_or {
                match expand_dnf(&nnf, self.max_clauses) {
                    Ok(clauses) => clauses,
                    Err(estimated) => {
                        new_diags.push(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Warning)
                                .code("lowering-budget-exceeded")
                                .message(format!(
                                    "disjunctive expansion would produce {estimated}+ rules (limit {}); keeping rule unsplit",
                                    self.max_clauses
                                ))
                                .maybe_origin(rule.origin.clone())
                                .build(),
                        );
                        out.push(rule);
                        continue;
                    }
                }
            } else {
                split_top_level_or(nnf)
            };

            if clauses.len() == 1 && clauses[0] == rule.matcher {
                out.push(rule);
                continue;
            }

            changed = true;

            if clauses.len() > 1 {
                new_diags.push(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Info)
                        .code("rule-lowered")
                        .message(format!(
                            "split logical OR expression into {} rules",
                            clauses.len()
                        ))
                        .maybe_origin(rule.origin.clone())
                        .build(),
                );
            }

            for clause in clauses {
                out.push(IrRule::new(clause, rule.action, rule.origin.clone()));
            }
        }

        ir.rules = out;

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

fn needs_split_or_nnf(matcher: &RuleMatcher) -> bool {
    match matcher {
        RuleMatcher::Any(_) => true,
        RuleMatcher::Not(inner) => {
            matches!(
                inner.as_ref(),
                RuleMatcher::All(_) | RuleMatcher::Any(_) | RuleMatcher::Not(_)
            )
        }
        RuleMatcher::All(children) => children.iter().any(needs_split_or_nnf),
        _ => false,
    }
}

fn split_top_level_or(matcher: RuleMatcher) -> Vec<RuleMatcher> {
    match matcher {
        RuleMatcher::Any(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.extend(split_top_level_or(item));
            }
            out
        }
        other => vec![other],
    }
}

/// Expands an NNF expression into bounded DNF (`Vec` of conjunctions / literals).
/// Returns `Err(count)` if expansion exceeds `max_clauses`.
fn expand_dnf(matcher: &RuleMatcher, max_clauses: usize) -> Result<Vec<RuleMatcher>, usize> {
    match matcher {
        RuleMatcher::Any(children) => {
            let mut out = Vec::new();

            for child in children {
                let sub = expand_dnf(child, max_clauses)?;

                if out.len() + sub.len() > max_clauses {
                    return Err(out.len() + sub.len());
                }

                out.extend(sub);
            }

            Ok(out)
        }
        RuleMatcher::All(children) => {
            let mut acc: Vec<Vec<RuleMatcher>> = vec![Vec::new()];

            for child in children {
                let branches = expand_dnf(child, max_clauses)?;
                let next_count = acc.len().saturating_mul(branches.len());

                if next_count > max_clauses {
                    return Err(next_count);
                }

                let mut next = Vec::with_capacity(next_count);

                for base in &acc {
                    for branch in &branches {
                        let mut combined = base.clone();
                        match branch {
                            RuleMatcher::All(terms) => combined.extend(terms.iter().cloned()),
                            other => combined.push(other.clone()),
                        }
                        next.push(combined);
                    }
                }

                acc = next;
            }

            Ok(acc
                .into_iter()
                .map(|mut terms| {
                    if terms.len() == 1 {
                        terms.pop().unwrap()
                    } else {
                        RuleMatcher::All(terms)
                    }
                })
                .collect())
        }
        other => Ok(vec![other.clone()]),
    }
}

#[cfg(test)]
mod test {
    use domain::RouteAction;

    use super::*;

    #[test]
    fn distributes_and_over_or_and_splits_into_consecutive_rules() {
        let mut ir = PolicyIr {
            rules: vec![IrRule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::Any(vec![
                        RuleMatcher::DomainSuffix("openai.com".to_owned()),
                        RuleMatcher::Domain("chatgpt.com".to_owned()),
                    ]),
                    RuleMatcher::Not(Box::new(RuleMatcher::Domain(
                        "status.openai.com".to_owned(),
                    ))),
                ]),
                RouteAction::Proxy,
                None,
            )],
            ..PolicyIr::default()
        };

        let outcome = SplitDisjunctions::default().run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(ir.rules.len(), 2);
    }

    #[test]
    fn enforces_max_clauses_budget() {
        let pair = || {
            RuleMatcher::Any(vec![
                RuleMatcher::Domain("a.com".to_owned()),
                RuleMatcher::Domain("b.com".to_owned()),
            ])
        };
        let mut ir = PolicyIr {
            rules: vec![IrRule::new(
                RuleMatcher::All(vec![pair(), pair(), pair()]),
                RouteAction::Proxy,
                None,
            )],
            ..PolicyIr::default()
        };

        let pass = SplitDisjunctions::builder().max_clauses(4).build();
        let outcome = pass.run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Unchanged);
        assert_eq!(ir.rules.len(), 1);
        assert!(
            ir.diagnostics
                .iter()
                .any(|d| d.code == "lowering-budget-exceeded")
        );
    }
}
