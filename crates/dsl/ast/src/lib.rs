//! Flat, source-borrowing syntax AST frontend for the `buh` routing rule DSL.
//!
//! Represents syntax only (unresolved matcher names, raw literal spans, and
//! explicit parenthesized groups). Domain lowering belongs in `dsl-lower`.

mod ast;
mod backend;

use std::borrow::Cow;

use dsl_parser::{Backend, FrontendLimits, ParseMode};

pub use ast::{Ast, ExprId, Kind, Node, PredicateId, RuleId, RuleNode, SetRefId, UseId};

/// Reusable AST parser backend selector.
#[derive(Debug, Clone, Copy, Default)]
pub struct AstBackend;

impl Backend for AstBackend {
    type Output<'src> = Ast<'src>;

    fn run<'src, M: ParseMode>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
        mode: &M,
    ) -> M::Output<Self::Output<'src>> {
        mode.run::<backend::Builder<'src>>(source, limits)
    }
}
