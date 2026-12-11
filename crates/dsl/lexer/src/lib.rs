//! Lossless modal lexer, compact byte spans, and literal codec for the
//! `buh` routing rule DSL.
//!
//! Every byte of the input is accounted for in the output token stream,
//! including whitespace, newlines, comments, and unrecognized text.

mod items;

#[cfg(test)]
mod test;

pub use items::{
    ItemTracker, LineDecision, LineSummary, split_item_ranges, split_item_ranges_from_tokens,
};

use std::borrow::Cow;
use std::ops::Range;

use logos::Logos;
use strum::{Display, FromRepr};
use thiserror::Error;

pub const DEFAULT_MAX_TOKENS: usize = 1_000_000;

/// Compact half-open UTF-8 byte range admitted to 32 bits by the scanner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub const fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(self) -> bool {
        self.start >= self.end
    }

    pub const fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    pub const fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

impl From<Range<u32>> for Span {
    fn from(range: Range<u32>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
}

impl From<Span> for Range<u32> {
    fn from(span: Span) -> Self {
        span.start..span.end
    }
}

impl From<Span> for Range<usize> {
    fn from(span: Span) -> Self {
        span.range()
    }
}

const _: () = {
    assert!(size_of::<Span>() == 8);
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Error)]
pub enum LexError {
    #[default]
    #[error("unrecognized character")]
    UnknownCharacter,

    #[error("unexpected `&`")]
    SingleAmpersand,

    #[error("unexpected `|`")]
    SinglePipe,

    #[error("unexpected `->`")]
    ThinArrow,

    #[error("unexpected `=`")]
    StrayEquals,

    #[error("unexpected `>`")]
    StrayGreater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexLimits {
    pub max_tokens: usize,
}

impl Default for LexLimits {
    fn default() -> Self {
        Self {
            max_tokens: DEFAULT_MAX_TOKENS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LexLimitError {
    #[error("source length {length} exceeds compact span limit {limit}")]
    SourceTooLarge { limit: usize, length: usize },

    #[error("token limit {limit} exceeded")]
    TokenLimitExceeded { span: Span, limit: usize },
}

impl LexLimitError {
    pub const fn span(self) -> Span {
        match self {
            Self::SourceTooLarge { .. } => Span::new(0, 0),
            Self::TokenLimitExceeded { span, .. } => span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Logos, Display, FromRepr)]
#[logos(error = LexError)]
#[strum(serialize_all = "snake_case")]
pub enum TokenKind {
    #[regex(r"\r?\n")]
    Newline,

    #[regex(r"[ \t\r]+")]
    Whitespace,

    #[regex(r"#[^\r\n]*", allow_greedy = true)]
    Comment,

    #[token("=>")]
    #[strum(serialize = "`=>`")]
    Arrow,

    #[token("&&")]
    #[strum(serialize = "`&&`")]
    And,

    #[token("||")]
    #[strum(serialize = "`||`")]
    Or,

    #[token("!")]
    #[strum(serialize = "`!`")]
    Bang,

    #[token("(")]
    #[strum(serialize = "`(`")]
    LParen,

    #[token(")")]
    #[strum(serialize = "`)`")]
    RParen,

    #[token(":")]
    #[strum(serialize = "`:`")]
    Colon,

    #[token(",")]
    #[strum(serialize = "`,`")]
    Comma,

    #[token("*", priority = 3)]
    #[strum(serialize = "`*`")]
    Star,

    #[token("@", priority = 3)]
    #[strum(serialize = "`@`")]
    At,

    #[token("\"")]
    #[strum(serialize = "`\"`")]
    QuoteOpen,

    #[strum(serialize = "string text")]
    StringText,

    #[strum(serialize = "escape sequence")]
    StringEscape,

    #[strum(serialize = "invalid escape sequence")]
    StringInvalidEscape,

    #[strum(serialize = "incomplete escape sequence")]
    StringIncompleteEscape,

    #[strum(serialize = "`\"`")]
    QuoteClose,

    /// Unquoted identifier, domain, IPv4/CIDR fragment, port spec, or option name.
    #[regex(r#"[^ \t\r\n#(),;!&|=>:"@]+"#)]
    #[strum(serialize = "matcher or action")]
    Atom,

    /// Unrecognized byte sequence (e.g., stray `=`, `&`, `|`, `->`).
    #[token("&", callback = |_| { Err::<(), LexError>(LexError::SingleAmpersand) })]
    #[token("|", callback = |_| { Err::<(), LexError>(LexError::SinglePipe) })]
    #[token("->", callback = |_| { Err::<(), LexError>(LexError::ThinArrow) })]
    #[token("=", callback = |_| { Err::<(), LexError>(LexError::StrayEquals) })]
    #[token(">", callback = |_| { Err::<(), LexError>(LexError::StrayGreater) })]
    #[strum(serialize = "invalid token")]
    Error,
}

impl TokenKind {
    pub const fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Comment)
    }

    pub const fn is_whitespace_or_newline(self) -> bool {
        matches!(self, Self::Whitespace | Self::Newline)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexDiagnostic {
    pub span: Span,
    pub error: LexError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<LexDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Logos)]
enum StringToken {
    #[token("\"")]
    QuoteClose,

    #[regex(r"\r?\n")]
    Newline,

    #[regex(r#"\\[\\"nrt]"#, priority = 5)]
    Escape,

    #[regex(r#"\\[^\r\n]"#, priority = 3)]
    InvalidEscape,

    #[token("\\")]
    IncompleteEscape,

    #[regex(r#"[^"\\\r\n]+"#)]
    Text,
}

enum LexerMode<'src> {
    Normal(logos::Lexer<'src, TokenKind>),
    InString(logos::Lexer<'src, StringToken>),
}

/// Modal token iterator switching to [`StringToken`] after `"` until a closing
/// `"` or line break.
pub(crate) struct Scanner<'src> {
    mode: Option<LexerMode<'src>>,
}

impl<'src> Scanner<'src> {
    pub(crate) fn new(source: &'src str) -> Self {
        Self {
            mode: Some(LexerMode::Normal(TokenKind::lexer(source))),
        }
    }
}

impl Iterator for Scanner<'_> {
    type Item = (Token, Option<LexError>);

    fn next(&mut self) -> Option<Self::Item> {
        let mode = self.mode.take()?;

        match mode {
            LexerMode::Normal(mut lexer) => {
                let result = lexer.next()?;
                let range = lexer.span();
                let span = Span::new(range.start as u32, range.end as u32);

                let (kind, error) = match result {
                    Ok(kind) => (kind, None),
                    Err(err) => (TokenKind::Error, Some(err)),
                };

                self.mode = Some(if kind == TokenKind::QuoteOpen {
                    LexerMode::InString(lexer.morph())
                } else {
                    LexerMode::Normal(lexer)
                });

                Some((Token { kind, span }, error))
            }
            LexerMode::InString(mut lexer) => {
                let result = lexer.next()?;
                let range = lexer.span();
                let span = Span::new(range.start as u32, range.end as u32);

                let (kind, error, exit_string) = match result {
                    Ok(StringToken::QuoteClose) => (TokenKind::QuoteClose, None, true),
                    Ok(StringToken::Newline) => (TokenKind::Newline, None, true),
                    Ok(StringToken::Escape) => (TokenKind::StringEscape, None, false),
                    Ok(StringToken::InvalidEscape) => (TokenKind::StringInvalidEscape, None, false),
                    Ok(StringToken::IncompleteEscape) => {
                        (TokenKind::StringIncompleteEscape, None, false)
                    }
                    Ok(StringToken::Text) => (TokenKind::StringText, None, false),
                    Err(()) => (TokenKind::Error, Some(LexError::UnknownCharacter), false),
                };

                self.mode = Some(if exit_string {
                    LexerMode::Normal(lexer.morph())
                } else {
                    LexerMode::InString(lexer)
                });

                Some((Token { kind, span }, error))
            }
        }
    }
}

/// Scans `source` under `limits`, invoking `on_token` for every lossless token.
/// Adjacent `UnknownCharacter` errors are coalesced before delivery.
pub fn scan_with_limits(
    source: &str,
    limits: LexLimits,
    mut on_token: impl FnMut(Token, Option<LexError>),
) -> Result<(), LexLimitError> {
    if u32::try_from(source.len()).is_err() {
        return Err(LexLimitError::SourceTooLarge {
            limit: u32::MAX as usize,
            length: source.len(),
        });
    }

    let mut emitted = 0usize;
    let mut pending_unknown: Option<Span> = None;

    for (Token { kind, span }, error) in Scanner::new(source) {
        if error == Some(LexError::UnknownCharacter) {
            if let Some(prev) = &mut pending_unknown
                && prev.end == span.start
            {
                prev.end = span.end;
                continue;
            }

            if let Some(prev) = pending_unknown.replace(span) {
                emitted += 1;
                if emitted > limits.max_tokens {
                    return Err(LexLimitError::TokenLimitExceeded {
                        span: prev,
                        limit: limits.max_tokens,
                    });
                }

                on_token(
                    Token {
                        kind: TokenKind::Error,
                        span: prev,
                    },
                    Some(LexError::UnknownCharacter),
                );
            }

            continue;
        }

        if let Some(prev) = pending_unknown.take() {
            emitted += 1;
            if emitted > limits.max_tokens {
                return Err(LexLimitError::TokenLimitExceeded {
                    span: prev,
                    limit: limits.max_tokens,
                });
            }

            on_token(
                Token {
                    kind: TokenKind::Error,
                    span: prev,
                },
                Some(LexError::UnknownCharacter),
            );
        }

        emitted += 1;
        if emitted > limits.max_tokens {
            return Err(LexLimitError::TokenLimitExceeded {
                span,
                limit: limits.max_tokens,
            });
        }

        on_token(Token { kind, span }, error);
    }

    if let Some(prev) = pending_unknown.take() {
        emitted += 1;
        if emitted > limits.max_tokens {
            return Err(LexLimitError::TokenLimitExceeded {
                span: prev,
                limit: limits.max_tokens,
            });
        }

        on_token(
            Token {
                kind: TokenKind::Error,
                span: prev,
            },
            Some(LexError::UnknownCharacter),
        );
    }

    Ok(())
}

/// Lexes `source` into a contiguous, lossless token stream using default limits.
pub fn lex(source: &str) -> Result<LexOutput, LexLimitError> {
    lex_with_limits(source, LexLimits::default())
}

/// Lexes `source` into a contiguous, lossless token stream using explicit limits.
pub fn lex_with_limits(source: &str, limits: LexLimits) -> Result<LexOutput, LexLimitError> {
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();

    scan_with_limits(source, limits, |token, error| {
        if let Some(err) = error {
            diagnostics.push(LexDiagnostic {
                span: token.span,
                error: err,
            });
        }

        tokens.push(token);
    })?;

    Ok(LexOutput {
        tokens,
        diagnostics,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StringDecodeError {
    #[error("unterminated double-quoted string")]
    Unterminated,

    #[error("unterminated escape sequence in quoted string")]
    UnterminatedEscape,

    #[error("unsupported escape sequence `\\{0}` in quoted string")]
    UnsupportedEscape(char),
}

/// Decodes a double-quoted DSL literal, borrowing directly when no escapes occur.
pub fn decode_quoted_string(raw: &str) -> Result<Cow<'_, str>, StringDecodeError> {
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return Err(StringDecodeError::Unterminated);
    };

    if !inner.contains('\\') {
        return Ok(Cow::Borrowed(inner));
    }

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }

        let Some(escaped) = chars.next() else {
            return Err(StringDecodeError::UnterminatedEscape);
        };

        match escaped {
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            other => return Err(StringDecodeError::UnsupportedEscape(other)),
        }
    }

    Ok(Cow::Owned(out))
}

/// Encodes a raw string as an escaped double-quoted DSL string literal.
pub fn quote_string(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len() + 2);
    escaped.push('"');

    for ch in raw.chars() {
        match ch {
            '\\' => escaped.push_str(r"\\"),
            '"' => escaped.push_str(r#"\""#),
            '\n' => escaped.push_str(r"\n"),
            '\r' => escaped.push_str(r"\r"),
            '\t' => escaped.push_str(r"\t"),
            other => escaped.push(other),
        }
    }

    escaped.push('"');

    escaped
}

/// Formats a raw predicate value as unquoted text when safe, or as an escaped
/// double-quoted string otherwise.
pub fn format_value(raw: &str) -> String {
    let needs_quotes = raw.is_empty()
        || raw.chars().any(|ch| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '#' | '(' | ')' | ',' | ';' | '!' | '&' | '|' | '=' | '>' | '"' | '\\' | '@'
                )
        });

    if !needs_quotes {
        return raw.to_owned();
    }

    quote_string(raw)
}
