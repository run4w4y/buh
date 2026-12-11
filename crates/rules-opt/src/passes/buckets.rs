//! Bucketed engine compilation (`CompileBuckets`): picks optimal `RouteOrder`,
//! resolves same-dimension cross-bucket priority inversions via exact CIDR/domain subtraction,
//! diagnoses irreducible conflicts, and infers `DomainStrategyHint`.

use std::collections::BTreeMap;

use domain::{
    BucketRouteOrder, CompileBuckets, DiagnosticSeverity, DomainStrategyHint, GeoTagKind,
    MatcherOption, RouteAction, RuleMatcher, SupportLevel,
};
use ipnet::IpNet;

use crate::CompiledRuleSet;
use crate::algebra::Simplified;
use crate::algebra::cidr::{cidrs_overlap, subtract_ip_cidrs};
use crate::algebra::domain::{
    DomainSolverLimits, domains_overlap, is_domain_matcher, subtract_domain_matchers,
};
use crate::ir::{BucketPlan, IrRule, PolicyDiagnostic, PolicyIr};
use crate::passes::{LoweringPass, PassContext, PassOutcome, PassPhase};

const BUCKET_MAX_CIDRS: usize = 128;

impl LoweringPass for CompileBuckets {
    fn id(&self) -> &'static str {
        "compile-buckets"
    }

    fn phase(&self) -> PassPhase {
        PassPhase::Finalize
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        let fallback_action = ir
            .rules
            .iter()
            .find(|r| matches!(r.matcher, RuleMatcher::Match))
            .map(|r| r.action)
            .filter(|&act| {
                ctx.target_caps.is_none_or(|caps| {
                    caps.support_for_action(act, true) == SupportLevel::Supported
                })
            })
            .unwrap_or(RouteAction::Direct);

        let limits = DomainSolverLimits::default();
        let allowed = if self.allowed_orders.is_empty() {
            vec![BucketRouteOrder::BlockProxyDirect]
        } else {
            self.allowed_orders.clone()
        };

        // 1. Score each allowed RouteOrder on all bucket-eligible rules.
        let route_order = choose_best_route_order(
            &ir.rules,
            &ir.referenced_sets,
            &allowed,
            self.inline_limit,
            limits,
        );

        // 2. Resolve cross-bucket inversions under the winning RouteOrder.
        let mut changed = false;
        let mut out_rules: Vec<IrRule> = Vec::with_capacity(ir.rules.len());
        let mut new_diags: Vec<PolicyDiagnostic> = Vec::new();

        for idx in 0..ir.rules.len() {
            let rule = &ir.rules[idx];

            if matches!(rule.matcher, RuleMatcher::Match) || !is_bucket_eligible(&rule.matcher) {
                out_rules.push(rule.clone());
                continue;
            }

            // Collect earlier rules (`i < idx`) whose action has LOWER priority in `route_order`
            // (so the bucket engine would wrongly evaluate `rule` before them!).
            let earlier_lower_priority: Vec<&IrRule> = ir.rules[..idx]
                .iter()
                .filter(|earlier| {
                    !matches!(earlier.matcher, RuleMatcher::Match)
                        && is_bucket_eligible(&earlier.matcher)
                        && route_order.rank(earlier.action) > route_order.rank(rule.action)
                })
                .collect();

            if earlier_lower_priority.is_empty() {
                out_rules.push(rule.clone());
                continue;
            }

            let resolved = resolve_bucket_inversions(
                rule,
                &earlier_lower_priority,
                route_order,
                &ir.referenced_sets,
                self.inline_limit,
                limits,
                &mut new_diags,
            );

            match resolved {
                Resolution::Unchanged => out_rules.push(rule.clone()),
                Resolution::Replaced(replacement) => {
                    changed = true;
                    if replacement.is_empty() {
                        ir.eliminated_rules += 1;
                    } else {
                        out_rules.extend(replacement);
                    }
                }
            }
        }

        ir.rules = out_rules;

        for diag in new_diags {
            ir.push_diagnostic(diag);
        }

        // 3. Infer DomainStrategy (`AsIs` iff surviving IP rules all specify `,no-resolve`).
        let (domain_strategy, honors_no_resolve) = if self.infer_domain_strategy {
            infer_domain_strategy(&ir.rules, &ir.referenced_sets)
        } else {
            (DomainStrategyHint::IpIfNonMatch, false)
        };

        ir.bucket_plan = Some(BucketPlan {
            route_order,
            fallback_action,
            domain_strategy,
            honors_no_resolve,
        });

        if changed {
            PassOutcome::Changed
        } else {
            PassOutcome::Unchanged
        }
    }
}

fn is_bucket_eligible(matcher: &RuleMatcher) -> bool {
    is_domain_matcher(matcher)
        || matches!(
            matcher,
            RuleMatcher::IpCidr { .. } | RuleMatcher::RuleSet { .. }
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlapKind {
    None,
    ResolvableSameDim,
    Irreducible,
}

fn choose_best_route_order(
    rules: &[IrRule],
    sets: &BTreeMap<String, CompiledRuleSet>,
    allowed: &[BucketRouteOrder],
    inline_limit: Option<usize>,
    limits: DomainSolverLimits,
) -> BucketRouteOrder {
    let mut best = allowed[0];
    let mut best_score = (usize::MAX, usize::MAX);

    for &order in allowed {
        let mut unresolvable = 0usize;
        let mut resolvable = 0usize;

        for j in 0..rules.len() {
            let later = &rules[j];
            if matches!(later.matcher, RuleMatcher::Match) || !is_bucket_eligible(&later.matcher) {
                continue;
            }

            for earlier in &rules[..j] {
                if matches!(earlier.matcher, RuleMatcher::Match)
                    || !is_bucket_eligible(&earlier.matcher)
                {
                    continue;
                }

                if order.rank(earlier.action) <= order.rank(later.action) {
                    continue;
                }

                match classify_overlap(&earlier.matcher, &later.matcher, sets, inline_limit, limits)
                {
                    OverlapKind::None => {}
                    OverlapKind::ResolvableSameDim => resolvable += 1,
                    OverlapKind::Irreducible => unresolvable += 1,
                }
            }
        }

        let score = (unresolvable, resolvable);
        if score < best_score {
            best_score = score;
            best = order;
        }
    }

    best
}

fn classify_overlap(
    earlier: &RuleMatcher,
    later: &RuleMatcher,
    sets: &BTreeMap<String, CompiledRuleSet>,
    inline_limit: Option<usize>,
    limits: DomainSolverLimits,
) -> OverlapKind {
    match (earlier, later) {
        (a, b) if is_domain_matcher(a) && is_domain_matcher(b) => {
            if domains_overlap(a, b, limits) {
                OverlapKind::ResolvableSameDim
            } else {
                OverlapKind::None
            }
        }
        (RuleMatcher::IpCidr { cidr: a, .. }, RuleMatcher::IpCidr { cidr: b, .. }) => {
            if cidrs_overlap(*a, *b) {
                OverlapKind::ResolvableSameDim
            } else {
                OverlapKind::None
            }
        }
        (a, RuleMatcher::IpCidr { .. }) | (RuleMatcher::IpCidr { .. }, a)
            if is_domain_matcher(a) =>
        {
            // Domain and destination IP can both exist on the same connection.
            OverlapKind::Irreducible
        }
        (RuleMatcher::RuleSet { name, .. }, other) => {
            classify_set_vs_matcher(name, other, false, sets, inline_limit, limits)
        }
        (other, RuleMatcher::RuleSet { name, .. }) => {
            classify_set_vs_matcher(name, other, true, sets, inline_limit, limits)
        }
        _ => OverlapKind::None,
    }
}

fn classify_set_vs_matcher(
    slug: &str,
    other: &RuleMatcher,
    set_is_later: bool,
    sets: &BTreeMap<String, CompiledRuleSet>,
    inline_limit: Option<usize>,
    limits: DomainSolverLimits,
) -> OverlapKind {
    let Some(feed) = sets.get(slug) else {
        return OverlapKind::Irreducible;
    };

    if feed.opaque {
        return match (feed.geo_alias.as_ref().map(|g| g.kind), other) {
            // Geosite-only vs Domain, or Geoip-only vs IpCidr -> potential overlap (opaque)
            (Some(GeoTagKind::Geosite), m) if is_domain_matcher(m) => OverlapKind::Irreducible,
            (Some(GeoTagKind::Geoip), RuleMatcher::IpCidr { .. }) => OverlapKind::Irreducible,
            (Some(GeoTagKind::Geosite), RuleMatcher::IpCidr { .. })
            | (Some(GeoTagKind::Geoip), _) => OverlapKind::Irreducible,
            _ => OverlapKind::Irreducible,
        };
    }

    if let RuleMatcher::RuleSet {
        name: other_slug, ..
    } = other
    {
        let Some(other_feed) = sets.get(other_slug) else {
            return OverlapKind::Irreducible;
        };

        if other_feed.opaque {
            return OverlapKind::Irreducible;
        }

        let mut any_overlap = false;
        for a in &feed.matchers {
            for b in &other_feed.matchers {
                if classify_overlap(a, b, sets, inline_limit, limits) != OverlapKind::None {
                    any_overlap = true;
                    break;
                }
            }
            if any_overlap {
                break;
            }
        }

        return if !any_overlap {
            OverlapKind::None
        } else if set_is_later && inline_limit.is_none_or(|lim| feed.matchers.len() <= lim) {
            OverlapKind::ResolvableSameDim
        } else {
            OverlapKind::Irreducible
        };
    }

    let mut has_same_dim_overlap = false;
    let mut has_cross_dim_overlap = false;

    for entry in &feed.matchers {
        match classify_overlap(entry, other, sets, inline_limit, limits) {
            OverlapKind::None => {}
            OverlapKind::ResolvableSameDim => has_same_dim_overlap = true,
            OverlapKind::Irreducible => has_cross_dim_overlap = true,
        }
    }

    if !has_same_dim_overlap && !has_cross_dim_overlap {
        return OverlapKind::None;
    }

    if has_cross_dim_overlap {
        return OverlapKind::Irreducible;
    }

    if set_is_later && inline_limit.is_none_or(|lim| feed.matchers.len() <= lim) {
        OverlapKind::ResolvableSameDim
    } else {
        OverlapKind::Irreducible
    }
}

enum Resolution {
    Unchanged,
    Replaced(Vec<IrRule>),
}

fn resolve_bucket_inversions(
    later: &IrRule,
    earlier_list: &[&IrRule],
    route_order: BucketRouteOrder,
    sets: &BTreeMap<String, CompiledRuleSet>,
    inline_limit: Option<usize>,
    limits: DomainSolverLimits,
    diagnostics: &mut Vec<PolicyDiagnostic>,
) -> Resolution {
    match &later.matcher {
        m if is_domain_matcher(m) => {
            let mut domain_exclusions = Vec::new();

            for earlier in earlier_list {
                match &earlier.matcher {
                    em if is_domain_matcher(em) => {
                        if domains_overlap(em, m, limits) {
                            domain_exclusions.push(em.clone());
                        }
                    }
                    RuleMatcher::RuleSet { name, .. } => {
                        if let Some(feed) = sets.get(name)
                            && !feed.opaque
                            && inline_limit.is_none_or(|lim| feed.matchers.len() <= lim)
                        {
                            for entry in &feed.matchers {
                                if is_domain_matcher(entry) && domains_overlap(entry, m, limits) {
                                    domain_exclusions.push(entry.clone());
                                }
                            }
                        } else if classify_overlap(&earlier.matcher, m, sets, inline_limit, limits)
                            != OverlapKind::None
                        {
                            push_conflict_warning(earlier, later, route_order, diagnostics);
                        }
                    }
                    RuleMatcher::IpCidr { .. } => {
                        push_conflict_warning(earlier, later, route_order, diagnostics);
                    }
                    _ => {}
                }
            }

            if domain_exclusions.is_empty() {
                return Resolution::Unchanged;
            }

            match subtract_domain_matchers(m, &domain_exclusions, limits) {
                Ok(Simplified::False) => {
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message(
                                "eliminated bucket rule fully overridden by earlier higher-priority rules",
                            )
                            .maybe_origin(later.origin.clone())
                            .build(),
                    );
                    Resolution::Replaced(Vec::new())
                }
                Ok(Simplified::True) => Resolution::Unchanged,
                Ok(Simplified::Expr(rewritten)) => {
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message(format!(
                                "subtracted earlier `{}` exception(s) from `{}` domain bucket to preserve rule priority under `{route_order}`",
                                earlier_list[0].action, later.action
                            ))
                            .maybe_origin(later.origin.clone())
                            .build(),
                    );
                    Resolution::Replaced(vec![IrRule::new(
                        rewritten,
                        later.action,
                        later.origin.clone(),
                    )])
                }
                Err(_) => {
                    for earlier in earlier_list {
                        if classify_overlap(&earlier.matcher, m, sets, inline_limit, limits)
                            != OverlapKind::None
                        {
                            push_conflict_warning(earlier, later, route_order, diagnostics);
                        }
                    }
                    Resolution::Unchanged
                }
            }
        }
        RuleMatcher::IpCidr { cidr, options } => {
            let mut ip_exclusions: Vec<IpNet> = Vec::new();

            for earlier in earlier_list {
                match &earlier.matcher {
                    RuleMatcher::IpCidr { cidr: ec, .. } => {
                        if cidrs_overlap(*ec, *cidr) {
                            ip_exclusions.push(*ec);
                        }
                    }
                    RuleMatcher::RuleSet { name, .. } => {
                        if let Some(feed) = sets.get(name)
                            && !feed.opaque
                            && inline_limit.is_none_or(|lim| feed.matchers.len() <= lim)
                        {
                            for entry in &feed.matchers {
                                if let RuleMatcher::IpCidr { cidr: ec, .. } = entry
                                    && cidrs_overlap(*ec, *cidr)
                                {
                                    ip_exclusions.push(*ec);
                                }
                            }
                        } else if classify_overlap(
                            &earlier.matcher,
                            &later.matcher,
                            sets,
                            inline_limit,
                            limits,
                        ) != OverlapKind::None
                        {
                            push_conflict_warning(earlier, later, route_order, diagnostics);
                        }
                    }
                    em if is_domain_matcher(em) => {
                        push_conflict_warning(earlier, later, route_order, diagnostics);
                    }
                    _ => {}
                }
            }

            if ip_exclusions.is_empty() {
                return Resolution::Unchanged;
            }

            match subtract_ip_cidrs(*cidr, &ip_exclusions, options, BUCKET_MAX_CIDRS) {
                Ok(remaining) => {
                    diagnostics.push(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Info)
                            .code("rule-lowered")
                            .message(format!(
                                "subtracted earlier IP exception(s) from `{}` CIDR bucket ({} prefix(es)) to preserve priority under `{route_order}`",
                                later.action,
                                remaining.len()
                            ))
                            .maybe_origin(later.origin.clone())
                            .build(),
                    );
                    let rules = remaining
                        .into_iter()
                        .map(|m| IrRule::new(m, later.action, later.origin.clone()))
                        .collect();
                    Resolution::Replaced(rules)
                }
                Err(_) => {
                    for earlier in earlier_list {
                        if classify_overlap(
                            &earlier.matcher,
                            &later.matcher,
                            sets,
                            inline_limit,
                            limits,
                        ) != OverlapKind::None
                        {
                            push_conflict_warning(earlier, later, route_order, diagnostics);
                        }
                    }
                    Resolution::Unchanged
                }
            }
        }
        RuleMatcher::RuleSet { name, options } => {
            let Some(feed) = sets.get(name) else {
                return Resolution::Unchanged;
            };

            let conflicting: Vec<&IrRule> = earlier_list
                .iter()
                .copied()
                .filter(|earlier| {
                    classify_overlap(&earlier.matcher, &later.matcher, sets, inline_limit, limits)
                        != OverlapKind::None
                })
                .collect();

            if conflicting.is_empty() {
                return Resolution::Unchanged;
            }

            // Can we inline this rule-set and subtract the conflicting exceptions?
            if !feed.opaque && inline_limit.is_none_or(|lim| feed.matchers.len() <= lim) {
                let mut expanded_rules = Vec::new();
                let mut any_unresolved = false;

                for entry in &feed.matchers {
                    let propagated = match entry {
                        RuleMatcher::IpCidr {
                            cidr,
                            options: entry_opts,
                        } if options.contains(&MatcherOption::NoResolve) => {
                            let mut merged = entry_opts.clone();
                            merged.insert(MatcherOption::NoResolve);
                            RuleMatcher::IpCidr {
                                cidr: *cidr,
                                options: merged,
                            }
                        }
                        other => other.clone(),
                    };

                    let entry_rule = IrRule::new(propagated, later.action, later.origin.clone());
                    let before_diags = diagnostics.len();

                    match resolve_bucket_inversions(
                        &entry_rule,
                        &conflicting,
                        route_order,
                        sets,
                        inline_limit,
                        limits,
                        diagnostics,
                    ) {
                        Resolution::Unchanged => {
                            if diagnostics.len() > before_diags {
                                any_unresolved = true;
                            }
                            expanded_rules.push(entry_rule);
                        }
                        Resolution::Replaced(mut sub) => expanded_rules.append(&mut sub),
                    }
                }

                if !any_unresolved {
                    return Resolution::Replaced(expanded_rules);
                }
            }

            for earlier in conflicting {
                push_conflict_warning(earlier, later, route_order, diagnostics);
            }

            Resolution::Unchanged
        }
        _ => Resolution::Unchanged,
    }
}

fn push_conflict_warning(
    earlier: &IrRule,
    later: &IrRule,
    route_order: BucketRouteOrder,
    diagnostics: &mut Vec<PolicyDiagnostic>,
) {
    diagnostics.push(
        PolicyDiagnostic::builder()
            .severity(DiagnosticSeverity::Warning)
            .code("bucket-priority-conflict")
            .message(format!(
                "earlier `{}` rule may be overridden by later `{}` rule because target evaluates `{route_order}`",
                earlier.action, later.action
            ))
            .help("reorder rules to match bucket priority or split conflicting domains/CIDRs")
            .maybe_origin(earlier.origin.clone().or_else(|| later.origin.clone()))
            .build(),
    );
}

fn infer_domain_strategy(
    rules: &[IrRule],
    sets: &BTreeMap<String, CompiledRuleSet>,
) -> (DomainStrategyHint, bool) {
    let mut saw_ip = false;
    let mut all_no_resolve = true;

    for rule in rules {
        match &rule.matcher {
            RuleMatcher::IpCidr { options, .. } => {
                saw_ip = true;
                if !options.contains(&MatcherOption::NoResolve) {
                    all_no_resolve = false;
                }
            }
            RuleMatcher::RuleSet { name, options } => {
                if let Some(feed) = sets.get(name) {
                    let is_ip_set = feed.ip_cidr_count > 0
                        || feed
                            .geo_alias
                            .as_ref()
                            .is_some_and(|g| g.kind == GeoTagKind::Geoip);

                    if is_ip_set {
                        saw_ip = true;
                        let ref_no_resolve = options.contains(&MatcherOption::NoResolve);
                        let all_entries_no_resolve = !feed.opaque
                            && !feed.matchers.is_empty()
                            && feed.matchers.iter().all(|m| match m {
                                RuleMatcher::IpCidr { options: opts, .. } => {
                                    opts.contains(&MatcherOption::NoResolve)
                                }
                                _ => true,
                            });

                        if !ref_no_resolve && !all_entries_no_resolve {
                            all_no_resolve = false;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if saw_ip && all_no_resolve {
        (DomainStrategyHint::AsIs, true)
    } else {
        (DomainStrategyHint::IpIfNonMatch, false)
    }
}

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn chooses_block_direct_proxy_when_direct_exception_precedes_proxy() {
        let mut ir = PolicyIr {
            rules: vec![
                IrRule::new(
                    RuleMatcher::Domain("api.openai.com".to_owned()),
                    RouteAction::Direct,
                    None,
                ),
                IrRule::new(
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RouteAction::Proxy,
                    None,
                ),
            ],
            ..PolicyIr::default()
        };

        let pass = CompileBuckets::builder()
            .allowed_orders(vec![
                BucketRouteOrder::BlockProxyDirect,
                BucketRouteOrder::BlockDirectProxy,
            ])
            .inline_limit(500)
            .build();

        pass.run(&mut ir, &PassContext::default());
        let plan = ir.bucket_plan.expect("bucket plan");
        assert_eq!(plan.route_order, BucketRouteOrder::BlockDirectProxy);
        assert!(ir.diagnostics.is_empty());
    }

    #[test]
    fn subtracts_proxy_exception_from_higher_priority_block_bucket() {
        let mut ir = PolicyIr {
            rules: vec![
                IrRule::new(
                    RuleMatcher::Domain("good.doubleclick.net".to_owned()),
                    RouteAction::Proxy,
                    None,
                ),
                IrRule::new(
                    RuleMatcher::DomainSuffix("doubleclick.net".to_owned()),
                    RouteAction::Reject,
                    None,
                ),
            ],
            ..PolicyIr::default()
        };

        let pass = CompileBuckets::builder()
            .allowed_orders(vec![
                BucketRouteOrder::BlockProxyDirect,
                BucketRouteOrder::BlockDirectProxy,
            ])
            .inline_limit(500)
            .build();

        let outcome = pass.run(&mut ir, &PassContext::default());
        assert_eq!(outcome, PassOutcome::Changed);
        assert_eq!(
            ir.rules[0].matcher,
            RuleMatcher::Domain("good.doubleclick.net".to_owned())
        );

        let RuleMatcher::DomainRegex(ref pattern) = ir.rules[1].matcher else {
            panic!("expected subtracted DomainRegex, got {:?}", ir.rules[1]);
        };
        let re = regex::Regex::new(pattern).unwrap();
        assert!(!re.is_match("good.doubleclick.net"));
        assert!(re.is_match("ads.doubleclick.net"));
        assert!(re.is_match("doubleclick.net"));
        assert!(
            !ir.diagnostics
                .iter()
                .any(|d| d.code == "bucket-priority-conflict")
        );
    }

    #[test]
    fn infers_as_is_domain_strategy_when_all_ip_rules_are_no_resolve() {
        let mut ir = PolicyIr {
            rules: vec![IrRule::new(
                RuleMatcher::IpCidr {
                    cidr: "192.168.0.0/16".parse().unwrap(),
                    options: BTreeSet::from([MatcherOption::NoResolve]),
                },
                RouteAction::Direct,
                None,
            )],
            ..PolicyIr::default()
        };

        let pass = CompileBuckets::builder()
            .allowed_orders(vec![BucketRouteOrder::BlockProxyDirect])
            .build();
        pass.run(&mut ir, &PassContext::default());

        let plan = ir.bucket_plan.expect("bucket plan");
        assert_eq!(plan.domain_strategy, DomainStrategyHint::AsIs);
        assert!(plan.honors_no_resolve);
    }
}
