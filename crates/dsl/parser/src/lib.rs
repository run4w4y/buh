//! Shared Chumsky grammar, static parse modes, and backend construction hooks
//! for the `buh` routing rule DSL.

mod backend;
mod diagnostic;
mod mode;
mod parse;

pub use backend::{
    Backend, Construction, DecodedPredicate, DecodedSetRef, DecodedUse, Discard, OptionSpan,
    PredicateSpans, SetRefSpans, TokenStorage, UseSpans,
};
pub use diagnostic::{
    BinaryOp, DEFAULT_MAX_DIAGNOSTICS, ParseError, ParseReport, SecondaryNote, SecondaryNoteKind,
    SyntaxDiagnostic, SyntaxDiagnosticKind, SyntaxError,
};
pub use dsl_lexer::Span;
pub use mode::{ParseMode, Parser, Recovering, Strict};
pub use parse::FrontendLimits;
