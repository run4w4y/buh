//! Single Chumsky grammar using `chumsky::pratt`, LL(1) left-factoring, and
//! in-line recovery driving any `Construction` backend directly.

use chumsky::{
    DefaultExpected,
    error::{EmptyErr, Error as ChumskyError, LabelError},
    input::{Input as _, MappedInput},
    pratt,
    prelude::*,
    recovery::via_parser,
    span::SimpleSpan,
    util::MaybeRef,
};
use dsl_lexer::{Span, TokenKind};

use super::state::{Completed, State};
use crate::{
    BinaryOp, Construction, OptionSpan, PredicateSpans, SecondaryNote, SecondaryNoteKind,
    SetRefSpans, SyntaxDiagnostic, SyntaxDiagnosticKind, SyntaxError, UseSpans,
};

type Input<'src> = MappedInput<
    'src,
    TokenKind,
    SimpleSpan<u32>,
    &'src [(TokenKind, SimpleSpan<u32>)],
    fn(&(TokenKind, SimpleSpan<u32>)) -> (&TokenKind, &SimpleSpan<u32>),
>;

type Extra<'src, 'text, B, E> = extra::Full<E, State<'text, B>, ()>;
type ModeExtra<'src, 'text, B, M> = Extra<'src, 'text, B, <M as ErrorMode>::Error<'src>>;
type FoldExtra<'src, 'a, 'b, 'text, B, E> =
    &'a mut chumsky::input::MapExtra<'src, 'b, Input<'src>, Extra<'src, 'text, B, E>>;

#[derive(Debug, Clone)]
struct GrammarError {
    span: SimpleSpan<u32>,
    error: Option<SyntaxError>,
    secondary: Option<SecondaryNote>,
    found: Option<TokenKind>,
    expected: Vec<String>,
}

impl GrammarError {
    fn new(span: SimpleSpan<u32>, error: SyntaxError) -> Self {
        Self {
            span,
            error: Some(error),
            secondary: None,
            found: None,
            expected: Vec::new(),
        }
    }

    fn with_secondary(
        span: SimpleSpan<u32>,
        error: SyntaxError,
        secondary_span: SimpleSpan<u32>,
        kind: SecondaryNoteKind,
    ) -> Self {
        Self {
            span,
            error: Some(error),
            secondary: Some(SecondaryNote {
                span: to_span(secondary_span),
                kind,
            }),
            found: None,
            expected: Vec::new(),
        }
    }

    fn into_diagnostic(self, line_span: Span) -> SyntaxDiagnostic {
        let mut span = to_span(self.span);

        if span.is_empty() && !line_span.is_empty() {
            span = Span::new(
                line_span.end.saturating_sub(1).max(line_span.start),
                line_span.end,
            );
        }

        let error = match self.error {
            Some(err) => err,
            None => {
                let mut expected = self.expected;
                expected.sort_unstable();
                expected.dedup();

                SyntaxError::Unexpected {
                    found: self.found,
                    expected,
                }
            }
        };

        SyntaxDiagnostic {
            span,
            kind: SyntaxDiagnosticKind::Syntax(error),
            secondary: self.secondary,
        }
    }
}

impl<'src> ChumskyError<'src, Input<'src>> for GrammarError {
    fn merge(mut self, mut other: Self) -> Self {
        if self.error.is_some() {
            return self;
        }

        if other.error.is_some() {
            return other;
        }

        self.expected.append(&mut other.expected);
        self
    }
}

impl<'src> LabelError<'src, Input<'src>, DefaultExpected<'src, TokenKind>> for GrammarError {
    fn expected_found<E: IntoIterator<Item = DefaultExpected<'src, TokenKind>>>(
        expected: E,
        found: Option<MaybeRef<'src, TokenKind>>,
        span: SimpleSpan<u32>,
    ) -> Self {
        let expected = expected
            .into_iter()
            .filter_map(|pat| match pat {
                DefaultExpected::Token(tok) => Some(tok.to_string()),
                DefaultExpected::EndOfInput => Some("end of rule".to_owned()),
                _ => None,
            })
            .collect();

        Self {
            span,
            error: None,
            secondary: None,
            found: found.as_deref().copied(),
            expected,
        }
    }
}

trait ErrorMode: 'static {
    const RECOVER: bool;

    type Error<'src>: ChumskyError<'src, Input<'src>>;

    fn expected_value<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn expected_set_ref_name<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn missing_colon<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn missing_option<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn unclosed_paren<'src>(span: SimpleSpan<u32>, open: SimpleSpan<u32>) -> Self::Error<'src>;

    fn unclosed_string<'src>(span: SimpleSpan<u32>, open: SimpleSpan<u32>) -> Self::Error<'src>;

    fn invalid_string_escape<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn incomplete_string_escape<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;

    fn missing_group_expr<'src>(span: SimpleSpan<u32>) -> Self::Error<'src>;
}

struct StrictMode;

impl ErrorMode for StrictMode {
    const RECOVER: bool = false;

    type Error<'src> = EmptyErr;

    fn expected_value<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn expected_set_ref_name<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn missing_colon<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn missing_option<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn unclosed_paren<'src>(_: SimpleSpan<u32>, _: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn unclosed_string<'src>(_: SimpleSpan<u32>, _: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn invalid_string_escape<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn incomplete_string_escape<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }

    fn missing_group_expr<'src>(_: SimpleSpan<u32>) -> Self::Error<'src> {
        EmptyErr::default()
    }
}

struct DetailedMode;

impl ErrorMode for DetailedMode {
    const RECOVER: bool = true;

    type Error<'src> = GrammarError;

    fn expected_value<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::ExpectedValue)
    }

    fn expected_set_ref_name<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::ExpectedSetRefName)
    }

    fn missing_colon<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::MissingColon)
    }

    fn missing_option<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::MissingOption)
    }

    fn unclosed_paren<'src>(span: SimpleSpan<u32>, open: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::with_secondary(
            span,
            SyntaxError::UnclosedParen,
            open,
            SecondaryNoteKind::UnclosedParen,
        )
    }

    fn unclosed_string<'src>(span: SimpleSpan<u32>, open: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::with_secondary(
            span,
            SyntaxError::UnclosedString,
            open,
            SecondaryNoteKind::UnclosedString,
        )
    }

    fn invalid_string_escape<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::InvalidStringEscape)
    }

    fn incomplete_string_escape<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::IncompleteStringEscape)
    }

    fn missing_group_expr<'src>(span: SimpleSpan<u32>) -> Self::Error<'src> {
        GrammarError::new(span, SyntaxError::MissingGroupExpr)
    }
}

fn to_span(span: SimpleSpan<u32>) -> Span {
    Span::new(span.start, span.end)
}

fn make_input(tokens: &[(TokenKind, SimpleSpan<u32>)], line_span: Span) -> Input<'_> {
    tokens.map(
        SimpleSpan::from(line_span.end..line_span.end),
        (|(kind, span): &(TokenKind, SimpleSpan<u32>)| (kind, span))
            as fn(&(TokenKind, SimpleSpan<u32>)) -> (&TokenKind, &SimpleSpan<u32>),
    )
}

pub(super) fn parse_statement_strict<'src, 'text: 'src, B: Construction<'text> + 'text>(
    tokens: &'src [(TokenKind, SimpleSpan<u32>)],
    line_span: Span,
    state: &mut State<'text, B>,
) -> bool {
    let (output, errors) = statement_strict::<B>(line_span)
        .parse_with_state(make_input(tokens, line_span), state)
        .into_output_errors();

    output.is_some() && errors.is_empty()
}

pub(super) fn parse_statement_detailed<'src, 'text: 'src, B: Construction<'text> + 'text>(
    tokens: &'src [(TokenKind, SimpleSpan<u32>)],
    line_span: Span,
    has_lex_error: bool,
    state: &mut State<'text, B>,
) -> Vec<SyntaxDiagnostic> {
    let (_, errors) = statement_detailed::<B>(line_span, has_lex_error)
        .parse_with_state(make_input(tokens, line_span), state)
        .into_output_errors();

    errors
        .into_iter()
        .map(|err| err.into_diagnostic(line_span))
        .collect()
}

fn tok<'src, 'text: 'src, B: Construction<'text> + 'src, M: ErrorMode>(
    kind: TokenKind,
) -> impl Parser<'src, Input<'src>, TokenKind, ModeExtra<'src, 'text, B, M>> + Clone {
    just::<_, Input<'src>, ModeExtra<'src, 'text, B, M>>(kind)
}

fn parse_quoted_string<'src, 'text: 'src, B: Construction<'text> + 'text, M: ErrorMode>(
    inp: &mut chumsky::input::InputRef<'src, '_, Input<'src>, ModeExtra<'src, 'text, B, M>>,
) -> Result<Span, M::Error<'src>> {
    let before = inp.cursor();
    inp.next();
    let open_span = inp.span_since(&before);
    let mark = inp.state().backend.start(to_span(open_span));
    let mut closed = false;

    while let Some(tok) = inp.peek() {
        let tok_before = inp.cursor();

        match tok {
            TokenKind::StringText | TokenKind::StringEscape => {
                inp.next();
            }
            TokenKind::StringInvalidEscape => {
                inp.next();
                let esc_span = inp.span_since(&tok_before);

                if !M::RECOVER {
                    return Err(M::invalid_string_escape(esc_span));
                }

                inp.state().line_errored = true;
                inp.emit(M::invalid_string_escape(esc_span));
            }
            TokenKind::StringIncompleteEscape => {
                inp.next();
                let esc_span = inp.span_since(&tok_before);

                if !M::RECOVER {
                    return Err(M::incomplete_string_escape(esc_span));
                }

                inp.state().line_errored = true;
                inp.emit(M::incomplete_string_escape(esc_span));
            }
            TokenKind::Error => {
                inp.next();

                if !M::RECOVER {
                    return Err(M::expected_value(inp.span_since(&tok_before)));
                }

                inp.state().line_errored = true;
            }
            TokenKind::QuoteClose => {
                inp.next();
                closed = true;
                break;
            }
            _ => break,
        }
    }

    let full_span = inp.span_since(&before);

    if !closed {
        if !M::RECOVER {
            return Err(M::unclosed_string(full_span, open_span));
        }

        inp.state().line_errored = true;
        inp.state().unclosed_string = true;
        inp.emit(M::unclosed_string(full_span, open_span));
    }

    let span = to_span(full_span);
    inp.state().backend.quoted_string(mark, span);

    Ok(span)
}

fn starts_with_use_keyword<'src, 'text: 'src, B: Construction<'text> + 'text, E>(
    inp: &mut chumsky::input::InputRef<'src, '_, Input<'src>, Extra<'src, 'text, B, E>>,
) -> bool
where
    E: ChumskyError<'src, Input<'src>>,
{
    if inp.peek() != Some(TokenKind::Atom) {
        return false;
    }

    let save = inp.save();
    let before = inp.cursor();
    inp.next();
    let first_span = to_span(inp.span_since(&before));
    let is_use = &inp.state().backend.source()[first_span.range()] == "use";
    let followed_by_colon = inp.peek() == Some(TokenKind::Colon);
    inp.rewind(save);

    is_use && !followed_by_colon
}

fn statement_strict<'src, 'text: 'src, B: Construction<'text> + 'text>(
    line_span: Span,
) -> impl Parser<'src, Input<'src>, (), Extra<'src, 'text, B, EmptyErr>> {
    let expr_parser = expression::<B, StrictMode>().boxed();

    custom::<_, Input<'src>, (), Extra<'src, 'text, B, EmptyErr>>(move |inp| {
        let start = inp.state().backend.start(line_span);

        if starts_with_use_keyword(inp) {
            let kw_before = inp.cursor();
            inp.next();
            let keyword = to_span(inp.span_since(&kw_before));

            let (target, target_quoted) = match inp.peek() {
                Some(TokenKind::QuoteOpen) => (parse_quoted_string::<B, StrictMode>(inp)?, true),
                Some(TokenKind::Atom) => {
                    let t_before = inp.cursor();
                    inp.next();
                    (to_span(inp.span_since(&t_before)), false)
                }
                _ => return Err(EmptyErr::default()),
            };

            let (as_keyword, alias) = if inp.peek() == Some(TokenKind::Atom) {
                let as_before = inp.cursor();
                inp.next();
                let as_span = to_span(inp.span_since(&as_before));

                if &inp.state().backend.source()[as_span.range()] != "as" {
                    return Err(EmptyErr::default());
                }

                if inp.peek() != Some(TokenKind::Atom) {
                    return Err(EmptyErr::default());
                }

                let alias_before = inp.cursor();
                inp.next();
                let alias_span = to_span(inp.span_since(&alias_before));

                (Some(as_span), Some(alias_span))
            } else {
                (None, None)
            };

            if inp.peek().is_some() {
                return Err(EmptyErr::default());
            }

            inp.state().backend.use_decl(
                start,
                UseSpans {
                    keyword,
                    target,
                    target_quoted,
                    as_keyword,
                    alias,
                    span: line_span,
                },
            );

            return Ok(());
        }

        let expr = inp.parse(&expr_parser)?;

        if inp.peek() == Some(TokenKind::Arrow) {
            let arrow_before = inp.cursor();
            inp.next();
            let arrow = to_span(inp.span_since(&arrow_before));

            if inp.peek() != Some(TokenKind::Atom) {
                return Err(EmptyErr::default());
            }

            let action_before = inp.cursor();
            inp.next();
            let action = to_span(inp.span_since(&action_before));

            if inp.peek().is_some() {
                return Err(EmptyErr::default());
            }

            inp.state()
                .backend
                .rule(start, expr.value, arrow, action, line_span);
            return Ok(());
        }

        if inp.peek().is_some() {
            return Err(EmptyErr::default());
        }

        inp.state()
            .backend
            .expr_statement(start, expr.value, line_span);
        Ok(())
    })
}

fn statement_detailed<'src, 'text: 'src, B: Construction<'text> + 'text>(
    line_span: Span,
    has_lex_error: bool,
) -> impl Parser<'src, Input<'src>, (), Extra<'src, 'text, B, GrammarError>> {
    let expr_parser = expression::<B, DetailedMode>().boxed();

    custom::<_, Input<'src>, (), Extra<'src, 'text, B, GrammarError>>(move |inp| {
        inp.state().line_errored = has_lex_error;
        inp.state().unclosed_string = false;

        let line_start = inp.state().backend.start(line_span);

        if starts_with_use_keyword(inp) {
            let kw_before = inp.cursor();
            inp.next();
            let keyword = to_span(inp.span_since(&kw_before));

            let target = match inp.peek() {
                Some(TokenKind::QuoteOpen) => parse_quoted_string::<B, DetailedMode>(inp)
                    .ok()
                    .map(|sp| (sp, true)),
                Some(TokenKind::Atom) => {
                    let t_before = inp.cursor();
                    inp.next();
                    Some((to_span(inp.span_since(&t_before)), false))
                }
                _ => {
                    let sp = SimpleSpan::from(keyword.end..keyword.end);
                    inp.emit(GrammarError::new(sp, SyntaxError::ExpectedUseTarget));
                    inp.state().line_errored = true;
                    while inp.next().is_some() {}
                    None
                }
            };

            let mut as_keyword = None;
            let mut alias = None;

            if target.is_some()
                && let Some(next) = inp.peek()
            {
                let next_before = inp.cursor();
                inp.next();
                let next_span = inp.span_since(&next_before);

                if next == TokenKind::Atom
                    && &inp.state().backend.source()[to_span(next_span).range()] == "as"
                {
                    as_keyword = Some(to_span(next_span));

                    if inp.peek() == Some(TokenKind::Atom) {
                        let alias_before = inp.cursor();
                        inp.next();
                        alias = Some(to_span(inp.span_since(&alias_before)));
                    } else {
                        inp.emit(GrammarError::new(next_span, SyntaxError::ExpectedAlias));
                        inp.state().line_errored = true;
                    }
                } else {
                    inp.emit(GrammarError::new(
                        next_span,
                        SyntaxError::UnexpectedTokenInUse,
                    ));
                    inp.state().line_errored = true;
                }
            }

            if inp.peek().is_some() {
                let rest_before = inp.cursor();
                while inp.next().is_some() {}
                let rest_span = inp.span_since(&rest_before);
                inp.emit(GrammarError::new(
                    rest_span,
                    SyntaxError::UnexpectedTokenInUse,
                ));
                inp.state().line_errored = true;
            }

            if !inp.state().line_errored
                && let Some((target_span, target_quoted)) = target
            {
                inp.state().backend.use_decl(
                    line_start,
                    UseSpans {
                        keyword,
                        target: target_span,
                        target_quoted,
                        as_keyword,
                        alias,
                        span: line_span,
                    },
                );
                return Ok(());
            }

            inp.state().backend.error_statement(line_start, line_span);
            return Ok(());
        }

        let mut suppressed_missing_arrow = false;
        let mut parsed_expr: Option<Completed<B::Expr>> = None;

        // Handle leading `=>` with no matcher expression.
        if inp.peek() == Some(TokenKind::Arrow) {
            let before = inp.cursor();
            inp.next();
            let arrow_span = inp.span_since(&before);
            inp.emit(GrammarError::new(arrow_span, SyntaxError::MissingRuleExpr));
            inp.state().line_errored = true;

            while inp.next().is_some() {}

            inp.state().backend.error_statement(line_start, line_span);
            return Ok(());
        }

        // Parse the primary matcher expression.
        let before_expr = inp.save();
        match inp.parse(&expr_parser) {
            Ok(expr) => {
                parsed_expr = Some(expr);
            }
            Err(_) => {
                inp.rewind(before_expr);
                inp.state().line_errored = true;
            }
        }

        if inp.state().unclosed_string {
            suppressed_missing_arrow = true;
        }

        // Recover any leftover expression-level tokens before `=>` or end of line.
        while let Some(next_tok) = inp.peek() {
            if next_tok == TokenKind::Arrow {
                break;
            }

            let before = inp.cursor();
            match next_tok {
                TokenKind::And | TokenKind::Or => {
                    inp.next();
                    let op_span = inp.span_since(&before);
                    let op = if next_tok == TokenKind::And {
                        BinaryOp::And
                    } else {
                        BinaryOp::Or
                    };
                    let err = if parsed_expr.is_some() {
                        SyntaxError::MissingRightOperand { op }
                    } else {
                        SyntaxError::UnexpectedLeadingOperator { op }
                    };

                    inp.emit(GrammarError::new(op_span, err));
                    inp.state().line_errored = true;

                    let retry = inp.save();
                    if inp.parse(&expr_parser).is_err() {
                        inp.rewind(retry);
                    }
                }
                TokenKind::Bang => {
                    inp.next();
                    let op_span = inp.span_since(&before);
                    inp.emit(GrammarError::new(op_span, SyntaxError::MissingNotOperand));
                    inp.state().line_errored = true;
                }
                TokenKind::RParen => {
                    inp.next();
                    let rparen_span = inp.span_since(&before);
                    inp.emit(GrammarError::new(
                        rparen_span,
                        SyntaxError::UnexpectedClosingParen,
                    ));
                    inp.state().line_errored = true;
                }
                TokenKind::QuoteOpen => {
                    inp.next();
                    while let Some(inner) = inp.peek() {
                        match inner {
                            TokenKind::StringText
                            | TokenKind::StringEscape
                            | TokenKind::StringInvalidEscape
                            | TokenKind::StringIncompleteEscape => {
                                inp.next();
                            }
                            TokenKind::QuoteClose => {
                                inp.next();
                                break;
                            }
                            _ => break,
                        }
                    }

                    let str_span = inp.span_since(&before);
                    inp.emit(GrammarError::new(
                        str_span,
                        SyntaxError::UnexpectedTokenBeforeArrow {
                            found: TokenKind::QuoteOpen,
                        },
                    ));
                    inp.state().line_errored = true;
                }
                TokenKind::Error => {
                    // Lexer already emitted a concrete diagnostic for this token.
                    inp.next();
                    inp.state().line_errored = true;

                    // Treat a single trailing `Atom` at EOL (e.g. `domain:a.com -> proxy`)
                    // as the action after a mistyped arrow instead of cascading errors.
                    let lookahead = inp.save();
                    let is_trailing_action =
                        matches!(inp.next(), Some(TokenKind::Atom)) && inp.peek().is_none();
                    inp.rewind(lookahead);

                    if is_trailing_action {
                        inp.next();
                        suppressed_missing_arrow = true;
                        break;
                    }

                    if inp.peek().is_none() {
                        suppressed_missing_arrow = true;
                        break;
                    }

                    let retry = inp.save();
                    if inp.parse(&expr_parser).is_err() {
                        inp.rewind(retry);
                    }
                }
                _ => {
                    inp.next();
                    let tok_span = inp.span_since(&before);
                    inp.emit(GrammarError::new(
                        tok_span,
                        SyntaxError::UnexpectedTokenBeforeArrow { found: next_tok },
                    ));
                    inp.state().line_errored = true;
                }
            }
        }

        // Parse `=> <action>` or recover gracefully while preserving parsed expression nodes.
        if inp.peek() == Some(TokenKind::Arrow) {
            let arrow_before = inp.cursor();
            inp.next();
            let arrow_span = inp.span_since(&arrow_before);

            if inp.peek() == Some(TokenKind::Atom) {
                let action_before = inp.cursor();
                inp.next();
                let action_span = inp.span_since(&action_before);

                if inp.peek().is_some() {
                    let rest_before = inp.cursor();
                    while inp.next().is_some() {}
                    let rest_span = inp.span_since(&rest_before);
                    inp.emit(GrammarError::new(
                        rest_span,
                        SyntaxError::UnexpectedTokenAfterAction,
                    ));
                    inp.state().line_errored = true;
                }

                if !inp.state().line_errored
                    && let Some(expr) = parsed_expr
                {
                    inp.state().backend.rule(
                        line_start,
                        expr.value,
                        to_span(arrow_span),
                        to_span(action_span),
                        line_span,
                    );
                    return Ok(());
                }
            } else {
                inp.emit(GrammarError::new(arrow_span, SyntaxError::MissingAction));
                while inp.next().is_some() {}
            }
        } else if !inp.state().line_errored
            && let Some(expr) = parsed_expr
        {
            inp.state()
                .backend
                .expr_statement(line_start, expr.value, line_span);
            return Ok(());
        } else if !suppressed_missing_arrow {
            let eof_span = SimpleSpan::from(line_span.end..line_span.end);
            inp.emit(GrammarError::new(eof_span, SyntaxError::MissingArrow));
        }

        inp.state().backend.error_statement(line_start, line_span);
        Ok(())
    })
}

enum AtomTail {
    Predicate {
        colon: Span,
        value: Span,
        value_quoted: bool,
        options: Vec<OptionSpan>,
    },
    MissingColon,
}

fn expression<'src, 'text: 'src, B: Construction<'text> + 'text, M: ErrorMode>()
-> impl Parser<'src, Input<'src>, Completed<B::Expr>, Extra<'src, 'text, B, M::Error<'src>>> {
    recursive(|expr| {
        let value = custom::<_, Input<'src>, _, Extra<'src, 'text, B, M::Error<'src>>>(|inp| {
            let before = inp.cursor();

            match inp.peek() {
                Some(TokenKind::QuoteOpen) => {
                    let span = parse_quoted_string::<B, M>(inp)?;
                    Ok((span, true))
                }
                Some(TokenKind::Atom | TokenKind::Colon | TokenKind::Star) => {
                    inp.next();
                    let first = inp.span_since(&before);
                    let start = first.start;
                    let mut end = first.end;

                    // Merge adjacent Atom/Colon/Star runs (such as IPv6 CIDRs like
                    // `::1/128` or bare `*` values) without rewriting the lexer stream.
                    loop {
                        let save = inp.save();
                        let next_before = inp.cursor();

                        match inp.peek() {
                            Some(TokenKind::Atom | TokenKind::Colon | TokenKind::Star) => {
                                inp.next();
                                let next_span = inp.span_since(&next_before);

                                if next_span.start == end {
                                    end = next_span.end;
                                } else {
                                    inp.rewind(save);
                                    break;
                                }
                            }
                            _ => break,
                        }
                    }

                    Ok((Span::new(start, end), false))
                }
                Some(TokenKind::Error) if M::RECOVER => {
                    inp.next();
                    Ok((to_span(inp.span_since(&before)), false))
                }
                _ => Err(M::expected_value(inp.span_since(&before))),
            }
        });

        let recovered_value = value.recover_with(via_parser(custom::<
            _,
            Input<'src>,
            _,
            Extra<'src, 'text, B, M::Error<'src>>,
        >(|inp| {
            if !M::RECOVER {
                return Err(M::expected_value(SimpleSpan::from(0..0)));
            }

            inp.state().line_errored = true;
            let before = inp.cursor();
            let pos = to_span(inp.span_since(&before));

            Ok((Span::new(pos.start, pos.start), false))
        })));

        let options = custom::<_, Input<'src>, _, Extra<'src, 'text, B, M::Error<'src>>>(|inp| {
            let mut parsed = Vec::new();

            while inp.peek() == Some(TokenKind::Comma) {
                let comma_before = inp.cursor();
                inp.next();
                let comma = to_span(inp.span_since(&comma_before));

                if inp.peek() == Some(TokenKind::Atom) {
                    let opt_before = inp.cursor();
                    inp.next();
                    let opt = to_span(inp.span_since(&opt_before));
                    parsed.push(OptionSpan {
                        comma,
                        option: Some(opt),
                    });
                } else if M::RECOVER {
                    inp.state().line_errored = true;
                    inp.emit(M::missing_option(SimpleSpan::from(comma.start..comma.end)));
                    parsed.push(OptionSpan {
                        comma,
                        option: None,
                    });
                    break;
                } else {
                    return Err(M::missing_option(SimpleSpan::from(comma.start..comma.end)));
                }
            }

            Ok(parsed)
        });

        let predicate_tail = tok::<B, M>(TokenKind::Colon)
            .map_with(|_, extra| to_span(extra.span()))
            .then(recovered_value)
            .then(options)
            .map(
                |((colon, (value, value_quoted)), options)| AtomTail::Predicate {
                    colon,
                    value,
                    value_quoted,
                    options,
                },
            );

        let close_paren = tok::<B, M>(TokenKind::RParen).map(Some).or(custom::<
            _,
            Input<'src>,
            _,
            ModeExtra<'src, 'text, B, M>,
        >(|inp| {
            if M::RECOVER {
                Ok(None)
            } else {
                let sp = inp.span_since(&inp.cursor());
                Err(M::unclosed_paren(sp, sp))
            }
        }));

        let missing_colon_tail = custom::<_, Input<'src>, _, ModeExtra<'src, 'text, B, M>>(|inp| {
            let before = inp.cursor();

            if M::RECOVER {
                Ok(AtomTail::MissingColon)
            } else {
                Err(M::missing_colon(inp.span_since(&before)))
            }
        });

        let named_atom = tok::<B, M>(TokenKind::Atom)
            .map_with(|_, extra| {
                let name = to_span(extra.span());
                (extra.state().backend.start(name), name)
            })
            .then(choice((predicate_tail, missing_colon_tail)))
            .validate(|((start, name), tail), extra, emitter| {
                let span = to_span(extra.span());

                match tail {
                    AtomTail::Predicate {
                        colon,
                        value,
                        value_quoted,
                        options,
                    } => {
                        let node = PredicateSpans {
                            kind: name,
                            colon,
                            value,
                            value_quoted,
                            options,
                            span,
                        };

                        Completed {
                            value: extra.state().backend.predicate(start, node),
                            span,
                        }
                    }
                    AtomTail::MissingColon => {
                        extra.state().line_errored = true;
                        emitter.emit(M::missing_colon(SimpleSpan::from(name.start..name.end)));

                        Completed {
                            value: extra.state().backend.error_expr(start, span),
                            span,
                        }
                    }
                }
            });

        let group = tok::<B, M>(TokenKind::LParen)
            .map_with(|_, extra| {
                let sp = extra.span();
                (extra.state().backend.start(to_span(sp)), sp)
            })
            .then(expr.clone().recover_with(via_parser(custom::<
                _,
                Input<'src>,
                _,
                ModeExtra<'src, 'text, B, M>,
            >(|inp| {
                let before = inp.cursor();

                if !M::RECOVER {
                    return Err(M::missing_group_expr(inp.span_since(&before)));
                }

                let err_start_span = to_span(inp.span_since(&before));
                let start = inp.state().backend.start(err_start_span);

                while let Some(tok) = inp.peek() {
                    if matches!(tok, TokenKind::RParen | TokenKind::Arrow) {
                        break;
                    }
                    inp.next();
                }

                let span = to_span(inp.span_since(&before));
                inp.state().line_errored = true;
                inp.emit(M::missing_group_expr(SimpleSpan::from(
                    span.start..span.end,
                )));

                Ok(Completed {
                    value: inp.state().backend.error_expr(start, span),
                    span,
                })
            }))))
            .then(close_paren)
            .validate(|(((start, lparen), inner), rparen), extra, emitter| {
                if rparen.is_none() {
                    extra.state().line_errored = true;
                    emitter.emit(M::unclosed_paren(extra.span(), lparen));
                }

                let span = to_span(extra.span());
                Completed {
                    value: extra.state().backend.group(start, inner.value, span),
                    span,
                }
            });

        let set_ref = custom::<_, Input<'src>, _, Extra<'src, 'text, B, M::Error<'src>>>(|inp| {
            if inp.peek() != Some(TokenKind::At) {
                return Err(M::expected_set_ref_name(SimpleSpan::from(0..0)));
            }

            let at_before = inp.cursor();
            inp.next();
            let at_raw = inp.span_since(&at_before);
            let at = to_span(at_raw);
            let start = inp.state().backend.start(at);

            let name = if inp.peek() == Some(TokenKind::Atom) {
                let n_before = inp.cursor();
                inp.next();
                to_span(inp.span_since(&n_before))
            } else if M::RECOVER {
                inp.state().line_errored = true;
                inp.emit(M::expected_set_ref_name(at_raw));
                let span = to_span(inp.span_since(&at_before));
                return Ok(Completed {
                    value: inp.state().backend.error_expr(start, span),
                    span,
                });
            } else {
                return Err(M::expected_set_ref_name(at_raw));
            };

            let mut options = Vec::new();

            while inp.peek() == Some(TokenKind::Comma) {
                let comma_before = inp.cursor();
                inp.next();
                let comma = to_span(inp.span_since(&comma_before));

                if inp.peek() == Some(TokenKind::Atom) {
                    let opt_before = inp.cursor();
                    inp.next();
                    let opt = to_span(inp.span_since(&opt_before));
                    options.push(OptionSpan {
                        comma,
                        option: Some(opt),
                    });
                } else if M::RECOVER {
                    inp.state().line_errored = true;
                    inp.emit(M::missing_option(SimpleSpan::from(comma.start..comma.end)));
                    options.push(OptionSpan {
                        comma,
                        option: None,
                    });
                    break;
                } else {
                    return Err(M::missing_option(SimpleSpan::from(comma.start..comma.end)));
                }
            }

            let span = to_span(inp.span_since(&at_before));
            let value = inp.state().backend.set_ref(
                start,
                SetRefSpans {
                    at,
                    name,
                    options,
                    span,
                },
            );

            Ok(Completed { value, span })
        });

        let wildcard = tok::<B, M>(TokenKind::Star).map_with(|_, extra| {
            let span = to_span(extra.span());
            let start = extra.state().backend.start(span);

            Completed {
                value: extra.state().backend.wildcard(start, span),
                span,
            }
        });

        let atom = choice((wildcard, set_ref, named_atom, group)).boxed();

        atom.pratt((
            pratt::prefix(
                3,
                tok::<B, M>(TokenKind::Bang).map_with(|_, extra| {
                    let op = to_span(extra.span());
                    (extra.state().backend.start(op), op)
                }),
                |(start, op): (B::Mark, Span),
                 rhs: Completed<B::Expr>,
                 extra: FoldExtra<'src, '_, '_, 'text, B, M::Error<'src>>| {
                    let span = Span::new(op.start, rhs.span.end);
                    Completed {
                        value: extra.state().backend.not(start, rhs.value, span),
                        span,
                    }
                },
            ),
            pratt::infix(
                pratt::left(2),
                tok::<B, M>(TokenKind::And),
                |left: Completed<B::Expr>,
                 _,
                 right: Completed<B::Expr>,
                 extra: FoldExtra<'src, '_, '_, 'text, B, M::Error<'src>>| {
                    let span = Span::new(left.span.start, right.span.end);
                    Completed {
                        value: extra
                            .state()
                            .backend
                            .binary(left.value, right.value, span, true),
                        span,
                    }
                },
            ),
            pratt::infix(
                pratt::left(1),
                tok::<B, M>(TokenKind::Or),
                |left: Completed<B::Expr>,
                 _,
                 right: Completed<B::Expr>,
                 extra: FoldExtra<'src, '_, '_, 'text, B, M::Error<'src>>| {
                    let span = Span::new(left.span.start, right.span.end);
                    Completed {
                        value: extra
                            .state()
                            .backend
                            .binary(left.value, right.value, span, false),
                        span,
                    }
                },
            ),
        ))
    })
}
