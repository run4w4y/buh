//! Target-independent boolean / NNF simplification and intra-dimension exact algebras.

pub(crate) mod cidr;
pub(crate) mod domain;
pub(crate) mod port;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use ::domain::{MatcherOption, RuleMatcher, TransportProtocol};
use ipnet::IpNet;

use crate::CompiledRuleSet;
use crate::ir::PolicyIr;

use self::cidr::{CidrAxis, IpSet, cidrs_overlap};
use self::domain::{domain_matches_leaf, is_domain_suffix_of, norm_domain};
use self::port::{PortAxis, port_set_to_simplified, spec_to_range_set};

/// Result of simplifying a [`RuleMatcher`] expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Simplified {
    /// Tautology (matches every request, equivalent to top-level `*`).
    True,
    /// Contradiction (matches no request; dead rule).
    False,
    /// Simplified non-constant matcher expression.
    Expr(RuleMatcher),
}

/// Pushes `Not` inward via De Morgan's laws and eliminates double negation (NNF).
pub(crate) fn to_nnf(matcher: &RuleMatcher) -> RuleMatcher {
    match matcher {
        RuleMatcher::Not(inner) => negate_nnf(inner),
        RuleMatcher::All(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                push_flattened(to_nnf(child), true, &mut flat);
            }
            wrap_combinator(flat, true)
        }
        RuleMatcher::Any(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                push_flattened(to_nnf(child), false, &mut flat);
            }
            wrap_combinator(flat, false)
        }
        other => other.clone(),
    }
}

fn negate_nnf(matcher: &RuleMatcher) -> RuleMatcher {
    match matcher {
        RuleMatcher::Not(inner) => to_nnf(inner),
        RuleMatcher::Network(TransportProtocol::Tcp) => {
            RuleMatcher::Network(TransportProtocol::Udp)
        }
        RuleMatcher::Network(TransportProtocol::Udp) => {
            RuleMatcher::Network(TransportProtocol::Tcp)
        }
        RuleMatcher::All(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                push_flattened(negate_nnf(child), false, &mut flat);
            }
            wrap_combinator(flat, false)
        }
        RuleMatcher::Any(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                push_flattened(negate_nnf(child), true, &mut flat);
            }
            wrap_combinator(flat, true)
        }
        other => RuleMatcher::Not(Box::new(other.clone())),
    }
}

fn push_flattened(matcher: RuleMatcher, is_and: bool, out: &mut Vec<RuleMatcher>) {
    match (matcher, is_and) {
        (RuleMatcher::All(children), true) | (RuleMatcher::Any(children), false) => {
            out.extend(children);
        }
        (other, _) => out.push(other),
    }
}

fn wrap_combinator(mut items: Vec<RuleMatcher>, is_and: bool) -> RuleMatcher {
    if items.len() == 1 {
        items.pop().unwrap()
    } else if is_and {
        RuleMatcher::All(items)
    } else {
        RuleMatcher::Any(items)
    }
}

/// Runs target-independent, non-expanding algebraic and boolean simplification across `ir.rules`.
///
/// Drops rules proven unsatisfiable (`False`) and rewrites tautologies (`True`) to `*`.
pub(crate) fn simplify_policy_shrink_only(ir: &mut PolicyIr) -> bool {
    let mut changed = false;
    let mut kept = Vec::with_capacity(ir.rules.len());

    for mut rule in mem::take(&mut ir.rules) {
        let simplified = simplify_matcher_shrink_only(&rule.matcher, &ir.referenced_sets);

        match simplified {
            Simplified::False => {
                changed = true;
                ir.eliminated_rules += 1;
            }
            Simplified::True => {
                if rule.matcher != RuleMatcher::Match {
                    changed = true;
                    rule.matcher = RuleMatcher::Match;
                }
                kept.push(rule);
            }
            Simplified::Expr(next) => {
                if next != rule.matcher {
                    changed = true;
                    rule.matcher = next;
                }
                kept.push(rule);
            }
        }
    }

    ir.rules = kept;
    changed
}

/// Universal, non-expanding simplification of a single [`RuleMatcher`].
///
/// Guaranteed to never increase the number of leaf predicates (safe for every backend).
pub(crate) fn simplify_matcher_shrink_only(
    matcher: &RuleMatcher,
    referenced_sets: &BTreeMap<String, CompiledRuleSet>,
) -> Simplified {
    match matcher {
        RuleMatcher::Match => Simplified::True,
        RuleMatcher::DstPort(spec) if spec.start() == 1 && spec.end() == u16::MAX => {
            Simplified::True
        }
        RuleMatcher::SrcPort(spec) if spec.start() == 1 && spec.end() == u16::MAX => {
            Simplified::True
        }
        RuleMatcher::RuleSet { name, .. }
            if referenced_sets
                .get(name)
                .is_some_and(CompiledRuleSet::is_empty) =>
        {
            Simplified::False
        }
        RuleMatcher::Not(inner) => match simplify_matcher_shrink_only(inner, referenced_sets) {
            Simplified::True => Simplified::False,
            Simplified::False => Simplified::True,
            Simplified::Expr(RuleMatcher::Not(double_inner)) => Simplified::Expr(*double_inner),
            Simplified::Expr(RuleMatcher::Network(TransportProtocol::Tcp)) => {
                Simplified::Expr(RuleMatcher::Network(TransportProtocol::Udp))
            }
            Simplified::Expr(RuleMatcher::Network(TransportProtocol::Udp)) => {
                Simplified::Expr(RuleMatcher::Network(TransportProtocol::Tcp))
            }
            Simplified::Expr(other) => Simplified::Expr(RuleMatcher::Not(Box::new(other))),
        },
        RuleMatcher::All(children) => simplify_all(children, referenced_sets),
        RuleMatcher::Any(children) => simplify_any(children, referenced_sets),
        other => Simplified::Expr(other.clone()),
    }
}

fn simplify_all(
    children: &[RuleMatcher],
    referenced_sets: &BTreeMap<String, CompiledRuleSet>,
) -> Simplified {
    let mut flat = Vec::with_capacity(children.len());

    for child in children {
        match simplify_matcher_shrink_only(child, referenced_sets) {
            Simplified::False => return Simplified::False,
            Simplified::True => continue,
            Simplified::Expr(expr) => push_flattened(expr, true, &mut flat),
        }
    }

    // Dedup while preserving order.
    let mut unique: Vec<RuleMatcher> = Vec::with_capacity(flat.len());
    for item in flat {
        if !unique.contains(&item) {
            unique.push(item);
        }
    }

    // Complement check (`A && !A => False`) and transport protocol contradiction (`tcp && udp`).
    for item in &unique {
        if let RuleMatcher::Not(inner) = item
            && unique.contains(inner.as_ref())
        {
            return Simplified::False;
        }
    }

    if unique.contains(&RuleMatcher::Network(TransportProtocol::Tcp))
        && unique.contains(&RuleMatcher::Network(TransportProtocol::Udp))
    {
        return Simplified::False;
    }

    // Absorption: `A && (A || B) => A`.
    let snapshot = unique.clone();
    unique.retain(|item| {
        if let RuleMatcher::Any(disjuncts) = item {
            !disjuncts.iter().any(|d| snapshot.contains(d))
        } else {
            true
        }
    });

    // Shrink-only intra-dimension intersections:
    if !shrink_ports_in_all(&mut unique, PortAxis::Dst)
        || !shrink_ports_in_all(&mut unique, PortAxis::Src)
        || !shrink_cidrs_in_all(&mut unique, CidrAxis::Dst)
        || !shrink_cidrs_in_all(&mut unique, CidrAxis::Src)
        || !shrink_domains_in_all(&mut unique)
    {
        return Simplified::False;
    }

    match unique.len() {
        0 => Simplified::True,
        1 => Simplified::Expr(unique.pop().unwrap()),
        _ => Simplified::Expr(RuleMatcher::All(unique)),
    }
}

fn simplify_any(
    children: &[RuleMatcher],
    referenced_sets: &BTreeMap<String, CompiledRuleSet>,
) -> Simplified {
    let mut flat = Vec::with_capacity(children.len());

    for child in children {
        match simplify_matcher_shrink_only(child, referenced_sets) {
            Simplified::True => return Simplified::True,
            Simplified::False => continue,
            Simplified::Expr(expr) => push_flattened(expr, false, &mut flat),
        }
    }

    let mut unique: Vec<RuleMatcher> = Vec::with_capacity(flat.len());
    for item in flat {
        if !unique.contains(&item) {
            unique.push(item);
        }
    }

    // Complement check (`A || !A => True`) and transport exhaustiveness (`tcp || udp => True`).
    for item in &unique {
        if let RuleMatcher::Not(inner) = item
            && unique.contains(inner.as_ref())
        {
            return Simplified::True;
        }
    }

    if unique.contains(&RuleMatcher::Network(TransportProtocol::Tcp))
        && unique.contains(&RuleMatcher::Network(TransportProtocol::Udp))
    {
        return Simplified::True;
    }

    // Absorption: `A || (A && B) => A`.
    let snapshot = unique.clone();
    unique.retain(|item| {
        if let RuleMatcher::All(conjuncts) = item {
            !conjuncts.iter().any(|c| snapshot.contains(c))
        } else {
            true
        }
    });

    // Shrink-only intra-dimension unions (merge adjacent ports/CIDRs, absorb subsumed domains):
    if shrink_ports_in_any(&mut unique, PortAxis::Dst)
        || shrink_ports_in_any(&mut unique, PortAxis::Src)
    {
        return Simplified::True;
    }

    shrink_cidrs_in_any(&mut unique, CidrAxis::Dst);
    shrink_cidrs_in_any(&mut unique, CidrAxis::Src);
    shrink_domains_in_any(&mut unique);

    match unique.len() {
        0 => Simplified::False,
        1 => Simplified::Expr(unique.pop().unwrap()),
        _ => Simplified::Expr(RuleMatcher::Any(unique)),
    }
}

/// Returns `false` iff the conjunction is proven unsatisfiable.
fn shrink_ports_in_all(items: &mut Vec<RuleMatcher>, axis: PortAxis) -> bool {
    let port_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| axis.extract(m).map(|_| idx))
        .collect();

    if port_indices.len() < 2 {
        return true;
    }

    let mut acc = spec_to_range_set(axis.extract(&items[port_indices[0]]).unwrap());

    for &idx in &port_indices[1..] {
        acc = acc & spec_to_range_set(axis.extract(&items[idx]).unwrap());
    }

    match port_set_to_simplified(&acc, axis) {
        Simplified::False => false,
        Simplified::True => {
            for &idx in port_indices.iter().rev() {
                items.remove(idx);
            }
            true
        }
        Simplified::Expr(merged) => {
            let first = port_indices[0];
            for &idx in port_indices[1..].iter().rev() {
                items.remove(idx);
            }
            items[first] = merged;
            true
        }
    }
}

/// Returns `true` iff the disjunction collapses to tautology (`1..=65535`).
fn shrink_ports_in_any(items: &mut Vec<RuleMatcher>, axis: PortAxis) -> bool {
    let port_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| axis.extract(m).map(|_| idx))
        .collect();

    if port_indices.len() < 2 {
        return false;
    }

    let mut acc = spec_to_range_set(axis.extract(&items[port_indices[0]]).unwrap());

    for &idx in &port_indices[1..] {
        acc |= spec_to_range_set(axis.extract(&items[idx]).unwrap());
    }

    match port_set_to_simplified(&acc, axis) {
        Simplified::True => true,
        Simplified::False => false,
        Simplified::Expr(merged) => {
            let first = port_indices[0];
            for &idx in port_indices[1..].iter().rev() {
                items.remove(idx);
            }
            match merged {
                RuleMatcher::Any(parts) => {
                    items.splice(first..=first, parts);
                }
                single => items[first] = single,
            }
            false
        }
    }
}

/// Intersects positive CIDRs sharing identical options in an `All`; returns `false` on contradiction.
fn shrink_cidrs_in_all(items: &mut Vec<RuleMatcher>, axis: CidrAxis) -> bool {
    let mut by_opts: BTreeMap<BTreeSet<MatcherOption>, Vec<(usize, IpNet)>> = BTreeMap::new();

    for (idx, item) in items.iter().enumerate() {
        match (axis, item) {
            (CidrAxis::Dst, RuleMatcher::IpCidr { cidr, options }) => {
                by_opts
                    .entry(options.clone())
                    .or_default()
                    .push((idx, *cidr));
            }
            (CidrAxis::Src, RuleMatcher::SrcIpCidr(cidr)) => {
                by_opts
                    .entry(BTreeSet::new())
                    .or_default()
                    .push((idx, *cidr));
            }
            _ => {}
        }
    }

    // Check cross-option CIDR disjointness (disjoint CIDRs are contradictory even across options!).
    let all_pos: Vec<IpNet> = by_opts
        .values()
        .flat_map(|v| v.iter().map(|(_, net)| *net))
        .collect();

    for i in 0..all_pos.len() {
        for j in (i + 1)..all_pos.len() {
            if !cidrs_overlap(all_pos[i], all_pos[j]) {
                return false;
            }
        }
    }

    // Also check positive CIDR against negated identical-option CIDR if negated covers positive.
    for (opts, group) in &by_opts {
        for &(_, pos_net) in group {
            for item in items.iter() {
                if let RuleMatcher::Not(inner) = item {
                    let covered = match (axis, inner.as_ref()) {
                        (
                            CidrAxis::Dst,
                            RuleMatcher::IpCidr {
                                cidr: neg_net,
                                options: neg_opts,
                            },
                        ) => neg_opts == opts && neg_net.contains(&pos_net),
                        (CidrAxis::Src, RuleMatcher::SrcIpCidr(neg_net)) => {
                            neg_net.contains(&pos_net)
                        }
                        _ => false,
                    };

                    if covered {
                        return false;
                    }
                }
            }
        }
    }

    let mut removals = Vec::new();
    let mut replacements = Vec::new();

    for (opts, group) in by_opts {
        if group.len() < 2 {
            continue;
        }

        let mut acc = IpSet::from_net(group[0].1);

        for &(_, net) in &group[1..] {
            acc = acc.intersect(&IpSet::from_net(net));
        }

        let nets = acc.to_nets();

        if nets.is_empty() {
            return false;
        }

        if nets.len() == 1 {
            let merged = match axis {
                CidrAxis::Dst => RuleMatcher::IpCidr {
                    cidr: nets[0],
                    options: opts,
                },
                CidrAxis::Src => RuleMatcher::SrcIpCidr(nets[0]),
            };
            replacements.push((group[0].0, merged));
            removals.extend(group[1..].iter().map(|&(idx, _)| idx));
        }
    }

    for (idx, matcher) in replacements {
        items[idx] = matcher;
    }

    removals.sort_unstable();
    for idx in removals.into_iter().rev() {
        items.remove(idx);
    }

    true
}

/// Aggregates adjacent/overlapping positive CIDRs sharing identical options in an `Any`.
fn shrink_cidrs_in_any(items: &mut Vec<RuleMatcher>, axis: CidrAxis) {
    let mut by_opts: BTreeMap<BTreeSet<MatcherOption>, Vec<(usize, IpNet)>> = BTreeMap::new();

    for (idx, item) in items.iter().enumerate() {
        match (axis, item) {
            (CidrAxis::Dst, RuleMatcher::IpCidr { cidr, options }) => {
                by_opts
                    .entry(options.clone())
                    .or_default()
                    .push((idx, *cidr));
            }
            (CidrAxis::Src, RuleMatcher::SrcIpCidr(cidr)) => {
                by_opts
                    .entry(BTreeSet::new())
                    .or_default()
                    .push((idx, *cidr));
            }
            _ => {}
        }
    }

    let mut ops: Vec<(usize, Vec<usize>, Vec<RuleMatcher>)> = Vec::new();

    for (opts, group) in by_opts {
        if group.len() < 2 {
            continue;
        }

        let mut set = IpSet::default();
        for &(_, net) in &group {
            set.add_net(net);
        }
        set.simplify();
        let nets = set.to_nets();

        if nets.len() < group.len() {
            let matchers: Vec<RuleMatcher> = nets
                .into_iter()
                .map(|cidr| match axis {
                    CidrAxis::Dst => RuleMatcher::IpCidr {
                        cidr,
                        options: opts.clone(),
                    },
                    CidrAxis::Src => RuleMatcher::SrcIpCidr(cidr),
                })
                .collect();
            ops.push((
                group[0].0,
                group[1..].iter().map(|&(idx, _)| idx).collect(),
                matchers,
            ));
        }
    }

    if ops.is_empty() {
        return;
    }

    // Apply replacements/removals in reverse index order to keep indices stable.
    let mut to_remove: Vec<usize> = ops.iter().flat_map(|(_, r, _)| r.iter().copied()).collect();
    let mut to_splice: Vec<(usize, Vec<RuleMatcher>)> =
        ops.into_iter().map(|(first, _, m)| (first, m)).collect();

    to_remove.sort_unstable();
    to_splice.sort_by_key(|(idx, _)| *idx);

    let mut next = Vec::with_capacity(items.len());
    for (idx, item) in items.drain(..).enumerate() {
        if to_remove.binary_search(&idx).is_ok() {
            continue;
        }
        if let Ok(pos) = to_splice.binary_search_by_key(&idx, |(i, _)| *i) {
            next.extend(to_splice[pos].1.clone());
        } else {
            next.push(item);
        }
    }
    *items = next;
}

/// Shrink-only domain simplification in an `All`:
/// - Exact domain tested against all other domain leaves (positive or negated)
/// - Positive `DomainSuffix`es intersected into tightest suffix (or contradiction)
/// - Redundant positive keywords contained in tightest suffix dropped
/// - Disjoint negated exact/suffix domains dropped; covering negated suffix -> contradiction
fn shrink_domains_in_all(items: &mut Vec<RuleMatcher>) -> bool {
    // 1. If an exact `Domain(d)` is present, test all other domain literals against `d`.
    if let Some(exact_idx) = items
        .iter()
        .position(|m| matches!(m, RuleMatcher::Domain(_)))
    {
        let RuleMatcher::Domain(ref raw) = items[exact_idx] else {
            unreachable!();
        };
        let exact = norm_domain(raw);
        let mut keep = vec![true; items.len()];

        for (idx, item) in items.iter().enumerate() {
            if idx == exact_idx {
                continue;
            }

            if let Some(matched) = domain_matches_leaf(&exact, item) {
                if !matched {
                    return false;
                }

                keep[idx] = false;
            } else if let RuleMatcher::Not(inner) = item
                && let Some(matched) = domain_matches_leaf(&exact, inner)
            {
                if matched {
                    return false;
                }

                keep[idx] = false;
            }
        }

        let mut i = 0;
        items.retain(|_| {
            let k = keep[i];
            i += 1;
            k
        });
        return true;
    }

    // 2. Intersect positive `DomainSuffix`es.
    let suffix_indices: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| match m {
            RuleMatcher::DomainSuffix(s) => Some((idx, norm_domain(s))),
            _ => None,
        })
        .collect();

    let Some(mut tightest) = suffix_indices.first().map(|(_, s)| s.clone()) else {
        return true;
    };

    for (_, s) in &suffix_indices[1..] {
        if is_domain_suffix_of(s, &tightest) {
            tightest = s.clone();
        } else if !is_domain_suffix_of(&tightest, s) {
            return false;
        }
    }

    let first_suffix_idx = suffix_indices[0].0;
    let mut keep = vec![true; items.len()];

    for &(idx, _) in &suffix_indices[1..] {
        keep[idx] = false;
    }

    // Check keywords and negated domain literals against `tightest`.
    for (idx, item) in items.iter().enumerate() {
        if !keep[idx] || idx == first_suffix_idx {
            continue;
        }

        match item {
            RuleMatcher::DomainKeyword(kw) => {
                let needle = kw.trim().to_ascii_lowercase();
                if !needle.is_empty() && tightest.contains(&needle) {
                    keep[idx] = false;
                }
            }
            RuleMatcher::Not(inner) => match inner.as_ref() {
                RuleMatcher::Domain(d) => {
                    if !is_domain_suffix_of(&norm_domain(d), &tightest) {
                        keep[idx] = false;
                    }
                }
                RuleMatcher::DomainSuffix(s) => {
                    let ns = norm_domain(s);

                    if is_domain_suffix_of(&tightest, &ns) {
                        return false;
                    }

                    if !is_domain_suffix_of(&ns, &tightest) {
                        keep[idx] = false;
                    }
                }
                RuleMatcher::DomainKeyword(kw) => {
                    let needle = kw.trim().to_ascii_lowercase();
                    if !needle.is_empty() && tightest.contains(&needle) {
                        return false;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    items[first_suffix_idx] = RuleMatcher::DomainSuffix(tightest);

    let mut i = 0;
    items.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });

    true
}

/// Drops domains/sub-suffixes in an `Any` that are already subsumed by a broader `DomainSuffix`.
fn shrink_domains_in_any(items: &mut Vec<RuleMatcher>) {
    let suffixes: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| match m {
            RuleMatcher::DomainSuffix(s) => Some((idx, norm_domain(s))),
            _ => None,
        })
        .collect();

    if suffixes.is_empty() {
        return;
    }

    let mut keep = vec![true; items.len()];

    for (idx, item) in items.iter().enumerate() {
        match item {
            RuleMatcher::Domain(d) => {
                let nd = norm_domain(d);
                if suffixes.iter().any(|(_, s)| is_domain_suffix_of(&nd, s)) {
                    keep[idx] = false;
                }
            }
            RuleMatcher::DomainSuffix(s) => {
                let ns = norm_domain(s);
                if suffixes
                    .iter()
                    .any(|(other_idx, other)| *other_idx != idx && is_domain_suffix_of(&ns, other))
                {
                    keep[idx] = false;
                }
            }
            _ => {}
        }
    }

    let mut i = 0;
    items.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });
}
