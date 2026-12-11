//! Lossless `cstree` Concrete Syntax Tree frontend, item-granularity incremental
//! CST session, and typed CST views.

mod events;
mod incremental;
mod sink;
pub mod syntax;

#[cfg(test)]
mod test;

use std::borrow::Cow;

use dsl_parser::{Backend, FrontendLimits, ParseMode};

pub use dsl_parser::OptionSpan;
pub use incremental::IncrementalCst;
pub use syntax::{Cst, Element, Kind, Node, ResolvedNode, Syntax, Token, WalkEvent, ast};

/// Reusable CST parser backend selector.
#[derive(Debug, Clone, Copy, Default)]
pub struct CstBackend;

impl Backend for CstBackend {
    type Output<'src> = Cst<'src>;

    fn run<'src, M: ParseMode>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
        mode: &M,
    ) -> M::Output<Self::Output<'src>> {
        mode.run::<events::Events<'src>>(source, limits)
    }
}
