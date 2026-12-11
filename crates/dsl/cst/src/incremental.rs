//! Item-granularity incremental CST session backed by `cstree`'s `NodeCache`
//! and cheap `Arc`-shared `Kind::Item` `GreenNode`s.

use std::borrow::Cow;
use std::iter;

use cstree::{Syntax as _, build::NodeCache, green::GreenNode};
use derive_getters::Getters;
use dsl_lexer::{LexLimitError, split_item_ranges};
use dsl_parser::{
    Backend, FrontendLimits, ParseMode, Parser, SyntaxDiagnostic, SyntaxDiagnosticKind,
};

use crate::{
    events::{ItemCapture, ItemEvents},
    sink,
    syntax::{Kind, Node, ast},
};

struct ItemBackend;

impl Backend for ItemBackend {
    type Output<'src> = ItemCapture;

    fn run<'src, M: ParseMode>(
        &self,
        source: Cow<'src, str>,
        limits: FrontendLimits,
        mode: &M,
    ) -> M::Output<Self::Output<'src>> {
        mode.run::<ItemEvents<'src>>(source, limits)
    }
}

#[derive(Debug, Clone)]
struct ItemEntry {
    text: String,
    green: GreenNode,
    diagnostics: Vec<SyntaxDiagnostic>,
    valid: bool,
}

/// Incremental lossless CST session that re-lexes and re-parses only modified
/// top-level items (single- or multi-line rules, comments, or blank lines),
/// reusing untouched `Kind::Item` `GreenNode`s and the shared `cstree::NodeCache`.
#[derive(Debug, Getters)]
pub struct IncrementalCst {
    source: String,
    #[getter(skip)]
    items: Vec<ItemEntry>,
    #[getter(skip)]
    green: GreenNode,
    root: Node,
    #[getter(skip)]
    cache: NodeCache<'static>,
    diagnostics: Vec<SyntaxDiagnostic>,
    /// Number of top-level items re-lexed and re-parsed during the most recent `update`.
    last_reparsed_items: usize,
}

impl IncrementalCst {
    pub fn new(source: &str) -> Self {
        let green = GreenNode::new(Kind::Document.into_raw(), iter::empty());
        let root = Node::new_root(green.clone());
        let mut session = Self {
            source: String::new(),
            items: Vec::new(),
            green,
            root,
            cache: NodeCache::new(),
            diagnostics: Vec::new(),
            last_reparsed_items: 0,
        };
        session.update(source);
        session
    }

    /// Incrementally updates the CST to `new_source`, re-parsing only the changed item range.
    pub fn update(&mut self, new_source: &str) {
        if new_source == self.source && (!self.items.is_empty() || new_source.is_empty()) {
            self.last_reparsed_items = 0;
            return;
        }

        if u32::try_from(new_source.len()).is_err() {
            self.source = new_source.to_owned();
            self.items.clear();
            self.green = GreenNode::new(Kind::Document.into_raw(), iter::empty());
            self.root = Node::new_root(self.green.clone());
            self.diagnostics = vec![SyntaxDiagnostic {
                span: dsl_parser::Span::new(0, 0),
                kind: SyntaxDiagnosticKind::Limit(LexLimitError::SourceTooLarge {
                    limit: u32::MAX as usize,
                    length: new_source.len(),
                }),
                secondary: None,
            }];
            self.last_reparsed_items = 0;
            return;
        }

        let new_ranges = split_item_ranges(new_source);
        let new_slices: Vec<&str> = new_ranges
            .iter()
            .map(|sp| &new_source[sp.range()])
            .collect();
        let old_len = self.items.len();
        let new_len = new_slices.len();

        let mut prefix = 0;
        while prefix < old_len && prefix < new_len && self.items[prefix].text == new_slices[prefix]
        {
            prefix += 1;
        }

        let mut suffix = 0;
        while prefix + suffix < old_len
            && prefix + suffix < new_len
            && self.items[old_len - 1 - suffix].text == new_slices[new_len - 1 - suffix]
        {
            suffix += 1;
        }

        let dirty = &new_slices[prefix..new_len - suffix];
        self.last_reparsed_items = dirty.len();

        let mut rebuilt = Vec::with_capacity(dirty.len());
        let parser = Parser::new(ItemBackend).recovering();

        for &item_text in dirty {
            let report = parser.parse(item_text);
            let (capture, diagnostics) = report.into_parts();
            let green =
                sink::build_item(&mut self.cache, item_text, &capture.tokens, &capture.events);
            rebuilt.push(ItemEntry {
                text: item_text.to_owned(),
                green,
                diagnostics,
                valid: capture.valid,
            });
        }

        self.items.splice(prefix..old_len - suffix, rebuilt);

        let children = self.items.iter().map(|entry| entry.green.clone().into());
        self.green = GreenNode::new(Kind::Document.into_raw(), children);
        self.root = Node::new_root(self.green.clone());

        self.diagnostics.clear();
        let mut offset = 0u32;

        for entry in &self.items {
            for diag in &entry.diagnostics {
                self.diagnostics.push(diag.clone().shift(offset));
            }
            offset += entry.text.len() as u32;
        }

        self.source = new_source.to_owned();
    }

    pub fn document(&self) -> Option<ast::DocumentNode<'_>> {
        ast::DocumentNode::cast(&self.root)
    }

    pub fn is_valid(&self) -> bool {
        self.diagnostics.is_empty() && self.items.iter().all(|item| item.valid)
    }

    /// Reconstructs exact source text from the green tree via the shared `cstree` interner.
    pub fn resolve_text(&self) -> String {
        self.root.resolve_text(self.cache.interner()).to_string()
    }
}
