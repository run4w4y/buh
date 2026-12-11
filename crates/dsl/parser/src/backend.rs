//! Backend selection and cross-crate construction hooks; Chumsky stays private.

use std::borrow::Cow;

use dsl_lexer::{Span, StringDecodeError, Token, decode_quoted_string};

use crate::{FrontendLimits, ParseMode};

/// Reusable syntax backend selector. Each run creates independent construction
/// state whose output borrows only its source.
pub trait Backend {
    type Output<'src>;

    #[doc(hidden)]
    fn run<'src, M: ParseMode>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
        mode: &M,
    ) -> M::Output<Self::Output<'src>>;
}

/// Statically selected storage for original lossless lexer tokens.
pub trait TokenStorage: Default {
    fn record(&mut self, token: Token);
}

impl TokenStorage for Vec<Token> {
    fn record(&mut self, token: Token) {
        self.push(token);
    }
}

#[derive(Debug, Default)]
pub struct Discard;

impl TokenStorage for Discard {
    fn record(&mut self, _: Token) {}
}

/// Source spans of one comma-separated option clause (`,option` or trailing `,`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionSpan {
    pub comma: Span,
    pub option: Option<Span>,
}

impl OptionSpan {
    /// Best span for anchoring diagnostics on this option clause.
    pub fn span(self) -> Span {
        self.option.unwrap_or(self.comma)
    }

    /// Span covering `,option` (or trailing `,`) for quick-fix removal.
    pub fn removal_span(self) -> Span {
        let end = self.option.map_or(self.comma.end, |opt| opt.end);
        Span::new(self.comma.start, end)
    }
}

/// Borrowed, syntactically decoded slices of a single predicate (`kind:value[,option]*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPredicate<'a> {
    pub kind: &'a str,
    pub raw_value: &'a str,
    pub value: Result<Cow<'a, str>, StringDecodeError>,
    pub options: Vec<(OptionSpan, Option<&'a str>)>,
}

/// Source spans of one syntactic predicate (`kind:value[,option]*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredicateSpans {
    pub kind: Span,
    pub colon: Span,
    pub value: Span,
    pub value_quoted: bool,
    pub options: Vec<OptionSpan>,
    pub span: Span,
}

impl PredicateSpans {
    /// Slices `source` into borrowed predicate text, decoding quoted values when needed.
    pub fn decode<'a>(&self, source: &'a str) -> DecodedPredicate<'a> {
        let kind = &source[self.kind.range()];
        let raw_value = &source[self.value.range()];
        let value = if self.value_quoted {
            decode_quoted_string(raw_value)
        } else {
            Ok(Cow::Borrowed(raw_value))
        };
        let options = self
            .options
            .iter()
            .copied()
            .map(|opt| (opt, opt.option.map(|sp| &source[sp.range()])))
            .collect();

        DecodedPredicate {
            kind,
            raw_value,
            value,
            options,
        }
    }

    /// Span covering all `,option` clauses for bulk removal.
    pub fn options_clause_span(&self) -> Option<Span> {
        let first = self.options.first()?;
        let last = self.options.last()?;
        let end = last.option.map_or(last.comma.end, |opt| opt.end);

        Some(Span::new(first.comma.start, end))
    }
}

/// Borrowed, syntactically decoded slices of a `use` declaration (`use <slug | "path"> [as <alias>]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedUse<'a> {
    pub target: Result<Cow<'a, str>, StringDecodeError>,
    pub target_quoted: bool,
    pub alias: Option<&'a str>,
}

/// Source spans of a `use` declaration (`use <slug | "path"> [as <alias>]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseSpans {
    pub keyword: Span,
    pub target: Span,
    pub target_quoted: bool,
    pub as_keyword: Option<Span>,
    pub alias: Option<Span>,
    pub span: Span,
}

impl UseSpans {
    pub fn decode<'a>(&self, source: &'a str) -> DecodedUse<'a> {
        let raw_target = &source[self.target.range()];
        let target = if self.target_quoted {
            decode_quoted_string(raw_target)
        } else {
            Ok(Cow::Borrowed(raw_target))
        };

        DecodedUse {
            target,
            target_quoted: self.target_quoted,
            alias: self.alias.map(|sp| &source[sp.range()]),
        }
    }
}

/// Borrowed, syntactically decoded slices of a `@name[,option]*` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedSetRef<'a> {
    pub name: &'a str,
    pub options: Vec<(OptionSpan, Option<&'a str>)>,
}

/// Source spans of one syntactic `@name[,option]*` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetRefSpans {
    pub at: Span,
    pub name: Span,
    pub options: Vec<OptionSpan>,
    pub span: Span,
}

impl SetRefSpans {
    pub fn decode<'a>(&self, source: &'a str) -> DecodedSetRef<'a> {
        let options = self
            .options
            .iter()
            .copied()
            .map(|opt| (opt, opt.option.map(|sp| &source[sp.range()])))
            .collect();

        DecodedSetRef {
            name: &source[self.name.range()],
            options,
        }
    }

    pub fn options_clause_span(&self) -> Option<Span> {
        let first = self.options.first()?;
        let last = self.options.last()?;
        let end = last.option.map_or(last.comma.end, |opt| opt.end);

        Some(Span::new(first.comma.start, end))
    }
}

/// Direct single-pass construction hook driven by the shared grammar.
///
/// Backends must support `checkpoint()` / `rewind()` to undo speculative
/// parser branches without retaining intermediate AST trees.
#[doc(hidden)]
pub trait Construction<'src>: Sized {
    type Expr: Copy;
    type Mark: Copy;
    type Checkpoint: Clone;
    type Tokens: TokenStorage;
    type Output;

    fn new(source: Cow<'src, str>) -> Self;

    fn source(&self) -> &str;

    fn rejected(source: Cow<'src, str>) -> Self::Output;

    fn finish(self, tokens: Self::Tokens, valid: bool) -> Self::Output;

    fn checkpoint(&self) -> Self::Checkpoint;

    fn rewind(&mut self, checkpoint: &Self::Checkpoint);

    fn start(&mut self, span: Span) -> Self::Mark;

    fn quoted_string(&mut self, start: Self::Mark, span: Span);

    fn predicate(&mut self, start: Self::Mark, node: PredicateSpans) -> Self::Expr;

    fn set_ref(&mut self, start: Self::Mark, node: SetRefSpans) -> Self::Expr;

    fn wildcard(&mut self, start: Self::Mark, span: Span) -> Self::Expr;

    fn not(&mut self, start: Self::Mark, child: Self::Expr, span: Span) -> Self::Expr;

    fn binary(
        &mut self,
        left: Self::Expr,
        right: Self::Expr,
        span: Span,
        is_and: bool,
    ) -> Self::Expr;

    fn group(&mut self, start: Self::Mark, child: Self::Expr, span: Span) -> Self::Expr;

    fn error_expr(&mut self, start: Self::Mark, span: Span) -> Self::Expr;

    fn use_decl(&mut self, start: Self::Mark, node: UseSpans);

    fn expr_statement(&mut self, start: Self::Mark, expr: Self::Expr, span: Span);

    fn rule(&mut self, start: Self::Mark, expr: Self::Expr, arrow: Span, action: Span, span: Span);

    fn error_statement(&mut self, start: Self::Mark, span: Span);
}
