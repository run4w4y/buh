//! Typed borrowed views over `cstree` nodes.

use dsl_parser::{OptionSpan, PredicateSpans, SetRefSpans, Span, UseSpans};

use super::{Element, Kind, Node, Token, node_span, token_span};

#[derive(Debug, Clone, Copy)]
pub struct DocumentNode<'a>(&'a Node);

impl<'a> DocumentNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::Document).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn items(self) -> impl Iterator<Item = ItemNode<'a>> + 'a {
        self.0.children().filter_map(ItemNode::cast)
    }

    pub fn rules(self) -> impl Iterator<Item = RuleNode<'a>> + 'a {
        self.items().filter_map(ItemNode::rule)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ItemNode<'a>(&'a Node);

impl<'a> ItemNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::Item).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn span(self) -> Span {
        node_span(self.0)
    }

    pub fn rule(self) -> Option<RuleNode<'a>> {
        self.0.children().find_map(RuleNode::cast)
    }

    pub fn use_decl(self) -> Option<UseDeclNode<'a>> {
        self.0.children().find_map(UseDeclNode::cast)
    }

    pub fn expr_stmt(self) -> Option<ExprStmtNode<'a>> {
        self.0.children().find_map(ExprStmtNode::cast)
    }

    pub fn error(self) -> Option<&'a Node> {
        self.0
            .children()
            .find(|child| child.kind() == Kind::ErrorNode)
    }

    pub fn comment(self) -> Option<&'a Token> {
        self.0
            .children_with_tokens()
            .filter_map(Element::into_token)
            .find(|tok| tok.kind() == Kind::Comment)
    }

    pub fn comment_span(self) -> Option<Span> {
        self.comment().map(token_span)
    }

    /// Returns this item's exact source text with any trailing `\r\n` or `\n` stripped.
    pub fn text_without_newline(self, source: &str) -> &str {
        let raw = &source[self.span().range()];
        raw.strip_suffix('\n').map_or(raw, |without_lf| {
            without_lf.strip_suffix('\r').unwrap_or(without_lf)
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RuleNode<'a>(&'a Node);

impl<'a> RuleNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::Rule).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn span(self) -> Span {
        node_span(self.0)
    }

    pub fn expr(self) -> Option<ExprNode<'a>> {
        self.0.children().find_map(ExprNode::cast)
    }

    pub fn arrow(self) -> Option<&'a Token> {
        self.0
            .children_with_tokens()
            .filter_map(Element::into_token)
            .find(|tok| tok.kind() == Kind::Arrow)
    }

    pub fn action(self) -> Option<&'a Token> {
        self.0
            .children_with_tokens()
            .filter_map(Element::into_token)
            .filter(|tok| tok.kind() == Kind::Atom)
            .last()
    }

    pub fn action_span(self) -> Option<Span> {
        self.action().map(token_span)
    }

    /// Collects spans of any comments embedded inside a multi-line rule body.
    pub fn internal_comment_spans(self) -> Vec<Span> {
        let mut out = Vec::new();
        collect_comment_spans(self.0, &mut out);
        out
    }
}

fn collect_comment_spans(node: &Node, out: &mut Vec<Span>) {
    for elem in node.children_with_tokens() {
        match elem {
            Element::Node(child) => collect_comment_spans(child, out),
            Element::Token(tok) if tok.kind() == Kind::Comment => out.push(token_span(tok)),
            Element::Token(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ExprNode<'a>(&'a Node);

impl<'a> ExprNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        node.kind().is_expression().then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn kind(self) -> Kind {
        self.0.kind()
    }

    pub fn span(self) -> Span {
        node_span(self.0)
    }

    pub fn operands(self) -> impl Iterator<Item = Self> + 'a {
        self.0.children().filter_map(Self::cast)
    }

    pub fn predicate(self) -> Option<PredicateNode<'a>> {
        PredicateNode::cast(self.0)
    }

    pub fn set_ref(self) -> Option<SetRefNode<'a>> {
        SetRefNode::cast(self.0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UseDeclNode<'a>(&'a Node);

impl<'a> UseDeclNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::UseDecl).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn spans(self) -> Option<UseSpans> {
        let mut keyword = None;
        let mut target = None;
        let mut target_quoted = false;
        let mut as_keyword = None;
        let mut alias = None;

        for elem in self.0.children_with_tokens() {
            match elem {
                Element::Node(child) if child.kind() == Kind::QuotedString && target.is_none() => {
                    target = Some(node_span(child));
                    target_quoted = true;
                }
                Element::Token(token) if token.kind() == Kind::Atom => {
                    let sp = token_span(token);

                    if keyword.is_none() {
                        keyword = Some(sp);
                    } else if target.is_none() {
                        target = Some(sp);
                    } else if as_keyword.is_none() {
                        as_keyword = Some(sp);
                    } else if alias.is_none() {
                        alias = Some(sp);
                    }
                }
                _ => {}
            }
        }

        Some(UseSpans {
            keyword: keyword?,
            target: target?,
            target_quoted,
            as_keyword,
            alias,
            span: node_span(self.0),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ExprStmtNode<'a>(&'a Node);

impl<'a> ExprStmtNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::ExprStmt).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn span(self) -> Span {
        node_span(self.0)
    }

    pub fn expr(self) -> Option<ExprNode<'a>> {
        self.0.children().find_map(ExprNode::cast)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SetRefNode<'a>(&'a Node);

impl<'a> SetRefNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::SetRef).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn spans(self) -> Option<SetRefSpans> {
        let mut at = None;
        let mut name = None;
        let mut options: Vec<OptionSpan> = Vec::new();

        for elem in self.0.children_with_tokens() {
            let Element::Token(token) = elem else {
                continue;
            };

            match token.kind() {
                Kind::At if at.is_none() => at = Some(token_span(token)),
                Kind::Atom if at.is_some() && name.is_none() => name = Some(token_span(token)),
                Kind::Comma if name.is_some() => {
                    options.push(OptionSpan {
                        comma: token_span(token),
                        option: None,
                    });
                }
                Kind::Atom => {
                    if let Some(last) = options.last_mut()
                        && last.option.is_none()
                    {
                        last.option = Some(token_span(token));
                    }
                }
                _ => {}
            }
        }

        Some(SetRefSpans {
            at: at?,
            name: name?,
            options,
            span: node_span(self.0),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PredicateNode<'a>(&'a Node);

impl<'a> PredicateNode<'a> {
    pub fn cast(node: &'a Node) -> Option<Self> {
        (node.kind() == Kind::Predicate).then_some(Self(node))
    }

    pub fn syntax(self) -> &'a Node {
        self.0
    }

    pub fn spans(self) -> Option<PredicateSpans> {
        let mut kind = None;
        let mut colon = None;
        let mut value_start = None;
        let mut value_end = None;
        let mut value_quoted = false;
        let mut options: Vec<OptionSpan> = Vec::new();

        for elem in self.0.children_with_tokens() {
            match elem {
                Element::Node(child)
                    if child.kind() == Kind::QuotedString
                        && colon.is_some()
                        && options.is_empty() =>
                {
                    let sp = node_span(child);
                    value_start = Some(sp.start);
                    value_end = Some(sp.end);
                    value_quoted = true;
                }
                Element::Token(token) => match token.kind() {
                    Kind::Atom if kind.is_none() => kind = Some(token_span(token)),
                    Kind::Colon if colon.is_none() => colon = Some(token_span(token)),
                    Kind::Atom | Kind::Colon | Kind::Star
                        if colon.is_some() && options.is_empty() =>
                    {
                        let sp = token_span(token);
                        value_start.get_or_insert(sp.start);
                        value_end = Some(sp.end);
                    }
                    Kind::Comma if colon.is_some() => {
                        options.push(OptionSpan {
                            comma: token_span(token),
                            option: None,
                        });
                    }
                    Kind::Atom => {
                        if let Some(last) = options.last_mut()
                            && last.option.is_none()
                        {
                            last.option = Some(token_span(token));
                        }
                    }
                    _ => {}
                },
                Element::Node(_) => {}
            }
        }

        let colon_span = colon?;
        let value = match (value_start, value_end) {
            (Some(s), Some(e)) => Span::new(s, e),
            _ => Span::new(colon_span.end, colon_span.end),
        };

        Some(PredicateSpans {
            kind: kind?,
            colon: colon_span,
            value,
            value_quoted,
            options,
            span: node_span(self.0),
        })
    }
}
