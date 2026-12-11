//! Single-pass lexical preparation and indentation-aware statement chunking
//! over canonical lexer tokens.

use std::ops::Range;

use chumsky::span::SimpleSpan;
use dsl_lexer::{
    ItemTracker, LexError, LexLimitError, LexLimits, LineDecision, LineSummary, Span, Token,
    TokenKind, scan_with_limits,
};

use super::FrontendLimits;
use crate::{SyntaxDiagnostic, TokenStorage};

/// Strict preparation retains one error bit; detailed modes collect diagnostics.
pub(super) trait Errors: Default {
    fn record(&mut self, span: Span, error: LexError);
}

impl Errors for bool {
    fn record(&mut self, _: Span, _: LexError) {
        *self = true;
    }
}

impl Errors for Vec<SyntaxDiagnostic> {
    fn record(&mut self, span: Span, error: LexError) {
        self.push(SyntaxDiagnostic::from_lex(span, error));
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StatementChunk {
    pub tokens: Range<usize>,
    pub span: Span,
    pub has_lex_error: bool,
}

#[derive(Debug)]
pub(crate) struct Prepared<E> {
    pub tokens: Vec<(TokenKind, SimpleSpan<u32>)>,
    pub chunks: Vec<StatementChunk>,
    pub errors: E,
}

#[derive(Default)]
struct ChunkBuilder<E> {
    tokens: Vec<(TokenKind, SimpleSpan<u32>)>,
    chunks: Vec<StatementChunk>,
    errors: E,
    tracker: ItemTracker,
    line_summary: LineSummary,
    in_line: bool,
    line_tok_start: usize,
    line_has_lex_error: bool,
    stmt_tok_start: usize,
    stmt_has_lex_error: bool,
}

impl<E: Errors> ChunkBuilder<E> {
    fn push_token(&mut self, source: &str, token: Token, error: Option<LexError>) {
        self.in_line = true;
        self.line_summary.observe(source, token);

        if let Some(err) = error {
            self.line_has_lex_error = true;
            self.errors.record(token.span, err);
        }

        if token.kind == TokenKind::Newline {
            self.commit_line();
        } else if !token.kind.is_trivia() {
            self.tokens.push((
                token.kind,
                SimpleSpan::from(token.span.start..token.span.end),
            ));
        }
    }

    fn commit_line(&mut self) {
        if !self.in_line {
            return;
        }

        match self.tracker.feed_line(self.line_summary) {
            LineDecision::Continue => {
                self.stmt_has_lex_error |= self.line_has_lex_error;
            }
            LineDecision::StartStatement => {
                self.flush_stmt(self.stmt_tok_start, self.line_tok_start);
                self.stmt_tok_start = self.line_tok_start;
                self.stmt_has_lex_error = self.line_has_lex_error;
            }
            LineDecision::StandaloneTrivia => {
                self.flush_stmt(self.stmt_tok_start, self.line_tok_start);
                self.stmt_tok_start = self.tokens.len();
                self.stmt_has_lex_error = false;
            }
        }

        self.line_summary = LineSummary::default();
        self.in_line = false;
        self.line_tok_start = self.tokens.len();
        self.line_has_lex_error = false;
    }

    fn flush_stmt(&mut self, start: usize, end: usize) {
        if end > start {
            let first = self.tokens[start].1;
            let last = self.tokens[end - 1].1;
            self.chunks.push(StatementChunk {
                tokens: start..end,
                span: Span::new(first.start, last.end),
                has_lex_error: self.stmt_has_lex_error,
            });
        }
    }

    fn finish(mut self) -> Prepared<E> {
        self.commit_line();
        self.flush_stmt(self.stmt_tok_start, self.tokens.len());

        Prepared {
            tokens: self.tokens,
            chunks: self.chunks,
            errors: self.errors,
        }
    }
}

pub(super) fn prepare<R: TokenStorage, E: Errors>(
    source: &str,
    limits: FrontendLimits,
) -> Result<(Prepared<E>, R), LexLimitError> {
    let mut builder = ChunkBuilder::<E>::default();
    let mut raw = R::default();

    scan_with_limits(
        source,
        LexLimits {
            max_tokens: limits.max_tokens,
        },
        |token, error| {
            builder.push_token(source, token, error);
            raw.record(token);
        },
    )?;

    Ok((builder.finish(), raw))
}
