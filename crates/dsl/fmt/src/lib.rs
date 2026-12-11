//! Width-aware canonical infix formatter for the `buh` routing rule DSL,
//! backed by `tiny_pretty` and supporting `domain::BundleItem`,
//! `domain::RuleSetItem`, `domain::Rule`, `dsl-cst::Node`, and caller-supplied
//! expression documents directly.

#[cfg(test)]
mod test;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::slice;

use bon::Builder;
use domain::{
    BundleItem, ImportTarget, MatcherKind, MatcherOption, Rule, RuleMatcher, RuleSetItem, UseDecl,
};
#[cfg(feature = "cst")]
use dsl_cst::{
    Kind, Node,
    ast::{DocumentNode, ExprNode},
};
use dsl_lexer::{format_value, quote_string};
use tiny_pretty::{Doc, IndentKind, LineBreak, PrintOptions, print};

pub const DEFAULT_WIDTH: usize = 80;
pub const DEFAULT_INDENT: usize = 2;

/// Layout configuration for DSL formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Builder)]
pub struct FormatOptions {
    #[builder(default = DEFAULT_WIDTH)]
    pub width: usize,
    #[builder(default = DEFAULT_INDENT)]
    pub indent: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl FormatOptions {
    /// Formats every rule on a single line regardless of length (useful for previews).
    pub const fn single_line() -> Self {
        Self {
            width: usize::MAX,
            indent: DEFAULT_INDENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    And,
    Or,
}

impl Combinator {
    const fn op(self) -> &'static str {
        match self {
            Self::And => "&&",
            Self::Or => "||",
        }
    }

    const fn prec(self) -> u8 {
        match self {
            Self::And => 2,
            Self::Or => 1,
        }
    }
}

/// Borrowed or owned leaf predicate ready for formatting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaf<'a> {
    pub kind: Cow<'a, str>,
    pub value: Cow<'a, str>,
    /// True when `value` already contains its exact source representation (e.g. a quoted string).
    pub raw_value: bool,
    pub options: Vec<Cow<'a, str>>,
}

/// Printable expression tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr<'a> {
    Leaf(Leaf<'a>),
    SetRef {
        name: Cow<'a, str>,
        options: Vec<Cow<'a, str>>,
    },
    Wildcard,
    Not(Box<Expr<'a>>),
    Group {
        combinator: Combinator,
        children: Vec<Expr<'a>>,
    },
}

/// Printable `use <slug | "path"> [as <alias>]` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseDoc<'a> {
    pub target: Cow<'a, str>,
    pub quoted: bool,
    pub raw_target: bool,
    pub alias: Option<Cow<'a, str>>,
    pub comment: Option<Cow<'a, str>>,
}

/// Printable standalone expression statement (bundle `@include` or headless rule-set matcher).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExprDoc<'a> {
    pub expr: Expr<'a>,
    pub comment: Option<Cow<'a, str>>,
}

/// Printable rule (`expr => action`) with an optional trailing inline comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDoc<'a> {
    pub expr: Expr<'a>,
    pub action: Cow<'a, str>,
    pub comment: Option<Cow<'a, str>>,
}

/// Printable top-level document item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item<'a> {
    Use(UseDoc<'a>),
    Expr(ExprDoc<'a>),
    Rule(RuleDoc<'a>),
    Comment(Cow<'a, str>),
    BlankLine,
    Raw(Cow<'a, str>),
}

/// Formats validated [`domain::BundleItem`] statements with default width and indentation.
pub fn format_bundle_items(items: &[BundleItem]) -> String {
    format_bundle_items_with(items, FormatOptions::default())
}

/// Formats validated [`domain::BundleItem`] statements with explicit layout options.
pub fn format_bundle_items_with(items: &[BundleItem], options: FormatOptions) -> String {
    let docs: Vec<Item<'_>> = items.iter().map(item_from_bundle_item).collect();
    format_items(&docs, options)
}

/// Formats validated [`domain::RuleSetItem`] statements with default width and indentation.
pub fn format_rule_set_items(items: &[RuleSetItem]) -> String {
    format_rule_set_items_with(items, FormatOptions::default())
}

/// Formats validated [`domain::RuleSetItem`] statements with explicit layout options.
pub fn format_rule_set_items_with(items: &[RuleSetItem], options: FormatOptions) -> String {
    let docs: Vec<Item<'_>> = items.iter().map(item_from_rule_set_item).collect();
    format_items(&docs, options)
}

/// Formats validated [`domain::Rule`] values with default width and indentation.
pub fn format_rules(rules: &[Rule]) -> String {
    format_rules_with(rules, FormatOptions::default())
}

/// Formats validated [`domain::Rule`] values with explicit layout options.
pub fn format_rules_with(rules: &[Rule], options: FormatOptions) -> String {
    let items: Vec<Item<'_>> = rules
        .iter()
        .map(|rule| {
            Item::Rule(RuleDoc {
                expr: expr_from_matcher(&rule.matcher),
                action: Cow::Borrowed(rule.action.as_ref()),
                comment: None,
            })
        })
        .collect();

    format_items(&items, options)
}

/// Formats a single validated [`domain::Rule`] with default layout options.
pub fn format_rule(rule: &Rule) -> String {
    format_rules(slice::from_ref(rule))
}

/// Formats a `dsl-cst` document root directly, preserving comments, blank lines,
/// and unparseable blocks verbatim while normalizing valid statements.
#[cfg(feature = "cst")]
pub fn format_cst(source: &str, root: &Node) -> String {
    format_cst_with(source, root, FormatOptions::default())
}

/// Formats a `dsl-cst` document root with explicit layout options.
#[cfg(feature = "cst")]
pub fn format_cst_with(source: &str, root: &Node, options: FormatOptions) -> String {
    let items = items_from_cst(source, root);
    format_items(&items, options)
}

/// Converts a `dsl-cst` document root into printable [`Item`]s, preserving
/// comments, blank lines, and unparseable blocks while normalizing infix
/// combinators.
#[cfg(feature = "cst")]
pub fn items_from_cst<'a>(source: &'a str, root: &Node) -> Vec<Item<'a>> {
    let Some(document) = DocumentNode::cast(root) else {
        return Vec::new();
    };

    let mut items = Vec::new();

    for item in document.items() {
        if let Some(use_decl) = item.use_decl() {
            let Some(spans) = use_decl.spans() else {
                items.push(Item::Raw(Cow::Borrowed(item.text_without_newline(source))));
                continue;
            };

            let comment = item
                .comment_span()
                .map(|span| Cow::Borrowed(&source[span.range()]));

            items.push(Item::Use(UseDoc {
                target: Cow::Borrowed(&source[spans.target.range()]),
                quoted: spans.target_quoted,
                raw_target: spans.target_quoted,
                alias: spans.alias.map(|sp| Cow::Borrowed(&source[sp.range()])),
                comment,
            }));
        } else if let Some(expr_stmt) = item.expr_stmt() {
            let Some(expr_node) = expr_stmt.expr() else {
                items.push(Item::Raw(Cow::Borrowed(item.text_without_newline(source))));
                continue;
            };

            let comment = item
                .comment_span()
                .map(|span| Cow::Borrowed(&source[span.range()]));

            items.push(Item::Expr(ExprDoc {
                expr: expr_from_cst(source, expr_node),
                comment,
            }));
        } else if let Some(rule) = item.rule() {
            let Some(expr_node) = rule.expr() else {
                items.push(Item::Raw(Cow::Borrowed(item.text_without_newline(source))));
                continue;
            };

            for comment_span in rule.internal_comment_spans() {
                items.push(Item::Comment(Cow::Borrowed(&source[comment_span.range()])));
            }

            let action = rule.action_span().map_or("", |span| &source[span.range()]);
            let comment = item
                .comment_span()
                .map(|span| Cow::Borrowed(&source[span.range()]));

            items.push(Item::Rule(RuleDoc {
                expr: expr_from_cst(source, expr_node),
                action: Cow::Borrowed(action),
                comment,
            }));
        } else if item.error().is_some() {
            items.push(Item::Raw(Cow::Borrowed(item.text_without_newline(source))));
        } else if let Some(comment_span) = item.comment_span() {
            items.push(Item::Comment(Cow::Borrowed(&source[comment_span.range()])));
        } else {
            items.push(Item::BlankLine);
        }
    }

    items
}

/// Formats a single [`RuleDoc`] with explicit layout options.
pub fn format_rule_doc(rule: &RuleDoc<'_>, options: FormatOptions) -> String {
    let doc = rule_to_doc(rule, options.indent);
    print(&doc, &print_options(options))
}

/// Formats a sequence of [`Item`]s with canonical blank-line collapsing.
pub fn format_items(items: &[Item<'_>], options: FormatOptions) -> String {
    let mut lines = Vec::with_capacity(items.len());
    let mut prev_blank = false;

    for item in items {
        match item {
            Item::Use(decl) => {
                lines.push(format_use_doc(decl));
                prev_blank = false;
            }
            Item::Expr(expr_doc) => {
                let doc = expr_doc_to_doc(expr_doc, options.indent);
                lines.push(print(&doc, &print_options(options)));
                prev_blank = false;
            }
            Item::Rule(rule) => {
                lines.push(format_rule_doc(rule, options));
                prev_blank = false;
            }
            Item::Comment(text) => {
                lines.push(text.as_ref().to_owned());
                prev_blank = false;
            }
            Item::Raw(text) => {
                lines.push(text.as_ref().to_owned());
                prev_blank = false;
            }
            Item::BlankLine => {
                if !lines.is_empty() && !prev_blank {
                    lines.push(String::new());
                    prev_blank = true;
                }
            }
        }
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }

    lines.join("\n")
}

fn print_options(options: FormatOptions) -> PrintOptions {
    PrintOptions {
        indent_kind: IndentKind::Space,
        line_break: LineBreak::Lf,
        width: options.width,
        tab_size: options.indent,
    }
}

fn format_use_doc(decl: &UseDoc<'_>) -> String {
    let mut out = String::from("use ");

    if decl.quoted {
        if decl.raw_target {
            out.push_str(&decl.target);
        } else {
            out.push_str(&quote_string(&decl.target));
        }
    } else {
        out.push_str(&decl.target);
    }

    if let Some(alias) = &decl.alias {
        out.push_str(" as ");
        out.push_str(alias);
    }

    if let Some(comment) = &decl.comment {
        out.push(' ');
        out.push_str(comment);
    }

    out
}

fn expr_doc_to_doc<'a>(expr_doc: &'a ExprDoc<'a>, indent: usize) -> Doc<'a> {
    let mut doc = expr_to_doc(&expr_doc.expr, 0, indent);

    if let Some(comment) = &expr_doc.comment {
        doc = doc.append(Doc::space()).append(Doc::text(comment.as_ref()));
    }

    doc.group()
}

fn rule_to_doc<'a>(rule: &'a RuleDoc<'a>, indent: usize) -> Doc<'a> {
    let mut tail = Doc::line_or_space()
        .append(Doc::text("=> "))
        .append(Doc::text(rule.action.as_ref()));

    if let Some(comment) = &rule.comment {
        tail = tail
            .append(Doc::space())
            .append(Doc::text(comment.as_ref()));
    }

    expr_to_doc(&rule.expr, 0, indent)
        .append(tail.nest(indent))
        .group()
}

fn expr_to_doc<'a>(expr: &'a Expr<'a>, parent_prec: u8, indent: usize) -> Doc<'a> {
    match expr {
        Expr::Leaf(leaf) => Doc::text(format_leaf(leaf)),
        Expr::SetRef { name, options } => Doc::text(format_set_ref(name, options)),
        Expr::Wildcard => Doc::char('*'),
        Expr::Not(inner) => Doc::char('!').append(expr_to_doc(inner, 3, indent)),
        Expr::Group {
            combinator,
            children,
        } => group_to_doc(*combinator, children, parent_prec, indent),
    }
}

fn group_to_doc<'a>(
    combinator: Combinator,
    children: &'a [Expr<'a>],
    parent_prec: u8,
    indent: usize,
) -> Doc<'a> {
    if children.is_empty() {
        return Doc::nil();
    }

    let prec = combinator.prec();
    let op = combinator.op();
    let wrap = parent_prec > prec;

    if wrap {
        let mut inner = Vec::with_capacity(children.len() * 4);

        for (idx, child) in children.iter().enumerate() {
            if idx > 0 {
                inner.push(Doc::line_or_space());
                inner.push(Doc::text(op));
                inner.push(Doc::space());
            }

            inner.push(expr_to_doc(child, prec, indent));
        }

        return Doc::char('(')
            .append(Doc::line_or_nil().append(Doc::list(inner)).nest(indent))
            .append(Doc::line_or_nil())
            .append(Doc::char(')'))
            .group();
    }

    let first = expr_to_doc(&children[0], prec, indent);
    if children.len() == 1 {
        return first;
    }

    let mut rest = Vec::with_capacity((children.len() - 1) * 4);

    for child in &children[1..] {
        rest.push(Doc::line_or_space());
        rest.push(Doc::text(op));
        rest.push(Doc::space());
        rest.push(expr_to_doc(child, prec, indent));
    }

    first.append(Doc::list(rest).nest(indent)).group()
}

fn format_leaf(leaf: &Leaf<'_>) -> String {
    let mut out = String::new();
    out.push_str(&leaf.kind);
    out.push(':');

    if leaf.raw_value {
        out.push_str(&leaf.value);
    } else {
        out.push_str(&format_value(&leaf.value));
    }

    for option in &leaf.options {
        out.push(',');
        out.push_str(option);
    }

    out
}

fn format_set_ref(name: &str, options: &[Cow<'_, str>]) -> String {
    let mut out = String::with_capacity(name.len() + 1);
    out.push('@');
    out.push_str(name);

    for opt in options {
        out.push(',');
        out.push_str(opt);
    }

    out
}

// ---------------------------------------------------------------------------
// Direct converters from domain types and dsl-cst::ast::ExprNode
// ---------------------------------------------------------------------------

fn use_doc_from_decl(decl: &UseDecl) -> UseDoc<'_> {
    let (target, quoted) = match &decl.target {
        ImportTarget::Slug(slug) => (Cow::Borrowed(slug.as_str()), false),
        ImportTarget::Path(path) => (Cow::Borrowed(path.as_str()), true),
    };

    UseDoc {
        target,
        quoted,
        raw_target: false,
        alias: decl.alias.as_deref().map(Cow::Borrowed),
        comment: None,
    }
}

fn item_from_bundle_item(item: &BundleItem) -> Item<'_> {
    match item {
        BundleItem::Use(decl) => Item::Use(use_doc_from_decl(decl)),
        BundleItem::Include { name } => Item::Expr(ExprDoc {
            expr: Expr::SetRef {
                name: Cow::Borrowed(name.as_str()),
                options: Vec::new(),
            },
            comment: None,
        }),
        BundleItem::Rule(rule) => Item::Rule(RuleDoc {
            expr: expr_from_matcher(&rule.matcher),
            action: Cow::Borrowed(rule.action.as_ref()),
            comment: None,
        }),
    }
}

fn item_from_rule_set_item(item: &RuleSetItem) -> Item<'_> {
    match item {
        RuleSetItem::Use(decl) => Item::Use(use_doc_from_decl(decl)),
        RuleSetItem::Matcher(matcher) => Item::Expr(ExprDoc {
            expr: expr_from_matcher(matcher),
            comment: None,
        }),
    }
}

/// Converts a validated [`domain::RuleMatcher`] into a printable [`Expr`].
pub fn expr_from_matcher(matcher: &RuleMatcher) -> Expr<'_> {
    if let RuleMatcher::RuleSet { name, options } = matcher {
        return Expr::SetRef {
            name: Cow::Borrowed(name.as_str()),
            options: options
                .iter()
                .map(|opt| Cow::Borrowed(opt.dsl_name()))
                .collect(),
        };
    }

    if let Some((kind, value, options)) = matcher.as_leaf() {
        return make_leaf(kind, value, options);
    }

    match matcher {
        RuleMatcher::Match => Expr::Wildcard,
        RuleMatcher::All(items) => Expr::Group {
            combinator: Combinator::And,
            children: items.iter().map(expr_from_matcher).collect(),
        },
        RuleMatcher::Any(items) => Expr::Group {
            combinator: Combinator::Or,
            children: items.iter().map(expr_from_matcher).collect(),
        },
        RuleMatcher::Not(inner) => Expr::Not(Box::new(expr_from_matcher(inner))),
        _ => unreachable!("all leaf matchers handled above"),
    }
}

fn make_leaf<'a>(
    kind: MatcherKind,
    value: Cow<'a, str>,
    options: &BTreeSet<MatcherOption>,
) -> Expr<'a> {
    Expr::Leaf(Leaf {
        kind: Cow::Borrowed(kind.dsl_name()),
        value,
        raw_value: false,
        options: options
            .iter()
            .map(|opt| Cow::Borrowed(opt.dsl_name()))
            .collect(),
    })
}

/// Converts a `dsl-cst` expression node directly into a printable [`Expr`].
#[cfg(feature = "cst")]
pub fn expr_from_cst<'a>(source: &'a str, expr: ExprNode<'_>) -> Expr<'a> {
    match expr.kind() {
        Kind::Predicate => {
            let Some(spans) = expr.predicate().and_then(|p| p.spans()) else {
                return empty_leaf();
            };

            let decoded = spans.decode(source);
            let (value, raw_value) = if spans.value_quoted {
                (Cow::Borrowed(decoded.raw_value), true)
            } else {
                (Cow::Borrowed(decoded.raw_value), false)
            };
            let options = normalize_cst_options(&decoded.options);

            Expr::Leaf(Leaf {
                kind: Cow::Borrowed(decoded.kind),
                value,
                raw_value,
                options,
            })
        }
        Kind::SetRef => {
            let Some(spans) = expr.set_ref().and_then(|s| s.spans()) else {
                return empty_leaf();
            };

            let decoded = spans.decode(source);
            let options = normalize_cst_options(&decoded.options);

            Expr::SetRef {
                name: Cow::Borrowed(decoded.name),
                options,
            }
        }
        Kind::WildcardExpr => Expr::Wildcard,
        Kind::NotExpr => {
            let inner = expr
                .operands()
                .next()
                .map_or_else(empty_leaf, |child| expr_from_cst(source, child));
            Expr::Not(Box::new(inner))
        }
        Kind::AndExpr => binary_from_cst(source, expr, Combinator::And),
        Kind::OrExpr => binary_from_cst(source, expr, Combinator::Or),
        Kind::GroupExpr => expr
            .operands()
            .next()
            .map_or_else(empty_leaf, |child| expr_from_cst(source, child)),
        _ => empty_leaf(),
    }
}

#[cfg(feature = "cst")]
fn binary_from_cst<'a>(source: &'a str, expr: ExprNode<'_>, combinator: Combinator) -> Expr<'a> {
    let mut children = Vec::new();

    for operand in expr.operands() {
        flatten_group(expr_from_cst(source, operand), combinator, &mut children);
    }

    Expr::Group {
        combinator,
        children,
    }
}

#[cfg(feature = "cst")]
fn flatten_group<'a>(expr: Expr<'a>, target: Combinator, out: &mut Vec<Expr<'a>>) {
    match expr {
        Expr::Group {
            combinator,
            children,
        } if combinator == target => out.extend(children),
        other => out.push(other),
    }
}

#[cfg(feature = "cst")]
fn normalize_cst_options<'a>(raw: &[(dsl_cst::OptionSpan, Option<&'a str>)]) -> Vec<Cow<'a, str>> {
    raw.iter()
        .filter_map(|&(_, opt)| opt)
        .map(|opt| {
            MatcherOption::from_dsl_name(opt)
                .map_or(Cow::Borrowed(opt), |known| Cow::Borrowed(known.dsl_name()))
        })
        .collect()
}

#[cfg(feature = "cst")]
fn empty_leaf<'a>() -> Expr<'a> {
    Expr::Leaf(Leaf {
        kind: Cow::Borrowed(MatcherKind::DomainSuffix.dsl_name()),
        value: Cow::Borrowed(""),
        raw_value: false,
        options: Vec::new(),
    })
}
