//! Policy compilation pipeline: module resolution, universal simplification,
//! symbolic BDD pruning, opt-in lowering middlewares, and target verification.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::mem;

use domain::{
    BundleItem, DiagnosticSeverity, ImportTarget, MatcherOption, Rule, RuleCapabilities,
    RuleEngine, RuleMatcher, RuleSetSupport, SupportLevel,
};

use crate::algebra::{Simplified, simplify_matcher_shrink_only};
use crate::bdd::{eliminate_dead_and_shadowed, eliminate_tail_redundant};
use crate::compact::{
    compile_authored_rule_set, is_catch_all_regex, resolve_error_diagnostic,
    unbound_reference_diagnostic,
};
use crate::ir::{CompiledPolicy, IrRule, PolicyDiagnostic, PolicyIr, RuleOrigin};
use crate::passes::{PassContext, PassOutcome, PassRegistry};
use crate::resolver::{
    CanonicalId, CompiledRuleSet, ResolvedBundle, ResolvedRuleSet, RuleResolver,
};

/// Resolves all `use` aliases, `@bundle` includes, and `@rule-set` references, runs universal
/// simplification and BDD pruning, executes any target opt-in lowering middlewares, and verifies
/// final compatibility against `target_caps`.
pub fn compile_policy<R: RuleResolver + ?Sized>(
    root_id: Option<&CanonicalId>,
    items: &[BundleItem],
    resolver: &R,
    target_caps: Option<&RuleCapabilities>,
) -> CompiledPolicy {
    let mut visited = HashSet::new();

    if let Some(id) = root_id {
        visited.insert(id.clone());
    }

    let mut ir = PolicyIr::default();

    expand_bundle_items(root_id, items, resolver, &mut visited, None, &[], &mut ir);

    run_compilation_pipeline(ir, target_caps)
}

/// Runs the compilation & target-lowering pipeline on already-expanded [`Rule`]s
/// (used by standalone `RuleDialect::export_rules` callers).
pub fn lower_rules(
    rules: &[Rule],
    referenced_sets: &BTreeMap<String, CompiledRuleSet>,
    target_caps: Option<&RuleCapabilities>,
) -> CompiledPolicy {
    let ir_rules = rules
        .iter()
        .enumerate()
        .map(|(idx, rule)| {
            IrRule::new(
                rule.matcher.clone(),
                rule.action,
                Some(RuleOrigin {
                    root_item_index: idx,
                    include_path: Vec::new(),
                }),
            )
        })
        .collect();

    let ir = PolicyIr {
        rules: ir_rules,
        referenced_sets: referenced_sets.clone(),
        ..PolicyIr::default()
    };

    run_compilation_pipeline(ir, target_caps)
}

fn run_compilation_pipeline(
    mut ir: PolicyIr,
    target_caps: Option<&RuleCapabilities>,
) -> CompiledPolicy {
    if let Some(caps) = target_caps
        && caps.engine == RuleEngine::None
    {
        let total = ir.rules.len();

        if total > 0 {
            ir.push_diagnostic(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Info)
                    .code("routing-not-supported")
                    .message(format!(
                        "target client does not support client-side routing; {total} rule(s) omitted"
                    ))
                    .build(),
            );
        }

        return CompiledPolicy {
            rules: Vec::new(),
            referenced_sets: ir.referenced_sets,
            bucket_plan: None,
            diagnostics: ir.diagnostics,
            eliminated_rules: ir.eliminated_rules + total,
        };
    }

    // Regex sanity check on the expanded rules before simplification.
    let regex_diags: Vec<PolicyDiagnostic> = ir
        .rules
        .iter()
        .flat_map(|rule| {
            let mut found = Vec::new();
            check_regex_sanity(&rule.matcher, &rule.origin, &mut found);
            found
        })
        .collect();

    for diag in regex_diags {
        ir.push_diagnostic(diag);
    }

    // Stage U2: Universal shrink-only algebraic simplification (recording dead rules).
    simplify_initial_rules(&mut ir);

    // Stage U3: Symbolic BDD dead-branch, shadowing, and tail-redundancy elimination.
    eliminate_dead_and_shadowed(&mut ir, true);
    eliminate_tail_redundant(&mut ir, target_caps);

    // Stage P1–P8: Target-declared opt-in lowering middlewares.
    if let Some(caps) = target_caps
        && !caps.lowering.is_empty()
    {
        let ctx = PassContext {
            target_caps: Some(caps),
        };
        let outcome = PassRegistry::run_plan(&caps.lowering, &mut ir, &ctx);

        if outcome == PassOutcome::Changed {
            eliminate_dead_and_shadowed(&mut ir, false);
            eliminate_tail_redundant(&mut ir, Some(caps));
        }
    }

    // Stage V1: Final capability verification on the lowered IR.
    if let Some(caps) = target_caps {
        let honors_no_resolve = ir
            .bucket_plan
            .as_ref()
            .is_some_and(|plan| plan.honors_no_resolve);

        let mut kept = Vec::with_capacity(ir.rules.len());
        let mut cap_diags = Vec::new();

        for rule in mem::take(&mut ir.rules) {
            let compat = caps.diagnose_rule(&rule.as_rule());

            for diag in compat.diagnostics {
                if honors_no_resolve
                    && diag.code == "ignored-option"
                    && diag.message.contains(MatcherOption::NoResolve.dsl_name())
                {
                    continue;
                }

                cap_diags.push(
                    PolicyDiagnostic::builder()
                        .severity(diag.severity)
                        .code(diag.code)
                        .message(diag.message)
                        .help(diag.help)
                        .maybe_origin(rule.origin.clone())
                        .build(),
                );
            }

            if compat.skipped {
                ir.eliminated_rules += 1;
                continue;
            }

            kept.push(rule);
        }

        ir.rules = kept;

        for diag in cap_diags {
            ir.push_diagnostic(diag);
        }

        check_rule_set_support(&mut ir, caps);
    }

    CompiledPolicy {
        rules: ir.rules.into_iter().map(IrRule::into_rule).collect(),
        referenced_sets: ir.referenced_sets,
        bucket_plan: ir.bucket_plan,
        diagnostics: ir.diagnostics,
        eliminated_rules: ir.eliminated_rules,
    }
}

fn simplify_initial_rules(ir: &mut PolicyIr) {
    let mut kept = Vec::with_capacity(ir.rules.len());
    let mut new_diags = Vec::new();

    for (idx, mut rule) in mem::take(&mut ir.rules).into_iter().enumerate() {
        match simplify_matcher_shrink_only(&rule.matcher, &ir.referenced_sets) {
            Simplified::False => {
                ir.eliminated_rules += 1;
                new_diags.push(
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
            Simplified::True => {
                rule.matcher = RuleMatcher::Match;
                kept.push(rule);
            }
            Simplified::Expr(next) => {
                rule.matcher = next;
                kept.push(rule);
            }
        }
    }

    ir.rules = kept;

    for diag in new_diags {
        ir.push_diagnostic(diag);
    }
}

struct BoundImport {
    target: ImportTarget,
    resolved: bool,
}

fn expand_bundle_items<R: RuleResolver + ?Sized>(
    from: Option<&CanonicalId>,
    items: &[BundleItem],
    resolver: &R,
    visited: &mut HashSet<CanonicalId>,
    inherited_root_index: Option<usize>,
    include_path: &[String],
    ir: &mut PolicyIr,
) {
    let mut scope: HashMap<String, BoundImport> = HashMap::new();

    for (idx, item) in items.iter().enumerate() {
        let root_idx = inherited_root_index.unwrap_or(idx);
        let origin = Some(RuleOrigin {
            root_item_index: root_idx,
            include_path: include_path.to_vec(),
        });

        match item {
            BundleItem::Use(decl) => {
                let Some(name) = decl.bound_name() else {
                    continue;
                };

                let target = decl.target.clone();
                let bundle_res = resolver.resolve_bundle(from, &target);
                let rule_set_res = resolver.resolve_rule_set(from, &target);
                let resolved = bundle_res.is_ok() || rule_set_res.is_ok();

                if !resolved
                    && let Err(err) = bundle_res
                        .map(|_| ())
                        .or_else(|e| rule_set_res.map(|_| ()).map_err(|_| e))
                {
                    let mut diag: PolicyDiagnostic =
                        resolve_error_diagnostic(target.display_name(), &err).into();
                    diag.origin = origin.clone();
                    ir.push_diagnostic(diag);
                }

                if scope
                    .insert(name.to_owned(), BoundImport { target, resolved })
                    .is_some()
                {
                    ir.push_diagnostic(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Error)
                            .code("duplicate-import")
                            .message(format!("duplicate `use` binding `{name}`"))
                            .maybe_origin(origin)
                            .build(),
                    );
                }
            }
            BundleItem::Include { name } => {
                let Some(binding) = scope.get(name) else {
                    let mut diag: PolicyDiagnostic = unbound_reference_diagnostic(name).into();
                    diag.origin = origin;
                    ir.push_diagnostic(diag);
                    continue;
                };

                if !binding.resolved {
                    continue;
                }

                let target = &binding.target;

                match resolver.resolve_bundle(from, target) {
                    Ok(ResolvedBundle::Loaded { id, items: nested }) => {
                        if !visited.insert(id.clone()) {
                            ir.push_diagnostic(
                                PolicyDiagnostic::builder()
                                    .severity(DiagnosticSeverity::Error)
                                    .code("cyclic-bundle")
                                    .message(format!(
                                        "cyclic bundle include detected involving `{}`",
                                        target.display_name()
                                    ))
                                    .maybe_origin(origin)
                                    .build(),
                            );
                            continue;
                        }

                        let mut next_path = include_path.to_vec();
                        next_path.push(name.clone());

                        expand_bundle_items(
                            Some(&id),
                            &nested,
                            resolver,
                            visited,
                            Some(root_idx),
                            &next_path,
                            ir,
                        );
                        visited.remove(&id);
                    }
                    Ok(ResolvedBundle::WrongKindRuleSet { .. }) => {
                        ir.push_diagnostic(
                            PolicyDiagnostic::builder()
                                .severity(DiagnosticSeverity::Error)
                                .code("wrong-module-kind")
                                .message(format!(
                                    "`@{name}` is a rule-set (has no routing action); write `@{name} => proxy | direct | reject`"
                                ))
                                .maybe_origin(origin)
                                .build(),
                        );
                    }
                    Err(err) => {
                        let mut diag: PolicyDiagnostic =
                            resolve_error_diagnostic(name, &err).into();
                        diag.origin = origin;
                        ir.push_diagnostic(diag);
                    }
                }
            }
            BundleItem::Rule(rule) => {
                let rewritten =
                    rewrite_matcher_refs(from, &rule.matcher, &scope, resolver, &origin, ir);
                ir.rules.push(IrRule::new(rewritten, rule.action, origin));
            }
        }
    }
}

fn rewrite_matcher_refs<R: RuleResolver + ?Sized>(
    from: Option<&CanonicalId>,
    matcher: &RuleMatcher,
    scope: &HashMap<String, BoundImport>,
    resolver: &R,
    origin: &Option<RuleOrigin>,
    ir: &mut PolicyIr,
) -> RuleMatcher {
    match matcher {
        RuleMatcher::RuleSet { name, options } => {
            let Some(binding) = scope.get(name) else {
                let mut diag: PolicyDiagnostic = unbound_reference_diagnostic(name).into();
                diag.origin = origin.clone();
                ir.push_diagnostic(diag);
                return matcher.clone();
            };

            if !binding.resolved {
                return matcher.clone();
            }

            let target = &binding.target;

            match resolver.resolve_rule_set(from, target) {
                Ok(ResolvedRuleSet::Loaded { set, .. }) => {
                    let canonical_slug = set.slug.clone();
                    ir.referenced_sets
                        .entry(canonical_slug.clone())
                        .or_insert_with(|| set.into_owned());

                    RuleMatcher::RuleSet {
                        name: canonical_slug,
                        options: options.clone(),
                    }
                }
                Ok(ResolvedRuleSet::Authored { id, items }) => {
                    let slug = match target {
                        ImportTarget::Slug(s) => s.clone(),
                        ImportTarget::Path(_) => name.clone(),
                    };

                    if !ir.referenced_sets.contains_key(&slug) {
                        let (compiled, nested_diags) =
                            compile_authored_rule_set(&slug, Some(&id), &items, resolver);
                        for raw in nested_diags {
                            let mut diag: PolicyDiagnostic = raw.into();
                            diag.origin = origin.clone();
                            ir.push_diagnostic(diag);
                        }
                        ir.referenced_sets.insert(slug.clone(), compiled);
                    }

                    RuleMatcher::RuleSet {
                        name: slug,
                        options: options.clone(),
                    }
                }
                Ok(ResolvedRuleSet::WrongKindBundle { .. }) => {
                    ir.push_diagnostic(
                        PolicyDiagnostic::builder()
                            .severity(DiagnosticSeverity::Error)
                            .code("wrong-module-kind")
                            .message(format!(
                                "`@{name}` is a routing bundle (already defines actions); use it as a standalone line `@{name}` instead of inside an expression"
                            ))
                            .maybe_origin(origin.clone())
                            .build(),
                    );
                    matcher.clone()
                }
                Err(err) => {
                    let mut diag: PolicyDiagnostic = resolve_error_diagnostic(name, &err).into();
                    diag.origin = origin.clone();
                    ir.push_diagnostic(diag);
                    matcher.clone()
                }
            }
        }
        RuleMatcher::All(children) => RuleMatcher::All(
            children
                .iter()
                .map(|child| rewrite_matcher_refs(from, child, scope, resolver, origin, ir))
                .collect(),
        ),
        RuleMatcher::Any(children) => RuleMatcher::Any(
            children
                .iter()
                .map(|child| rewrite_matcher_refs(from, child, scope, resolver, origin, ir))
                .collect(),
        ),
        RuleMatcher::Not(inner) => RuleMatcher::Not(Box::new(rewrite_matcher_refs(
            from, inner, scope, resolver, origin, ir,
        ))),
        other => other.clone(),
    }
}

fn check_regex_sanity(
    matcher: &RuleMatcher,
    origin: &Option<RuleOrigin>,
    diagnostics: &mut Vec<PolicyDiagnostic>,
) {
    match matcher {
        RuleMatcher::DomainRegex(pattern) if is_catch_all_regex(pattern) => {
            diagnostics.push(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Warning)
                    .code("catch-all-regex")
                    .message(format!(
                        "regex `{pattern}` matches every domain; consider using `*` or a narrower pattern"
                    ))
                    .maybe_origin(origin.clone())
                    .build(),
            );
        }
        RuleMatcher::All(items) | RuleMatcher::Any(items) => {
            for item in items {
                check_regex_sanity(item, origin, diagnostics);
            }
        }
        RuleMatcher::Not(inner) => check_regex_sanity(inner, origin, diagnostics),
        _ => {}
    }
}

fn check_rule_set_support(ir: &mut PolicyIr, caps: &RuleCapabilities) {
    let RuleSetSupport::Inline {
        max_entries,
        supports_geo_alias,
    } = caps.rule_sets
    else {
        return;
    };

    let mut used_slugs: BTreeMap<String, Option<RuleOrigin>> = BTreeMap::new();

    for rule in &ir.rules {
        collect_rule_set_origins(&rule.matcher, &rule.origin, &mut used_slugs);
    }

    let mut new_diags = Vec::new();

    for (slug, origin) in used_slugs {
        let Some(feed) = ir.referenced_sets.get(&slug) else {
            continue;
        };

        if supports_geo_alias && feed.geo_alias.is_some() {
            continue;
        }

        if feed.opaque {
            new_diags.push(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Warning)
                    .code("rule-set-not-inlinable")
                    .message(format!(
                        "rule-set `@{slug}` is not materialized locally and has no geo alias; skipped for inline routing"
                    ))
                    .maybe_origin(origin)
                    .build(),
            );
            continue;
        }

        if let Some(limit) = max_entries
            && feed.matchers.len() > limit
        {
            new_diags.push(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Warning)
                    .code("rule-set-not-inlinable")
                    .message(format!(
                        "rule-set `@{slug}` has {} entries (inline limit {limit}) and no geo alias; skipped",
                        feed.matchers.len()
                    ))
                    .maybe_origin(origin)
                    .build(),
            );
            continue;
        }

        let unsupported_count = feed
            .matchers
            .iter()
            .filter(|m| {
                m.kind()
                    .is_none_or(|k| caps.support_for_matcher(k) == SupportLevel::Unsupported)
            })
            .count();

        if unsupported_count > 0 {
            new_diags.push(
                PolicyDiagnostic::builder()
                    .severity(DiagnosticSeverity::Warning)
                    .code("rule-set-partial-support")
                    .message(format!(
                        "rule-set `@{slug}` has {unsupported_count} entry/entries unsupported by target client; those entries will be skipped"
                    ))
                    .maybe_origin(origin)
                    .build(),
            );
        }
    }

    for diag in new_diags {
        ir.push_diagnostic(diag);
    }
}

fn collect_rule_set_origins(
    matcher: &RuleMatcher,
    origin: &Option<RuleOrigin>,
    out: &mut BTreeMap<String, Option<RuleOrigin>>,
) {
    match matcher {
        RuleMatcher::RuleSet { name, .. } => {
            out.entry(name.clone()).or_insert_with(|| origin.clone());
        }
        RuleMatcher::All(children) | RuleMatcher::Any(children) => {
            for child in children {
                collect_rule_set_origins(child, origin, out);
            }
        }
        RuleMatcher::Not(inner) => collect_rule_set_origins(inner, origin, out),
        _ => {}
    }
}
