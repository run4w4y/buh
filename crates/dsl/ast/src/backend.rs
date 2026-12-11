use std::borrow::Cow;

use dsl_parser::{Construction, Discard, PredicateSpans, SetRefSpans, Span, UseSpans};

use crate::{Ast, ExprId, Kind, Node, PredicateId, RuleNode, SetRefId, UseId};

#[derive(Debug)]
pub(crate) struct Builder<'src>(Ast<'src>);

impl Builder<'_> {
    fn push(&mut self, kind: Kind, span: Span) -> ExprId {
        let raw = u32::try_from(self.0.nodes.len())
            .unwrap_or_else(|_| unreachable!("AST nodes fit admitted token count"));
        self.0.nodes.push(Node { kind, span });
        ExprId(raw)
    }
}

impl<'src> Construction<'src> for Builder<'src> {
    type Expr = ExprId;
    type Mark = ();
    type Checkpoint = (u32, u32, u32, u32, u32);
    type Tokens = Discard;
    type Output = Ast<'src>;

    fn new(source: Cow<'src, str>) -> Self {
        Self(Ast {
            source,
            nodes: Vec::new(),
            predicates: Vec::new(),
            set_refs: Vec::new(),
            uses: Vec::new(),
            rules: Vec::new(),
            valid: false,
        })
    }

    fn source(&self) -> &str {
        &self.0.source
    }

    fn rejected(source: Cow<'src, str>) -> Self::Output {
        Self::new(source).0
    }

    fn finish(mut self, _: Discard, valid: bool) -> Self::Output {
        self.0.valid = valid;
        self.0
    }

    fn checkpoint(&self) -> Self::Checkpoint {
        (
            self.0.nodes.len() as u32,
            self.0.predicates.len() as u32,
            self.0.set_refs.len() as u32,
            self.0.uses.len() as u32,
            self.0.rules.len() as u32,
        )
    }

    fn rewind(&mut self, &(nodes, predicates, set_refs, uses, rules): &Self::Checkpoint) {
        self.0.nodes.truncate(nodes as usize);
        self.0.predicates.truncate(predicates as usize);
        self.0.set_refs.truncate(set_refs as usize);
        self.0.uses.truncate(uses as usize);
        self.0.rules.truncate(rules as usize);
    }

    fn start(&mut self, _: Span) {}

    fn quoted_string(&mut self, (): (), _: Span) {}

    fn predicate(&mut self, (): (), node: PredicateSpans) -> ExprId {
        let id = PredicateId(self.0.predicates.len() as u32);
        let span = node.span;
        self.0.predicates.push(node);

        self.push(Kind::Predicate(id), span)
    }

    fn set_ref(&mut self, (): (), node: SetRefSpans) -> ExprId {
        let id = SetRefId(self.0.set_refs.len() as u32);
        let span = node.span;
        self.0.set_refs.push(node);

        self.push(Kind::SetRef(id), span)
    }

    fn wildcard(&mut self, (): (), span: Span) -> ExprId {
        self.push(Kind::Wildcard, span)
    }

    fn not(&mut self, (): (), child: ExprId, span: Span) -> ExprId {
        self.push(Kind::Not(child), span)
    }

    fn binary(&mut self, left: ExprId, right: ExprId, span: Span, is_and: bool) -> ExprId {
        let kind = if is_and {
            Kind::And(left, right)
        } else {
            Kind::Or(left, right)
        };

        self.push(kind, span)
    }

    fn group(&mut self, (): (), child: ExprId, span: Span) -> ExprId {
        self.push(Kind::Group(child), span)
    }

    fn error_expr(&mut self, (): (), span: Span) -> ExprId {
        self.push(Kind::Error, span)
    }

    fn use_decl(&mut self, (): (), node: UseSpans) {
        let id = UseId(self.0.uses.len() as u32);
        self.0.uses.push(node);
        self.0.rules.push(RuleNode::Use(id));
    }

    fn expr_statement(&mut self, (): (), expr: ExprId, span: Span) {
        self.0.rules.push(RuleNode::Expr { expr, span });
    }

    fn rule(&mut self, (): (), expr: ExprId, arrow: Span, action: Span, span: Span) {
        self.0.rules.push(RuleNode::Rule {
            expr,
            arrow,
            action,
            span,
        });
    }

    fn error_statement(&mut self, (): (), span: Span) {
        self.0.rules.push(RuleNode::Error(span));
    }
}
