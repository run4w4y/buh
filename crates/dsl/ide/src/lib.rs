//! Embeddable, synchronous, WASM-compatible language intelligence for the `buh`
//! routing rule DSL.
//!
//! Single owner of human-facing diagnostic messages/hints, typo suggestions,
//! quick fixes, contextual warnings (`UnknownRuleSet`), semantic highlighting,
//! hover documentation, completions, and UTF-8/UTF-16 line indexing.

mod analysis;
mod completion;
mod highlight;
mod hints;
mod hover;
mod line_index;

#[cfg(test)]
mod test;

pub use analysis::{
    Analysis, CodeAnalysis, Diagnostic, DiagnosticSeverity, DocumentKind, IdeContext, SourceNote,
    analyze_code, analyze_cst, analyze_incremental,
};
pub use completion::{CompletionItem, CompletionKind, completions};
pub use dsl_cst::IncrementalCst;
pub use dsl_fmt::format_cst;
pub use dsl_lexer::Span;
pub use highlight::{SemanticRole, SemanticToken, highlight_node};
pub use hints::{QuickFix, TextEdit, leaf_error_help, rule_set_help};
pub use hover::{HoverInfo, hover};
pub use line_index::LineIndex;
