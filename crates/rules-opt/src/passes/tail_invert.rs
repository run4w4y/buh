//! Whole-policy tail negation inversion (`!A => X; * => Y` -> `A => Y; * => X`).

use domain::{DiagnosticSeverity, InvertTailNegation, RouteAction, RuleMatcher, SupportLevel};

use crate::ir::{IrRule, PolicyDiagnostic, PolicyIr};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for InvertTailNegation {
    fn id(&self) -> &'static str {
        "invert-tail-negation"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::PreSplit
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        let mut changed = false;

        loop {
            if ir.rules.is_empty() {
                break;
            }

            // Locate the last non-catchall rule and the effective fallback action behind it.
            let (tail_idx, fallback_action, has_explicit_catchall) =
                match ir.rules.last().map(|r| (&r.matcher, r.action)) {
                    Some((RuleMatcher::Match, act)) => {
                        if ir.rules.len() < 2 {
                            break;
                        }
                        (ir.rules.len() - 2, act, true)
                    }
                    Some(_) => (ir.rules.len() - 1, RouteAction::Direct, false),
                    None => break,
                };

            let target_action = ir.rules[tail_idx].action;

            // Only invert when the target supports catch-all `* => target_action`.
            let catchall_supported = ctx.target_caps.is_none_or(|caps| {
                caps.support_for_action(target_action, true) == SupportLevel::Supported
            });

            if !catchall_supported || target_action == fallback_action {
                break;
            }

            let Some(inverted_matcher) = extract_pure_negation(&ir.rules[tail_idx].matcher) else {
                break;
            };

            let origin = ir.rules[tail_idx].origin.clone();

            ir.rules[tail_idx] = IrRule::new(inverted_matcher, fallback_action, origin.clone());

            if has_explicit_catchall {
                ir.rules.last_mut().unwrap().action = target_action;
            } else {
                ir.rules.push(IrRule::new(
                    RuleMatcher::Match,
                    target_action,
                    origin.clone(),
                ));
            }

            ir.push_diagnostic(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("rule-lowered")
                    .message(format!(
                        "inverted negated tail rule into `{fallback_action}` exception with `* => {target_action}` fallback"
                    ))
                    .maybe_origin(origin)
                    .build(),
            );

            changed = true;
        }

        if changed {
            PassOutcome::Changed
        } else {
            PassOutcome::Unchanged
        }
    }
}

/// Extracts `A` when `matcher` is `!A`, or `Any([A1, A2, ...])` when `matcher` is
/// a De Morgan conjunction of negations `!A1 && !A2 && ...` (`!(A1 || A2 || ...)`).
fn extract_pure_negation(matcher: &RuleMatcher) -> Option<RuleMatcher> {
    match matcher {
        RuleMatcher::Not(inner) => Some((**inner).clone()),
        RuleMatcher::All(children) if !children.is_empty() => {
            let mut positives = Vec::with_capacity(children.len());

            for child in children {
                match child {
                    RuleMatcher::Not(inner) => positives.push((**inner).clone()),
                    _ => return None,
                }
            }

            if positives.len() == 1 {
                positives.pop()
            } else {
                Some(RuleMatcher::Any(positives))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn inverts_single_and_de_morgan_conjunction_tail_negations() {
        let mut ir = PolicyIr {
            rules: vec![IrRule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::Not(Box::new(RuleMatcher::DomainSuffix("ru".to_owned()))),
                    RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
                        cidr: "10.0.0.0/8".parse().unwrap(),
                        options: Default::default(),
                    })),
                ]),
                RouteAction::Proxy,
                None,
            )],
            ..PolicyIr::default()
        };

        let outcome = InvertTailNegation {}.run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(ir.rules.len(), 2);
        assert_eq!(ir.rules[0].action, RouteAction::Direct);
        assert!(matches!(ir.rules[0].matcher, RuleMatcher::Any(ref v) if v.len() == 2));
        assert_eq!(ir.rules[1].matcher, RuleMatcher::Match);
        assert_eq!(ir.rules[1].action, RouteAction::Proxy);
    }
}
