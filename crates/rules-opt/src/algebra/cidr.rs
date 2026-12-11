//! Exact IPv4/IPv6 CIDR set algebra backed by `iprange` + `ipnet`.

use std::collections::BTreeSet;

use domain::{MatcherOption, RuleMatcher};
use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use iprange::IpRange;

use super::Simplified;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CidrAxis {
    Dst,
    Src,
}

/// Dual-stack IPv4 + IPv6 simplified prefix set.
#[derive(Debug, Clone, Default)]
pub(crate) struct IpSet {
    pub(crate) v4: IpRange<Ipv4Net>,
    pub(crate) v6: IpRange<Ipv6Net>,
}

impl IpSet {
    pub(crate) fn from_net(net: IpNet) -> Self {
        let mut set = Self::default();
        set.add_net(net);
        set
    }

    pub(crate) fn add_net(&mut self, net: IpNet) {
        match net {
            IpNet::V4(v4) => {
                self.v4.add(v4);
            }
            IpNet::V6(v6) => {
                self.v6.add(v6);
            }
        }
    }

    pub(crate) fn simplify(&mut self) {
        self.v4.simplify();
        self.v6.simplify();
    }

    pub(crate) fn intersect(&self, other: &Self) -> Self {
        Self {
            v4: self.v4.intersect(&other.v4),
            v6: self.v6.intersect(&other.v6),
        }
    }

    pub(crate) fn exclude(&self, other: &Self) -> Self {
        Self {
            v4: self.v4.exclude(&other.v4),
            v6: self.v6.exclude(&other.v6),
        }
    }

    pub(crate) fn contains_net(&self, net: &IpNet) -> bool {
        match net {
            IpNet::V4(v4) => self.v4.contains(v4),
            IpNet::V6(v6) => self.v6.contains(v6),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    pub(crate) fn to_nets(&self) -> Vec<IpNet> {
        let mut out = Vec::new();
        out.extend(self.v4.iter().map(IpNet::V4));
        out.extend(self.v6.iter().map(IpNet::V6));
        out
    }
}

/// Checks whether two option sets can be combined in CIDR algebra.
///
/// When `ignore_no_resolve` is true (e.g. Happ), all `IpCidr` options are treated identically.
/// Otherwise options must match exactly.
pub(crate) fn cidr_options_compatible(
    a: &BTreeSet<MatcherOption>,
    b: &BTreeSet<MatcherOption>,
    ignore_no_resolve: bool,
) -> bool {
    if ignore_no_resolve {
        a.iter()
            .copied()
            .filter(|&opt| opt != MatcherOption::NoResolve)
            .eq(b
                .iter()
                .copied()
                .filter(|&opt| opt != MatcherOption::NoResolve))
    } else {
        a == b
    }
}

/// Reduces a positive-guarded conjunction of `IpCidr` (or `SrcIpCidr`) literals
/// (`positive_1 && ... && !negative_1 && ...`) into minimal CIDR prefixes.
///
/// Requires at least one positive CIDR literal so the lowered predicate still requires
/// a destination/source IP to exist (preventing unbounded `!ip-cidr` from mis-matching
/// domain-only requests).
pub(crate) fn reduce_guarded_cidr_conjunction(
    positives: &[IpNet],
    negatives: &[IpNet],
    axis: CidrAxis,
    options: &BTreeSet<MatcherOption>,
    max_cidrs: usize,
) -> Result<Simplified, usize> {
    let Some((&first, rest)) = positives.split_first() else {
        return Ok(Simplified::False);
    };

    let mut current = IpSet::from_net(first);

    for &net in rest {
        current = current.intersect(&IpSet::from_net(net));
        if current.is_empty() {
            return Ok(Simplified::False);
        }
    }

    if !negatives.is_empty() {
        let mut excluded = IpSet::default();
        for &net in negatives {
            excluded.add_net(net);
        }
        excluded.simplify();
        current = current.exclude(&excluded);
    }

    let nets = current.to_nets();

    if nets.is_empty() {
        return Ok(Simplified::False);
    }

    if nets.len() > max_cidrs {
        return Err(nets.len());
    }

    let mut matchers: Vec<RuleMatcher> = nets
        .into_iter()
        .map(|cidr| match axis {
            CidrAxis::Dst => RuleMatcher::IpCidr {
                cidr,
                options: options.clone(),
            },
            CidrAxis::Src => RuleMatcher::SrcIpCidr(cidr),
        })
        .collect();

    if matchers.len() == 1 {
        Ok(Simplified::Expr(matchers.pop().unwrap()))
    } else {
        Ok(Simplified::Expr(RuleMatcher::Any(matchers)))
    }
}

/// Subtracts `excluded` CIDRs from a single `IpCidr` rule matcher.
pub(crate) fn subtract_ip_cidrs(
    base: IpNet,
    excluded: &[IpNet],
    options: &BTreeSet<MatcherOption>,
    max_cidrs: usize,
) -> Result<Vec<RuleMatcher>, usize> {
    match reduce_guarded_cidr_conjunction(&[base], excluded, CidrAxis::Dst, options, max_cidrs)? {
        Simplified::False => Ok(Vec::new()),
        Simplified::True => unreachable!("bounded CIDR subtraction cannot produce True"),
        Simplified::Expr(RuleMatcher::Any(items)) => Ok(items),
        Simplified::Expr(single) => Ok(vec![single]),
    }
}

/// Checks whether two single IP CIDRs intersect.
pub(crate) fn cidrs_overlap(a: IpNet, b: IpNet) -> bool {
    match (a, b) {
        (IpNet::V4(a), IpNet::V4(b)) => a.contains(&b) || b.contains(&a),
        (IpNet::V6(a), IpNet::V6(b)) => a.contains(&b) || b.contains(&a),
        _ => false,
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn subtracts_nested_subnet_into_minimal_prefix_cover() {
        let base: IpNet = "10.0.0.0/8".parse().unwrap();
        let excluded: IpNet = "10.0.0.0/16".parse().unwrap();
        let opts = BTreeSet::from([MatcherOption::NoResolve]);

        let lowered =
            reduce_guarded_cidr_conjunction(&[base], &[excluded], CidrAxis::Dst, &opts, 32)
                .expect("within budget");

        let Simplified::Expr(RuleMatcher::Any(cidrs)) = lowered else {
            panic!("expected Any of 8 CIDRs, got {lowered:?}");
        };

        assert_eq!(cidrs.len(), 8);

        // Re-merging with the excluded subnet must recover the exact original `/8`.
        let mut rebuilt = IpSet::from_net(excluded);
        for matcher in &cidrs {
            let RuleMatcher::IpCidr { cidr, options } = matcher else {
                panic!("expected IpCidr");
            };
            assert_eq!(options, &opts);
            assert!(!cidrs_overlap(*cidr, excluded));
            rebuilt.add_net(*cidr);
        }
        rebuilt.simplify();
        assert_eq!(rebuilt.to_nets(), vec![base]);
    }

    #[test]
    fn enforces_max_cidr_budget() {
        let base: IpNet = "10.0.0.0/8".parse().unwrap();
        let excluded: IpNet = "10.0.0.1/32".parse().unwrap();

        let err = reduce_guarded_cidr_conjunction(
            &[base],
            &[excluded],
            CidrAxis::Dst,
            &BTreeSet::new(),
            4,
        )
        .expect_err("24 CIDRs should exceed budget 4");

        assert_eq!(err, 24);
    }

    #[test]
    fn ip_set_catches_multi_prefix_shadowing() {
        let mut covered = IpSet::default();
        covered.add_net("10.0.0.0/25".parse().unwrap());
        covered.add_net("10.0.0.128/25".parse().unwrap());
        covered.simplify();

        assert!(covered.contains_net(&"10.0.0.0/24".parse().unwrap()));
        assert!(!covered.contains_net(&"10.0.0.0/23".parse().unwrap()));
    }
}
