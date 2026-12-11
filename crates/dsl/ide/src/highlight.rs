//! Single-pass `O(tokens)` semantic highlighting derived directly from CST structure
//! and `domain` action enums.

use domain::RouteAction;
use dsl_cst::{Element, Kind, Node, Token};
use dsl_lexer::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticRole {
    Plain,
    Comment,
    MatcherKind,
    Value,
    Escape,
    Option,
    Operator,
    ActionProxy,
    ActionDirect,
    ActionReject,
    Punctuation,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticToken {
    pub span: Span,
    pub role: SemanticRole,
}

/// Walks a lossless CST root and returns contiguous semantic token spans covering
/// every byte of `source`.
pub fn highlight_node(source: &str, root: &Node) -> Vec<SemanticToken> {
    let mut out = Vec::new();
    walk_node(source, root, &mut out);

    out
}

fn walk_node(source: &str, node: &Node, out: &mut Vec<SemanticToken>) {
    match node.kind() {
        Kind::UseDecl => highlight_use_decl(node, out),
        Kind::SetRef => highlight_set_ref(node, out),
        Kind::Predicate => highlight_predicate(node, out),
        Kind::WildcardExpr => highlight_wildcard(node, out),
        Kind::QuotedString => highlight_quoted_string(node, out),
        Kind::Rule | Kind::ErrorNode => highlight_rule(source, node, out),
        _ => {
            for elem in node.children_with_tokens() {
                match elem {
                    Element::Node(child) => walk_node(source, child, out),
                    Element::Token(tok) => push_token(tok, default_role(tok.kind()), out),
                }
            }
        }
    }
}

fn highlight_use_decl(node: &Node, out: &mut Vec<SemanticToken>) {
    let mut atom_idx = 0usize;

    for elem in node.children_with_tokens() {
        match elem {
            Element::Node(child) => walk_node("", child, out),
            Element::Token(tok) => {
                let role = match tok.kind() {
                    Kind::Atom => {
                        atom_idx += 1;
                        match atom_idx {
                            1 => SemanticRole::MatcherKind, // `use`
                            2 => SemanticRole::Value,       // slug target
                            3 => SemanticRole::MatcherKind, // `as`
                            _ => SemanticRole::Option,      // alias
                        }
                    }
                    other => default_role(other),
                };
                push_token(tok, role, out);
            }
        }
    }
}

fn highlight_set_ref(node: &Node, out: &mut Vec<SemanticToken>) {
    let mut seen_comma = false;

    for elem in node.children_with_tokens() {
        let Element::Token(tok) = elem else {
            continue;
        };

        let role = match tok.kind() {
            Kind::At => SemanticRole::Punctuation,
            Kind::Atom if !seen_comma => SemanticRole::Value,
            Kind::Comma => {
                seen_comma = true;
                SemanticRole::Punctuation
            }
            Kind::Atom => SemanticRole::Option,
            other => default_role(other),
        };
        push_token(tok, role, out);
    }
}

fn highlight_predicate(node: &Node, out: &mut Vec<SemanticToken>) {
    let mut seen_kind = false;
    let mut seen_colon = false;
    let mut seen_comma = false;

    for elem in node.children_with_tokens() {
        match elem {
            Element::Node(child) if child.kind() == Kind::QuotedString => {
                highlight_quoted_string(child, out);
            }
            Element::Node(_) => {}
            Element::Token(tok) => {
                let role = match tok.kind() {
                    Kind::Whitespace | Kind::Newline => SemanticRole::Plain,
                    Kind::Comment => SemanticRole::Comment,
                    Kind::LexError => SemanticRole::Error,
                    Kind::Atom if !seen_kind => {
                        seen_kind = true;
                        SemanticRole::MatcherKind
                    }
                    Kind::Colon if !seen_colon => {
                        seen_colon = true;
                        SemanticRole::Punctuation
                    }
                    Kind::Comma if seen_colon && !seen_comma => {
                        seen_comma = true;
                        SemanticRole::Punctuation
                    }
                    Kind::Atom | Kind::Colon | Kind::Star if seen_colon && !seen_comma => {
                        SemanticRole::Value
                    }
                    Kind::Atom if seen_comma => SemanticRole::Option,
                    other => default_role(other),
                };

                push_token(tok, role, out);
            }
        }
    }
}

fn highlight_wildcard(node: &Node, out: &mut Vec<SemanticToken>) {
    for elem in node.children_with_tokens() {
        let Element::Token(tok) = elem else {
            continue;
        };

        let role = match tok.kind() {
            Kind::Star => SemanticRole::MatcherKind,
            other => default_role(other),
        };

        push_token(tok, role, out);
    }
}

fn highlight_quoted_string(node: &Node, out: &mut Vec<SemanticToken>) {
    for elem in node.children_with_tokens() {
        let Element::Token(tok) = elem else {
            continue;
        };

        let role = match tok.kind() {
            Kind::QuoteOpen | Kind::QuoteClose | Kind::StringText => SemanticRole::Value,
            Kind::StringEscape => SemanticRole::Escape,
            Kind::StringInvalidEscape | Kind::StringIncompleteEscape | Kind::LexError => {
                SemanticRole::Error
            }
            other => default_role(other),
        };

        push_token(tok, role, out);
    }
}

fn highlight_rule(source: &str, node: &Node, out: &mut Vec<SemanticToken>) {
    let mut seen_arrow = false;
    let mut seen_action = false;

    for elem in node.children_with_tokens() {
        match elem {
            Element::Node(child) => walk_node(source, child, out),
            Element::Token(tok) => {
                let role = match tok.kind() {
                    Kind::Arrow => {
                        seen_arrow = true;
                        SemanticRole::Operator
                    }
                    Kind::Atom if seen_arrow && !seen_action => {
                        seen_action = true;
                        let span = token_span(tok);
                        let raw = &source[span.range()];

                        match raw.to_ascii_lowercase().parse::<RouteAction>() {
                            Ok(RouteAction::Proxy) => SemanticRole::ActionProxy,
                            Ok(RouteAction::Direct) => SemanticRole::ActionDirect,
                            Ok(RouteAction::Reject) => SemanticRole::ActionReject,
                            Err(_) => SemanticRole::Plain,
                        }
                    }
                    other => default_role(other),
                };

                push_token(tok, role, out);
            }
        }
    }
}

fn default_role(kind: Kind) -> SemanticRole {
    match kind {
        Kind::Comment => SemanticRole::Comment,
        Kind::Arrow | Kind::And | Kind::Or | Kind::Bang => SemanticRole::Operator,
        Kind::LParen | Kind::RParen | Kind::Colon | Kind::Comma => SemanticRole::Punctuation,
        Kind::QuoteOpen | Kind::QuoteClose | Kind::StringText => SemanticRole::Value,
        Kind::StringEscape => SemanticRole::Escape,
        Kind::StringInvalidEscape | Kind::StringIncompleteEscape | Kind::LexError => {
            SemanticRole::Error
        }
        _ => SemanticRole::Plain,
    }
}

fn push_token(tok: &Token, role: SemanticRole, out: &mut Vec<SemanticToken>) {
    let span = token_span(tok);

    if span.is_empty() {
        return;
    }

    if let Some(prev) = out.last_mut()
        && prev.role == role
        && prev.span.end == span.start
    {
        prev.span.end = span.end;
        return;
    }

    out.push(SemanticToken { span, role });
}

fn token_span(tok: &Token) -> Span {
    let range = tok.text_range();
    Span::new(range.start().into(), range.end().into())
}
