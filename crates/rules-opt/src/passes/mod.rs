//! Standalone, strictly-typed lowering middleware passes, static pipeline chaining,
//! and exhaustive registry dispatch for [`domain::LoweringPlan`].

mod buckets;
mod context;
mod expand_sets;
mod intra_dim;
mod peel;
mod split_or;
mod tail_invert;

use domain::{LoweringPassSpec, LoweringPlan, RuleCapabilities};

use crate::algebra::simplify_policy_shrink_only;
use crate::bdd::{eliminate_dead_and_shadowed, eliminate_tail_redundant};
use crate::ir::PolicyIr;

/// Read-only target context passed into every [`LoweringPass`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PassContext<'a> {
    pub target_caps: Option<&'a RuleCapabilities>,
}

/// Whether a lowering middleware mutated [`PolicyIr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOutcome {
    Unchanged,
    Changed,
}

/// Canonical compiler phases used by [`PassRegistry`] unless `plan.preserve_order` is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PassPhase {
    /// Pre-split whole-policy rewrites (e.g. tail negation inversion before De Morgan).
    PreSplit = 10,
    /// Materializing rule-sets nested inside combinators.
    Expand = 20,
    /// Disjunction splitting and bounded DNF distribution.
    Split = 30,
    /// Context-sensitive simplification using earlier target-surviving rules.
    Context = 40,
    /// Intra-dimension exact algebras (ports, IP CIDRs, domain -> RE2).
    IntraDimension = 50,
    /// Cross-rule and cross-dimension ordered peeling.
    Peel = 60,
    /// Target engine finalization (bucket routing order, cross-bucket subtraction, DNS strategy).
    Finalize = 70,
}

/// Standalone lowering middleware pass transforming [`PolicyIr`] in place.
pub trait LoweringPass {
    /// Stable kebab-case pass identifier.
    fn id(&self) -> &'static str;

    /// Canonical execution phase when driven from a declarative [`LoweringPlan`].
    fn phase(&self) -> PassPhase;

    /// Transforms `ir` in place, emitting any `Info` or `Warning` diagnostics.
    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome;
}

impl LoweringPass for LoweringPassSpec {
    fn id(&self) -> &'static str {
        match self {
            Self::InvertTailNegation(p) => p.id(),
            Self::ContextSimplify(p) => p.id(),
            Self::ExpandRuleSetsInCombinators(p) => p.id(),
            Self::SplitDisjunctions(p) => p.id(),
            Self::ExpandIntraDimension(p) => p.id(),
            Self::PeelOrderedNegation(p) => p.id(),
            Self::PeelUnivariateCrossDimension(p) => p.id(),
            Self::CompileBuckets(p) => p.id(),
        }
    }

    fn phase(&self) -> PassPhase {
        match self {
            Self::InvertTailNegation(p) => p.phase(),
            Self::ContextSimplify(p) => p.phase(),
            Self::ExpandRuleSetsInCombinators(p) => p.phase(),
            Self::SplitDisjunctions(p) => p.phase(),
            Self::ExpandIntraDimension(p) => p.phase(),
            Self::PeelOrderedNegation(p) => p.phase(),
            Self::PeelUnivariateCrossDimension(p) => p.phase(),
            Self::CompileBuckets(p) => p.phase(),
        }
    }

    fn run(&self, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        match self {
            Self::InvertTailNegation(p) => p.run(ir, ctx),
            Self::ContextSimplify(p) => p.run(ir, ctx),
            Self::ExpandRuleSetsInCombinators(p) => p.run(ir, ctx),
            Self::SplitDisjunctions(p) => p.run(ir, ctx),
            Self::ExpandIntraDimension(p) => p.run(ir, ctx),
            Self::PeelOrderedNegation(p) => p.run(ir, ctx),
            Self::PeelUnivariateCrossDimension(p) => p.run(ir, ctx),
            Self::CompileBuckets(p) => p.run(ir, ctx),
        }
    }
}

/// Built-in pass registry executing any declarative [`LoweringPlan`].
///
/// Sorts passes stably by [`PassPhase`] by default so backends cannot accidentally
/// mis-order dependent rewrites, unless `plan.preserve_order` is explicitly opted in.
pub struct PassRegistry;

impl PassRegistry {
    pub fn run_plan(plan: &LoweringPlan, ir: &mut PolicyIr, ctx: &PassContext<'_>) -> PassOutcome {
        if plan.is_empty() {
            return PassOutcome::Unchanged;
        }

        let mut ordered: Vec<&LoweringPassSpec> = plan.passes.iter().collect();

        if !plan.preserve_order {
            ordered.sort_by_key(|spec| spec.phase());
        }

        let mut overall = PassOutcome::Unchanged;
        let mut cleaned_before_finalize = false;

        for spec in ordered {
            if !plan.preserve_order
                && !cleaned_before_finalize
                && spec.phase() >= PassPhase::Finalize
                && overall == PassOutcome::Changed
            {
                eliminate_dead_and_shadowed(ir, false);
                eliminate_tail_redundant(ir, ctx.target_caps);
                cleaned_before_finalize = true;
            }

            if spec.run(ir, ctx) == PassOutcome::Changed {
                overall = PassOutcome::Changed;
                simplify_policy_shrink_only(ir);
            }
        }

        overall
    }
}
