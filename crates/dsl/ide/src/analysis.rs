//! Direct CST analysis combining syntax diagnostics, `dsl-lower` semantic checks,
//! contextual `@rule-set`/`@bundle` warnings, target-capability lints, semantic
//! highlighting, and quick fixes.

use std::collections::HashMap;

use bon::Builder;
use derive_where::derive_where;
use domain::{
    BundleItem, DiagnosticSeverity as DomainSeverity, ImportTarget, MatcherOption, Rule,
    RuleCapabilities, RuleMatcher, RuleSetItem,
};
use dsl_cst::{
    Cst, CstBackend, IncrementalCst, Kind as CstKind, Node, OptionSpan,
    ast::{DocumentNode, ExprNode},
};
use dsl_lexer::Span;
use dsl_lower::{
    LowerError, LowerErrorKind, combine_binary, lower_action, lower_predicate, lower_set_ref,
    lower_use,
};
use dsl_parser::{Parser, SyntaxDiagnostic, SyntaxError};
use rules_opt::{
    CanonicalId, EMPTY_RESOLVER, ResolveError, ResolvedBundle, ResolvedRuleSet, RuleResolver,
    compile_authored_rule_set, compile_policy,
};
use serde::{Deserialize, Serialize};

use crate::{
    LineIndex, SemanticToken, highlight_node,
    hints::{
        QuickFix, line_delete_span, lower_details, module_details, syntax_details, use_import_edit,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// Whether the document being analyzed is a routing bundle (`=> action`) or a
/// headless rule-set (matchers only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentKind {
    #[default]
    Bundle,
    RuleSet,
}

/// Secondary source location attached to a [`Diagnostic`] (for example the opening
/// `(` of an unclosed group or `"` of an unclosed string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceNote {
    pub span: Span,
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub message: String,
}

/// Rich source-anchored IDE diagnostic with hint text and optional quick fixes.
#[derive(Debug, Clone, PartialEq, Eq, Builder)]
pub struct Diagnostic {
    pub span: Span,
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub severity: DiagnosticSeverity,
    #[builder(into)]
    pub message: String,
    #[builder(into)]
    pub help: Option<String>,
    pub secondary: Option<SourceNote>,
    #[builder(default)]
    pub fixes: Vec<QuickFix>,
}

/// Workspace context supplied to contextual lints, completions, and hover.
#[derive(Clone, Copy)]
#[derive_where(Debug)]
pub struct IdeContext<'a> {
    pub kind: DocumentKind,
    #[derive_where(skip)]
    pub resolver: &'a dyn RuleResolver,
    pub from: Option<&'a CanonicalId>,
    pub target_capabilities: Option<&'a RuleCapabilities>,
}

impl Default for IdeContext<'static> {
    fn default() -> Self {
        Self {
            kind: DocumentKind::Bundle,
            resolver: &EMPTY_RESOLVER,
            from: None,
            target_capabilities: None,
        }
    }
}

/// Full IDE analysis result over a CST document root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub tokens: Vec<SemanticToken>,
    pub items: Vec<BundleItem>,
    pub rule_set_items: Vec<RuleSetItem>,
    pub rules: Vec<Rule>,
    pub rule_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

impl Analysis {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    }

    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count()
    }
}

/// One-shot CST parse + IDE analysis result (used by CLI, tests, and standalone callers).
#[derive(Debug, Clone)]
pub struct CodeAnalysis<'src> {
    pub cst: Cst<'src>,
    pub syntax_diagnostics: Vec<SyntaxDiagnostic>,
    pub analysis: Analysis,
}

impl CodeAnalysis<'_> {
    pub fn has_syntax_errors(&self) -> bool {
        !self.syntax_diagnostics.is_empty()
    }
}

/// Analyzes an [`IncrementalCst`] directly without re-parsing untouched lines.
pub fn analyze_incremental(session: &IncrementalCst, ctx: &IdeContext<'_>) -> Analysis {
    analyze_cst(session.source(), session.root(), session.diagnostics(), ctx)
}

/// Analyzes a borrowed CST root directly, including explicit-`use` scope checks,
/// host module resolution, and transitive cycle / BDD / target-lowering analysis via `ctx.resolver`.
pub fn analyze_cst(
    source: &str,
    root: &Node,
    syntax_diagnostics: &[SyntaxDiagnostic],
    ctx: &IdeContext<'_>,
) -> Analysis {
    let tokens = highlight_node(source, root);
    let checked = check_cst(source, root, ctx);
    let mut semantic_diags = checked.semantic_diags;
    let has_syntax_errors = !syntax_diagnostics.is_empty();
    let has_semantic_errors = semantic_diags
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);

    if !has_syntax_errors && !has_semantic_errors {
        match ctx.kind {
            DocumentKind::Bundle if !checked.bundle_items.is_empty() => {
                let compiled = compile_policy(
                    ctx.from,
                    &checked.bundle_items,
                    ctx.resolver,
                    ctx.target_capabilities,
                );

                for diag in compiled.diagnostics {
                    let severity = match diag.severity {
                        DomainSeverity::Error => DiagnosticSeverity::Error,
                        DomainSeverity::Warning => DiagnosticSeverity::Warning,
                        DomainSeverity::Info => continue,
                    };

                    let item_index = diag.origin.as_ref().map(|o| o.root_item_index);

                    if diag.code == "shadowed-rule"
                        && item_index
                            .is_some_and(|idx| checked.unreachable_item_indices.contains(&idx))
                    {
                        continue;
                    }

                    let mut span = item_index
                        .and_then(|idx| checked.item_spans.get(idx).copied())
                        .unwrap_or_else(|| Span::new(0, 0));
                    let mut fixes = Vec::new();

                    if diag.code == "ignored-option"
                        && let Some(idx) = item_index
                        && let Some(opt_spans) = checked.rule_option_spans.get(&idx)
                    {
                        for &(opt, opt_span, removal_span) in opt_spans {
                            if diag.message.contains(opt.dsl_name()) {
                                span = opt_span;
                                fixes.push(QuickFix::delete(
                                    format!("Remove `,{}`", opt.dsl_name()),
                                    removal_span,
                                ));
                                break;
                            }
                        }
                    }

                    semantic_diags.push(PendingSemantic {
                        span,
                        severity,
                        message: diag.message,
                        help: diag.help,
                        secondary: None,
                        fixes,
                    });
                }
            }
            DocumentKind::RuleSet if !checked.rule_set_items.is_empty() => {
                let slug = ctx.from.map_or("rule-set", |id| id.0.as_str());
                let (_, opt_diags) = compile_authored_rule_set(
                    slug,
                    ctx.from,
                    &checked.rule_set_items,
                    ctx.resolver,
                );

                for diag in opt_diags {
                    let severity = match diag.severity {
                        DomainSeverity::Error => DiagnosticSeverity::Error,
                        DomainSeverity::Warning => DiagnosticSeverity::Warning,
                        DomainSeverity::Info => continue,
                    };

                    semantic_diags.push(PendingSemantic {
                        span: Span::new(0, 0),
                        severity,
                        message: diag.message,
                        help: None,
                        secondary: None,
                        fixes: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }

    let diagnostics = project_diagnostics(source, syntax_diagnostics, semantic_diags);

    Analysis {
        tokens,
        items: checked.bundle_items,
        rule_set_items: checked.rule_set_items,
        rules: checked.rules,
        rule_count: checked.rule_count,
        diagnostics,
    }
}

/// Parses `source` once through `dsl-cst` in recovering mode and analyzes it.
pub fn analyze_code<'src>(source: &'src str, ctx: &IdeContext<'_>) -> CodeAnalysis<'src> {
    let report = Parser::new(CstBackend).recovering().parse(source);
    let (cst, syntax_diagnostics) = report.into_parts();

    let analysis = match cst.root() {
        Some(root) => analyze_cst(source, root, &syntax_diagnostics, ctx),
        None => Analysis {
            tokens: Vec::new(),
            items: Vec::new(),
            rule_set_items: Vec::new(),
            rules: Vec::new(),
            rule_count: 0,
            diagnostics: project_diagnostics(source, &syntax_diagnostics, Vec::new()),
        },
    };

    CodeAnalysis {
        cst,
        syntax_diagnostics,
        analysis,
    }
}

struct PendingSemantic {
    span: Span,
    severity: DiagnosticSeverity,
    message: String,
    help: Option<String>,
    secondary: Option<(Span, String)>,
    fixes: Vec<QuickFix>,
}

struct ScopeBinding {
    decl_span: Span,
    is_bundle: bool,
    is_rule_set: bool,
    resolved_ok: bool,
    used: bool,
}

#[derive(Default)]
struct CheckedCst {
    bundle_items: Vec<BundleItem>,
    item_spans: Vec<Span>,
    unreachable_item_indices: Vec<usize>,
    rule_option_spans: HashMap<usize, Vec<(MatcherOption, Span, Span)>>,
    rule_set_items: Vec<RuleSetItem>,
    rules: Vec<Rule>,
    rule_count: usize,
    semantic_diags: Vec<PendingSemantic>,
}

fn check_cst(source: &str, root: &Node, ctx: &IdeContext<'_>) -> CheckedCst {
    let Some(document) = DocumentNode::cast(root) else {
        return CheckedCst::default();
    };

    let mut bundle_items = Vec::new();
    let mut item_spans = Vec::new();
    let mut unreachable_item_indices = Vec::new();
    let mut rule_option_spans: HashMap<usize, Vec<(MatcherOption, Span, Span)>> = HashMap::new();
    let mut rule_set_items = Vec::new();
    let mut rules = Vec::new();
    let mut rule_count = 0usize;
    let mut diags = Vec::new();
    let mut seen_catch_all = false;
    let mut scope: HashMap<String, ScopeBinding> = HashMap::new();
    let mut binding_order: Vec<String> = Vec::new();

    for item in document.items() {
        if let Some(use_node) = item.use_decl()
            && let Some(spans) = use_node.spans()
        {
            let mut errs = Vec::new();

            if let Some(decl) = lower_use(source, &spans, &mut errs) {
                let target_ref = &decl.target;
                let bundle_res = ctx.resolver.resolve_bundle(ctx.from, target_ref);
                let rule_set_res = ctx.resolver.resolve_rule_set(ctx.from, target_ref);
                let is_bundle = matches!(bundle_res, Ok(ResolvedBundle::Loaded { .. }))
                    || matches!(rule_set_res, Ok(ResolvedRuleSet::WrongKindBundle { .. }));
                let is_rule_set =
                    matches!(
                        rule_set_res,
                        Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. })
                    ) || matches!(bundle_res, Ok(ResolvedBundle::WrongKindRuleSet { .. }));
                let mut resolved_ok = is_bundle || is_rule_set;

                if !resolved_ok {
                    let err = match (bundle_res, rule_set_res) {
                        (Err(e @ ResolveError::UnsupportedPath(_)), _)
                        | (_, Err(e @ ResolveError::UnsupportedPath(_)))
                        | (Err(e @ ResolveError::Io { .. }), _)
                        | (_, Err(e @ ResolveError::Io { .. }))
                        | (Err(e @ ResolveError::Parse { .. }), _)
                        | (_, Err(e @ ResolveError::Parse { .. }))
                        | (Err(e), _)
                        | (_, Err(e)) => e,
                        _ => ResolveError::NotFound(target_ref.display_name().to_owned()),
                    };

                    let (help, fixes) = match &err {
                        ResolveError::NotFound(missing) => {
                            let known_sets = ctx.resolver.known_rule_sets();
                            let known_bundles = if ctx.kind == DocumentKind::Bundle {
                                ctx.resolver.known_bundles()
                            } else {
                                Vec::new()
                            };
                            let candidates = known_sets
                                .iter()
                                .chain(known_bundles.iter())
                                .map(|m| m.slug.as_str());
                            let (h, f) = module_details(
                                missing,
                                spans.target,
                                candidates,
                                "check the slug spelling or create this module first",
                            );
                            (Some(h), f)
                        }
                        ResolveError::UnsupportedPath(_) => (
                            Some(
                                "replace the relative path with a saved bundle or rule-set slug"
                                    .to_owned(),
                            ),
                            Vec::new(),
                        ),
                        ResolveError::Io { .. } | ResolveError::Parse { .. } => (None, Vec::new()),
                    };

                    diags.push(PendingSemantic {
                        span: spans.target,
                        severity: DiagnosticSeverity::Error,
                        message: err.to_string(),
                        help,
                        secondary: None,
                        fixes,
                    });
                } else if ctx.kind == DocumentKind::RuleSet && is_bundle && !is_rule_set {
                    resolved_ok = false;
                    diags.push(PendingSemantic {
                        span: spans.target,
                        severity: DiagnosticSeverity::Error,
                        message: format!(
                            "`{}` is a routing bundle (which has actions) and cannot be imported into a headless rule-set",
                            target_ref.display_name()
                        ),
                        help: Some("import a headless rule-set instead".to_owned()),
                        secondary: None,
                        fixes: Vec::new(),
                    });
                }

                if let Some(bound) = decl.bound_name() {
                    if let Some(prev) = scope.get(bound) {
                        diags.push(PendingSemantic {
                            span: spans.alias.unwrap_or(spans.target),
                            severity: DiagnosticSeverity::Error,
                            message: format!("duplicate `use` binding `{bound}`"),
                            help: Some(
                                "remove the duplicate import or bind it with `as <alias>`"
                                    .to_owned(),
                            ),
                            secondary: Some((
                                prev.decl_span,
                                "previously imported here".to_owned(),
                            )),
                            fixes: Vec::new(),
                        });
                    } else {
                        binding_order.push(bound.to_owned());
                        scope.insert(
                            bound.to_owned(),
                            ScopeBinding {
                                decl_span: spans.span,
                                is_bundle,
                                is_rule_set,
                                resolved_ok,
                                used: false,
                            },
                        );
                    }
                }

                match ctx.kind {
                    DocumentKind::Bundle => {
                        bundle_items.push(BundleItem::Use(decl));
                        item_spans.push(spans.span);
                    }
                    DocumentKind::RuleSet => rule_set_items.push(RuleSetItem::Use(decl)),
                }
            }

            push_lower_errors(&errs, &[], &mut diags);
            continue;
        }

        if let Some(expr_stmt) = item.expr_stmt() {
            let Some(expr) = expr_stmt.expr() else {
                continue;
            };

            match ctx.kind {
                DocumentKind::Bundle => {
                    if let Some(set_ref) = expr.set_ref()
                        && let Some(spans) = set_ref.spans()
                    {
                        let decoded = spans.decode(source);

                        if !decoded.options.is_empty() {
                            let err = LowerError {
                                span: spans.options_clause_span().unwrap_or(expr_stmt.span()),
                                kind: LowerErrorKind::OptionOnBundleInclude,
                            };
                            push_lower_errors(&[err], &[], &mut diags);
                        } else {
                            let name = decoded.name;

                            if let Some(binding) = scope.get_mut(name) {
                                binding.used = true;

                                if binding.resolved_ok && !binding.is_bundle {
                                    diags.push(PendingSemantic {
                                        span: spans.name,
                                        severity: DiagnosticSeverity::Error,
                                        message: format!(
                                            "`@{name}` is a rule-set (has no routing action)"
                                        ),
                                        help: Some(format!(
                                            "add `=> proxy | direct | reject` after `@{name}`"
                                        )),
                                        secondary: Some((
                                            binding.decl_span,
                                            "imported as a rule-set here".to_owned(),
                                        )),
                                        fixes: Vec::new(),
                                    });
                                }
                            } else {
                                let (help, fixes) =
                                    unbound_bundle_hint(source, name, spans.name, ctx);

                                diags.push(PendingSemantic {
                                    span: spans.name,
                                    severity: DiagnosticSeverity::Error,
                                    message: format!("bundle `@{name}` is not in scope"),
                                    help: Some(help),
                                    secondary: None,
                                    fixes,
                                });
                            }

                            if seen_catch_all {
                                unreachable_item_indices.push(bundle_items.len());
                                diags.push(PendingSemantic {
                                    span: expr_stmt.span(),
                                    severity: DiagnosticSeverity::Warning,
                                    message: format!(
                                        "bundle include `@{name}` is unreachable after catch-all `*` rule"
                                    ),
                                    help: Some(
                                        "move `@bundle` includes above `* => ...` or remove the unreachable include"
                                            .to_owned(),
                                    ),
                                    secondary: None,
                                    fixes: Vec::new(),
                                });
                            }

                            bundle_items.push(BundleItem::Include {
                                name: name.to_owned(),
                            });
                            item_spans.push(expr_stmt.span());
                        }
                    } else {
                        let _ = check_cst_expr(source, expr, true, &mut scope, ctx, &mut diags);
                        let eof = expr_stmt.span().end;
                        let err = LowerError {
                            span: Span::new(eof, eof),
                            kind: LowerErrorKind::Syntax(SyntaxError::MissingArrow),
                        };
                        push_lower_errors(&[err], &[], &mut diags);
                    }
                }
                DocumentKind::RuleSet => {
                    rule_count += 1;

                    if expr.kind() == CstKind::WildcardExpr {
                        let err = LowerError {
                            span: expr.span(),
                            kind: LowerErrorKind::WildcardInRuleSet,
                        };
                        push_lower_errors(&[err], &[], &mut diags);
                    } else if let Some(matcher) =
                        check_cst_expr(source, expr, false, &mut scope, ctx, &mut diags)
                    {
                        rule_set_items.push(RuleSetItem::Matcher(matcher));
                    }
                }
            }

            continue;
        }

        let Some(rule) = item.rule() else {
            continue;
        };

        if ctx.kind == DocumentKind::RuleSet {
            let err = LowerError {
                span: rule.span(),
                kind: LowerErrorKind::ActionInRuleSet,
            };
            push_lower_errors(&[err], &[], &mut diags);
            continue;
        }

        rule_count += 1;

        let rule_expr = rule.expr();
        let matcher = rule_expr
            .and_then(|expr| check_cst_expr(source, expr, true, &mut scope, ctx, &mut diags));

        let mut action_errors = Vec::new();
        let action_span = rule.action_span();
        let action = action_span
            .and_then(|span| lower_action(&source[span.range()], span, &mut action_errors));

        push_lower_errors(&action_errors, &[], &mut diags);

        if let (Some(matcher), Some(action)) = (matcher, action) {
            let is_catch_all = matches!(matcher, RuleMatcher::Match);
            let item_idx = bundle_items.len();

            if seen_catch_all {
                unreachable_item_indices.push(item_idx);
                let message = if is_catch_all {
                    "duplicate catch-all `*` rule is unreachable".to_owned()
                } else {
                    "rule is unreachable after catch-all `*` rule".to_owned()
                };
                diags.push(PendingSemantic {
                    span: rule.span(),
                    severity: DiagnosticSeverity::Warning,
                    message,
                    help: Some(
                        "move rules above `* => ...` or remove the unreachable rule".to_owned(),
                    ),
                    secondary: None,
                    fixes: Vec::new(),
                });
            }

            if is_catch_all {
                seen_catch_all = true;
            }

            if let Some(expr) = rule_expr {
                let mut opt_spans = Vec::new();
                collect_expr_option_spans(source, expr, &mut opt_spans);

                if !opt_spans.is_empty() {
                    rule_option_spans.insert(item_idx, opt_spans);
                }
            }

            let compiled_rule = Rule::new(matcher, action);
            bundle_items.push(BundleItem::Rule(compiled_rule.clone()));
            item_spans.push(rule.span());
            rules.push(compiled_rule);
        }
    }

    for bound in binding_order {
        if let Some(binding) = scope.get(&bound)
            && !binding.used
            && binding.resolved_ok
        {
            let delete_span = line_delete_span(source, binding.decl_span);
            diags.push(PendingSemantic {
                span: binding.decl_span,
                severity: DiagnosticSeverity::Warning,
                message: format!("unused import `{bound}`"),
                help: Some("remove the unused `use` declaration".to_owned()),
                secondary: None,
                fixes: vec![QuickFix::delete(
                    format!("Remove unused import `{bound}`"),
                    delete_span,
                )],
            });
        }
    }

    CheckedCst {
        bundle_items,
        item_spans,
        unreachable_item_indices,
        rule_option_spans,
        rule_set_items,
        rules,
        rule_count,
        semantic_diags: diags,
    }
}

fn unbound_bundle_hint(
    source: &str,
    name: &str,
    span: Span,
    ctx: &IdeContext<'_>,
) -> (String, Vec<QuickFix>) {
    let target = ImportTarget::Slug(name.to_owned());

    match ctx.resolver.resolve_bundle(ctx.from, &target) {
        Ok(ResolvedBundle::Loaded { .. }) => {
            let edit = use_import_edit(source, name);
            (
                format!("import it first with `use {name}`"),
                vec![QuickFix {
                    title: format!("Import `{name}` with `use {name}`"),
                    edits: vec![edit],
                }],
            )
        }
        Ok(ResolvedBundle::WrongKindRuleSet { .. }) => (
            format!(
                "`{name}` is a rule-set (has no action); import it with `use {name}` and add `=> proxy | direct | reject`"
            ),
            Vec::new(),
        ),
        Err(_) => {
            let known = ctx.resolver.known_bundles();
            module_details(
                name,
                span,
                known.iter().map(|b| b.slug.as_str()),
                &format!("import it first with `use {name}` or check the bundle slug"),
            )
        }
    }
}

fn unbound_rule_set_hint(
    source: &str,
    name: &str,
    span: Span,
    ctx: &IdeContext<'_>,
) -> (String, Vec<QuickFix>) {
    let target = ImportTarget::Slug(name.to_owned());

    match ctx.resolver.resolve_rule_set(ctx.from, &target) {
        Ok(ResolvedRuleSet::Loaded { .. } | ResolvedRuleSet::Authored { .. }) => {
            let edit = use_import_edit(source, name);
            (
                format!("import it first with `use {name}`"),
                vec![QuickFix {
                    title: format!("Import `{name}` with `use {name}`"),
                    edits: vec![edit],
                }],
            )
        }
        Ok(ResolvedRuleSet::WrongKindBundle { .. }) => (
            format!(
                "`{name}` is a routing bundle (already defines actions); import it with `use {name}` and include it standalone as `@{name}`"
            ),
            Vec::new(),
        ),
        Err(_) => {
            let known = ctx.resolver.known_rule_sets();
            module_details(
                name,
                span,
                known.iter().map(|s| s.slug.as_str()),
                &format!("import it first with `use {name}` or check the rule-set slug"),
            )
        }
    }
}

fn check_cst_expr(
    source: &str,
    expr: ExprNode<'_>,
    allow_wildcard: bool,
    scope: &mut HashMap<String, ScopeBinding>,
    ctx: &IdeContext<'_>,
    diags: &mut Vec<PendingSemantic>,
) -> Option<RuleMatcher> {
    match expr.kind() {
        CstKind::Predicate => {
            let spans = expr.predicate()?.spans()?;
            let mut errors = Vec::new();
            let matcher = lower_predicate(source, &spans, &mut errors);
            push_lower_errors(&errors, &spans.options, diags);
            matcher
        }
        CstKind::SetRef => {
            let spans = expr.set_ref()?.spans()?;
            let mut errors = Vec::new();
            let matcher = lower_set_ref(source, &spans, &mut errors);
            push_lower_errors(&errors, &spans.options, diags);

            if let Some(RuleMatcher::RuleSet { ref name, .. }) = matcher {
                if let Some(binding) = scope.get_mut(name.as_str()) {
                    binding.used = true;

                    if binding.resolved_ok && !binding.is_rule_set {
                        diags.push(PendingSemantic {
                            span: spans.name,
                            severity: DiagnosticSeverity::Error,
                            message: format!(
                                "`@{name}` is a routing bundle (already carries actions)"
                            ),
                            help: Some(format!(
                                "include it as a standalone line `@{name}` instead of inside an expression"
                            )),
                            secondary: Some((
                                binding.decl_span,
                                "imported as a routing bundle here".to_owned(),
                            )),
                            fixes: Vec::new(),
                        });
                    }
                } else {
                    let (help, fixes) = unbound_rule_set_hint(source, name, spans.name, ctx);

                    diags.push(PendingSemantic {
                        span: spans.name,
                        severity: DiagnosticSeverity::Error,
                        message: format!("rule-set `@{name}` is not in scope"),
                        help: Some(help),
                        secondary: None,
                        fixes,
                    });
                }
            }

            matcher
        }
        CstKind::WildcardExpr => {
            if allow_wildcard {
                Some(RuleMatcher::Match)
            } else {
                let err = LowerError {
                    span: expr.span(),
                    kind: LowerErrorKind::NestedWildcard,
                };
                push_lower_errors(&[err], &[], diags);
                None
            }
        }
        CstKind::NotExpr => {
            let child = expr.operands().next()?;
            let inner = check_cst_expr(source, child, false, scope, ctx, diags)?;
            Some(RuleMatcher::Not(Box::new(inner)))
        }
        CstKind::AndExpr | CstKind::OrExpr => {
            let mut ops = expr.operands();
            let lhs = ops
                .next()
                .and_then(|c| check_cst_expr(source, c, false, scope, ctx, diags));
            let rhs = ops
                .next()
                .and_then(|c| check_cst_expr(source, c, false, scope, ctx, diags));

            Some(combine_binary(lhs?, rhs?, expr.kind() == CstKind::AndExpr))
        }
        CstKind::GroupExpr => {
            let inner = expr.operands().next()?;
            check_cst_expr(source, inner, allow_wildcard, scope, ctx, diags)
        }
        _ => None,
    }
}

fn collect_expr_option_spans(
    source: &str,
    expr: ExprNode<'_>,
    out: &mut Vec<(MatcherOption, Span, Span)>,
) {
    match expr.kind() {
        CstKind::Predicate => {
            if let Some(spans) = expr.predicate().and_then(|p| p.spans()) {
                for &(opt_span, raw_opt) in &spans.decode(source).options {
                    if let Some(raw) = raw_opt
                        && let Some(opt) = MatcherOption::from_dsl_name(raw)
                    {
                        out.push((opt, opt_span.span(), opt_span.removal_span()));
                    }
                }
            }
        }
        CstKind::SetRef => {
            if let Some(spans) = expr.set_ref().and_then(|s| s.spans()) {
                for &(opt_span, raw_opt) in &spans.decode(source).options {
                    if let Some(raw) = raw_opt
                        && let Some(opt) = MatcherOption::from_dsl_name(raw)
                    {
                        out.push((opt, opt_span.span(), opt_span.removal_span()));
                    }
                }
            }
        }
        CstKind::NotExpr | CstKind::AndExpr | CstKind::OrExpr | CstKind::GroupExpr => {
            for child in expr.operands() {
                collect_expr_option_spans(source, child, out);
            }
        }
        _ => {}
    }
}

fn push_lower_errors(
    errors: &[LowerError],
    options: &[OptionSpan],
    out: &mut Vec<PendingSemantic>,
) {
    for err in errors {
        let option_removal = options
            .iter()
            .find(|opt| opt.span() == err.span)
            .map(|opt| opt.removal_span());
        let (help, fixes) = lower_details(err, option_removal);
        out.push(PendingSemantic {
            span: err.span,
            severity: DiagnosticSeverity::Error,
            message: err.kind.to_string(),
            help,
            secondary: None,
            fixes,
        });
    }
}

fn project_diagnostics(
    source: &str,
    syntax_diagnostics: &[SyntaxDiagnostic],
    semantic_diagnostics: Vec<PendingSemantic>,
) -> Vec<Diagnostic> {
    if syntax_diagnostics.is_empty() && semantic_diagnostics.is_empty() {
        return Vec::new();
    }

    let line_index = LineIndex::new(source);
    let mut out = Vec::with_capacity(syntax_diagnostics.len() + semantic_diagnostics.len());

    for diag in syntax_diagnostics {
        let (line, col_start, col_end) = line_index.line_col_span(source, diag.span);
        let (message, help, fixes) = syntax_details(source, diag);
        let secondary = diag.secondary.map(|note| {
            let (n_line, n_col_start, n_col_end) = line_index.line_col_span(source, note.span);
            SourceNote {
                span: note.span,
                line: n_line,
                col_start: n_col_start,
                col_end: n_col_end,
                message: note.kind.to_string(),
            }
        });

        out.push(
            Diagnostic::builder()
                .span(diag.span)
                .line(line)
                .col_start(col_start)
                .col_end(col_end)
                .severity(DiagnosticSeverity::Error)
                .message(message)
                .maybe_help(help)
                .maybe_secondary(secondary)
                .fixes(fixes)
                .build(),
        );
    }

    for diag in semantic_diagnostics {
        let (line, col_start, col_end) = line_index.line_col_span(source, diag.span);
        let secondary = diag.secondary.map(|(sec_span, message)| {
            let (n_line, n_col_start, n_col_end) = line_index.line_col_span(source, sec_span);
            SourceNote {
                span: sec_span,
                line: n_line,
                col_start: n_col_start,
                col_end: n_col_end,
                message,
            }
        });

        out.push(
            Diagnostic::builder()
                .span(diag.span)
                .line(line)
                .col_start(col_start)
                .col_end(col_end)
                .severity(diag.severity)
                .message(diag.message)
                .maybe_help(diag.help)
                .maybe_secondary(secondary)
                .fixes(diag.fixes)
                .build(),
        );
    }

    out.sort_by_key(|d| (d.span.start, d.span.end));
    out.dedup();

    out
}
