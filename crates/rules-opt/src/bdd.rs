//! Symbolic BDD static analysis: dead-rule elimination, shadowing, tail-action redundancy,
//! context-sensitive cofactor simplification, and univariate slice constancy.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::iter;
use std::mem;

use biodivine_lib_bdd::{Bdd, BddVariable, BddVariableSet, BddVariableSetBuilder};
use domain::{
    DiagnosticSeverity, MatcherOption, PortSpec, RouteAction, RuleCapabilities, RuleMatcher,
    TransportProtocol,
};
use ipnet::IpNet;
use radix_trie::Trie;
use range_set_blaze::RangeSetBlaze;

use crate::CompiledRuleSet;
use crate::algebra::cidr::{IpSet, cidrs_overlap};
use crate::algebra::domain::{domain_matches_leaf, is_domain_suffix_of, norm_domain};
use crate::compact::reversed_domain_key;
use crate::ir::{IrRule, PolicyDiagnostic, PolicyIr};

/// Upper bound on distinct atomic predicates encoded into the symbolic BDD pass.
/// Policies exceeding this fall back to exact trie/`IpRange`/`RangeSetBlaze` shadowing
/// without risking exponential BDD blowup.
pub(crate) const MAX_BDD_VARIABLES: usize = 64;

/// Normalized atomic predicate used as a BDD variable key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum AtomKey {
    Domain(String),
    DomainSuffix(String),
    DomainKeyword(String),
    DomainRegex(String),
    IpCidr {
        cidr: IpNet,
        options: BTreeSet<MatcherOption>,
    },
    SrcIpCidr(IpNet),
    DstPort(u16, u16),
    SrcPort(u16, u16),
    Network(TransportProtocol),
    ProcessName(String),
    RuleSet {
        name: String,
        options: BTreeSet<MatcherOption>,
    },
}

impl AtomKey {
    pub(crate) fn from_leaf(matcher: &RuleMatcher) -> Option<Self> {
        match matcher {
            RuleMatcher::Domain(v) => Some(Self::Domain(norm_domain(v))),
            RuleMatcher::DomainSuffix(v) => Some(Self::DomainSuffix(norm_domain(v))),
            RuleMatcher::DomainKeyword(v) => {
                Some(Self::DomainKeyword(v.trim().to_ascii_lowercase()))
            }
            RuleMatcher::DomainRegex(v) => Some(Self::DomainRegex(v.clone())),
            RuleMatcher::IpCidr { cidr, options } => Some(Self::IpCidr {
                cidr: *cidr,
                options: options.clone(),
            }),
            RuleMatcher::SrcIpCidr(cidr) => Some(Self::SrcIpCidr(*cidr)),
            RuleMatcher::DstPort(p) => Some(Self::DstPort(p.start(), p.end())),
            RuleMatcher::SrcPort(p) => Some(Self::SrcPort(p.start(), p.end())),
            RuleMatcher::Network(proto) => Some(Self::Network(*proto)),
            RuleMatcher::ProcessName(v) => Some(Self::ProcessName(v.clone())),
            RuleMatcher::RuleSet { name, options } => Some(Self::RuleSet {
                name: name.clone(),
                options: options.clone(),
            }),
            RuleMatcher::Match
            | RuleMatcher::All(_)
            | RuleMatcher::Any(_)
            | RuleMatcher::Not(_) => None,
        }
    }

    pub(crate) fn to_matcher(&self) -> RuleMatcher {
        match self {
            Self::Domain(v) => RuleMatcher::Domain(v.clone()),
            Self::DomainSuffix(v) => RuleMatcher::DomainSuffix(v.clone()),
            Self::DomainKeyword(v) => RuleMatcher::DomainKeyword(v.clone()),
            Self::DomainRegex(v) => RuleMatcher::DomainRegex(v.clone()),
            Self::IpCidr { cidr, options } => RuleMatcher::IpCidr {
                cidr: *cidr,
                options: options.clone(),
            },
            Self::SrcIpCidr(cidr) => RuleMatcher::SrcIpCidr(*cidr),
            Self::DstPort(s, e) => RuleMatcher::DstPort(port_spec(*s, *e)),
            Self::SrcPort(s, e) => RuleMatcher::SrcPort(port_spec(*s, *e)),
            Self::Network(proto) => RuleMatcher::Network(*proto),
            Self::ProcessName(v) => RuleMatcher::ProcessName(v.clone()),
            Self::RuleSet { name, options } => RuleMatcher::RuleSet {
                name: name.clone(),
                options: options.clone(),
            },
        }
    }
}

fn port_spec(start: u16, end: u16) -> PortSpec {
    if start == end {
        PortSpec::Single(start)
    } else {
        PortSpec::Range { start, end }
    }
}

/// Shared symbolic BDD environment for a policy.
pub(crate) struct BddContext {
    pub(crate) vars: BddVariableSet,
    pub(crate) var_map: HashMap<AtomKey, BddVariable>,
    pub(crate) universe: Bdd,
}

impl BddContext {
    pub(crate) fn build(
        rules: &[IrRule],
        referenced_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> Option<Self> {
        let mut atoms = Vec::new();
        let mut seen = HashSet::new();

        for rule in rules {
            collect_atoms(&rule.matcher, &mut atoms, &mut seen);
        }

        if atoms.len() > MAX_BDD_VARIABLES {
            return None;
        }

        let mut builder = BddVariableSetBuilder::new();
        let mut var_map = HashMap::with_capacity(atoms.len());

        for (idx, atom) in atoms.iter().enumerate() {
            let var = builder.make_variable(&format!("v{idx}"));
            var_map.insert(atom.clone(), var);
        }

        let vars = builder.build();
        let universe = build_universe_axioms(&vars, &atoms, &var_map, referenced_sets);

        Some(Self {
            vars,
            var_map,
            universe,
        })
    }

    pub(crate) fn encode(&self, matcher: &RuleMatcher) -> Bdd {
        encode_matcher(&self.vars, matcher, &self.var_map)
    }
}

fn collect_atoms(matcher: &RuleMatcher, out: &mut Vec<AtomKey>, seen: &mut HashSet<AtomKey>) {
    if let Some(atom) = AtomKey::from_leaf(matcher) {
        if seen.insert(atom.clone()) {
            out.push(atom);
        }
        return;
    }

    match matcher {
        RuleMatcher::All(items) | RuleMatcher::Any(items) => {
            for item in items {
                collect_atoms(item, out, seen);
            }
        }
        RuleMatcher::Not(inner) => collect_atoms(inner, out, seen),
        _ => {}
    }
}

fn options_imply_no_resolve_monotonic(
    a: &BTreeSet<MatcherOption>,
    b: &BTreeSet<MatcherOption>,
) -> bool {
    let nr_a = a.contains(&MatcherOption::NoResolve);
    let nr_b = b.contains(&MatcherOption::NoResolve);

    if !(nr_a || !nr_b) {
        return false;
    }

    a.iter()
        .filter(|&&opt| opt != MatcherOption::NoResolve)
        .eq(b.iter().filter(|&&opt| opt != MatcherOption::NoResolve))
}

fn build_universe_axioms(
    vars: &BddVariableSet,
    atoms: &[AtomKey],
    var_map: &HashMap<AtomKey, BddVariable>,
    referenced_sets: &BTreeMap<String, CompiledRuleSet>,
) -> Bdd {
    let mut universe = vars.mk_true();

    // 1. Transport protocol mutual exclusion & exhaustiveness (TCP xor UDP).
    if let (Some(&tcp), Some(&udp)) = (
        var_map.get(&AtomKey::Network(TransportProtocol::Tcp)),
        var_map.get(&AtomKey::Network(TransportProtocol::Udp)),
    ) {
        let tcp_b = vars.mk_var(tcp);
        let udp_b = vars.mk_var(udp);
        universe = universe.and(&tcp_b.xor(&udp_b));
    }

    // 2. Empty referenced rule-sets evaluate to false.
    for atom in atoms {
        if let AtomKey::RuleSet { name, .. } = atom
            && let Some(compiled) = referenced_sets.get(name)
            && compiled.is_empty()
        {
            let v = vars.mk_var(var_map[atom]);
            universe = universe.and(&v.not());
        }
    }

    // 3. Domain & suffix subsumption via reversed-label radix_trie + mutual exclusion.
    let mut suffix_trie: Trie<String, Vec<BddVariable>> = Trie::new();

    for atom in atoms {
        if let AtomKey::DomainSuffix(suffix) = atom {
            let key = reversed_domain_key(suffix);

            if let Some(vars_list) = suffix_trie.get_mut(&key) {
                vars_list.push(var_map[atom]);
            } else {
                suffix_trie.insert(key, vec![var_map[atom]]);
            }
        }
    }

    for atom in atoms {
        let (domain, is_exact) = match atom {
            AtomKey::Domain(d) => (d.as_str(), true),
            AtomKey::DomainSuffix(d) => (d.as_str(), false),
            _ => continue,
        };

        let child_var = var_map[atom];
        let mut probe = reversed_domain_key(domain);

        while !probe.is_empty() {
            if let Some(ancestors) = suffix_trie.get(&probe) {
                for &anc_var in ancestors {
                    if anc_var != child_var {
                        universe = universe.and(&vars.mk_var(child_var).imp(&vars.mk_var(anc_var)));
                    }
                }
            }

            let without_dot = probe.trim_end_matches('.');
            match without_dot.rfind('.') {
                Some(pos) => probe.truncate(pos + 1),
                None => break,
            }
        }

        if is_exact {
            for other in atoms {
                if other == atom {
                    continue;
                }

                let a = vars.mk_var(child_var);
                let b = vars.mk_var(var_map[other]);

                match other {
                    AtomKey::Domain(_) => {
                        universe = universe.and(&a.and(&b).not());
                    }
                    AtomKey::DomainSuffix(s) if !is_domain_suffix_of(domain, s) => {
                        universe = universe.and(&a.and(&b).not());
                    }
                    AtomKey::DomainKeyword(_) | AtomKey::DomainRegex(_) => {
                        if let Some(matched) = domain_matches_leaf(domain, &other.to_matcher()) {
                            if matched {
                                universe = universe.and(&a.imp(&b));
                            } else {
                                universe = universe.and(&a.and(&b).not());
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else {
            // Two disjoint suffixes cannot match the same hostname; suffix implies contained keyword.
            for other in atoms {
                if other == atom {
                    continue;
                }

                let a = vars.mk_var(child_var);
                let b = vars.mk_var(var_map[other]);

                match other {
                    AtomKey::DomainSuffix(other_s)
                        if !is_domain_suffix_of(domain, other_s)
                            && !is_domain_suffix_of(other_s, domain) =>
                    {
                        universe = universe.and(&a.and(&b).not());
                    }
                    AtomKey::DomainKeyword(kw) if !kw.is_empty() && domain.contains(kw) => {
                        universe = universe.and(&a.imp(&b));
                    }
                    _ => {}
                }
            }
        }
    }

    // 4. CIDR, port, and rule-set subsumption & disjointness.
    for (i, atom_a) in atoms.iter().enumerate() {
        for (j, atom_b) in atoms.iter().enumerate() {
            if i == j {
                continue;
            }

            let implies = match (atom_a, atom_b) {
                (
                    AtomKey::IpCidr {
                        cidr: a,
                        options: opts_a,
                    },
                    AtomKey::IpCidr {
                        cidr: b,
                        options: opts_b,
                    },
                ) => b.contains(a) && options_imply_no_resolve_monotonic(opts_a, opts_b),
                (AtomKey::SrcIpCidr(a), AtomKey::SrcIpCidr(b)) => b.contains(a),
                (AtomKey::DstPort(s1, e1), AtomKey::DstPort(s2, e2)) => s1 >= s2 && e1 <= e2,
                (AtomKey::SrcPort(s1, e1), AtomKey::SrcPort(s2, e2)) => s1 >= s2 && e1 <= e2,
                (
                    AtomKey::RuleSet {
                        name: n1,
                        options: opts_a,
                    },
                    AtomKey::RuleSet {
                        name: n2,
                        options: opts_b,
                    },
                ) => n1 == n2 && options_imply_no_resolve_monotonic(opts_a, opts_b),
                _ => false,
            };

            if implies {
                let a_bdd = vars.mk_var(var_map[atom_a]);
                let b_bdd = vars.mk_var(var_map[atom_b]);
                universe = universe.and(&a_bdd.imp(&b_bdd));
            }

            if i < j {
                let disjoint = match (atom_a, atom_b) {
                    (AtomKey::IpCidr { cidr: a, .. }, AtomKey::IpCidr { cidr: b, .. }) => {
                        !cidrs_overlap(*a, *b)
                    }
                    (AtomKey::SrcIpCidr(a), AtomKey::SrcIpCidr(b)) => !cidrs_overlap(*a, *b),
                    (AtomKey::DstPort(s1, e1), AtomKey::DstPort(s2, e2)) => e1 < s2 || e2 < s1,
                    (AtomKey::SrcPort(s1, e1), AtomKey::SrcPort(s2, e2)) => e1 < s2 || e2 < s1,
                    _ => false,
                };

                if disjoint {
                    let a_bdd = vars.mk_var(var_map[atom_a]);
                    let b_bdd = vars.mk_var(var_map[atom_b]);
                    universe = universe.and(&a_bdd.and(&b_bdd).not());
                }
            }
        }
    }

    // 5. Full port range 1..=65535 is a tautology.
    for atom in atoms {
        if matches!(
            atom,
            AtomKey::DstPort(1, 65535) | AtomKey::SrcPort(1, 65535)
        ) {
            universe = universe.and(&vars.mk_var(var_map[atom]));
        }
    }

    universe
}

fn encode_matcher(
    vars: &BddVariableSet,
    matcher: &RuleMatcher,
    var_map: &HashMap<AtomKey, BddVariable>,
) -> Bdd {
    if let Some(atom) = AtomKey::from_leaf(matcher) {
        return vars.mk_var(var_map[&atom]);
    }

    match matcher {
        RuleMatcher::Match => vars.mk_true(),
        RuleMatcher::Not(inner) => encode_matcher(vars, inner, var_map).not(),
        RuleMatcher::All(children) => children.iter().fold(vars.mk_true(), |acc, child| {
            acc.and(&encode_matcher(vars, child, var_map))
        }),
        RuleMatcher::Any(children) => children.iter().fold(vars.mk_false(), |acc, child| {
            acc.or(&encode_matcher(vars, child, var_map))
        }),
        _ => unreachable!("all leaf matchers handled by AtomKey::from_leaf"),
    }
}

/// Eliminates unsatisfiable (dead) and completely shadowed rules from `ir`.
///
/// When `emit_diagnostics` is `true`, emits `dead-rule` and `shadowed-rule` warnings
/// anchored to each eliminated rule's [`RuleOrigin`].
pub(crate) fn eliminate_dead_and_shadowed(ir: &mut PolicyIr, emit_diagnostics: bool) {
    if ir.rules.is_empty() {
        return;
    }

    let Some(bdd) = BddContext::build(&ir.rules, &ir.referenced_sets) else {
        eliminate_dead_branches_fast(ir, emit_diagnostics);
        return;
    };

    let mut remaining = bdd.universe.clone();
    let mut kept = Vec::with_capacity(ir.rules.len());

    for (idx, rule) in mem::take(&mut ir.rules).into_iter().enumerate() {
        let rule_bdd = bdd.encode(&rule.matcher);

        if rule_bdd.and(&bdd.universe).is_false() {
            ir.eliminated_rules += 1;
            if emit_diagnostics {
                ir.push_diagnostic(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("dead-rule")
                        .message(format!(
                            "rule #{} is unsatisfiable and was eliminated",
                            idx + 1
                        ))
                        .maybe_origin(rule.origin)
                        .build(),
                );
            }
            continue;
        }

        if rule_bdd.and(&remaining).is_false() {
            ir.eliminated_rules += 1;
            if emit_diagnostics {
                ir.push_diagnostic(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("shadowed-rule")
                        .message(format!(
                            "rule #{} is completely shadowed by earlier rules and was eliminated",
                            idx + 1
                        ))
                        .maybe_origin(rule.origin)
                        .build(),
                );
            }
            continue;
        }

        remaining = remaining.and(&rule_bdd.not());
        kept.push(rule);
    }

    ir.rules = kept;
}

/// Eliminates rules that are semantically redundant with the remaining tail policy:
///
/// - Any rule followed by an **explicit** catch-all `* => action` (or later rules) that
///   already guarantees the exact same action for every reachable request matching this rule.
/// - Any rule that is **unsupported** by `target_caps` whose action already matches the
///   effective fallback (including implicit `* => direct`) for every reachable request
///   (avoids false "skipped rule" warnings on semantic no-ops like `network:udp && dst-port:5353 => direct`
///   before implicit `* => direct`).
pub(crate) fn eliminate_tail_redundant(ir: &mut PolicyIr, target_caps: Option<&RuleCapabilities>) {
    if ir.rules.is_empty() {
        return;
    }

    let has_explicit_catchall = ir
        .rules
        .iter()
        .any(|r| matches!(r.matcher, RuleMatcher::Match));

    let Some(bdd) = BddContext::build(&ir.rules, &ir.referenced_sets) else {
        eliminate_tail_redundant_fast(ir, target_caps, has_explicit_catchall);
        return;
    };

    // Forward pass: compute each rule's effective reachable slice.
    let mut remaining = bdd.universe.clone();
    let mut slices = Vec::with_capacity(ir.rules.len());

    for rule in &ir.rules {
        let rule_bdd = bdd.encode(&rule.matcher);
        slices.push(rule_bdd.and(&remaining));
        remaining = remaining.and(&rule_bdd.not());
    }

    // Backward pass: track exact BDD per action for the suffix policy `[i+1..] + fallback`.
    let mut suffix_proxy = bdd.vars.mk_false();
    let mut suffix_direct = bdd.universe.clone();
    let mut suffix_reject = bdd.vars.mk_false();

    let mut drop_flags = vec![false; ir.rules.len()];

    for idx in (0..ir.rules.len()).rev() {
        let rule = &ir.rules[idx];
        let slice = &slices[idx];

        let is_wildcard = matches!(rule.matcher, RuleMatcher::Match);
        let suffix_same = match rule.action {
            RouteAction::Proxy => &suffix_proxy,
            RouteAction::Direct => &suffix_direct,
            RouteAction::Reject => &suffix_reject,
        };

        // True iff every reachable request matched by `rule` already resolves to `rule.action`
        // under the suffix policy.
        let redundant_with_suffix = slice.and(&suffix_same.not()).is_false();

        let is_unsupported =
            target_caps.is_some_and(|caps| caps.diagnose_rule(&rule.as_rule()).skipped);

        if !is_wildcard && redundant_with_suffix && (has_explicit_catchall || is_unsupported) {
            drop_flags[idx] = true;
            ir.eliminated_rules += 1;
            ir.push_diagnostic(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("redundant-rule")
                    .message(format!(
                        "rule #{} has the same action (`{}`) as the following fallback and was omitted",
                        idx + 1,
                        rule.action
                    ))
                    .maybe_origin(rule.origin.clone())
                    .build(),
            );
            continue;
        }

        // Incorporate this kept rule into the suffix action partition.
        let rule_bdd = bdd.encode(&rule.matcher);
        let not_rule = rule_bdd.not();
        suffix_proxy = suffix_proxy.and(&not_rule);
        suffix_direct = suffix_direct.and(&not_rule);
        suffix_reject = suffix_reject.and(&not_rule);

        let covered = rule_bdd.and(&bdd.universe);
        match rule.action {
            RouteAction::Proxy => suffix_proxy = suffix_proxy.or(&covered),
            RouteAction::Direct => suffix_direct = suffix_direct.or(&covered),
            RouteAction::Reject => suffix_reject = suffix_reject.or(&covered),
        }
    }

    let mut i = 0;
    ir.rules.retain(|_| {
        let keep = !drop_flags[i];
        i += 1;
        keep
    });
}

fn eliminate_tail_redundant_fast(
    ir: &mut PolicyIr,
    target_caps: Option<&RuleCapabilities>,
    has_explicit_catchall: bool,
) {
    // Walk strictly from the end until a rule with a different action is encountered.
    let fallback = ir
        .rules
        .iter()
        .find(|r| matches!(r.matcher, RuleMatcher::Match))
        .map_or(RouteAction::Direct, |r| r.action);

    let mut drop_flags = vec![false; ir.rules.len()];

    for idx in (0..ir.rules.len()).rev() {
        let rule = &ir.rules[idx];

        if matches!(rule.matcher, RuleMatcher::Match) {
            continue;
        }

        if rule.action != fallback {
            break;
        }

        let is_unsupported =
            target_caps.is_some_and(|caps| caps.diagnose_rule(&rule.as_rule()).skipped);

        if has_explicit_catchall || is_unsupported {
            drop_flags[idx] = true;
            ir.eliminated_rules += 1;
            ir.push_diagnostic(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("redundant-rule")
                    .message(format!(
                        "rule #{} has the same action (`{}`) as the following fallback and was omitted",
                        idx + 1,
                        rule.action
                    ))
                    .maybe_origin(rule.origin.clone())
                    .build(),
            );
        }
    }

    let mut i = 0;
    ir.rules.retain(|_| {
        let keep = !drop_flags[i];
        i += 1;
        keep
    });
}

/// Fast non-BDD fallback for large policies (> 64 unique atoms): catches exact duplicates,
/// rules after `*`, domain/suffix shadowing via `radix_trie`, CIDR shadowing via `iprange::IpSet`
/// (including multi-prefix merged coverage!), and port shadowing via `range-set-blaze`.
fn eliminate_dead_branches_fast(ir: &mut PolicyIr, emit_diagnostics: bool) {
    let mut seen_catch_all = false;
    let mut seen_exact: HashSet<RuleMatcher> = HashSet::new();
    let mut covered_suffixes: Trie<String, ()> = Trie::new();
    let mut covered_ip_resolve = IpSet::default();
    let mut covered_ip_any = IpSet::default();
    let mut covered_dst_ports = RangeSetBlaze::<u16>::new();
    let mut kept = Vec::with_capacity(ir.rules.len());

    for (idx, rule) in mem::take(&mut ir.rules).into_iter().enumerate() {
        if seen_catch_all {
            ir.eliminated_rules += 1;
            if emit_diagnostics {
                ir.push_diagnostic(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("shadowed-rule")
                        .message(format!(
                            "rule #{} appears after catch-all `*` and was eliminated",
                            idx + 1
                        ))
                        .maybe_origin(rule.origin)
                        .build(),
                );
            }
            continue;
        }

        let shadowed = match &rule.matcher {
            RuleMatcher::Domain(d) | RuleMatcher::DomainSuffix(d) => {
                covered_suffixes
                    .get_ancestor_value(&reversed_domain_key(d))
                    .is_some()
                    || seen_exact.contains(&rule.matcher)
            }
            RuleMatcher::IpCidr { cidr, options }
                if options.iter().all(|&o| o == MatcherOption::NoResolve) =>
            {
                if options.contains(&MatcherOption::NoResolve) {
                    covered_ip_any.contains_net(cidr)
                } else {
                    covered_ip_resolve.contains_net(cidr)
                }
            }
            RuleMatcher::DstPort(p) => {
                let probe = RangeSetBlaze::from_iter(iter::once(p.start()..=p.end()));
                probe.is_subset(&covered_dst_ports)
            }
            other => seen_exact.contains(other),
        };

        if shadowed {
            ir.eliminated_rules += 1;
            if emit_diagnostics {
                ir.push_diagnostic(
                    PolicyDiagnostic::builder()
                        .severity(DiagnosticSeverity::Warning)
                        .code("shadowed-rule")
                        .message(format!(
                            "rule #{} is completely shadowed by earlier rules and was eliminated",
                            idx + 1
                        ))
                        .maybe_origin(rule.origin)
                        .build(),
                );
            }
            continue;
        }

        match &rule.matcher {
            RuleMatcher::Match => seen_catch_all = true,
            RuleMatcher::DomainSuffix(d) => {
                covered_suffixes.insert(reversed_domain_key(d), ());
            }
            RuleMatcher::IpCidr { cidr, options }
                if options.iter().all(|&o| o == MatcherOption::NoResolve) =>
            {
                covered_ip_any.add_net(*cidr);
                covered_ip_any.simplify();
                if !options.contains(&MatcherOption::NoResolve) {
                    covered_ip_resolve.add_net(*cidr);
                    covered_ip_resolve.simplify();
                }
            }
            RuleMatcher::DstPort(p) => {
                covered_dst_ports.ranges_insert(p.start()..=p.end());
            }
            _ => {}
        }

        seen_exact.insert(rule.matcher.clone());
        kept.push(rule);
    }

    ir.rules = kept;
}

/// Computes the exact action partition `(proxy, direct, reject)` of the policy slice `rules`
/// (with implicit `* => direct` fallback) restricted to `scope`.
pub(crate) fn policy_action_partition(
    bdd: &BddContext,
    rules: &[IrRule],
    scope: &Bdd,
) -> (Bdd, Bdd, Bdd) {
    let mut rem = scope.clone();
    let mut proxy = bdd.vars.mk_false();
    let mut direct = bdd.vars.mk_false();
    let mut reject = bdd.vars.mk_false();

    for rule in rules {
        let slice = bdd.encode(&rule.matcher).and(&rem);
        match rule.action {
            RouteAction::Proxy => proxy = proxy.or(&slice),
            RouteAction::Direct => direct = direct.or(&slice),
            RouteAction::Reject => reject = reject.or(&slice),
        }
        rem = rem.and(&slice.not());
    }

    // Remaining unmatched traffic falls through to implicit `Direct`.
    direct = direct.or(&rem);

    (proxy, direct, reject)
}

/// Checks if the policy slice `rules` produces a single constant `RouteAction` across `slice`.
pub(crate) fn constant_action_on(
    bdd: &BddContext,
    rules: &[IrRule],
    slice: &Bdd,
) -> Option<RouteAction> {
    if slice.is_false() {
        return None;
    }

    let (proxy, direct, reject) = policy_action_partition(bdd, rules, slice);
    let has_proxy = !proxy.is_false();
    let has_direct = !direct.is_false();
    let has_reject = !reject.is_false();

    match (has_proxy, has_direct, has_reject) {
        (true, false, false) => Some(RouteAction::Proxy),
        (false, true, false) => Some(RouteAction::Direct),
        (false, false, true) => Some(RouteAction::Reject),
        _ => None,
    }
}
