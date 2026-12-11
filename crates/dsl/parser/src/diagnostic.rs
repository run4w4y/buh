use std::fmt::{Display, Formatter, Result as FmtResult};
use std::ops::Deref;

use bon::Builder;
use derive_getters::Getters;
use dsl_lexer::{LexError, LexLimitError, Span, TokenKind};
use thiserror::Error;

pub const DEFAULT_MAX_DIAGNOSTICS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    And,
    Or,
}

impl BinaryOp {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::And => "&&",
            Self::Or => "||",
        }
    }
}

impl Display for BinaryOp {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
pub enum SecondaryNoteKind {
    #[error("unclosed `(` opened here")]
    UnclosedParen,

    #[error("unclosed `\"` opened here")]
    UnclosedString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SecondaryNote {
    pub span: Span,
    pub kind: SecondaryNoteKind,
}

/// Typed structural syntax errors produced by the parser (free of UI hint prose).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyntaxError {
    #[error("expected matcher value after `:`")]
    ExpectedValue,

    #[error("expected name after `@`")]
    ExpectedSetRefName,

    #[error("expected slug or quoted path after `use`")]
    ExpectedUseTarget,

    #[error("expected alias name after `as`")]
    ExpectedAlias,

    #[error("unexpected token in `use` declaration")]
    UnexpectedTokenInUse,

    #[error("expected `:` after matcher name")]
    MissingColon,

    #[error("expected option name after `,`")]
    MissingOption,

    #[error("unclosed `(`")]
    UnclosedParen,

    #[error("unterminated double-quoted string")]
    UnclosedString,

    #[error("unsupported escape sequence in quoted string")]
    InvalidStringEscape,

    #[error("unterminated escape sequence in quoted string")]
    IncompleteStringEscape,

    #[error("expected matcher expression inside `(...)`")]
    MissingGroupExpr,

    #[error("missing matcher expression before `=>`")]
    MissingRuleExpr,

    #[error("missing right-hand expression after `{op}`")]
    MissingRightOperand { op: BinaryOp },

    #[error("unexpected leading `{op}` without a left-hand expression")]
    UnexpectedLeadingOperator { op: BinaryOp },

    #[error("missing expression after `!`")]
    MissingNotOperand,

    #[error("unexpected `)`")]
    UnexpectedClosingParen,

    #[error("unexpected {found} before `=>`")]
    UnexpectedTokenBeforeArrow { found: TokenKind },

    #[error("unexpected token after routing action")]
    UnexpectedTokenAfterAction,

    #[error("missing routing action after `=>`")]
    MissingAction,

    #[error("missing `=>` and routing action")]
    MissingArrow,

    #[error("{}", format_unexpected(*.found, expected))]
    Unexpected {
        found: Option<TokenKind>,
        expected: Vec<String>,
    },
}

fn format_unexpected(found: Option<TokenKind>, expected: &[String]) -> String {
    let found_text = match found {
        Some(tok) => tok.to_string(),
        None => "end of rule".to_owned(),
    };

    if expected.is_empty() {
        format!("unexpected {found_text}")
    } else {
        format!("expected {}, found {found_text}", expected.join(" or "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyntaxDiagnosticKind {
    #[error("{0}")]
    Lexical(#[from] LexError),

    #[error("{0}")]
    Syntax(#[from] SyntaxError),

    #[error("{0}")]
    Limit(#[from] LexLimitError),
}

#[derive(Debug, Clone, PartialEq, Eq, Error, Builder)]
#[error("{}..{}: {kind}", .span.start, .span.end)]
pub struct SyntaxDiagnostic {
    pub span: Span,
    pub kind: SyntaxDiagnosticKind,
    pub secondary: Option<SecondaryNote>,
}

impl SyntaxDiagnostic {
    pub fn from_lex(span: Span, error: LexError) -> Self {
        Self {
            span,
            kind: SyntaxDiagnosticKind::Lexical(error),
            secondary: None,
        }
    }

    pub fn shift(mut self, offset: u32) -> Self {
        self.span = Span::new(self.span.start + offset, self.span.end + offset);

        if let Some(note) = &mut self.secondary {
            note.span = Span::new(note.span.start + offset, note.span.end + offset);
        }

        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("invalid routing rule syntax")]
    InvalidSyntax,

    #[error(transparent)]
    Limit(#[from] LexLimitError),
}

/// Diagnostic report wrapping a backend's structural syntax product.
#[derive(Debug, Clone, PartialEq, Eq, Getters)]
pub struct ParseReport<T> {
    #[getter(skip)]
    syntax: T,
    diagnostics: Vec<SyntaxDiagnostic>,
    diagnostic_limit: usize,
}

impl<T> ParseReport<T> {
    pub(crate) fn new(
        syntax: T,
        diagnostics: Vec<SyntaxDiagnostic>,
        diagnostic_limit: usize,
    ) -> Self {
        Self {
            syntax,
            diagnostics,
            diagnostic_limit,
        }
    }

    pub fn into_parts(self) -> (T, Vec<SyntaxDiagnostic>) {
        (self.syntax, self.diagnostics)
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> ParseReport<U> {
        ParseReport {
            syntax: f(self.syntax),
            diagnostics: self.diagnostics,
            diagnostic_limit: self.diagnostic_limit,
        }
    }
}

impl<T> Deref for ParseReport<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.syntax
    }
}
