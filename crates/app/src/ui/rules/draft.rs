//! Visual-mode rule editor draft model, CST conversion, targeted validation,
//! and `dsl-fmt` adapter.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::mem;

use domain::{
    BundleItem, ImportTarget, MatcherKind, MatcherOption, RouteAction, TransportProtocol, UseDecl,
};
use dsl_cst::Node as CstNode;
use dsl_cst::ast::DocumentNode;
use dsl_fmt::{
    Combinator as FmtCombinator, Expr as FmtExpr, ExprDoc as FmtExprDoc, FormatOptions,
    Item as FmtItem, Leaf as FmtLeaf, RuleDoc as FmtRuleDoc, UseDoc as FmtUseDoc,
    expr_from_matcher, format_items, format_rule_doc, items_from_cst,
};
use dsl_ide::{Analysis, DiagnosticSeverity, leaf_error_help};
#[cfg(test)]
use dsl_ide::{IdeContext, analyze_code};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct RuleId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct IncludeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum LedgerItemId {
    Rule(RuleId),
    Include(IncludeId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Combinator {
    All,
    Any,
}

impl Combinator {
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "ALL (AND)",
            Self::Any => "ANY (OR)",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::All => Self::Any,
            Self::Any => Self::All,
        }
    }

    const fn to_fmt(self) -> FmtCombinator {
        match self {
            Self::All => FmtCombinator::And,
            Self::Any => FmtCombinator::Or,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LeafData {
    pub kind: MatcherKind,
    pub value: String,
    pub options: BTreeSet<MatcherOption>,
}

impl LeafData {
    pub fn new(
        kind: MatcherKind,
        value: impl Into<String>,
        options: impl IntoIterator<Item = MatcherOption>,
    ) -> Self {
        let filtered = options
            .into_iter()
            .filter(|&opt| kind.supports_option(opt))
            .collect();

        Self {
            kind,
            value: value.into(),
            options: filtered,
        }
    }

    pub fn default_empty() -> Self {
        Self::new(MatcherKind::DomainSuffix, "", [])
    }

    pub fn toggle_option(&mut self, opt: MatcherOption) {
        if !self.kind.supports_option(opt) {
            return;
        }

        if !self.options.remove(&opt) {
            self.options.insert(opt);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ExprKind {
    Leaf(LeafData),
    Wildcard,
    Not(Box<ExprNode>),
    Group {
        combinator: Combinator,
        children: Vec<ExprNode>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExprNode {
    pub id: NodeId,
    pub kind: ExprKind,
}

impl ExprNode {
    fn find_mut(&mut self, target: NodeId) -> Option<&mut Self> {
        if self.id == target {
            return Some(self);
        }

        match &mut self.kind {
            ExprKind::Leaf(_) | ExprKind::Wildcard => None,
            ExprKind::Not(inner) => inner.find_mut(target),
            ExprKind::Group { children, .. } => {
                children.iter_mut().find_map(|child| child.find_mut(target))
            }
        }
    }

    /// Recognizes an `ANY` group of 2+ plain leaves sharing one `MatcherKind`
    /// without `no-resolve` options so it can render as a LogicFlow chip bar.
    pub fn same_kind_any_chips(&self) -> Option<(MatcherKind, Vec<(NodeId, String)>)> {
        let ExprKind::Group {
            combinator: Combinator::Any,
            children,
        } = &self.kind
        else {
            return None;
        };

        if children.len() < 2 {
            return None;
        }

        let first_kind = match &children[0].kind {
            ExprKind::Leaf(leaf)
                if leaf.options.is_empty() && leaf.kind != MatcherKind::Network =>
            {
                leaf.kind
            }
            _ => return None,
        };

        let mut chips = Vec::with_capacity(children.len());

        for child in children {
            match &child.kind {
                ExprKind::Leaf(leaf) if leaf.kind == first_kind && leaf.options.is_empty() => {
                    chips.push((child.id, leaf.value.clone()));
                }
                _ => return None,
            }
        }

        Some((first_kind, chips))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RuleEntry {
    pub id: RuleId,
    pub root: ExprNode,
    pub action: RouteAction,
    pub comment: Option<String>,
}

impl RuleEntry {
    pub fn format_preview(&self) -> String {
        format_rule_doc(&rule_to_fmt(self), FormatOptions::single_line())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct IncludeEntry {
    pub id: IncludeId,
    pub node_id: NodeId,
    pub name: String,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LedgerEntry {
    Rule(RuleEntry),
    Include(IncludeEntry),
}

impl LedgerEntry {
    pub const fn id(&self) -> LedgerItemId {
        match self {
            Self::Rule(entry) => LedgerItemId::Rule(entry.id),
            Self::Include(entry) => LedgerItemId::Include(entry.id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DraftItem {
    Use(UseDecl),
    Include(IncludeEntry),
    Rule(RuleEntry),
    Comment(String),
    BlankLine,
}

impl DraftItem {
    fn matches_ledger_id(&self, id: LedgerItemId) -> bool {
        match (self, id) {
            (Self::Rule(entry), LedgerItemId::Rule(target)) => entry.id == target,
            (Self::Include(entry), LedgerItemId::Include(target)) => entry.id == target,
            _ => false,
        }
    }

    const fn is_ledger_item(&self) -> bool {
        matches!(self, Self::Rule(_) | Self::Include(_))
    }
}

/// Visual-mode draft preserving comments, blank lines, `use` declarations,
/// `@bundle` includes, and strongly-typed structured rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct DraftDocument {
    items: Vec<DraftItem>,
    next_rule_id: u32,
    next_include_id: u32,
    next_node_id: u32,
}

impl DraftDocument {
    pub fn from_bundle_items(items: &[BundleItem]) -> Self {
        let mut doc = Self::default();

        for item in items {
            match item {
                BundleItem::Use(decl) => doc.items.push(DraftItem::Use(decl.clone())),
                BundleItem::Include { name } => {
                    doc.push_include(name.clone(), None);
                }
                BundleItem::Rule(rule) => {
                    if let Some(root) = doc.build_expr(expr_from_matcher(&rule.matcher), true) {
                        doc.push_rule(root, rule.action, None);
                    }
                }
            }
        }

        doc
    }

    /// Converts an error-free CST root into a typed visual draft, preserving
    /// comments, blank lines, `use`, and `@bundle` includes. Returns `None` if
    /// any item is not structurally valid.
    pub fn from_cst(source: &str, root: &CstNode) -> Option<Self> {
        let mut doc = Self::default();

        for item in items_from_cst(source, root) {
            match item {
                FmtItem::Use(decl) => {
                    let target = if decl.quoted {
                        ImportTarget::Path(decl.target.into_owned())
                    } else {
                        ImportTarget::Slug(decl.target.into_owned())
                    };
                    doc.items.push(DraftItem::Use(UseDecl {
                        target,
                        alias: decl.alias.map(Cow::into_owned),
                    }));
                }
                FmtItem::Expr(expr_doc) => match expr_doc.expr {
                    FmtExpr::SetRef { name, options } if options.is_empty() => {
                        doc.push_include(name.into_owned(), expr_doc.comment.map(Cow::into_owned));
                    }
                    _ => return None,
                },
                FmtItem::Rule(rule) => {
                    let action: RouteAction = rule.action.to_ascii_lowercase().parse().ok()?;
                    let root_expr = doc.build_expr(rule.expr, true)?;
                    doc.push_rule(root_expr, action, rule.comment.map(Cow::into_owned));
                }
                FmtItem::Comment(text) => doc.items.push(DraftItem::Comment(text.into_owned())),
                FmtItem::BlankLine => doc.items.push(DraftItem::BlankLine),
                FmtItem::Raw(_) => return None,
            }
        }

        Some(doc)
    }

    pub fn rule_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item, DraftItem::Rule(_)))
            .count()
    }

    pub fn has_include(&self, slug: &str) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, DraftItem::Include(entry) if entry.name == slug))
    }

    pub fn ledger_items(&self) -> Vec<LedgerEntry> {
        self.items
            .iter()
            .filter_map(|item| match item {
                DraftItem::Rule(entry) => Some(LedgerEntry::Rule(entry.clone())),
                DraftItem::Include(entry) => Some(LedgerEntry::Include(entry.clone())),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn rules(&self) -> impl Iterator<Item = &RuleEntry> {
        self.items.iter().filter_map(|item| match item {
            DraftItem::Rule(entry) => Some(entry),
            _ => None,
        })
    }

    pub fn to_code(&self) -> String {
        let items: Vec<FmtItem<'_>> = self
            .items
            .iter()
            .map(|item| match item {
                DraftItem::Use(decl) => {
                    let (target, is_path) = match &decl.target {
                        ImportTarget::Slug(s) => (Cow::Borrowed(s.as_str()), false),
                        ImportTarget::Path(p) => (Cow::Borrowed(p.as_str()), true),
                    };
                    FmtItem::Use(FmtUseDoc {
                        target,
                        quoted: is_path,
                        raw_target: false,
                        alias: decl.alias.as_deref().map(Cow::Borrowed),
                        comment: None,
                    })
                }
                DraftItem::Include(entry) => FmtItem::Expr(FmtExprDoc {
                    expr: FmtExpr::SetRef {
                        name: Cow::Borrowed(entry.name.as_str()),
                        options: Vec::new(),
                    },
                    comment: entry.comment.as_deref().map(Cow::Borrowed),
                }),
                DraftItem::Rule(entry) => FmtItem::Rule(rule_to_fmt(entry)),
                DraftItem::Comment(text) => FmtItem::Comment(Cow::Borrowed(text)),
                DraftItem::BlankLine => FmtItem::BlankLine,
            })
            .collect();

        format_items(&items, FormatOptions::default())
    }

    pub fn resolve_alias(&self, name: &str) -> Option<&ImportTarget> {
        self.items.iter().find_map(|item| match item {
            DraftItem::Use(decl) if decl.bound_name() == Some(name) => Some(&decl.target),
            _ => None,
        })
    }

    pub fn custom_uses(&self) -> Vec<UseDecl> {
        self.items
            .iter()
            .filter_map(|item| match item {
                DraftItem::Use(decl)
                    if decl.alias.is_some() || matches!(decl.target, ImportTarget::Path(_)) =>
                {
                    Some(decl.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// Validates the draft by delegating semantic and target-lowering analysis to `dsl-ide`
    /// while preserving exact per-leaf `NodeId` anchors for inline visual errors.
    #[cfg(test)]
    pub fn validate(&self, ctx: &IdeContext<'_>) -> (Vec<BundleItem>, BlockDiagnostics) {
        let code = self.to_code();
        let analyzed = analyze_code(&code, ctx);
        let diags = match analyzed.cst.root() {
            Some(root) => self.map_analysis_diagnostics(root, &analyzed.analysis),
            None => self.collect_leaf_diagnostics().0,
        };

        (analyzed.analysis.items, diags)
    }

    /// Maps `dsl-ide` [`Analysis`] diagnostics onto visual `NodeId`s, preserving exact per-leaf
    /// parse errors on unfinished visual inputs.
    pub fn map_analysis_diagnostics(
        &self,
        cst_root: &CstNode,
        analysis: &Analysis,
    ) -> BlockDiagnostics {
        let (mut diags, leaf_error_stmts) = self.collect_leaf_diagnostics();

        let stmt_anchors: Vec<(Option<NodeId>, Option<String>)> = self
            .items
            .iter()
            .filter_map(|item| match item {
                DraftItem::Use(decl) => Some((None, decl.bound_name().map(str::to_owned))),
                DraftItem::Include(entry) => Some((Some(entry.node_id), None)),
                DraftItem::Rule(entry) => Some((Some(entry.root.id), None)),
                DraftItem::Comment(_) | DraftItem::BlankLine => None,
            })
            .collect();

        let cst_spans: Vec<_> = DocumentNode::cast(cst_root)
            .into_iter()
            .flat_map(DocumentNode::items)
            .filter(|it| it.use_decl().is_some() || it.expr_stmt().is_some() || it.rule().is_some())
            .map(|it| it.span())
            .collect();

        let fallback_node = stmt_anchors.iter().find_map(|(node, _)| *node);

        for diag in &analysis.diagnostics {
            let stmt_idx = cst_spans
                .iter()
                .position(|span| diag.span.start >= span.start && diag.span.start < span.end);

            if diag.severity == DiagnosticSeverity::Error
                && stmt_idx.is_some_and(|idx| leaf_error_stmts.contains(&idx))
            {
                continue;
            }

            let target_node = stmt_idx
                .and_then(|idx| stmt_anchors.get(idx))
                .and_then(|(node, bound_name)| {
                    if let Some(id) = *node {
                        return Some(id);
                    }

                    bound_name
                        .as_deref()
                        .and_then(|name| self.first_node_referencing(name))
                })
                .or(fallback_node);

            let Some(node) = target_node else {
                continue;
            };

            diags.0.push(ValueDiagnostic {
                node,
                severity: diag.severity,
                message: diag.message.clone(),
                help: diag.help.clone(),
            });
        }

        diags
    }

    fn collect_leaf_diagnostics(&self) -> (BlockDiagnostics, HashSet<usize>) {
        let mut diags = Vec::new();
        let mut error_stmts = HashSet::new();
        let mut stmt_idx = 0usize;

        for item in &self.items {
            match item {
                DraftItem::Use(_) | DraftItem::Include(_) => {
                    stmt_idx += 1;
                }
                DraftItem::Rule(entry) => {
                    let before = diags.len();
                    collect_leaf_parse_errors(&entry.root, &mut diags);

                    if diags.len() > before {
                        error_stmts.insert(stmt_idx);
                    }

                    stmt_idx += 1;
                }
                DraftItem::Comment(_) | DraftItem::BlankLine => {}
            }
        }

        (BlockDiagnostics(diags), error_stmts)
    }

    fn first_node_referencing(&self, bound_name: &str) -> Option<NodeId> {
        for item in &self.items {
            match item {
                DraftItem::Include(entry) if entry.name == bound_name => {
                    return Some(entry.node_id);
                }
                DraftItem::Rule(entry) => {
                    if let Some(node_id) = find_rule_set_leaf(&entry.root, bound_name) {
                        return Some(node_id);
                    }
                }
                _ => {}
            }
        }

        None
    }

    pub fn add_empty_rule(&mut self) -> RuleId {
        let root = self.node(ExprKind::Leaf(LeafData::default_empty()));
        self.push_rule(root, RouteAction::Proxy, None)
    }

    /// Ensures `slug` is imported via `use`, returning the bound name in scope.
    pub fn ensure_use_slug(&mut self, slug: &str) -> String {
        for item in &self.items {
            if let DraftItem::Use(decl) = item
                && matches!(&decl.target, ImportTarget::Slug(s) if s == slug)
                && let Some(bound) = decl.bound_name()
            {
                return bound.to_owned();
            }
        }

        let decl = UseDecl {
            target: ImportTarget::Slug(slug.to_owned()),
            alias: None,
        };

        let last_use_idx = self
            .items
            .iter()
            .rposition(|item| matches!(item, DraftItem::Use(_)));

        if let Some(idx) = last_use_idx {
            self.items.insert(idx + 1, DraftItem::Use(decl));
        } else {
            let insert_idx = self
                .items
                .iter()
                .position(|item| !matches!(item, DraftItem::Comment(_) | DraftItem::BlankLine))
                .unwrap_or(self.items.len());

            let has_following_body = insert_idx < self.items.len();
            self.items.insert(insert_idx, DraftItem::Use(decl));

            if has_following_body
                && !matches!(self.items.get(insert_idx + 1), Some(DraftItem::BlankLine))
            {
                self.items.insert(insert_idx + 1, DraftItem::BlankLine);
            }
        }

        slug.to_owned()
    }

    /// Removes plain unaliased `use <slug>` items that are no longer referenced
    /// by any include or rule-set matcher in this draft.
    pub fn prune_unused_plain_uses(&mut self) {
        let mut referenced = HashSet::new();

        for item in &self.items {
            match item {
                DraftItem::Include(entry) => {
                    referenced.insert(entry.name.clone());
                }
                DraftItem::Rule(entry) => {
                    collect_referenced_rule_sets(&entry.root, &mut referenced)
                }
                DraftItem::Use(_) | DraftItem::Comment(_) | DraftItem::BlankLine => {}
            }
        }

        let prev_len = self.items.len();
        self.items.retain(|item| match item {
            DraftItem::Use(UseDecl {
                target: ImportTarget::Slug(slug),
                alias: None,
            }) => referenced.contains(slug),
            _ => true,
        });

        if self.items.len() != prev_len {
            while matches!(self.items.first(), Some(DraftItem::BlankLine)) {
                self.items.remove(0);
            }
        }
    }

    /// Inserts a `use <slug>` import (when not already in scope) and a `@<bound>`
    /// include immediately before the first catch-all `* => ...` rule when present,
    /// or at the end of the document otherwise.
    pub fn add_include(&mut self, name: impl Into<String>) -> IncludeId {
        let slug = name.into();
        let bound = self.ensure_use_slug(&slug);
        let entry = self.make_include(bound, None);
        let id = entry.id;
        let insert_idx = self
            .items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    DraftItem::Rule(rule) if matches!(rule.root.kind, ExprKind::Wildcard)
                )
            })
            .unwrap_or(self.items.len());

        self.items.insert(insert_idx, DraftItem::Include(entry));
        id
    }

    pub fn set_rule_set_leaf(&mut self, id: NodeId, slug: String) {
        let trimmed = slug.trim();
        let bound = if trimmed.is_empty() {
            String::new()
        } else {
            self.ensure_use_slug(trimmed)
        };

        self.update_leaf(id, |leaf| leaf.value = bound);
        self.prune_unused_plain_uses();
    }

    pub fn remove_rule(&mut self, id: RuleId) {
        self.items
            .retain(|item| !matches!(item, DraftItem::Rule(entry) if entry.id == id));
        self.prune_unused_plain_uses();
    }

    pub fn remove_include(&mut self, id: IncludeId) {
        self.items
            .retain(|item| !matches!(item, DraftItem::Include(entry) if entry.id == id));
        self.prune_unused_plain_uses();
    }

    pub fn move_item(&mut self, id: LedgerItemId, delta: isize) {
        let positions: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| item.is_ledger_item().then_some(idx))
            .collect();

        let Some(pos) = positions
            .iter()
            .position(|&idx| self.items[idx].matches_ledger_id(id))
        else {
            return;
        };

        let target = pos as isize + delta;
        if target < 0 || target as usize >= positions.len() {
            return;
        }

        self.items.swap(positions[pos], positions[target as usize]);
    }

    pub fn reorder_item(&mut self, from: LedgerItemId, to: LedgerItemId) {
        if from == to {
            return;
        }

        let Some(from_idx) = self
            .items
            .iter()
            .position(|item| item.matches_ledger_id(from))
        else {
            return;
        };

        let Some(to_idx) = self
            .items
            .iter()
            .position(|item| item.matches_ledger_id(to))
        else {
            return;
        };

        let moved = self.items.remove(from_idx);
        self.items.insert(to_idx, moved);
    }

    pub fn set_rule_action(&mut self, id: RuleId, action: RouteAction) {
        if let Some(entry) = self.rule_mut(id) {
            entry.action = action;
        }
    }

    pub fn set_rule_wildcard(&mut self, id: RuleId) {
        if let Some(entry) = self.rule_mut(id) {
            entry.root.kind = ExprKind::Wildcard;
        }
        self.prune_unused_plain_uses();
    }

    pub fn set_wildcard_to_leaf(&mut self, id: RuleId, kind: MatcherKind) {
        if let Some(entry) = self.rule_mut(id) {
            let default_value = kind.descriptor().default_value;
            entry.root.kind = ExprKind::Leaf(LeafData::new(kind, default_value, []));
        }
    }

    pub fn set_leaf_kind(&mut self, id: NodeId, kind: MatcherKind) {
        self.update_leaf(id, |leaf| {
            let prev_kind = leaf.kind;
            leaf.kind = kind;
            leaf.options.retain(|&opt| kind.supports_option(opt));

            let is_valid_protocol = leaf
                .value
                .to_ascii_lowercase()
                .parse::<TransportProtocol>()
                .is_ok();

            if kind == MatcherKind::Network {
                if !is_valid_protocol {
                    leaf.value = kind.descriptor().default_value.to_owned();
                }
            } else if prev_kind == MatcherKind::Network && is_valid_protocol {
                leaf.value.clear();
            }
        });
        self.prune_unused_plain_uses();
    }

    pub fn update_leaf(&mut self, id: NodeId, f: impl FnOnce(&mut LeafData)) {
        if let Some(ExprNode {
            kind: ExprKind::Leaf(leaf),
            ..
        }) = self.node_mut(id)
        {
            f(leaf);
        }
    }

    pub fn toggle_not(&mut self, rule_id: RuleId, target: NodeId) {
        let new_id = self.alloc_node_id();
        let Some(entry) = self.rule_mut(rule_id) else {
            return;
        };

        if let Some(node) = entry.root.find_mut(target) {
            if matches!(node.kind, ExprKind::Wildcard) {
                return;
            }

            let dummy = ExprNode {
                id: NodeId(0),
                kind: ExprKind::Leaf(LeafData::default_empty()),
            };
            let owned = mem::replace(node, dummy);

            *node = match owned.kind {
                ExprKind::Not(inner) => *inner,
                kind => ExprNode {
                    id: new_id,
                    kind: ExprKind::Not(Box::new(ExprNode { id: owned.id, kind })),
                },
            };
        }
    }

    pub fn wrap_in_group(&mut self, rule_id: RuleId, target: NodeId, combinator: Combinator) {
        let sibling = self.node(ExprKind::Leaf(LeafData::default_empty()));
        let group_id = self.alloc_node_id();
        let Some(entry) = self.rule_mut(rule_id) else {
            return;
        };

        let Some(node) = entry.root.find_mut(target) else {
            return;
        };

        if matches!(node.kind, ExprKind::Wildcard) {
            return;
        }

        if let ExprKind::Group {
            combinator: existing,
            children,
        } = &mut node.kind
            && *existing == combinator
        {
            children.push(sibling);
            return;
        }

        let dummy = ExprNode {
            id: NodeId(0),
            kind: ExprKind::Leaf(LeafData::default_empty()),
        };
        let owned = mem::replace(node, dummy);

        *node = ExprNode {
            id: group_id,
            kind: ExprKind::Group {
                combinator,
                children: vec![owned, sibling],
            },
        };
    }

    pub fn set_group_combinator(&mut self, id: NodeId, combinator: Combinator) {
        if let Some(ExprNode {
            kind:
                ExprKind::Group {
                    combinator: current,
                    ..
                },
            ..
        }) = self.node_mut(id)
        {
            *current = combinator;
        }
    }

    pub fn add_group_child(&mut self, group_id: NodeId) {
        let fresh = self.node(ExprKind::Leaf(LeafData::default_empty()));

        if let Some(ExprNode {
            kind: ExprKind::Group { children, .. },
            ..
        }) = self.node_mut(group_id)
        {
            children.push(fresh);
        }
    }

    /// Removes `child` from `group_id`, collapsing single-child groups back to
    /// their sole remaining child.
    pub fn remove_group_child(&mut self, rule_id: RuleId, group_id: NodeId, child: NodeId) {
        let Some(entry) = self.rule_mut(rule_id) else {
            return;
        };

        let Some(group_node) = entry.root.find_mut(group_id) else {
            return;
        };

        let remaining = match &mut group_node.kind {
            ExprKind::Group { children, .. } => {
                if let Some(pos) = children.iter().position(|node| node.id == child) {
                    children.remove(pos);
                }

                (children.len() == 1).then(|| children.pop()).flatten()
            }
            _ => None,
        };

        if let Some(sole_child) = remaining {
            *group_node = sole_child;
        }
        self.prune_unused_plain_uses();
    }

    pub fn duplicate_rule(&mut self, id: RuleId) -> Option<RuleId> {
        let idx = self
            .items
            .iter()
            .position(|item| matches!(item, DraftItem::Rule(entry) if entry.id == id))?;

        let (root_clone, action, comment) = match &self.items[idx] {
            DraftItem::Rule(entry) => (entry.root.clone(), entry.action, entry.comment.clone()),
            _ => return None,
        };

        let fresh_root = self.clone_expr_fresh(&root_clone);
        let new_id = RuleId(self.next_rule_id);
        self.next_rule_id += 1;

        self.items.insert(
            idx + 1,
            DraftItem::Rule(RuleEntry {
                id: new_id,
                root: fresh_root,
                action,
                comment,
            }),
        );

        Some(new_id)
    }

    /// Appends a nested condition group under `target`. When `target` is a
    /// leaf/negated node, wraps `[target, nested_group]` in an `ALL` group;
    /// when `target` is already a group, pushes a nested sub-group using the
    /// opposite combinator so `(A AND (B OR C))` reads naturally.
    pub fn add_nested_group(&mut self, rule_id: RuleId, target: NodeId) {
        let existing_combinator = {
            let Some(entry) = self.rule_mut(rule_id) else {
                return;
            };
            let Some(node) = entry.root.find_mut(target) else {
                return;
            };

            if matches!(node.kind, ExprKind::Wildcard) {
                return;
            }

            match &node.kind {
                ExprKind::Group { combinator, .. } => Some(*combinator),
                _ => None,
            }
        };

        let nested_combinator = existing_combinator.map_or(Combinator::Any, Combinator::toggle);
        let first = self.node(ExprKind::Leaf(LeafData::default_empty()));
        let second = self.node(ExprKind::Leaf(LeafData::default_empty()));
        let nested = self.node(ExprKind::Group {
            combinator: nested_combinator,
            children: vec![first, second],
        });

        let outer_id = self.alloc_node_id();
        let Some(entry) = self.rule_mut(rule_id) else {
            return;
        };
        let Some(node) = entry.root.find_mut(target) else {
            return;
        };

        if let ExprKind::Group { children, .. } = &mut node.kind {
            children.push(nested);
            return;
        }

        let dummy = ExprNode {
            id: NodeId(0),
            kind: ExprKind::Leaf(LeafData::default_empty()),
        };
        let owned = mem::replace(node, dummy);

        *node = ExprNode {
            id: outer_id,
            kind: ExprKind::Group {
                combinator: Combinator::All,
                children: vec![owned, nested],
            },
        };
    }

    pub fn append_chip_to_group(&mut self, group_id: NodeId, kind: MatcherKind, value: String) {
        let trimmed = value.trim();

        if trimmed.is_empty() {
            return;
        }

        let fresh = self.node(ExprKind::Leaf(LeafData::new(kind, trimmed, [])));

        if let Some(ExprNode {
            kind: ExprKind::Group { children, .. },
            ..
        }) = self.node_mut(group_id)
        {
            children.push(fresh);
        }
    }

    /// Returns the 1-based `(start_line, end_line)` span of `id` inside
    /// `self.to_code()`, or `None` if `id` is not present.
    pub fn rule_line_span(&self, id: RuleId) -> Option<(usize, usize)> {
        let mut line = 1usize;

        for item in &self.items {
            let formatted = match item {
                DraftItem::Use(decl) => {
                    let (target, quoted) = match &decl.target {
                        ImportTarget::Slug(s) => (Cow::Borrowed(s.as_str()), false),
                        ImportTarget::Path(p) => (Cow::Borrowed(p.as_str()), true),
                    };
                    format_items(
                        &[FmtItem::Use(FmtUseDoc {
                            target,
                            quoted,
                            raw_target: false,
                            alias: decl.alias.as_deref().map(Cow::Borrowed),
                            comment: None,
                        })],
                        FormatOptions::default(),
                    )
                }
                DraftItem::Include(entry) => format_items(
                    &[FmtItem::Expr(FmtExprDoc {
                        expr: FmtExpr::SetRef {
                            name: Cow::Borrowed(entry.name.as_str()),
                            options: Vec::new(),
                        },
                        comment: entry.comment.as_deref().map(Cow::Borrowed),
                    })],
                    FormatOptions::default(),
                ),
                DraftItem::Rule(entry) => {
                    let block = format_rule_doc(&rule_to_fmt(entry), FormatOptions::default());
                    let height = block.lines().count().max(1);

                    if entry.id == id {
                        return Some((line, line + height - 1));
                    }

                    block
                }
                DraftItem::Comment(text) => text.clone(),
                DraftItem::BlankLine => String::new(),
            };

            line += formatted.lines().count().max(1);
        }

        None
    }

    fn clone_expr_fresh(&mut self, node: &ExprNode) -> ExprNode {
        let kind = match &node.kind {
            ExprKind::Leaf(leaf) => ExprKind::Leaf(leaf.clone()),
            ExprKind::Wildcard => ExprKind::Wildcard,
            ExprKind::Not(inner) => ExprKind::Not(Box::new(self.clone_expr_fresh(inner))),
            ExprKind::Group {
                combinator,
                children,
            } => ExprKind::Group {
                combinator: *combinator,
                children: children.iter().map(|c| self.clone_expr_fresh(c)).collect(),
            },
        };

        self.node(kind)
    }

    fn alloc_node_id(&mut self) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        id
    }

    fn node(&mut self, kind: ExprKind) -> ExprNode {
        ExprNode {
            id: self.alloc_node_id(),
            kind,
        }
    }

    fn make_include(&mut self, name: String, comment: Option<String>) -> IncludeEntry {
        let id = IncludeId(self.next_include_id);
        self.next_include_id += 1;
        let node_id = self.alloc_node_id();

        IncludeEntry {
            id,
            node_id,
            name,
            comment,
        }
    }

    fn push_include(&mut self, name: String, comment: Option<String>) -> IncludeId {
        let entry = self.make_include(name, comment);
        let id = entry.id;
        self.items.push(DraftItem::Include(entry));
        id
    }

    fn push_rule(
        &mut self,
        root: ExprNode,
        action: RouteAction,
        comment: Option<String>,
    ) -> RuleId {
        let id = RuleId(self.next_rule_id);
        self.next_rule_id += 1;
        self.items.push(DraftItem::Rule(RuleEntry {
            id,
            root,
            action,
            comment,
        }));
        id
    }

    fn rule_mut(&mut self, id: RuleId) -> Option<&mut RuleEntry> {
        self.items.iter_mut().find_map(|item| match item {
            DraftItem::Rule(entry) if entry.id == id => Some(entry),
            _ => None,
        })
    }

    fn node_mut(&mut self, id: NodeId) -> Option<&mut ExprNode> {
        self.items.iter_mut().find_map(|item| match item {
            DraftItem::Rule(entry) => entry.root.find_mut(id),
            _ => None,
        })
    }

    fn build_expr(&mut self, expr: FmtExpr<'_>, allow_wildcard: bool) -> Option<ExprNode> {
        let kind = match expr {
            FmtExpr::Leaf(leaf) => {
                if leaf.raw_value {
                    return None;
                }

                let kind = MatcherKind::from_dsl_name(&leaf.kind)?;
                let mut options = BTreeSet::new();

                for raw_opt in leaf.options {
                    let opt = MatcherOption::from_dsl_name(&raw_opt)?;

                    if !kind.supports_option(opt) {
                        return None;
                    }

                    options.insert(opt);
                }

                ExprKind::Leaf(LeafData {
                    kind,
                    value: leaf.value.into_owned(),
                    options,
                })
            }
            FmtExpr::SetRef {
                name,
                options: raw_opts,
            } => {
                let mut options = BTreeSet::new();

                for raw_opt in raw_opts {
                    let opt = MatcherOption::from_dsl_name(&raw_opt)?;

                    if !MatcherKind::RuleSet.supports_option(opt) {
                        return None;
                    }

                    options.insert(opt);
                }

                ExprKind::Leaf(LeafData {
                    kind: MatcherKind::RuleSet,
                    value: name.into_owned(),
                    options,
                })
            }
            FmtExpr::Wildcard => {
                if !allow_wildcard {
                    return None;
                }

                ExprKind::Wildcard
            }
            FmtExpr::Not(inner) => ExprKind::Not(Box::new(self.build_expr(*inner, false)?)),
            FmtExpr::Group {
                combinator,
                children,
            } => {
                let mut built = Vec::with_capacity(children.len());

                for child in children {
                    built.push(self.build_expr(child, false)?);
                }

                ExprKind::Group {
                    combinator: match combinator {
                        FmtCombinator::And => Combinator::All,
                        FmtCombinator::Or => Combinator::Any,
                    },
                    children: built,
                }
            }
        };

        Some(self.node(kind))
    }
}

// ---------------------------------------------------------------------------
// Formatting adapter -> dsl-fmt
// ---------------------------------------------------------------------------

fn rule_to_fmt(entry: &RuleEntry) -> FmtRuleDoc<'_> {
    FmtRuleDoc {
        expr: expr_to_fmt(&entry.root),
        action: Cow::Borrowed(entry.action.as_ref()),
        comment: entry.comment.as_deref().map(Cow::Borrowed),
    }
}

fn expr_to_fmt(node: &ExprNode) -> FmtExpr<'_> {
    match &node.kind {
        ExprKind::Leaf(leaf) if leaf.kind == MatcherKind::RuleSet => FmtExpr::SetRef {
            name: Cow::Borrowed(&leaf.value),
            options: leaf
                .options
                .iter()
                .map(|opt| Cow::Borrowed(opt.dsl_name()))
                .collect(),
        },
        ExprKind::Leaf(leaf) => FmtExpr::Leaf(FmtLeaf {
            kind: Cow::Borrowed(leaf.kind.dsl_name()),
            value: Cow::Borrowed(&leaf.value),
            raw_value: false,
            options: leaf
                .options
                .iter()
                .map(|opt| Cow::Borrowed(opt.dsl_name()))
                .collect(),
        }),
        ExprKind::Wildcard => FmtExpr::Wildcard,
        ExprKind::Not(inner) => FmtExpr::Not(Box::new(expr_to_fmt(inner))),
        ExprKind::Group {
            combinator,
            children,
        } => FmtExpr::Group {
            combinator: combinator.to_fmt(),
            children: children.iter().map(expr_to_fmt).collect(),
        },
    }
}

// ---------------------------------------------------------------------------
// Leaf value diagnostics anchored straight to `NodeId`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ValueDiagnostic {
    pub node: NodeId,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub help: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct BlockDiagnostics(Vec<ValueDiagnostic>);

impl BlockDiagnostics {
    pub fn error_count(&self) -> usize {
        self.0
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count()
    }

    #[cfg(test)]
    pub fn warning_count(&self) -> usize {
        self.0
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count()
    }

    pub fn first_error(&self) -> Option<&ValueDiagnostic> {
        self.0
            .iter()
            .find(|d| d.severity == DiagnosticSeverity::Error)
    }

    pub fn for_node(&self, node: NodeId) -> impl Iterator<Item = &ValueDiagnostic> {
        self.0.iter().filter(move |d| d.node == node)
    }

    pub fn rule_has_error(&self, entry: &RuleEntry) -> bool {
        self.subtree_has_severity(&entry.root, DiagnosticSeverity::Error)
    }

    pub fn rule_has_warning(&self, entry: &RuleEntry) -> bool {
        self.subtree_has_severity(&entry.root, DiagnosticSeverity::Warning)
    }

    pub fn include_has_error(&self, entry: &IncludeEntry) -> bool {
        self.0
            .iter()
            .any(|d| d.node == entry.node_id && d.severity == DiagnosticSeverity::Error)
    }

    pub fn include_has_warning(&self, entry: &IncludeEntry) -> bool {
        self.0
            .iter()
            .any(|d| d.node == entry.node_id && d.severity == DiagnosticSeverity::Warning)
    }

    fn subtree_has_severity(&self, node: &ExprNode, severity: DiagnosticSeverity) -> bool {
        let has_here = self
            .0
            .iter()
            .any(|d| d.severity == severity && d.node == node.id);

        if has_here {
            return true;
        }

        match &node.kind {
            ExprKind::Leaf(_) | ExprKind::Wildcard => false,
            ExprKind::Not(inner) => self.subtree_has_severity(inner, severity),
            ExprKind::Group { children, .. } => children
                .iter()
                .any(|child| self.subtree_has_severity(child, severity)),
        }
    }
}

fn collect_referenced_rule_sets(node: &ExprNode, out: &mut HashSet<String>) {
    match &node.kind {
        ExprKind::Leaf(leaf) if leaf.kind == MatcherKind::RuleSet => {
            let trimmed = leaf.value.trim();

            if !trimmed.is_empty() {
                out.insert(trimmed.to_owned());
            }
        }
        ExprKind::Leaf(_) | ExprKind::Wildcard => {}
        ExprKind::Not(inner) => collect_referenced_rule_sets(inner, out),
        ExprKind::Group { children, .. } => {
            for child in children {
                collect_referenced_rule_sets(child, out);
            }
        }
    }
}

fn collect_leaf_parse_errors(node: &ExprNode, diags: &mut Vec<ValueDiagnostic>) {
    match &node.kind {
        ExprKind::Leaf(leaf) => {
            if let Err(err) = leaf
                .kind
                .parse_matcher(&leaf.value, leaf.options.iter().copied())
            {
                diags.push(ValueDiagnostic {
                    node: node.id,
                    severity: DiagnosticSeverity::Error,
                    message: err.to_string(),
                    help: leaf_error_help(&err),
                });
            }
        }
        ExprKind::Wildcard => {}
        ExprKind::Not(inner) => collect_leaf_parse_errors(inner, diags),
        ExprKind::Group { children, .. } => {
            for child in children {
                collect_leaf_parse_errors(child, diags);
            }
        }
    }
}

fn find_rule_set_leaf(node: &ExprNode, bound_name: &str) -> Option<NodeId> {
    match &node.kind {
        ExprKind::Leaf(leaf)
            if leaf.kind == MatcherKind::RuleSet && leaf.value.trim() == bound_name =>
        {
            Some(node.id)
        }
        ExprKind::Not(inner) => find_rule_set_leaf(inner, bound_name),
        ExprKind::Group { children, .. } => children
            .iter()
            .find_map(|child| find_rule_set_leaf(child, bound_name)),
        _ => None,
    }
}

#[cfg(test)]
mod test {
    use domain::{
        BundleItem, MatcherKind, PortSpec, RouteAction, Rule, RuleMatcher, TransportProtocol,
    };
    use dsl_ide::{DiagnosticSeverity, IdeContext, analyze_code};

    use super::{Combinator, DraftDocument, ExprKind, LedgerItemId};

    #[test]
    fn structural_mutations_and_single_child_collapsing() {
        let mut doc = DraftDocument::default();
        let rule_id = doc.add_empty_rule();
        let root_id = doc.rules().next().unwrap().root.id;

        doc.set_leaf_kind(root_id, MatcherKind::Network);
        doc.update_leaf(root_id, |leaf| leaf.value = "udp".to_owned());
        doc.set_rule_action(rule_id, RouteAction::Reject);

        doc.wrap_in_group(rule_id, root_id, Combinator::All);
        let group_id = doc.rules().next().unwrap().root.id;

        let second_child = match &doc.rules().next().unwrap().root.kind {
            ExprKind::Group { children, .. } => children[1].id,
            _ => panic!("expected group"),
        };
        doc.set_leaf_kind(second_child, MatcherKind::DstPort);
        doc.update_leaf(second_child, |leaf| leaf.value = "443".to_owned());
        doc.toggle_not(rule_id, second_child);

        let (rules, diags) = doc.validate(&IdeContext::default());
        assert_eq!(diags.error_count(), 0);
        assert_eq!(
            rules,
            vec![BundleItem::Rule(Rule::new(
                RuleMatcher::All(vec![
                    RuleMatcher::Network(TransportProtocol::Udp),
                    RuleMatcher::Not(Box::new(RuleMatcher::DstPort(PortSpec::Single(443)))),
                ]),
                RouteAction::Reject,
            ))]
        );
        assert_eq!(
            doc.rules().next().unwrap().format_preview(),
            "network:udp && !dst-port:443 => reject"
        );

        let negated_child = match &doc.rules().next().unwrap().root.kind {
            ExprKind::Group { children, .. } => children[1].id,
            _ => panic!("expected group"),
        };
        doc.remove_group_child(rule_id, group_id, negated_child);

        let (rules, _) = doc.validate(&IdeContext::default());
        assert_eq!(
            rules,
            vec![BundleItem::Rule(Rule::new(
                RuleMatcher::Network(TransportProtocol::Udp),
                RouteAction::Reject,
            ))]
        );
    }

    #[test]
    fn round_trips_cst_with_comments_and_reports_unknown_rule_set_error() {
        use domain::{RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView};
        use rules_opt::WorkspaceResolver;

        let source = "\
# Header
use geoip-r
@geoip-r => direct # inline";
        let resolver = WorkspaceResolver::new(
            Vec::new(),
            vec![
                RuleSetView::builder()
                    .spec(
                        RuleSetSpec::builder()
                            .slug("geoip-ru")
                            .name("GeoIP RU")
                            .source(RuleSetSource::Authored { items: Vec::new() })
                            .build(),
                    )
                    .status(RuleSetStatus::default())
                    .build(),
            ],
        );
        let ctx = IdeContext {
            resolver: &resolver,
            ..IdeContext::default()
        };

        let analysis = analyze_code(source, &ctx);
        let doc = DraftDocument::from_cst(source, analysis.cst.root().unwrap())
            .expect("valid structure converts to typed draft");
        let (items, diags) = doc.validate(&ctx);

        assert_eq!(items.len(), 2);
        assert_eq!(diags.error_count(), 1);
        assert_eq!(diags.0[0].severity, DiagnosticSeverity::Error);
        assert!(diags.0[0].message.contains("geoip-r"));

        let code = doc.to_code();
        assert!(code.contains("# Header"));
        assert!(code.contains("# inline"));
        assert_eq!(
            dsl_lower::parse_bundle_items(&code).expect("code reparses"),
            items
        );
    }

    #[test]
    fn wildcard_round_trips_and_warns_on_unreachable_following_rules() {
        let mut doc = DraftDocument::default();
        let fallback_id = doc.add_empty_rule();
        doc.set_rule_wildcard(fallback_id);
        doc.set_rule_action(fallback_id, RouteAction::Proxy);

        let late_id = doc.add_empty_rule();
        let late_root = doc.rules().nth(1).unwrap().root.id;
        doc.set_leaf_kind(late_root, MatcherKind::Domain);
        doc.update_leaf(late_root, |leaf| leaf.value = "late.example".to_owned());
        doc.set_rule_action(late_id, RouteAction::Direct);

        let (items, diags) = doc.validate(&IdeContext::default());
        assert_eq!(diags.error_count(), 0);
        assert_eq!(diags.warning_count(), 1);
        assert!(diags.0[0].message.contains("unreachable"));
        assert_eq!(doc.to_code(), "* => proxy\ndomain:late.example => direct");
        assert_eq!(
            dsl_lower::parse_bundle_items(&doc.to_code()).expect("reparses"),
            items
        );
    }

    #[test]
    fn duplicate_nested_group_chips_and_line_spans() {
        let mut doc = DraftDocument::default();
        let r1 = doc.add_empty_rule();
        let r1_root = doc.rules().next().unwrap().root.id;
        doc.update_leaf(r1_root, |leaf| leaf.value = "openai.com".to_owned());

        let r2 = doc.duplicate_rule(r1).expect("duplicates rule");
        assert_eq!(doc.rules().count(), 2);

        let r2_root = doc.rules().nth(1).unwrap().root.id;
        doc.wrap_in_group(r2, r2_root, Combinator::Any);
        let group_id = doc.rules().nth(1).unwrap().root.id;
        doc.append_chip_to_group(group_id, MatcherKind::DomainSuffix, "claude.ai".to_owned());

        let (kind, chips) = doc
            .rules()
            .nth(1)
            .unwrap()
            .root
            .same_kind_any_chips()
            .expect("recognizes same-kind ANY chips");
        assert_eq!(kind, MatcherKind::DomainSuffix);
        assert_eq!(chips.len(), 3);

        doc.add_nested_group(r1, r1_root);
        let span1 = doc.rule_line_span(r1).expect("r1 span");
        let span2 = doc.rule_line_span(r2).expect("r2 span");
        assert_eq!(span1.0, 1);
        assert!(span2.0 > span1.1);
    }

    #[test]
    fn includes_insert_before_catch_all_reorder_and_warn_when_unreachable_or_unknown() {
        let mut doc = DraftDocument::default();
        let fallback_id = doc.add_empty_rule();
        doc.set_rule_wildcard(fallback_id);
        doc.set_rule_action(fallback_id, RouteAction::Proxy);

        let inc_id = doc.add_include("block-ads");
        assert_eq!(doc.to_code(), "use block-ads\n\n@block-ads\n* => proxy");

        let resolver = rules_opt::WorkspaceResolver::new(
            vec![
                domain::RuleBundle::builder()
                    .slug("block-ads")
                    .name("Block Ads")
                    .items(Vec::new())
                    .build(),
            ],
            Vec::new(),
        );
        let ctx = IdeContext {
            resolver: &resolver,
            ..IdeContext::default()
        };

        let (items, diags) = doc.validate(&ctx);
        assert_eq!(diags.error_count(), 0);
        assert_eq!(diags.warning_count(), 0);
        assert_eq!(
            items,
            vec![
                BundleItem::Use(domain::UseDecl {
                    target: domain::ImportTarget::Slug("block-ads".to_owned()),
                    alias: None,
                }),
                BundleItem::Include {
                    name: "block-ads".to_owned(),
                },
                BundleItem::Rule(Rule::new(RuleMatcher::Match, RouteAction::Proxy)),
            ]
        );

        // Moving the include below `* => proxy` makes it unreachable.
        doc.move_item(LedgerItemId::Include(inc_id), 1);
        assert_eq!(doc.to_code(), "use block-ads\n\n* => proxy\n@block-ads");

        let (_, after_move) = doc.validate(&ctx);
        assert_eq!(after_move.warning_count(), 1);
        assert!(after_move.0[0].message.contains("unreachable"));

        // Unknown bundle include reports an error cleanly and removing prunes its `use`.
        let bad_id = doc.add_include("missing-bundle");
        doc.remove_include(inc_id);

        let (_, unknown_diags) = doc.validate(&ctx);
        assert_eq!(unknown_diags.error_count(), 1);
        assert!(unknown_diags.0[0].message.contains("missing-bundle"));

        doc.remove_include(bad_id);
        assert_eq!(doc.to_code(), "* => proxy");
    }

    #[test]
    fn custom_uses_excludes_plain_slug_imports_and_keeps_aliases_and_paths() {
        let doc = DraftDocument::from_bundle_items(&[
            BundleItem::Use(domain::UseDecl {
                target: domain::ImportTarget::Slug("block-ads".to_owned()),
                alias: None,
            }),
            BundleItem::Use(domain::UseDecl {
                target: domain::ImportTarget::Slug("block-ads".to_owned()),
                alias: Some("ads".to_owned()),
            }),
            BundleItem::Use(domain::UseDecl {
                target: domain::ImportTarget::Path("./local.buh".to_owned()),
                alias: None,
            }),
        ]);

        let custom = doc.custom_uses();
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[0].alias.as_deref(), Some("ads"));
        assert!(matches!(custom[1].target, domain::ImportTarget::Path(_)));
    }

    #[test]
    fn draft_validation_uses_lowering_plan_for_target_capabilities() {
        use domain::{
            ActionCapabilities, BucketRouteOrder, CompileBuckets, ExprFeature, FeatureSupport,
            LoweringPlan, RuleCapabilities, RuleEngine, RuleSetSupport, SplitDisjunctions,
            SupportLevel,
        };

        let happ_caps = RuleCapabilities::builder()
            .engine(RuleEngine::Bucketed)
            .matchers(vec![
                FeatureSupport::new(MatcherKind::Domain, SupportLevel::Supported),
                FeatureSupport::new(MatcherKind::DomainSuffix, SupportLevel::Supported),
            ])
            .expressions(vec![
                FeatureSupport::new(ExprFeature::Or, SupportLevel::Unsupported),
                FeatureSupport::new(ExprFeature::Wildcard, SupportLevel::Supported),
            ])
            .actions(
                ActionCapabilities::builder()
                    .rules(vec![
                        FeatureSupport::new(RouteAction::Proxy, SupportLevel::Supported),
                        FeatureSupport::new(RouteAction::Direct, SupportLevel::Supported),
                    ])
                    .catchall(vec![
                        FeatureSupport::new(RouteAction::Proxy, SupportLevel::Supported),
                        FeatureSupport::new(RouteAction::Direct, SupportLevel::Supported),
                    ])
                    .build(),
            )
            .rule_sets(RuleSetSupport::Inline {
                max_entries: Some(500),
                supports_geo_alias: true,
            })
            .lowering(
                LoweringPlan::default()
                    .with(SplitDisjunctions::default())
                    .with(
                        CompileBuckets::builder()
                            .allowed_orders(vec![BucketRouteOrder::BlockProxyDirect])
                            .build(),
                    ),
            )
            .build();

        let doc = DraftDocument::from_bundle_items(&[
            BundleItem::Rule(Rule::new(
                RuleMatcher::Any(vec![
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RuleMatcher::Domain("chatgpt.com".to_owned()),
                ]),
                RouteAction::Proxy,
            )),
            BundleItem::Rule(Rule::new(
                RuleMatcher::ProcessName("curl".to_owned()),
                RouteAction::Proxy,
            )),
        ]);

        let ctx = IdeContext {
            target_capabilities: Some(&happ_caps),
            ..IdeContext::default()
        };
        let (_, diags) = doc.validate(&ctx);
        let rules: Vec<_> = doc.rules().collect();

        // Lowered OR rule has zero warnings; unsupported process-name rule warns on its own row.
        assert!(!diags.rule_has_warning(rules[0]));
        assert!(diags.rule_has_warning(rules[1]));
    }
}
