//! Replay construction events into `cstree` using its built-in `NodeCache`
//! and `TokenInterner`, structuring every document as `Document -> Item*`.

use std::borrow::Cow;

use cstree::{
    Syntax as _,
    build::{Checkpoint, GreenNodeBuilder, NodeCache},
    green::GreenNode,
    interning::TokenInterner,
};
use dsl_lexer::{Token, split_item_ranges_from_tokens};

use crate::{
    events::Event,
    syntax::{Kind, Node, Syntax},
};

type Builder<'cache> = GreenNodeBuilder<'cache, 'static, Kind, TokenInterner>;

/// Builds a full lossless `Document` CST wrapped in `Kind::Item` children.
pub(crate) fn build<'src>(
    source: Cow<'src, str>,
    tokens: &[Token],
    events: &[Event],
) -> Syntax<'src> {
    let mut cache = NodeCache::new();
    let item_ranges = split_item_ranges_from_tokens(&source, tokens);
    let mut item_nodes = Vec::with_capacity(item_ranges.len());
    let mut token_idx = 0usize;
    let mut event_idx = 0usize;
    let mut marker_base = 0usize;

    for item_span in item_ranges {
        let item_tok_start = token_idx;

        while tokens
            .get(token_idx)
            .is_some_and(|tok| tok.span.end <= item_span.end)
        {
            token_idx += 1;
        }

        let item_tokens = &tokens[item_tok_start..token_idx];
        let ev_start = event_idx;
        let mut item_markers = 0usize;

        while let Some(ev) = events.get(event_idx) {
            let in_item = match *ev {
                Event::Mark { at } => at < item_span.end,
                Event::Wrap { end, .. } => end <= item_span.end,
            };

            if !in_item {
                break;
            }

            if matches!(ev, Event::Mark { .. }) {
                item_markers += 1;
            }

            event_idx += 1;
        }

        let item_green = build_item_slice(
            &mut cache,
            &source,
            item_tokens,
            &events[ev_start..event_idx],
            marker_base,
        );
        item_nodes.push(item_green);
        marker_base += item_markers;
    }

    let doc_green = GreenNode::new(
        Kind::Document.into_raw(),
        item_nodes.into_iter().map(Into::into),
    );
    let interner = cache
        .into_interner()
        .unwrap_or_else(|| unreachable!("owned NodeCache always yields its TokenInterner"));
    let root = Node::new_root_with_resolver(doc_green, interner);

    Syntax::new(root, source)
}

/// Builds a single `Kind::Item` `GreenNode` into an existing `NodeCache`.
pub(crate) fn build_item(
    cache: &mut NodeCache<'static>,
    source: &str,
    tokens: &[Token],
    events: &[Event],
) -> GreenNode {
    build_item_slice(cache, source, tokens, events, 0)
}

fn build_item_slice(
    cache: &mut NodeCache<'static>,
    source: &str,
    tokens: &[Token],
    events: &[Event],
    marker_base: usize,
) -> GreenNode {
    let mut builder = GreenNodeBuilder::with_cache(cache);
    builder.start_node(Kind::Item);

    let mut markers: Vec<Checkpoint> = Vec::new();
    let mut cursor = 0usize;

    for &event in events {
        match event {
            Event::Mark { at } => {
                emit_to(source, tokens, &mut cursor, at, &mut builder);
                markers.push(builder.checkpoint());
            }
            Event::Wrap { start, end, kind } => {
                emit_to(source, tokens, &mut cursor, end, &mut builder);
                builder.start_node_at(markers[start.0 - marker_base], kind);
                builder.finish_node();
            }
        }
    }

    while cursor < tokens.len() {
        emit(source, &tokens[cursor], &mut builder);
        cursor += 1;
    }

    builder.finish_node();
    let (green, _) = builder.finish();

    green
}

fn emit_to(
    source: &str,
    tokens: &[Token],
    cursor: &mut usize,
    end: u32,
    builder: &mut Builder<'_>,
) {
    while tokens
        .get(*cursor)
        .is_some_and(|token| token.span.end <= end)
    {
        emit(source, &tokens[*cursor], builder);
        *cursor += 1;
    }
}

fn emit(source: &str, token: &Token, builder: &mut Builder<'_>) {
    let kind = Kind::from_token(token.kind);

    if kind.static_text().is_some() {
        builder.static_token(kind);
    } else {
        builder.token(kind, &source[token.span.range()]);
    }
}
