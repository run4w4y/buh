//! Ordered negation peeling (`PeelOrderedNegation`) and cross-dimension univariate
//! slice peeling (`PeelUnivariateCrossDimension`).

use domain::{
    DiagnosticSeverity, MatcherOption, PeelOrderedNegation, PeelUnivariateCrossDimension,
    RouteAction, RuleEngine, RuleMatcher,
};

use crate::algebra::{Simplified, simplify_matcher_shrink_only};
use crate::bdd::{BddContext, constant_action_on};
use crate::ir::{IrRule, PolicyDiagnostic, PolicyIr};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for PeelOrderedNegation {
    fn id(&self) -> &'static str {
        "peel-ordered-negation"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Peel
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        if ctx
            .target_caps
            .is_some_and(|caps| caps.engine != RuleEngine::Ordered)
        {
            return PassOutcome::Unchanged;
        }

        let mut changed = false;
        let mut added_budget = self.max_rules_added;
        let mut idx = 0;

        while idx < ir.rules.len() {
            let Some((positive_ctx, negated_inner)) = split_first_negation(&ir.rules[idx].matcher)
            else {
                idx += 1;
                continue;
            };

            if !self.allow_hoist_resolving_ip && contains_resolving_ip(&negated_inner) {
                idx += 1;
                continue;
            }

            let rule_action = ir.rules[idx].action;
            let rule_origin = ir.rules[idx].origin.clone();
            let guard = combine_optional_and(positive_ctx.as_ref(), &negated_inner);
            let tail = &ir.rules[idx + 1..];

            let bdd = BddContext::build(&ir.rules, &ir.referenced_sets);
            let mut hoisted = Vec::new();
            let mut covered_in_guard = bdd.as_ref().map(|b| b.vars.mk_false());
            let guard_bdd = bdd.as_ref().map(|b| b.encode(&guard).and(&b.universe));

            let mut explicit_catchall = false;

            for tail_rule in tail {
                if matches!(tail_rule.matcher, RuleMatcher::Match) {
                    explicit_catchall = true;
                }

                let candidate_raw = match &tail_rule.matcher {
                    RuleMatcher::Match => guard.clone(),
                    other => RuleMatcher::All(vec![guard.clone(), other.clone()]),
                };

                let simplified = simplify_matcher_shrink_only(&candidate_raw, &ir.referenced_sets);
                let candidate = match simplified {
                    Simplified::False => continue,
                    Simplified::True => RuleMatcher::Match,
                    Simplified::Expr(expr) => expr,
                };

                if let (Some(b), Some(g_bdd), Some(cov)) = (&bdd, &guard_bdd, &mut covered_in_guard)
                {
                    let c_bdd = b.encode(&candidate).and(g_bdd);
                    if c_bdd.and(&cov.not()).is_false() {
                        continue;
                    }
                    *cov = cov.or(&c_bdd);
                }

                hoisted.push(IrRule::new(
                    candidate,
                    tail_rule.action,
                    rule_origin.clone(),
                ));
            }

            if !explicit_catchall {
                let needs_default = match (&guard_bdd, &covered_in_guard) {
                    (Some(g_bdd), Some(cov)) => !g_bdd.and(&cov.not()).is_false(),
                    _ => true,
                };

                if needs_default {
                    hoisted.push(IrRule::new(
                        guard.clone(),
                        RouteAction::Direct,
                        rule_origin.clone(),
                    ));
                }
            }

            if hoisted.len() > added_budget {
                ir.push_diagnostic(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("lowering-budget-exceeded")
                        .message(format!(
                            "peeling negation would add {} rule(s) (remaining budget {}); rule kept unlowered",
                            hoisted.len(),
                            added_budget
                        ))
                        .maybe_origin(rule_origin)
                        .build(),
                );
                idx += 1;
                continue;
            }

            added_budget -= hoisted.len();
            let peeled_count = hoisted.len();
            let replacement_matcher = positive_ctx.unwrap_or(RuleMatcher::Match);
            let replacement = IrRule::new(replacement_matcher, rule_action, rule_origin.clone());

            let mut splice_items = hoisted;
            splice_items.push(replacement);
            ir.rules.splice(idx..=idx, splice_items);

            ir.push_diagnostic(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("rule-lowered")
                    .message(format!(
                        "peeled negated rule into {peeled_count} ordered exception rule(s)"
                    ))
                    .maybe_origin(rule_origin)
                    .build(),
            );

            changed = true;
            // Re-inspect at the same index in case the rule had multiple negations.
        }

        if changed {
            PassOutcome::Changed
        } else {
            PassOutcome::Unchanged
        }
    }
}

impl LoweringPass for PeelUnivariateCrossDimension {
    fn id(&self) -> &'static str {
        "peel-univariate-cross-dimension"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Peel
    }

    fn run(&self, ir: &mut PolicyIr, _ctx: &PassContext<'_>) -> PassOutcome {
        let mut changed = false;

        // Iterate until no cross-dimension conjunction can be peeled further.
        while let Some(bdd) = BddContext::build(&ir.rules, &ir.referenced_sets) {
            let mut remaining = bdd.universe.clone();
            let mut peeled_here = false;

            for idx in 0..ir.rules.len() {
                let rule_bdd = bdd.encode(&ir.rules[idx].matcher);

                if let RuleMatcher::All(children) = &ir.rules[idx].matcher {
                    let mut chosen: Option<(usize, RuleMatcher, RouteAction)> = None;

                    for (child_idx, child) in children.iter().enumerate() {
                        let RuleMatcher::Not(inner) = child else {
                            continue;
                        };

                        // Only hoist positive leaf predicates so we never introduce a new `!`.
                        if inner.kind().is_none() {
                            continue;
                        }

                        if !self.allow_hoist_resolving_ip && contains_resolving_ip(inner) {
                            continue;
                        }

                        let slice = remaining.and(&bdd.encode(inner));
                        if let Some(const_action) =
                            constant_action_on(&bdd, &ir.rules[idx..], &slice)
                        {
                            chosen = Some((child_idx, (**inner).clone(), const_action));
                            break;
                        }
                    }

                    if let Some((child_idx, hoisted_leaf, const_action)) = chosen {
                        let origin = ir.rules[idx].origin.clone();
                        let mut next_children = children.clone();
                        next_children.remove(child_idx);

                        ir.rules[idx].matcher = match next_children.len() {
                            0 => RuleMatcher::Match,
                            1 => next_children.pop().unwrap(),
                            _ => RuleMatcher::All(next_children),
                        };

                        // Also drop the same `!hoisted_leaf` from immediately subsequent rules
                        // since `hoisted_leaf => const_action` now shadows it completely.
                        let negated_leaf = RuleMatcher::Not(Box::new(hoisted_leaf.clone()));
                        for later in &mut ir.rules[idx + 1..] {
                            if let RuleMatcher::All(ref mut later_children) = later.matcher
                                && let Some(pos) =
                                    later_children.iter().position(|c| *c == negated_leaf)
                            {
                                later_children.remove(pos);
                                if later_children.len() == 1 {
                                    later.matcher = later_children.pop().unwrap();
                                } else if later_children.is_empty() {
                                    later.matcher = RuleMatcher::Match;
                                }
                            }
                        }

                        ir.rules
                            .insert(idx, IrRule::new(hoisted_leaf, const_action, origin.clone()));

                        ir.push_diagnostic(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Info)
                                .code("rule-lowered")
                                .message(format!(
                                    "peeled constant univariate slice into `{const_action}` rule"
                                ))
                                .maybe_origin(origin)
                                .build(),
                        );

                        changed = true;
                        peeled_here = true;
                        break;
                    }
                }

                remaining = remaining.and(&rule_bdd.not());
            }

            if !peeled_here {
                break;
            }
        }

        if changed {
            PassOutcome::Changed
        } else {
            PassOutcome::Unchanged
        }
    }
}

fn split_first_negation(matcher: &RuleMatcher) -> Option<(Option<RuleMatcher>, RuleMatcher)> {
    match matcher {
        RuleMatcher::Not(inner) => Some((None, (**inner).clone())),
        RuleMatcher::All(children) => {
            let neg_pos = children
                .iter()
                .position(|c| matches!(c, RuleMatcher::Not(_)))?;
            let RuleMatcher::Not(ref inner) = children[neg_pos] else {
                unreachable!();
            };
            let mut rest: Vec<RuleMatcher> = children
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != neg_pos)
                .map(|(_, c)| c.clone())
                .collect();
            let positive_ctx = match rest.len() {
                0 => None,
                1 => Some(rest.pop().unwrap()),
                _ => Some(RuleMatcher::All(rest)),
            };
            Some((positive_ctx, (**inner).clone()))
        }
        _ => None,
    }
}

fn combine_optional_and(ctx: Option<&RuleMatcher>, extra: &RuleMatcher) -> RuleMatcher {
    match ctx {
        None => extra.clone(),
        Some(RuleMatcher::All(items)) => {
            let mut combined = items.clone();
            combined.push(extra.clone());
            RuleMatcher::All(combined)
        }
        Some(other) => RuleMatcher::All(vec![other.clone(), extra.clone()]),
    }
}

fn contains_resolving_ip(matcher: &RuleMatcher) -> bool {
    match matcher {
        RuleMatcher::IpCidr { options, .. } => !options.contains(&MatcherOption::NoResolve),
        RuleMatcher::All(items) | RuleMatcher::Any(items) => {
            items.iter().any(contains_resolving_ip)
        }
        RuleMatcher::Not(inner) => contains_resolving_ip(inner),
        _ => false,
    }
}

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn ordered_negation_peeling_preserves_tail_rules() {
        let mut ir = PolicyIr {
            rules: vec![
                IrRule::new(
                    RuleMatcher::All(vec![
                        RuleMatcher::DomainSuffix("example.com".to_owned()),
                        RuleMatcher::Not(Box::new(RuleMatcher::Domain(
                            "ads.example.com".to_owned(),
                        ))),
                    ]),
                    RouteAction::Proxy,
                    None,
                ),
                IrRule::new(
                    RuleMatcher::DomainKeyword("ads".to_owned()),
                    RouteAction::Reject,
                    None,
                ),
            ],
            ..PolicyIr::default()
        };

        let outcome = PeelOrderedNegation::default().run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(
            ir.rules[0].matcher,
            RuleMatcher::Domain("ads.example.com".to_owned())
        );
        assert_eq!(ir.rules[0].action, RouteAction::Reject);
        assert_eq!(
            ir.rules[1].matcher,
            RuleMatcher::DomainSuffix("example.com".to_owned())
        );
        assert_eq!(ir.rules[1].action, RouteAction::Proxy);
    }

    #[test]
    fn univariate_peeling_lowers_ai_dev_style_domain_and_not_loopback() {
        let loopback = RuleMatcher::IpCidr {
            cidr: "::1/128".parse().unwrap(),
            options: BTreeSet::from([MatcherOption::NoResolve]),
        };

        let mut ir = PolicyIr {
            rules: vec![
                IrRule::new(
                    RuleMatcher::All(vec![
                        RuleMatcher::DomainSuffix("openai.com".to_owned()),
                        RuleMatcher::Not(Box::new(loopback.clone())),
                    ]),
                    RouteAction::Proxy,
                    None,
                ),
                IrRule::new(
                    RuleMatcher::All(vec![
                        RuleMatcher::Domain("chatgpt.com".to_owned()),
                        RuleMatcher::Not(Box::new(loopback.clone())),
                    ]),
                    RouteAction::Proxy,
                    None,
                ),
            ],
            ..PolicyIr::default()
        };

        let outcome = PeelUnivariateCrossDimension::default().run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(ir.rules.len(), 3);
        assert_eq!(ir.rules[0].matcher, loopback);
        assert_eq!(ir.rules[0].action, RouteAction::Direct);
        assert_eq!(
            ir.rules[1].matcher,
            RuleMatcher::DomainSuffix("openai.com".to_owned())
        );
        assert_eq!(
            ir.rules[2].matcher,
            RuleMatcher::Domain("chatgpt.com".to_owned())
        );
    }
}
