//! Exact boolean algebra over TCP/UDP port ranges (`1..=65535`) backed by `range-set-blaze`.

use std::iter;

use domain::{PortSpec, RuleMatcher};
use range_set_blaze::RangeSetBlaze;

use super::Simplified;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortAxis {
    Dst,
    Src,
}

impl PortAxis {
    pub(crate) fn extract(self, matcher: &RuleMatcher) -> Option<PortSpec> {
        match (self, matcher) {
            (Self::Dst, RuleMatcher::DstPort(spec)) | (Self::Src, RuleMatcher::SrcPort(spec)) => {
                Some(*spec)
            }
            _ => None,
        }
    }

    pub(crate) fn wrap(self, spec: PortSpec) -> RuleMatcher {
        match self {
            Self::Dst => RuleMatcher::DstPort(spec),
            Self::Src => RuleMatcher::SrcPort(spec),
        }
    }
}

pub(crate) fn full_port_universe() -> RangeSetBlaze<u16> {
    RangeSetBlaze::from_iter(iter::once(1u16..=u16::MAX))
}

pub(crate) fn spec_to_range_set(spec: PortSpec) -> RangeSetBlaze<u16> {
    RangeSetBlaze::from_iter(iter::once(spec.start()..=spec.end()))
}

/// Evaluates an arbitrary boolean expression tree containing only `axis` port leaves
/// into its exact canonical set of ports. Returns `None` if any non-`axis` leaf is present.
pub(crate) fn eval_port_expr(matcher: &RuleMatcher, axis: PortAxis) -> Option<RangeSetBlaze<u16>> {
    if let Some(spec) = axis.extract(matcher) {
        return Some(spec_to_range_set(spec));
    }

    match matcher {
        RuleMatcher::Not(inner) => {
            let set = eval_port_expr(inner, axis)?;
            Some(full_port_universe() - set)
        }
        RuleMatcher::All(children) => {
            let mut acc = full_port_universe();

            for child in children {
                acc = acc & eval_port_expr(child, axis)?;
            }

            Some(acc)
        }
        RuleMatcher::Any(children) => {
            let mut acc = RangeSetBlaze::new();

            for child in children {
                acc |= eval_port_expr(child, axis)?;
            }

            Some(acc)
        }
        _ => None,
    }
}

/// Converts a canonical port set back into minimal `PortSpec` leaves (or `True` / `False`).
pub(crate) fn port_set_to_simplified(set: &RangeSetBlaze<u16>, axis: PortAxis) -> Simplified {
    if set.is_empty() {
        return Simplified::False;
    }

    if set.ranges_len() == 1
        && let Some(range) = set.ranges().next()
        && *range.start() == 1
        && *range.end() == u16::MAX
    {
        return Simplified::True;
    }

    let mut matchers: Vec<RuleMatcher> = set
        .ranges()
        .map(|range| {
            let (start, end) = (*range.start(), *range.end());
            let spec = if start == end {
                PortSpec::Single(start)
            } else {
                PortSpec::Range { start, end }
            };
            axis.wrap(spec)
        })
        .collect();

    if matchers.len() == 1 {
        Simplified::Expr(matchers.pop().unwrap())
    } else {
        Simplified::Expr(RuleMatcher::Any(matchers))
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn evaluates_port_intersection_difference_and_complement() {
        let expr = RuleMatcher::All(vec![
            RuleMatcher::DstPort(PortSpec::Range {
                start: 1,
                end: 1024,
            }),
            RuleMatcher::Not(Box::new(RuleMatcher::DstPort(PortSpec::Single(80)))),
            RuleMatcher::Not(Box::new(RuleMatcher::DstPort(PortSpec::Single(443)))),
        ]);

        let set = eval_port_expr(&expr, PortAxis::Dst).expect("pure dst-port expr");
        assert_eq!(
            port_set_to_simplified(&set, PortAxis::Dst),
            Simplified::Expr(RuleMatcher::Any(vec![
                RuleMatcher::DstPort(PortSpec::Range { start: 1, end: 79 }),
                RuleMatcher::DstPort(PortSpec::Range {
                    start: 81,
                    end: 442,
                }),
                RuleMatcher::DstPort(PortSpec::Range {
                    start: 444,
                    end: 1024,
                }),
            ]))
        );

        let full = RuleMatcher::Any(vec![
            RuleMatcher::DstPort(PortSpec::Single(443)),
            RuleMatcher::Not(Box::new(RuleMatcher::DstPort(PortSpec::Single(443)))),
        ]);
        let full_set = eval_port_expr(&full, PortAxis::Dst).expect("full");
        assert_eq!(
            port_set_to_simplified(&full_set, PortAxis::Dst),
            Simplified::True
        );
    }
}
