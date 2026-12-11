//! Intra-dimension exact algebras: lowers `&&`/`!` within ports, IP CIDRs, and domains
//! into equivalent flat leaves (port ranges, minimal CIDR prefixes, and RE2 regexes).

use std::collections::BTreeSet;
use std::mem;
use std::slice;

use domain::{
    DiagnosticSeverity, ExpandIntraDimension, ExprFeature, MatcherOption, RuleMatcher, SupportLevel,
};
use ipnet::IpNet;

use crate::algebra::Simplified;
use crate::algebra::cidr::{CidrAxis, cidr_options_compatible, reduce_guarded_cidr_conjunction};
use crate::algebra::domain::{
    DomainSolverLimits, DomainSynthError, is_domain_matcher, reduce_guarded_domain_conjunction,
};
use crate::algebra::port::{PortAxis, eval_port_expr, port_set_to_simplified};
use crate::ir::{IrRule, PolicyDiagnostic, PolicyIr, RuleOrigin};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

impl LoweringPass for ExpandIntraDimension {
    fn id(&self) -> &'static str {
        "expand-intra-dimension"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::IntraDimension
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        let mut changed = false;
        let mut out = Vec::with_capacity(ir.rules.len());
        let mut new_diags = Vec::new();
        let target_supports_or = ctx
            .target_caps
            .is_none_or(|caps| caps.support_for_expr(ExprFeature::Or) == SupportLevel::Supported);

        for rule in mem::take(&mut ir.rules) {
            match lower_rule_matcher(self, &rule.matcher, &rule.origin, &mut new_diags) {
                RuleRewrite::Unchanged => out.push(rule),
                RuleRewrite::Eliminate => {
                    changed = true;
                    ir.eliminated_rules += 1;
                }
                RuleRewrite::Replace(next) => {
                    changed = true;

                    if !target_supports_or {
                        for clause in distribute_generated_or(next, self.max_cidrs.max(64)) {
                            out.push(IrRule::new(clause, rule.action, rule.origin.clone()));
                        }
                    } else {
                        out.push(IrRule::new(next, rule.action, rule.origin.clone()));
                    }
                }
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

enum RuleRewrite {
    Unchanged,
    Eliminate,
    Replace(RuleMatcher),
}

fn domain_limits(cfg: &ExpandIntraDimension) -> DomainSolverLimits {
    DomainSolverLimits {
        max_dfa_states: cfg.max_dfa_states,
        max_regex_len: cfg.max_regex_len,
        solver_timeout_ms: cfg.solver_timeout_ms,
    }
}

fn lower_rule_matcher(
    cfg: &ExpandIntraDimension,
    matcher: &RuleMatcher,
    origin: &Option<RuleOrigin>,
    diagnostics: &mut Vec<PolicyDiagnostic>,
) -> RuleRewrite {
    // Pure port expressions (including standalone `!dst-port:53` or `!src-port:53`).
    if cfg.ports && matches!(matcher, RuleMatcher::Not(_) | RuleMatcher::All(_)) {
        for axis in [PortAxis::Dst, PortAxis::Src] {
            if let Some(set) = eval_port_expr(matcher, axis) {
                return match port_set_to_simplified(&set, axis) {
                    Simplified::False => RuleRewrite::Eliminate,
                    Simplified::True => RuleRewrite::Replace(RuleMatcher::Match),
                    Simplified::Expr(next) if next != *matcher => {
                        diagnostics.push(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Info)
                                .code("rule-lowered")
                                .message("lowered compound port expression into port ranges")
                                .maybe_origin(origin.clone())
                                .build(),
                        );
                        RuleRewrite::Replace(next)
                    }
                    Simplified::Expr(_) => RuleRewrite::Unchanged,
                };
            }
        }
    }

    let RuleMatcher::All(children) = matcher else {
        return RuleRewrite::Unchanged;
    };

    let mut dst_port_terms = Vec::new();
    let mut src_port_terms = Vec::new();
    let mut dst_cidr_pos: Vec<(IpNet, BTreeSet<MatcherOption>)> = Vec::new();
    let mut dst_cidr_neg: Vec<(IpNet, BTreeSet<MatcherOption>)> = Vec::new();
    let mut src_cidr_pos: Vec<IpNet> = Vec::new();
    let mut src_cidr_neg: Vec<IpNet> = Vec::new();
    let mut domain_pos: Vec<RuleMatcher> = Vec::new();
    let mut domain_neg: Vec<RuleMatcher> = Vec::new();
    let mut others: Vec<RuleMatcher> = Vec::new();

    for child in children {
        if cfg.ports && eval_port_expr(child, PortAxis::Dst).is_some() {
            dst_port_terms.push(child.clone());
            continue;
        }

        if cfg.ports && eval_port_expr(child, PortAxis::Src).is_some() {
            src_port_terms.push(child.clone());
            continue;
        }

        if cfg.ip_cidrs {
            match child {
                RuleMatcher::IpCidr { cidr, options } => {
                    dst_cidr_pos.push((*cidr, options.clone()));
                    continue;
                }
                RuleMatcher::Not(inner) => match inner.as_ref() {
                    RuleMatcher::IpCidr { cidr, options } => {
                        dst_cidr_neg.push((*cidr, options.clone()));
                        continue;
                    }
                    RuleMatcher::SrcIpCidr(cidr) => {
                        src_cidr_neg.push(*cidr);
                        continue;
                    }
                    _ => {}
                },
                RuleMatcher::SrcIpCidr(cidr) => {
                    src_cidr_pos.push(*cidr);
                    continue;
                }
                _ => {}
            }
        }

        if cfg.domains_to_regex {
            if is_domain_matcher(child) {
                domain_pos.push(child.clone());
                continue;
            }

            if let RuleMatcher::Not(inner) = child
                && is_domain_matcher(inner)
            {
                domain_neg.push((**inner).clone());
                continue;
            }
        }

        others.push(child.clone());
    }

    let mut any_changed = false;
    let mut rebuilt = Vec::new();

    // 1. Reduce DstPort / SrcPort buckets.
    for (terms, axis) in [
        (dst_port_terms, PortAxis::Dst),
        (src_port_terms, PortAxis::Src),
    ] {
        if terms.is_empty() {
            continue;
        }

        let needs_reduce = terms.len() > 1 || matches!(terms[0], RuleMatcher::Not(_));

        if !needs_reduce {
            rebuilt.extend(terms);
            continue;
        }

        let combined = RuleMatcher::All(terms.clone());
        if let Some(set) = eval_port_expr(&combined, axis) {
            match port_set_to_simplified(&set, axis) {
                Simplified::False => return RuleRewrite::Eliminate,
                Simplified::True => {
                    any_changed = true;
                }
                Simplified::Expr(next) => {
                    any_changed = true;
                    rebuilt.push(next);
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message("lowered compound port expression into port ranges")
                            .maybe_origin(origin.clone())
                            .build(),
                    );
                }
            }
        } else {
            rebuilt.extend(terms);
        }
    }

    // 2. Reduce positive-guarded Dst `IpCidr` bucket.
    if !dst_cidr_pos.is_empty() || !dst_cidr_neg.is_empty() {
        let can_combine = !dst_cidr_pos.is_empty()
            && (dst_cidr_pos.len() > 1 || !dst_cidr_neg.is_empty())
            && dst_cidr_pos
                .iter()
                .chain(dst_cidr_neg.iter())
                .all(|(_, opts)| {
                    cidr_options_compatible(opts, &dst_cidr_pos[0].1, cfg.ignore_no_resolve)
                });

        if can_combine {
            let pos_nets: Vec<IpNet> = dst_cidr_pos.iter().map(|(n, _)| *n).collect();
            let neg_nets: Vec<IpNet> = dst_cidr_neg.iter().map(|(n, _)| *n).collect();
            // Preserve NoResolve only if all positive terms had it (conservative on resolving).
            let out_opts = if dst_cidr_pos
                .iter()
                .all(|(_, o)| o.contains(&MatcherOption::NoResolve))
            {
                BTreeSet::from([MatcherOption::NoResolve])
            } else {
                BTreeSet::new()
            };

            match reduce_guarded_cidr_conjunction(
                &pos_nets,
                &neg_nets,
                CidrAxis::Dst,
                &out_opts,
                cfg.max_cidrs,
            ) {
                Ok(Simplified::False) => return RuleRewrite::Eliminate,
                Ok(Simplified::True) => any_changed = true,
                Ok(Simplified::Expr(next)) => {
                    any_changed = true;
                    let count = match &next {
                        RuleMatcher::Any(items) => items.len(),
                        _ => 1,
                    };
                    rebuilt.push(next);
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message(format!(
                                "lowered IP CIDR expression into {count} minimal CIDR rule(s)"
                            ))
                            .maybe_origin(origin.clone())
                            .build(),
                    );
                }
                Err(needed) => {
                    diagnostics.push(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Warning)
                                .code("lowering-budget-exceeded")
                                .message(format!(
                                    "IP CIDR subtraction requires {needed} prefixes (limit {}); rule kept unlowered",
                                    cfg.max_cidrs
                                ))
                                .maybe_origin(origin.clone())
                                .build(),
                        );
                    push_raw_dst_cidrs(&dst_cidr_pos, &dst_cidr_neg, &mut rebuilt);
                }
            }
        } else {
            push_raw_dst_cidrs(&dst_cidr_pos, &dst_cidr_neg, &mut rebuilt);
        }
    }

    // 3. Reduce positive-guarded `SrcIpCidr` bucket.
    if !src_cidr_pos.is_empty() || !src_cidr_neg.is_empty() {
        let can_combine =
            !src_cidr_pos.is_empty() && (src_cidr_pos.len() > 1 || !src_cidr_neg.is_empty());

        if can_combine {
            match reduce_guarded_cidr_conjunction(
                &src_cidr_pos,
                &src_cidr_neg,
                CidrAxis::Src,
                &BTreeSet::new(),
                cfg.max_cidrs,
            ) {
                Ok(Simplified::False) => return RuleRewrite::Eliminate,
                Ok(Simplified::True) => any_changed = true,
                Ok(Simplified::Expr(next)) => {
                    any_changed = true;
                    rebuilt.push(next);
                }
                Err(needed) => {
                    diagnostics.push(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Warning)
                                .code("lowering-budget-exceeded")
                                .message(format!(
                                    "source IP CIDR subtraction requires {needed} prefixes (limit {}); rule kept unlowered",
                                    cfg.max_cidrs
                                ))
                                .maybe_origin(origin.clone())
                                .build(),
                        );
                    push_raw_src_cidrs(&src_cidr_pos, &src_cidr_neg, &mut rebuilt);
                }
            }
        } else {
            push_raw_src_cidrs(&src_cidr_pos, &src_cidr_neg, &mut rebuilt);
        }
    }

    // 4. Reduce domain-guarded `Domain*` bucket -> exact Domain / DomainSuffix / RE2 DomainRegex.
    if !domain_pos.is_empty() || !domain_neg.is_empty() {
        let can_combine =
            !domain_pos.is_empty() && (domain_pos.len() > 1 || !domain_neg.is_empty());

        if can_combine {
            match reduce_guarded_domain_conjunction(&domain_pos, &domain_neg, domain_limits(cfg)) {
                Ok(Simplified::False) => return RuleRewrite::Eliminate,
                Ok(Simplified::True) => any_changed = true,
                Ok(Simplified::Expr(next)) => {
                    any_changed = true;
                    let is_regex = matches!(next, RuleMatcher::DomainRegex(_));
                    rebuilt.push(next);
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message(if is_regex {
                                "lowered compound domain expression into a pure RE2 `domain-regex`"
                            } else {
                                "simplified compound domain expression into a single domain matcher"
                            })
                            .maybe_origin(origin.clone())
                            .build(),
                    );
                }
                Err(DomainSynthError::BudgetExceeded(reason)) => {
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Warning)
                            .code("lowering-budget-exceeded")
                            .message(reason)
                            .maybe_origin(origin.clone())
                            .build(),
                    );
                    push_raw_domains(&domain_pos, &domain_neg, &mut rebuilt);
                }
                Err(DomainSynthError::Unsupported(_)) => {
                    push_raw_domains(&domain_pos, &domain_neg, &mut rebuilt);
                }
            }
        } else {
            push_raw_domains(&domain_pos, &domain_neg, &mut rebuilt);
        }
    }

    rebuilt.extend(others);

    if !any_changed {
        return RuleRewrite::Unchanged;
    }

    match rebuilt.len() {
        0 => RuleRewrite::Replace(RuleMatcher::Match),
        1 => RuleRewrite::Replace(rebuilt.pop().unwrap()),
        _ => RuleRewrite::Replace(RuleMatcher::All(rebuilt)),
    }
}

fn distribute_generated_or(matcher: RuleMatcher, max_clauses: usize) -> Vec<RuleMatcher> {
    match matcher {
        RuleMatcher::Any(parts) => parts,
        RuleMatcher::All(terms) if terms.iter().any(|term| matches!(term, RuleMatcher::Any(_))) => {
            let mut acc: Vec<Vec<RuleMatcher>> = vec![Vec::new()];

            for term in &terms {
                let branches: &[RuleMatcher] = match term {
                    RuleMatcher::Any(parts) => parts.as_slice(),
                    single => slice::from_ref(single),
                };

                if acc.len().saturating_mul(branches.len()) > max_clauses {
                    return vec![RuleMatcher::All(terms)];
                }

                let mut next = Vec::with_capacity(acc.len() * branches.len());
                for base in &acc {
                    for branch in branches {
                        let mut combined = base.clone();
                        combined.push(branch.clone());
                        next.push(combined);
                    }
                }
                acc = next;
            }

            acc.into_iter()
                .map(|mut items| {
                    if items.len() == 1 {
                        items.pop().unwrap()
                    } else {
                        RuleMatcher::All(items)
                    }
                })
                .collect()
        }
        other => vec![other],
    }
}

fn push_raw_dst_cidrs(
    pos: &[(IpNet, BTreeSet<MatcherOption>)],
    neg: &[(IpNet, BTreeSet<MatcherOption>)],
    out: &mut Vec<RuleMatcher>,
) {
    for (cidr, options) in pos {
        out.push(RuleMatcher::IpCidr {
            cidr: *cidr,
            options: options.clone(),
        });
    }

    for (cidr, options) in neg {
        out.push(RuleMatcher::Not(Box::new(RuleMatcher::IpCidr {
            cidr: *cidr,
            options: options.clone(),
        })));
    }
}

fn push_raw_src_cidrs(pos: &[IpNet], neg: &[IpNet], out: &mut Vec<RuleMatcher>) {
    for cidr in pos {
        out.push(RuleMatcher::SrcIpCidr(*cidr));
    }

    for cidr in neg {
        out.push(RuleMatcher::Not(Box::new(RuleMatcher::SrcIpCidr(*cidr))));
    }
}

fn push_raw_domains(pos: &[RuleMatcher], neg: &[RuleMatcher], out: &mut Vec<RuleMatcher>) {
    out.extend(pos.iter().cloned());

    for m in neg {
        out.push(RuleMatcher::Not(Box::new(m.clone())));
    }
}
