//! Context-sensitive BDD cofactor simplification conditioned ONLY on earlier
//! target-surviving rules.

use std::mem;

use biodivine_lib_bdd::Bdd;
use domain::{ContextSimplify, DiagnosticSeverity, RuleMatcher};

use crate::bdd::BddContext;
use crate::ir::{PolicyDiagnostic, PolicyIr};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for ContextSimplify {
    fn id(&self) -> &'static str {
        "context-simplify"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Context
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        if ir.rules.len() < 2 {
            return PassOutcome::Unchanged;
        }

        let Some(bdd) = BddContext::build(&ir.rules, &ir.referenced_sets) else {
            return PassOutcome::Unchanged;
        };

        let mut emitted_remaining = bdd.universe.clone();
        let mut changed = false;
        let mut kept = Vec::with_capacity(ir.rules.len());
        let mut new_diags = Vec::new();

        for mut rule in mem::take(&mut ir.rules) {
            if !emitted_remaining.is_false() {
                match simplify_in_context(&bdd, &emitted_remaining, &rule.matcher) {
                    ContextResult::AlwaysFalse => {
                        changed = true;
                        ir.eliminated_rules += 1;
                        continue;
                    }
                    ContextResult::AlwaysTrue => {
                        if rule.matcher != RuleMatcher::Match {
                            changed = true;
                            rule.matcher = RuleMatcher::Match;
                            new_diags.push(
                                PolicyDiagnostic::builder()
                                    .severity(DiagnosticSeverity::Info)
                                    .code("rule-lowered")
                                    .message("simplified matcher to `*` using earlier rules")
                                    .maybe_origin(rule.origin.clone())
                                    .build(),
                            );
                        }
                    }
                    ContextResult::Simplified(next) => {
                        if next != rule.matcher {
                            changed = true;
                            rule.matcher = next;
                            new_diags.push(
                                PolicyDiagnostic::builder()
                                    .severity(DiagnosticSeverity::Info)
                                    .code("rule-lowered")
                                    .message("simplified redundant conditions already enforced by earlier rules")
                                    .maybe_origin(rule.origin.clone())
                                    .build(),
                            );
                        }
                    }
                    ContextResult::Unchanged => {}
                }
            }

            // Soundness invariant: only condition subsequent rules on rules guaranteed
            // to survive on the target client.
            let survives_on_target = ctx
                .target_caps
                .is_none_or(|caps| !caps.diagnose_rule(&rule.as_rule()).skipped);

            if survives_on_target {
                let rule_bdd = bdd.encode(&rule.matcher);
                emitted_remaining = emitted_remaining.and(&rule_bdd.not());
            }

            kept.push(rule);
        }

        ir.rules = kept;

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

enum ContextResult {
    Unchanged,
    AlwaysTrue,
    AlwaysFalse,
    Simplified(RuleMatcher),
}

fn simplify_in_context(bdd: &BddContext, remaining: &Bdd, matcher: &RuleMatcher) -> ContextResult {
    match matcher {
        RuleMatcher::Match => ContextResult::Unchanged,
        RuleMatcher::All(children) => {
            let mut next = Vec::with_capacity(children.len());
            let mut any_changed = false;

            for child in children {
                let c_bdd = bdd.encode(child);

                if remaining.and(&c_bdd).is_false() {
                    return ContextResult::AlwaysFalse;
                }

                if remaining.and(&c_bdd.not()).is_false() {
                    any_changed = true;
                    continue;
                }

                next.push(child.clone());
            }

            if !any_changed {
                return ContextResult::Unchanged;
            }

            match next.len() {
                0 => ContextResult::AlwaysTrue,
                1 => ContextResult::Simplified(next.pop().unwrap()),
                _ => ContextResult::Simplified(RuleMatcher::All(next)),
            }
        }
        RuleMatcher::Any(children) => {
            let mut next = Vec::with_capacity(children.len());
            let mut any_changed = false;

            for child in children {
                let c_bdd = bdd.encode(child);

                if remaining.and(&c_bdd.not()).is_false() {
                    return ContextResult::AlwaysTrue;
                }

                if remaining.and(&c_bdd).is_false() {
                    any_changed = true;
                    continue;
                }

                next.push(child.clone());
            }

            if !any_changed {
                return ContextResult::Unchanged;
            }

            match next.len() {
                0 => ContextResult::AlwaysFalse,
                1 => ContextResult::Simplified(next.pop().unwrap()),
                _ => ContextResult::Simplified(RuleMatcher::Any(next)),
            }
        }
        other => {
            let m_bdd = bdd.encode(other);

            if remaining.and(&m_bdd).is_false() {
                ContextResult::AlwaysFalse
            } else if remaining.and(&m_bdd.not()).is_false() {
                ContextResult::AlwaysTrue
            } else {
                ContextResult::Unchanged
            }
        }
    }
}

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;

    use domain::{MatcherOption, RouteAction};

    use crate::ir::IrRule;

    use super::*;

    #[test]
    fn drops_negated_cidr_already_handled_by_earlier_rule() {
        let loopback = RuleMatcher::IpCidr {
            cidr: "::1/128".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        };

        let mut ir = PolicyIr {
            rules: vec![
                IrRule::new(loopback.clone(), RouteAction::Direct, None),
                IrRule::new(
                    RuleMatcher::All(vec![
                        RuleMatcher::DomainSuffix("openai.com".to_owned()),
                        RuleMatcher::Not(Box::new(loopback)),
                    ]),
                    RouteAction::Proxy,
                    None,
                ),
            ],
            ..PolicyIr::default()
        };

        let outcome = ContextSimplify {}.run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(
            ir.rules[1].matcher,
            RuleMatcher::DomainSuffix("openai.com".to_owned())
        );
    }
}
