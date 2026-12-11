//! Pure syntax-to-domain lowering for the `buh` routing rule DSL.
//!
//! Compiles DSL text via the `Strict` AST fast path (zero `cstree`, zero
//! recovery allocation, zero UI hint prose) and falls back to `Recovering` AST
//! parsing only when `Strict` rejects syntax so callers still receive structured
//! errors.

#[cfg(test)]
mod test;

use std::collections::BTreeSet;

use domain::{
    BundleItem, ImportTarget, LeafParseError, MatcherKind, MatcherOption, RouteAction, Rule,
    RuleMatcher, RuleSetItem, UseDecl,
};
use dsl_ast::{Ast, AstBackend, ExprId, Kind as AstKind, RuleNode};
use dsl_lexer::{LexError, LexLimitError, Span};
use dsl_parser::{
    OptionSpan, ParseError, Parser, PredicateSpans, SetRefSpans, SyntaxDiagnostic,
    SyntaxDiagnosticKind, SyntaxError, UseSpans,
};
use thiserror::Error;

/// Auto-detected document kind returned by [`parse_auto_document`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedDocument {
    Bundle(Vec<BundleItem>),
    RuleSet(Vec<RuleSetItem>),
}

/// Typed lowering or syntax failure produced while compiling DSL documents.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LowerErrorKind {
    #[error("{0}")]
    Lex(#[from] LexError),

    #[error("{0}")]
    Syntax(#[from] SyntaxError),

    #[error("{0}")]
    Limit(#[from] LexLimitError),

    #[error("unknown matcher `{name}`")]
    UnknownMatcher { name: String },

    #[error("use `@{name}` instead of `rule-set:{name}`")]
    LegacyRuleSetSyntax { name: String },

    #[error("unknown option `{option}`")]
    UnknownOption { option: String },

    #[error("unknown routing action `{raw}`")]
    UnknownAction { raw: String },

    #[error("catch-all `*` cannot be combined with `!`, `&&`, or `||`")]
    NestedWildcard,

    #[error("catch-all `*` is not allowed inside a headless rule-set")]
    WildcardInRuleSet,

    #[error("routing actions (`=> ...`) are not allowed inside a headless rule-set")]
    ActionInRuleSet,

    #[error(
        "modifier options cannot be used on a bundle include; add `=> action` to match a rule-set"
    )]
    OptionOnBundleInclude,

    #[error("cannot mix headless matchers and `=> action` rules in the same file")]
    MixedDocument,

    #[error("invalid `use` target: {reason}")]
    InvalidUseTarget { reason: String },

    #[error("{0}")]
    Leaf(#[from] LeafParseError),
}

impl From<SyntaxDiagnosticKind> for LowerErrorKind {
    fn from(kind: SyntaxDiagnosticKind) -> Self {
        match kind {
            SyntaxDiagnosticKind::Lexical(err) => Self::Lex(err),
            SyntaxDiagnosticKind::Syntax(err) => Self::Syntax(err),
            SyntaxDiagnosticKind::Limit(err) => Self::Limit(err),
        }
    }
}

/// Single lowering or syntax error anchored at a byte span.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{kind}")]
pub struct LowerError {
    pub span: Span,
    pub kind: LowerErrorKind,
}

impl From<SyntaxDiagnostic> for LowerError {
    fn from(diag: SyntaxDiagnostic) -> Self {
        Self {
            span: diag.span,
            kind: diag.kind.into(),
        }
    }
}

fn parse_ast(source: &str) -> (Ast<'_>, Vec<LowerError>) {
    match Parser::new(AstBackend).parse(source) {
        Ok(ast) => (ast, Vec::new()),
        Err(ParseError::Limit(err)) => {
            let (ast, _) = Parser::new(AstBackend)
                .recovering()
                .parse(source)
                .into_parts();
            (
                ast,
                vec![LowerError {
                    span: err.span(),
                    kind: LowerErrorKind::Limit(err),
                }],
            )
        }
        Err(ParseError::InvalidSyntax) => {
            let (ast, diagnostics) = Parser::new(AstBackend)
                .recovering()
                .parse(source)
                .into_parts();
            let errors = diagnostics.into_iter().map(Into::into).collect();
            (ast, errors)
        }
    }
}

/// Parses and lowers a `.buh` bundle/policy document into [`BundleItem`]s.
pub fn parse_bundle_items(source: &str) -> Result<Vec<BundleItem>, Vec<LowerError>> {
    let (ast, mut errors) = parse_ast(source);

    let items = lower_bundle_ast(&ast, &mut errors);

    if errors.is_empty() {
        Ok(items)
    } else {
        Err(errors)
    }
}

/// Parses and lowers a headless `.buh` rule-set document into [`RuleSetItem`]s.
pub fn parse_rule_set_items(source: &str) -> Result<Vec<RuleSetItem>, Vec<LowerError>> {
    let (ast, mut errors) = parse_ast(source);

    let items = lower_rule_set_ast(&ast, &mut errors);

    if errors.is_empty() {
        Ok(items)
    } else {
        Err(errors)
    }
}

/// Parses a `.buh` file and infers whether it is a [`ParsedDocument::Bundle`] or
/// a headless [`ParsedDocument::RuleSet`] (rejecting mixed files).
pub fn parse_auto_document(source: &str) -> Result<ParsedDocument, Vec<LowerError>> {
    let (ast, mut errors) = parse_ast(source);

    let has_rule = ast
        .rules()
        .iter()
        .any(|node| matches!(node, RuleNode::Rule { .. }));
    let has_non_include_expr = ast.rules().iter().any(|node| match node {
        RuleNode::Expr { expr, .. } => !is_bare_set_ref(&ast, *expr),
        _ => false,
    });

    if has_rule && has_non_include_expr {
        let span = ast
            .rules()
            .iter()
            .find_map(|node| match node {
                RuleNode::Expr { expr, span } if !is_bare_set_ref(&ast, *expr) => Some(*span),
                _ => None,
            })
            .unwrap_or_default();
        errors.push(LowerError {
            span,
            kind: LowerErrorKind::MixedDocument,
        });
        return Err(errors);
    }

    if has_non_include_expr {
        let items = lower_rule_set_ast(&ast, &mut errors);

        if errors.is_empty() {
            Ok(ParsedDocument::RuleSet(items))
        } else {
            Err(errors)
        }
    } else {
        let items = lower_bundle_ast(&ast, &mut errors);

        if errors.is_empty() {
            Ok(ParsedDocument::Bundle(items))
        } else {
            Err(errors)
        }
    }
}

/// Parses a `.buh` document containing only standalone `expr => action` rules.
pub fn parse_rules(source: &str) -> Result<Vec<Rule>, Vec<LowerError>> {
    let items = parse_bundle_items(source)?;
    let mut rules = Vec::with_capacity(items.len());

    for item in items {
        if let BundleItem::Rule(rule) = item {
            rules.push(rule);
        }
    }

    Ok(rules)
}

fn is_bare_set_ref(ast: &Ast<'_>, expr: ExprId) -> bool {
    matches!(ast.node(expr).map(|n| n.kind), Some(AstKind::SetRef(_)))
}

/// Lowers an [`Ast`] as a bundle/policy document.
pub fn lower_bundle_ast(ast: &Ast<'_>, errors: &mut Vec<LowerError>) -> Vec<BundleItem> {
    let mut items = Vec::with_capacity(ast.rules().len());

    for rule_node in ast.rules() {
        match *rule_node {
            RuleNode::Use(id) => {
                if let Some(spans) = ast.use_decl(id)
                    && let Some(decl) = lower_use(ast.source(), spans, errors)
                {
                    items.push(BundleItem::Use(decl));
                }
            }
            RuleNode::Expr { expr, span } => {
                if let Some(node) = ast.node(expr)
                    && let AstKind::SetRef(id) = node.kind
                    && let Some(spans) = ast.set_ref(id)
                {
                    let decoded = spans.decode(ast.source());

                    if !decoded.options.is_empty() {
                        errors.push(LowerError {
                            span: spans.options_clause_span().unwrap_or(span),
                            kind: LowerErrorKind::OptionOnBundleInclude,
                        });
                    } else {
                        items.push(BundleItem::Include {
                            name: decoded.name.to_owned(),
                        });
                    }
                } else {
                    // Lower the expression so inner matcher errors are also surfaced.
                    let _ = lower_expr(ast, expr, true, errors);
                    errors.push(LowerError {
                        span: Span::new(span.end, span.end),
                        kind: LowerErrorKind::Syntax(SyntaxError::MissingArrow),
                    });
                }
            }
            RuleNode::Rule { expr, action, .. } => {
                let matcher = lower_expr(ast, expr, true, errors);
                let act = lower_action(ast.text(action), action, errors);

                if let (Some(matcher), Some(action)) = (matcher, act) {
                    items.push(BundleItem::Rule(Rule::new(matcher, action)));
                }
            }
            RuleNode::Error(_) => {}
        }
    }

    items
}

/// Lowers an [`Ast`] as a headless rule-set document.
pub fn lower_rule_set_ast(ast: &Ast<'_>, errors: &mut Vec<LowerError>) -> Vec<RuleSetItem> {
    let mut items = Vec::with_capacity(ast.rules().len());

    for rule_node in ast.rules() {
        match *rule_node {
            RuleNode::Use(id) => {
                if let Some(spans) = ast.use_decl(id)
                    && let Some(decl) = lower_use(ast.source(), spans, errors)
                {
                    items.push(RuleSetItem::Use(decl));
                }
            }
            RuleNode::Expr { expr, span } => {
                if let Some(node) = ast.node(expr)
                    && node.kind == AstKind::Wildcard
                {
                    errors.push(LowerError {
                        span,
                        kind: LowerErrorKind::WildcardInRuleSet,
                    });
                } else if let Some(matcher) = lower_expr(ast, expr, false, errors) {
                    items.push(RuleSetItem::Matcher(matcher));
                }
            }
            RuleNode::Rule { arrow, action, .. } => {
                errors.push(LowerError {
                    span: Span::new(arrow.start, action.end),
                    kind: LowerErrorKind::ActionInRuleSet,
                });
            }
            RuleNode::Error(_) => {}
        }
    }

    items
}

fn lower_expr(
    ast: &Ast<'_>,
    id: ExprId,
    allow_wildcard: bool,
    errors: &mut Vec<LowerError>,
) -> Option<RuleMatcher> {
    let node = ast.node(id)?;

    match node.kind {
        AstKind::Predicate(pred_id) => {
            let spans = ast.predicate(pred_id)?;
            lower_predicate(ast.source(), spans, errors)
        }
        AstKind::SetRef(ref_id) => {
            let spans = ast.set_ref(ref_id)?;
            lower_set_ref(ast.source(), spans, errors)
        }
        AstKind::Wildcard => {
            if allow_wildcard {
                Some(RuleMatcher::Match)
            } else {
                errors.push(LowerError {
                    span: node.span,
                    kind: LowerErrorKind::NestedWildcard,
                });
                None
            }
        }
        AstKind::Not(child) => {
            let inner = lower_expr(ast, child, false, errors)?;
            Some(RuleMatcher::Not(Box::new(inner)))
        }
        AstKind::And(left, right) => {
            let lhs = lower_expr(ast, left, false, errors);
            let rhs = lower_expr(ast, right, false, errors);
            Some(combine_binary(lhs?, rhs?, true))
        }
        AstKind::Or(left, right) => {
            let lhs = lower_expr(ast, left, false, errors);
            let rhs = lower_expr(ast, right, false, errors);
            Some(combine_binary(lhs?, rhs?, false))
        }
        AstKind::Group(child) => lower_expr(ast, child, allow_wildcard, errors),
        AstKind::Error => None,
    }
}

/// Lowers one `use <slug | "path"> [as <alias>]` declaration.
pub fn lower_use(source: &str, spans: &UseSpans, errors: &mut Vec<LowerError>) -> Option<UseDecl> {
    let decoded = spans.decode(source);

    let target_str = match decoded.target {
        Ok(value) => value.into_owned(),
        Err(err) => {
            errors.push(LowerError {
                span: spans.target,
                kind: LowerErrorKind::InvalidUseTarget {
                    reason: err.to_string(),
                },
            });
            return None;
        }
    };

    if target_str.trim().is_empty() {
        errors.push(LowerError {
            span: spans.target,
            kind: LowerErrorKind::InvalidUseTarget {
                reason: "target cannot be empty".to_owned(),
            },
        });
        return None;
    }

    let target = if decoded.target_quoted {
        ImportTarget::Path(target_str)
    } else {
        ImportTarget::Slug(target_str)
    };

    Some(UseDecl {
        target,
        alias: decoded.alias.map(str::to_owned),
    })
}

fn lower_options(
    kind: MatcherKind,
    raw_options: &[(OptionSpan, Option<&str>)],
    errors: &mut Vec<LowerError>,
) -> (BTreeSet<MatcherOption>, bool) {
    let mut parsed = BTreeSet::new();
    let mut had_error = false;

    for &(opt_span, raw_opt) in raw_options {
        let Some(raw) = raw_opt else {
            continue;
        };

        let Some(opt) = MatcherOption::from_dsl_name(raw) else {
            errors.push(LowerError {
                span: opt_span.span(),
                kind: LowerErrorKind::UnknownOption {
                    option: raw.to_owned(),
                },
            });
            had_error = true;
            continue;
        };

        if !kind.supports_option(opt) {
            errors.push(LowerError {
                span: opt_span.span(),
                kind: LowerErrorKind::Leaf(LeafParseError::UnsupportedOption {
                    kind,
                    option: opt.dsl_name().to_owned(),
                }),
            });
            had_error = true;
            continue;
        }

        parsed.insert(opt);
    }

    (parsed, had_error)
}

/// Lowers one `@name[,option]*` reference into [`RuleMatcher::RuleSet`].
pub fn lower_set_ref(
    source: &str,
    spans: &SetRefSpans,
    errors: &mut Vec<LowerError>,
) -> Option<RuleMatcher> {
    let decoded = spans.decode(source);
    let (options, had_error) = lower_options(MatcherKind::RuleSet, &decoded.options, errors);

    if decoded.name.trim().is_empty() {
        errors.push(LowerError {
            span: spans.name,
            kind: LowerErrorKind::Leaf(LeafParseError::EmptyValue {
                kind: MatcherKind::RuleSet,
            }),
        });
        return None;
    }

    (!had_error).then(|| RuleMatcher::RuleSet {
        name: decoded.name.to_owned(),
        options,
    })
}

/// Lowers one syntactic predicate (`kind:value[,option]*`) into a typed [`RuleMatcher`].
pub fn lower_predicate(
    source: &str,
    spans: &PredicateSpans,
    errors: &mut Vec<LowerError>,
) -> Option<RuleMatcher> {
    let decoded = spans.decode(source);

    let Some(kind) = MatcherKind::from_dsl_name(decoded.kind) else {
        errors.push(LowerError {
            span: spans.kind,
            kind: LowerErrorKind::UnknownMatcher {
                name: decoded.kind.to_owned(),
            },
        });
        return None;
    };

    if kind == MatcherKind::RuleSet {
        let name = decoded
            .value
            .as_deref()
            .unwrap_or(decoded.raw_value)
            .to_owned();
        errors.push(LowerError {
            span: spans.span,
            kind: LowerErrorKind::LegacyRuleSetSyntax { name },
        });
        return None;
    }

    let (options, had_error) = lower_options(kind, &decoded.options, errors);

    let Ok(value) = decoded.value else {
        return None;
    };

    match kind.parse_matcher(&value, options) {
        Ok(matcher) if !had_error => Some(matcher),
        Ok(_) => None,
        Err(err) => {
            errors.push(LowerError {
                span: spans.value,
                kind: LowerErrorKind::Leaf(err),
            });
            None
        }
    }
}

/// Lowers a routing action atom (ASCII case-insensitive) into a [`RouteAction`].
pub fn lower_action(raw: &str, span: Span, errors: &mut Vec<LowerError>) -> Option<RouteAction> {
    match raw.to_ascii_lowercase().parse::<RouteAction>() {
        Ok(action) => Some(action),
        Err(_) => {
            errors.push(LowerError {
                span,
                kind: LowerErrorKind::UnknownAction {
                    raw: raw.to_owned(),
                },
            });
            None
        }
    }
}

/// Flattens nested `All` / `Any` combinators of the same kind while preserving order.
pub fn combine_binary(lhs: RuleMatcher, rhs: RuleMatcher, is_and: bool) -> RuleMatcher {
    let mut items = Vec::with_capacity(2);
    flatten_combinator(lhs, is_and, &mut items);
    flatten_combinator(rhs, is_and, &mut items);

    if is_and {
        RuleMatcher::All(items)
    } else {
        RuleMatcher::Any(items)
    }
}

pub fn flatten_combinator(matcher: RuleMatcher, is_and: bool, out: &mut Vec<RuleMatcher>) {
    match (matcher, is_and) {
        (RuleMatcher::All(children), true) | (RuleMatcher::Any(children), false) => {
            out.extend(children);
        }
        (other, _) => out.push(other),
    }
}
