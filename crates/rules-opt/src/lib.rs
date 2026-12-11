//! Host-agnostic rule resolution, Stage 1 leaf compaction, Stage 2 symbolic
//! BDD static analysis, and composable opt-in lowering middlewares for `buh`
//! routing policies.

mod algebra;
mod analyze;
mod bdd;
mod compact;
mod ir;
mod passes;
mod resolver;

#[cfg(test)]
mod test;

pub use analyze::{compile_policy, lower_rules};
pub use compact::{compact_matchers, compile_authored_rule_set, matcher_kind_counts};
pub use ir::{BucketPlan, CompiledPolicy, IrRule, PolicyDiagnostic, PolicyIr, RuleOrigin};
pub use passes::{LoweringPass, PassContext, PassOutcome, PassPhase, PassRegistry};
pub use resolver::{
    CanonicalId, CompiledRuleSet, EMPTY_RESOLVER, EmptyResolver, ModuleSummary, ResolveError,
    ResolvedBundle, ResolvedRuleSet, RuleResolver, WorkspaceResolver,
};
