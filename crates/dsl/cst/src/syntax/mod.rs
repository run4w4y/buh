pub mod ast;
mod kind;

use std::borrow::Cow;
use std::ops::Range;

use cstree::syntax::SyntaxNode;
use derive_getters::Getters;
use dsl_parser::Span;

pub use cstree::syntax::ResolvedNode;
pub use cstree::traversal::WalkEvent;
pub use kind::Kind;

pub type Node = SyntaxNode<Kind>;
pub type Token = cstree::syntax::SyntaxToken<Kind>;
pub type Element<'a> = cstree::util::NodeOrToken<&'a Node, &'a Token>;

pub(crate) fn node_span(node: &Node) -> Span {
    let range: Range<u32> = node.text_range().into();
    Span::from(range)
}

pub(crate) fn token_span(token: &Token) -> Span {
    let range: Range<u32> = token.text_range().into();
    Span::from(range)
}

/// Owning lossless CST root backed by `cstree`'s built-in `ResolvedNode`.
#[derive(Debug, Clone, Getters)]
pub struct Syntax<'src> {
    #[getter(rename = "resolved_root")]
    root: ResolvedNode<Kind>,
    source: Cow<'src, str>,
}

impl<'src> Syntax<'src> {
    pub(crate) fn new(root: ResolvedNode<Kind>, source: Cow<'src, str>) -> Self {
        Self { root, source }
    }

    pub fn root(&self) -> &Node {
        self.root.syntax()
    }

    pub fn document(&self) -> Option<ast::DocumentNode<'_>> {
        ast::DocumentNode::cast(self.root())
    }

    /// Reconstructs the exact source text covered by this tree via `cstree`'s interner.
    pub fn resolve_text(&self) -> String {
        self.root.text().to_string()
    }

    pub fn into_owned(self) -> Syntax<'static> {
        Syntax {
            root: self.root,
            source: Cow::Owned(self.source.into_owned()),
        }
    }
}

/// CST parser output retaining syntax (unless rejected before lexing) and validity.
#[derive(Debug, Clone, Getters)]
pub struct Cst<'src> {
    #[getter(skip)]
    pub(crate) syntax: Result<Syntax<'src>, Cow<'src, str>>,
    #[getter(rename = "is_valid")]
    pub(crate) valid: bool,
}

impl<'src> Cst<'src> {
    pub fn syntax(&self) -> Option<&Syntax<'src>> {
        self.syntax.as_ref().ok()
    }

    pub fn root(&self) -> Option<&Node> {
        self.syntax().map(Syntax::root)
    }

    pub fn source(&self) -> &str {
        match &self.syntax {
            Ok(syntax) => syntax.source(),
            Err(source) => source,
        }
    }

    pub fn into_owned(self) -> Cst<'static> {
        Cst {
            syntax: match self.syntax {
                Ok(syntax) => Ok(syntax.into_owned()),
                Err(source) => Err(Cow::Owned(source.into_owned())),
            },
            valid: self.valid,
        }
    }
}
