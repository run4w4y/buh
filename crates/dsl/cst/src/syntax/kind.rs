use cstree::{RawSyntaxKind, Syntax};
use dsl_lexer::TokenKind;
use strum::{EnumMessage, FromRepr};

/// Concrete syntax node and token kinds for the `buh` routing rule DSL.
///
/// Uses `strum::FromRepr` instead of `cstree`'s derive macro to remain
/// compatible with `#[forbid(unsafe_code)]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, FromRepr, EnumMessage)]
#[repr(u32)]
pub enum Kind {
    // Composite nodes
    Document,
    Item,
    UseDecl,
    ExprStmt,
    Rule,
    Predicate,
    SetRef,
    WildcardExpr,
    QuotedString,
    NotExpr,
    AndExpr,
    OrExpr,
    GroupExpr,
    ErrorNode,
    Unexpected,

    // Leaf tokens
    Newline,
    Whitespace,
    Comment,
    #[strum(message = "=>")]
    Arrow,
    #[strum(message = "&&")]
    And,
    #[strum(message = "||")]
    Or,
    #[strum(message = "!")]
    Bang,
    #[strum(message = "(")]
    LParen,
    #[strum(message = ")")]
    RParen,
    #[strum(message = ":")]
    Colon,
    #[strum(message = ",")]
    Comma,
    #[strum(message = "*")]
    Star,
    #[strum(message = "@")]
    At,
    #[strum(message = "\"")]
    QuoteOpen,
    StringText,
    StringEscape,
    StringInvalidEscape,
    #[strum(message = "\\")]
    StringIncompleteEscape,
    #[strum(message = "\"")]
    QuoteClose,
    Atom,
    LexError,
}

impl Kind {
    pub const fn from_token(kind: TokenKind) -> Self {
        match kind {
            TokenKind::Newline => Self::Newline,
            TokenKind::Whitespace => Self::Whitespace,
            TokenKind::Comment => Self::Comment,
            TokenKind::Arrow => Self::Arrow,
            TokenKind::And => Self::And,
            TokenKind::Or => Self::Or,
            TokenKind::Bang => Self::Bang,
            TokenKind::LParen => Self::LParen,
            TokenKind::RParen => Self::RParen,
            TokenKind::Colon => Self::Colon,
            TokenKind::Comma => Self::Comma,
            TokenKind::Star => Self::Star,
            TokenKind::At => Self::At,
            TokenKind::QuoteOpen => Self::QuoteOpen,
            TokenKind::StringText => Self::StringText,
            TokenKind::StringEscape => Self::StringEscape,
            TokenKind::StringInvalidEscape => Self::StringInvalidEscape,
            TokenKind::StringIncompleteEscape => Self::StringIncompleteEscape,
            TokenKind::QuoteClose => Self::QuoteClose,
            TokenKind::Atom => Self::Atom,
            TokenKind::Error => Self::LexError,
        }
    }

    pub const fn is_expression(self) -> bool {
        matches!(
            self,
            Self::Predicate
                | Self::SetRef
                | Self::WildcardExpr
                | Self::NotExpr
                | Self::AndExpr
                | Self::OrExpr
                | Self::GroupExpr
        )
    }
}

impl Syntax for Kind {
    fn from_raw(raw: RawSyntaxKind) -> Self {
        Self::from_repr(raw.0).unwrap_or_else(|| unreachable!("unknown syntax kind: {}", raw.0))
    }

    fn into_raw(self) -> RawSyntaxKind {
        RawSyntaxKind(self as u32)
    }

    fn static_text(self) -> Option<&'static str> {
        self.get_message()
    }
}
