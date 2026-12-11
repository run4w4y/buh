//! Compiler middle-end IR, source provenance, diagnostics, and compiled outputs.

use std::collections::BTreeMap;

use bon::Builder;
use domain::{
    BucketRouteOrder, ConfigDiagnostic, DiagnosticSeverity, DomainStrategyHint, RouteAction, Rule,
    RuleMatcher,
};

use crate::CompiledRuleSet;

/// Provenance linking an expanded or rewritten IR rule back to its source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleOrigin {
    /// Index into the root `items: &[BundleItem]` slice passed to `compile_policy`.
    pub root_item_index: usize,
    /// Include chain if expanded from `@bundle` includes (empty for rules in the root document).
    pub include_path: Vec<String>,
}

/// One routing rule inside the middle-end IR, preserving source provenance across rewrites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrRule {
    pub matcher: RuleMatcher,
    pub action: RouteAction,
    pub origin: Option<RuleOrigin>,
}

impl IrRule {
    pub fn new(matcher: RuleMatcher, action: RouteAction, origin: Option<RuleOrigin>) -> Self {
        Self {
            matcher,
            action,
            origin,
        }
    }

    pub fn into_rule(self) -> Rule {
        Rule::new(self.matcher, self.action)
    }

    pub fn as_rule(&self) -> Rule {
        Rule::new(self.matcher.clone(), self.action)
    }
}

/// Structured compilation diagnostic carrying optional source provenance and help text.
#[derive(Debug, Clone, PartialEq, Eq, Builder)]
pub struct PolicyDiagnostic {
    pub severity: DiagnosticSeverity,
    #[builder(into)]
    pub code: String,
    #[builder(into)]
    pub message: String,
    #[builder(into)]
    pub help: Option<String>,
    pub origin: Option<RuleOrigin>,
}

impl PolicyDiagnostic {
    pub fn to_config_diagnostic(&self) -> ConfigDiagnostic {
        ConfigDiagnostic {
            severity: self.severity,
            code: self.code.clone(),
            message: self.message.clone(),
        }
    }

    pub fn into_config_diagnostic(self) -> ConfigDiagnostic {
        ConfigDiagnostic {
            severity: self.severity,
            code: self.code,
            message: self.message,
        }
    }
}

impl From<ConfigDiagnostic> for PolicyDiagnostic {
    fn from(diag: ConfigDiagnostic) -> Self {
        Self {
            severity: diag.severity,
            code: diag.code,
            message: diag.message,
            help: None,
            origin: None,
        }
    }
}

/// Target bucket routing plan produced by [`domain::CompileBuckets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketPlan {
    pub route_order: BucketRouteOrder,
    pub fallback_action: RouteAction,
    pub domain_strategy: DomainStrategyHint,
    /// True when `domain_strategy` faithfully honors `,no-resolve` on all surviving IP rules
    /// so final verification does not emit spurious `ignored-option` warnings.
    pub honors_no_resolve: bool,
}

/// Mutable compiler state threaded through the lowering pass pipeline.
#[derive(Debug, Clone, Default)]
pub struct PolicyIr {
    pub rules: Vec<IrRule>,
    pub referenced_sets: BTreeMap<String, CompiledRuleSet>,
    pub bucket_plan: Option<BucketPlan>,
    pub diagnostics: Vec<PolicyDiagnostic>,
    pub eliminated_rules: usize,
}

impl PolicyIr {
    pub fn push_diagnostic(&mut self, diag: PolicyDiagnostic) {
        let duplicate = self.diagnostics.iter().any(|existing| {
            existing.code == diag.code
                && existing.message == diag.message
                && existing.origin == diag.origin
        });

        if !duplicate {
            self.diagnostics.push(diag);
        }
    }
}

/// Output of resolving, analyzing, lowering, and optimizing a routing policy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompiledPolicy {
    pub rules: Vec<Rule>,
    pub referenced_sets: BTreeMap<String, CompiledRuleSet>,
    pub bucket_plan: Option<BucketPlan>,
    pub diagnostics: Vec<PolicyDiagnostic>,
    pub eliminated_rules: usize,
}

impl CompiledPolicy {
    pub fn config_diagnostics(&self) -> Vec<ConfigDiagnostic> {
        self.diagnostics
            .iter()
            .map(PolicyDiagnostic::to_config_diagnostic)
            .collect()
    }
}
