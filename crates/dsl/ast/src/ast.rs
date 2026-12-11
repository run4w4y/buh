use std::borrow::Cow;

use derive_getters::Getters;
use dsl_parser::{PredicateSpans, SetRefSpans, Span, UseSpans};

/// Compact syntax expression index local to the owning [`Ast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExprId(pub(crate) u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PredicateId(pub(crate) u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SetRefId(pub(crate) u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UseId(pub(crate) u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuleId(pub(crate) u32);

/// Pure syntax node kind: unresolved names, raw spans, explicit groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Predicate(PredicateId),
    SetRef(SetRefId),
    Wildcard,
    Not(ExprId),
    And(ExprId, ExprId),
    Or(ExprId, ExprId),
    Group(ExprId),
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub kind: Kind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleNode {
    Use(UseId),
    Expr {
        expr: ExprId,
        span: Span,
    },
    Rule {
        expr: ExprId,
        arrow: Span,
        action: Span,
        span: Span,
    },
    Error(Span),
}

/// Flat, arena-allocated, source-borrowing syntax AST.
#[derive(Debug, Clone, PartialEq, Eq, Getters)]
pub struct Ast<'src> {
    pub(crate) source: Cow<'src, str>,
    pub(crate) nodes: Vec<Node>,
    #[getter(skip)]
    pub(crate) predicates: Vec<PredicateSpans>,
    #[getter(skip)]
    pub(crate) set_refs: Vec<SetRefSpans>,
    #[getter(skip)]
    pub(crate) uses: Vec<UseSpans>,
    pub(crate) rules: Vec<RuleNode>,
    #[getter(rename = "is_valid")]
    pub(crate) valid: bool,
}

impl Ast<'_> {
    pub fn node(&self, id: ExprId) -> Option<&Node> {
        self.nodes.get(id.0 as usize)
    }

    pub fn predicate(&self, id: PredicateId) -> Option<&PredicateSpans> {
        self.predicates.get(id.0 as usize)
    }

    pub fn set_ref(&self, id: SetRefId) -> Option<&SetRefSpans> {
        self.set_refs.get(id.0 as usize)
    }

    pub fn use_decl(&self, id: UseId) -> Option<&UseSpans> {
        self.uses.get(id.0 as usize)
    }

    pub fn text(&self, span: Span) -> &str {
        &self.source[span.range()]
    }

    pub fn into_owned(self) -> Ast<'static> {
        Ast {
            source: Cow::Owned(self.source.into_owned()),
            nodes: self.nodes,
            predicates: self.predicates,
            set_refs: self.set_refs,
            uses: self.uses,
            rules: self.rules,
            valid: self.valid,
        }
    }
}

const _: () = {
    assert!(size_of::<ExprId>() == 4);
    assert!(size_of::<PredicateId>() == 4);
    assert!(size_of::<SetRefId>() == 4);
    assert!(size_of::<UseId>() == 4);
    assert!(size_of::<RuleId>() == 4);
    assert!(size_of::<Node>() <= 28);
};
