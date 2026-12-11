//! Serializable opt-in lowering pass specifications shared across `domain`,
//! `rules-opt`, client backends, the OpenAPI schema, and the WASM console.

use bon::Builder;
use serde::{Deserialize, Serialize};
use strum::{AsRefStr, Display, EnumString};

use crate::RouteAction;

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Supported action-bucket evaluation orders for bucketed rule engines (such as Happ).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString, AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum BucketRouteOrder {
    BlockProxyDirect,
    BlockDirectProxy,
}

impl BucketRouteOrder {
    /// Returns the actions ordered from highest priority to lowest priority.
    pub const fn precedence(self) -> [RouteAction; 3] {
        match self {
            Self::BlockProxyDirect => {
                [RouteAction::Reject, RouteAction::Proxy, RouteAction::Direct]
            }
            Self::BlockDirectProxy => {
                [RouteAction::Reject, RouteAction::Direct, RouteAction::Proxy]
            }
        }
    }

    /// Returns the 0-based priority rank of `action` (lower means evaluated earlier).
    pub const fn rank(self, action: RouteAction) -> usize {
        let order = self.precedence();
        let mut idx = 0;

        while idx < order.len() {
            if order[idx] as u8 == action as u8 {
                return idx;
            }

            idx += 1;
        }

        order.len()
    }
}

/// DNS domain-resolution strategy inferred for bucketed engines.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Default,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum DomainStrategyHint {
    AsIs,
    #[default]
    IpIfNonMatch,
}

/// Rewrites trailing `!A => X; * => Y` (and De Morgan `!A && !B => X`) into `A => Y; * => X`
/// whenever the target supports `* => X`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InvertTailNegation {}

/// Simplifies later rules modulo BDD `remaining` conditioned only on earlier surviving rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContextSimplify {}

/// Expands locally materialized `@rule-set` references when nested inside `&&`/`||`/`!`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExpandRuleSetsInCombinators {
    #[builder(default = 500)]
    pub max_entries: usize,
}

impl Default for ExpandRuleSetsInCombinators {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// Pushes `!` inward (NNF), optionally distributes `&&` over `||` (bounded DNF),
/// and splits top-level `||` disjunctions into consecutive rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SplitDisjunctions {
    #[serde(default = "default_true")]
    #[builder(default = true)]
    pub distribute_and_over_or: bool,
    #[builder(default = 64)]
    pub max_clauses: usize,
}

impl Default for SplitDisjunctions {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// Lowers intra-dimension `&&`/`!` expressions into equivalent flat leaves
/// (port ranges, minimal IP CIDR sets, and RE2 domain regular expressions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExpandIntraDimension {
    #[serde(default)]
    #[builder(default)]
    pub ports: bool,
    #[serde(default)]
    #[builder(default)]
    pub ip_cidrs: bool,
    #[serde(default)]
    #[builder(default)]
    pub ignore_no_resolve: bool,
    #[builder(default = 128)]
    pub max_cidrs: usize,
    #[serde(default)]
    #[builder(default)]
    pub domains_to_regex: bool,
    #[builder(default = 256)]
    pub max_dfa_states: usize,
    #[builder(default = 2048)]
    pub max_regex_len: usize,
    #[builder(default = 100)]
    pub solver_timeout_ms: u64,
}

impl Default for ExpandIntraDimension {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// For ordered engines lacking `!`: hoists `(C && A && tail_j) => tail_j.action`
/// above `C => act` to eliminate negation without changing first-match semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PeelOrderedNegation {
    #[builder(default = 32)]
    pub max_rules_added: usize,
    #[serde(default)]
    #[builder(default)]
    pub allow_hoist_resolving_ip: bool,
}

impl Default for PeelOrderedNegation {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// For univariate engines lacking `&&`: peels cross-dimension conjunctions whenever
/// a univariate slice has a constant outcome over the remaining policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PeelUnivariateCrossDimension {
    #[serde(default)]
    #[builder(default)]
    pub allow_hoist_resolving_ip: bool,
}

impl Default for PeelUnivariateCrossDimension {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// For bucketed engines: picks optimal `RouteOrder`, subtracts same-dimension
/// cross-bucket inversions, infers `DomainStrategy`, and diagnoses irreducible conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CompileBuckets {
    pub allowed_orders: Vec<BucketRouteOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_limit: Option<usize>,
    #[serde(default = "default_true")]
    #[builder(default = true)]
    pub infer_domain_strategy: bool,
}

/// Closed, serializable sum of built-in opt-in lowering middlewares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "pass", rename_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LoweringPassSpec {
    InvertTailNegation(InvertTailNegation),
    ContextSimplify(ContextSimplify),
    ExpandRuleSetsInCombinators(ExpandRuleSetsInCombinators),
    SplitDisjunctions(SplitDisjunctions),
    ExpandIntraDimension(ExpandIntraDimension),
    PeelOrderedNegation(PeelOrderedNegation),
    PeelUnivariateCrossDimension(PeelUnivariateCrossDimension),
    CompileBuckets(CompileBuckets),
}

macro_rules! impl_pass_spec_from {
    ($($variant:ident),+ $(,)?) => {
        $(
            impl From<$variant> for LoweringPassSpec {
                fn from(value: $variant) -> Self {
                    Self::$variant(value)
                }
            }
        )+
    };
}

impl_pass_spec_from!(
    InvertTailNegation,
    ContextSimplify,
    ExpandRuleSetsInCombinators,
    SplitDisjunctions,
    ExpandIntraDimension,
    PeelOrderedNegation,
    PeelUnivariateCrossDimension,
    CompileBuckets,
);

/// Serializable stack of opt-in lowering middlewares declared by a client backend.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LoweringPlan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<LoweringPassSpec>,
    /// Run `passes` in exact declaration order instead of sorting stably by compiler phase.
    #[serde(default, skip_serializing_if = "is_false")]
    pub preserve_order: bool,
}

impl LoweringPlan {
    pub fn with(mut self, pass: impl Into<LoweringPassSpec>) -> Self {
        self.passes.push(pass.into());
        self
    }

    pub fn preserve_order(mut self, preserve: bool) -> Self {
        self.preserve_order = preserve;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.passes.is_empty()
    }
}
