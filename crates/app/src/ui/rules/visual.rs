use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use domain::{ImportTarget, MatcherKind, RouteAction, RuleCapabilities, TransportProtocol};
use dsl_ide::DiagnosticSeverity;
use strum::VariantArray;
use ui_kit::{
    Button, ButtonSize, ButtonVariant, Combobox, DropdownItem, DropdownMenu, DropdownSeparator,
    EmptyState, Icon, IconName, IconSize, Input, LogicClauseRow, LogicConnector,
    LogicConnectorKind, LogicGroup, LogicNode, LogicSpine, LogicThenBar, Select, SelectContent,
    SelectGroup, SelectOption, SelectSize, SelectTrigger, SelectValue, StatusDot, StatusTone,
    TooltipSide,
};

use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, action_icon};

use super::draft::{
    BlockDiagnostics, Combinator, ExprKind, ExprNode, IncludeEntry, LeafData, LedgerEntry,
    LedgerItemId, NodeId, RuleEntry, RuleId, ValueDiagnostic,
};
use super::{RuleEditorState, RuleEditorStateStoreExt};

struct VisibleLedgerItem {
    idx: usize,
    entry: LedgerEntry,
    line_span: Option<(usize, usize)>,
}

#[component]
pub(super) fn VisualModePanel(
    editor: Store<RuleEditorState>,
    diagnostics: BlockDiagnostics,
    available_rule_sets: Vec<String>,
    #[props(default)] studio: bool,
    #[props(default)] filter_query: String,
    #[props(default)] active_rule: Option<Signal<Option<RuleId>>>,
    #[props(default)] expand_all: bool,
    #[props(default)] on_jump_to_line: Option<EventHandler<(usize, usize)>>,
    on_edit: EventHandler<()>,
    on_input_edit: EventHandler<NodeId>,
) -> Element {
    let mut draft = editor.draft();
    let local_active = use_signal(|| None::<RuleId>);
    let mut active_rule = active_rule.unwrap_or(local_active);
    let mut armed_item = use_signal(|| None::<LedgerItemId>);
    let mut dragged_item = use_signal(|| None::<LedgerItemId>);
    let mut drag_over_item = use_signal(|| None::<LedgerItemId>);
    let unpacked_chip_groups = use_signal(HashSet::<NodeId>::new);

    let bundle_names: HashMap<String, String> = try_use_context::<ConsoleCache>()
        .map(|cache| {
            cache
                .data
                .bundles()
                .read()
                .iter()
                .map(|b| (b.slug.clone(), b.name.clone()))
                .collect()
        })
        .unwrap_or_default();

    let filter_lc = filter_query.trim().to_ascii_lowercase();
    let (entries, line_spans) = draft.with(|doc| {
        let entries = doc.ledger_items();
        let spans: Vec<Option<(usize, usize)>> = entries
            .iter()
            .map(|entry| match entry {
                LedgerEntry::Rule(rule) => doc.rule_line_span(rule.id),
                LedgerEntry::Include(_) => None,
            })
            .collect();
        (entries, spans)
    });
    let total = entries.len();

    let visible: Vec<VisibleLedgerItem> = entries
        .into_iter()
        .zip(line_spans)
        .enumerate()
        .filter(|(_, (entry, _))| {
            if filter_lc.is_empty() {
                return true;
            }

            match entry {
                LedgerEntry::Rule(rule) => {
                    rule.format_preview()
                        .to_ascii_lowercase()
                        .contains(&filter_lc)
                        || rule
                            .comment
                            .as_deref()
                            .is_some_and(|c| c.to_ascii_lowercase().contains(&filter_lc))
                }
                LedgerEntry::Include(inc) => {
                    let resolved_slug = draft.with(|doc| match doc.resolve_alias(&inc.name) {
                        Some(ImportTarget::Slug(slug)) => Some(slug.clone()),
                        _ => None,
                    });
                    let lookup_key = resolved_slug.as_deref().unwrap_or(inc.name.as_str());

                    inc.name.to_ascii_lowercase().contains(&filter_lc)
                        || format!("@{}", inc.name)
                            .to_ascii_lowercase()
                            .contains(&filter_lc)
                        || resolved_slug
                            .as_deref()
                            .is_some_and(|s| s.to_ascii_lowercase().contains(&filter_lc))
                        || bundle_names
                            .get(lookup_key)
                            .is_some_and(|n| n.to_ascii_lowercase().contains(&filter_lc))
                        || inc
                            .comment
                            .as_deref()
                            .is_some_and(|c| c.to_ascii_lowercase().contains(&filter_lc))
                }
            }
        })
        .map(|(idx, (entry, line_span))| VisibleLedgerItem {
            idx,
            entry,
            line_span,
        })
        .collect();

    if total == 0 {
        return rsx! {
            div { class: if studio { "p-6" } else { "" },
                EmptyState {
                    icon: IconName::EmptyRules,
                    title: "No routing rules yet".to_owned(),
                    description: if studio {
                        "Add a rule, include a shared bundle, or switch to Code to write DSL.".to_owned()
                    } else {
                        "Include a shared bundle, add a rule above, or switch to Code mode to edit `.buh` DSL directly.".to_owned()
                    },
                }
            }
        };
    }

    if visible.is_empty() {
        return rsx! {
            div { class: if studio { "p-6" } else { "py-4" },
                EmptyState {
                    icon: IconName::EmptySearch,
                    title: format!("No rules match “{}”", filter_query.trim()),
                    description: Some("Try a different domain, matcher, or comment query.".to_owned()),
                }
            }
        };
    }

    let current_active = *active_rule.read();
    let custom_uses = draft.with(|doc| doc.custom_uses());

    rsx! {
        div { class: if studio { "flex flex-col" } else { "overflow-hidden rounded-xl border border-border bg-card/40" },
            if !custom_uses.is_empty() {
                div { class: "flex flex-wrap items-center gap-1.5 border-b border-border bg-secondary/15 px-4 py-2 text-[11.5px] text-muted-foreground",
                    span { class: "font-medium text-foreground/80", "Imports" }
                    for (idx, decl) in custom_uses.iter().enumerate() {
                        {
                            let target = match &decl.target {
                                ImportTarget::Slug(slug) => slug.clone(),
                                ImportTarget::Path(path) => format!("\"{path}\""),
                            };
                            let text = match &decl.alias {
                                Some(alias) => format!("{target} as {alias}"),
                                None => target,
                            };

                            rsx! {
                                code {
                                    key: "custom-use-{idx}",
                                    class: "rounded border border-border/80 bg-secondary/45 px-1.5 py-0.5 font-mono text-[11px] text-foreground",
                                    "{text}"
                                }
                            }
                        }
                    }
                }
            }

            // Scannable ledger column header
            div { class: "hidden h-8 grid-cols-[56px_minmax(0,1fr)_104px_34px] items-center gap-2 border-b border-border bg-secondary/20 px-4 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase sm:grid",
                span { "Order" }
                span { "Match condition / Include" }
                span { "Action (Then)" }
                span {}
            }

            for VisibleLedgerItem { idx, entry, line_span } in visible {
                {
                    let item_id = entry.id();
                    let key_str = match item_id {
                        LedgerItemId::Rule(id) => format!("r-{}", id.0),
                        LedgerItemId::Include(id) => format!("i-{}", id.0),
                    };
                    let is_expanded = matches!(
                        &entry,
                        LedgerEntry::Rule(rule) if expand_all || current_active == Some(rule.id)
                    );
                    let is_dragging = *dragged_item.read() == Some(item_id);
                    let is_drop_target = *drag_over_item.read() == Some(item_id) && !is_dragging;

                    let drag_ring = if is_drop_target {
                        "ring-2 ring-inset ring-primary/70 bg-primary/10"
                    } else if is_dragging {
                        "opacity-45"
                    } else {
                        ""
                    };

                    rsx! {
                        div {
                            key: "{key_str}",
                            draggable: !is_expanded && *armed_item.read() == Some(item_id),
                            ondragstart: move |evt| {
                                if *armed_item.peek() == Some(item_id) {
                                    dragged_item.set(Some(item_id));
                                } else {
                                    evt.prevent_default();
                                }
                            },
                            ondragover: move |evt| {
                                evt.prevent_default();
                                if *dragged_item.peek() != Some(item_id) {
                                    drag_over_item.set(Some(item_id));
                                }
                            },
                            ondragleave: move |_| {
                                if *drag_over_item.peek() == Some(item_id) {
                                    drag_over_item.set(None);
                                }
                            },
                            ondrop: move |evt| {
                                evt.prevent_default();

                                if let Some(from) = *dragged_item.peek()
                                    && from != item_id
                                {
                                    draft.write().reorder_item(from, item_id);
                                    on_edit.call(());
                                }

                                armed_item.set(None);
                                dragged_item.set(None);
                                drag_over_item.set(None);
                            },
                            ondragend: move |_| {
                                armed_item.set(None);
                                dragged_item.set(None);
                                drag_over_item.set(None);
                            },
                            onmouseup: move |_| {
                                if armed_item.peek().is_some() {
                                    armed_item.set(None);
                                }
                            },
                            class: "ui-transition {drag_ring}",

                            match entry {
                                LedgerEntry::Include(inc) => {
                                    let include_id = inc.id;
                                    let resolved_slug =
                                        draft.with(|doc| match doc.resolve_alias(&inc.name) {
                                            Some(ImportTarget::Slug(slug)) => Some(slug.clone()),
                                            _ => None,
                                        });
                                    let lookup_key =
                                        resolved_slug.as_deref().unwrap_or(inc.name.as_str());
                                    let display_name = bundle_names.get(lookup_key).cloned();
                                    let has_error = diagnostics.include_has_error(&inc);
                                    let has_warning =
                                        !has_error && diagnostics.include_has_warning(&inc);
                                    let item_diags: Vec<ValueDiagnostic> =
                                        diagnostics.for_node(inc.node_id).cloned().collect();

                                    rsx! {
                                        IncludeLedgerRow {
                                            editor,
                                            idx,
                                            total,
                                            entry: inc,
                                            display_name,
                                            has_error,
                                            has_warning,
                                            item_diags,
                                            on_arm_drag: move |_| armed_item.set(Some(item_id)),
                                            on_disarm_drag: move |_| armed_item.set(None),
                                            on_remove: move |_| {
                                                draft.write().remove_include(include_id);
                                                on_edit.call(());
                                            },
                                            on_edit,
                                        }
                                    }
                                }
                                LedgerEntry::Rule(rule) => {
                                    let rule_id = rule.id;
                                    let has_error = diagnostics.rule_has_error(&rule);
                                    let has_warning =
                                        !has_error && diagnostics.rule_has_warning(&rule);

                                    if is_expanded {
                                        rsx! {
                                            ExpandedRuleFlow {
                                                editor,
                                                idx,
                                                total,
                                                entry: rule,
                                                line_span,
                                                diagnostics: diagnostics.clone(),
                                                available_rule_sets: available_rule_sets.clone(),
                                                unpacked_chip_groups,
                                                show_done: !expand_all,
                                                on_collapse: move |_| active_rule.set(None),
                                                on_duplicate: move |_| {
                                                    let created = draft.write().duplicate_rule(rule_id);
                                                    if let Some(new_id) = created {
                                                        active_rule.set(Some(new_id));
                                                    }
                                                    on_edit.call(());
                                                },
                                                on_remove: move |_| {
                                                    if *active_rule.peek() == Some(rule_id) {
                                                        active_rule.set(None);
                                                    }
                                                    draft.write().remove_rule(rule_id);
                                                    on_edit.call(());
                                                },
                                                on_edit,
                                                on_input_edit,
                                                on_jump_to_line,
                                            }
                                        }
                                    } else {
                                        rsx! {
                                            ClauseLedgerRow {
                                                editor,
                                                idx,
                                                total,
                                                entry: rule,
                                                has_error,
                                                has_warning,
                                                on_arm_drag: move |_| armed_item.set(Some(item_id)),
                                                on_disarm_drag: move |_| armed_item.set(None),
                                                on_select: move |_| active_rule.set(Some(rule_id)),
                                                on_duplicate: move |_| {
                                                    let created = draft.write().duplicate_rule(rule_id);
                                                    if let Some(new_id) = created {
                                                        active_rule.set(Some(new_id));
                                                    }
                                                    on_edit.call(());
                                                },
                                                on_remove: move |_| {
                                                    draft.write().remove_rule(rule_id);
                                                    on_edit.call(());
                                                },
                                                on_edit,
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Bundle Include Ledger Row
// ---------------------------------------------------------------------------

#[component]
fn IncludeLedgerRow(
    editor: Store<RuleEditorState>,
    idx: usize,
    total: usize,
    entry: IncludeEntry,
    display_name: Option<String>,
    has_error: bool,
    has_warning: bool,
    item_diags: Vec<ValueDiagnostic>,
    on_arm_drag: EventHandler<()>,
    on_disarm_drag: EventHandler<()>,
    on_remove: EventHandler<()>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut draft = editor.draft();
    let item_id = LedgerItemId::Include(entry.id);
    let idx_label = format!("{:02}", idx + 1);
    let menu_label = format!("More actions for include @{}", entry.name);
    let border = if has_error {
        "border-destructive/50"
    } else if has_warning {
        "border-warning/50"
    } else {
        "border-border"
    };

    rsx! {
        div {
            aria_label: "Included bundle @{entry.name}",
            class: "ui-transition group relative grid min-h-[42px] grid-cols-[48px_minmax(0,1fr)_auto_32px] items-center gap-2 border-b bg-card px-4 py-1.5 sm:grid-cols-[56px_minmax(0,1fr)_104px_34px] {border}",

            // Order column
            div { class: "flex items-center gap-1.5 text-muted-foreground",
                span {
                    title: "Drag to reorder",
                    class: "inline-flex cursor-grab text-muted-foreground/50 group-hover:text-muted-foreground active:cursor-grabbing",
                    onmousedown: move |evt| {
                        evt.stop_propagation();
                        on_arm_drag.call(());
                    },
                    onmouseup: move |evt| {
                        evt.stop_propagation();
                        on_disarm_drag.call(());
                    },
                    Icon { name: IconName::GripVertical, size: IconSize::Xs }
                }
                span { class: "font-mono text-[11px] tabular-nums", "{idx_label}" }
            }

            // Include summary & inline diagnostics
            div { class: "min-w-0 space-y-1",
                div { class: "flex min-w-0 flex-wrap items-center gap-1.5 text-xs",
                    span { class: "inline-flex items-center gap-1 rounded-md border border-primary/25 bg-primary/10 px-1.5 py-0.5 text-[11px] font-medium text-primary",
                        Icon { name: IconName::Bundles, size: IconSize::Xs }
                        "Include"
                    }
                    code { class: "rounded-md border border-border/80 bg-secondary/60 px-1.5 py-0.5 font-mono text-[11.5px] font-medium text-foreground",
                        "@{entry.name}"
                    }
                    if let Some(ref name) = display_name {
                        span { class: "truncate text-xs text-muted-foreground", "{name}" }
                    }
                    if let Some(ref comment) = entry.comment {
                        span { class: "truncate text-xs text-muted-foreground/80", "· {comment}" }
                    }
                }

                for diag in item_diags {
                    div {
                        class: if diag.severity == DiagnosticSeverity::Error {
                            "flex items-center gap-1 text-[11px] text-destructive"
                        } else {
                            "flex items-center gap-1 text-[11px] text-warning"
                        },
                        Icon {
                            name: if diag.severity == DiagnosticSeverity::Error {
                                IconName::AlertCircle
                            } else {
                                IconName::AlertTriangle
                            },
                            size: IconSize::Xs,
                        }
                        span { "{diag.message}" }
                    }
                }
            }

            // Action badge column
            div { class: "flex justify-end sm:justify-start",
                span { class: "inline-flex items-center gap-1.5 rounded-md border border-border bg-card px-2 py-0.5 text-[11.5px] font-medium text-muted-foreground",
                    "Bundle"
                }
            }

            // Row overflow menu
            div {
                class: "flex justify-end",
                onclick: move |evt| evt.stop_propagation(),
                DropdownMenu {
                    aria_label: menu_label,
                    DropdownItem {
                        icon: Some(IconName::ArrowUp),
                        disabled: idx == 0,
                        onclick: move |_| {
                            draft.write().move_item(item_id, -1);
                            on_edit.call(());
                        },
                        "Move up"
                    }
                    DropdownItem {
                        icon: Some(IconName::ArrowDown),
                        disabled: idx + 1 >= total,
                        onclick: move |_| {
                            draft.write().move_item(item_id, 1);
                            on_edit.call(());
                        },
                        "Move down"
                    }
                    DropdownSeparator {}
                    DropdownItem {
                        icon: Some(IconName::Trash),
                        destructive: true,
                        onclick: move |_| on_remove.call(()),
                        "Remove"
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Collapsed Scannable Clause Ledger Row
// ---------------------------------------------------------------------------

#[component]
fn ClauseLedgerRow(
    editor: Store<RuleEditorState>,
    idx: usize,
    total: usize,
    entry: RuleEntry,
    has_error: bool,
    has_warning: bool,
    on_arm_drag: EventHandler<()>,
    on_disarm_drag: EventHandler<()>,
    on_select: EventHandler<()>,
    on_duplicate: EventHandler<()>,
    on_remove: EventHandler<()>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut draft = editor.draft();
    let rule_id = entry.id;
    let idx_label = format!("{:02}", idx + 1);
    let menu_label = format!("More actions for rule {}", idx + 1);

    rsx! {
        div {
            role: "button",
            tabindex: 0,
            aria_label: "Edit rule {idx + 1}",
            onclick: move |_| on_select.call(()),
            onkeydown: move |evt| {
                if matches!(evt.key(), Key::Enter) {
                    on_select.call(());
                }
            },
            class: "ui-transition group relative grid min-h-[42px] cursor-pointer grid-cols-[48px_minmax(0,1fr)_auto_32px] items-center gap-2 border-b border-border bg-card px-4 py-1.5 hover:border-border-strong focus-visible:outline-ring sm:grid-cols-[56px_minmax(0,1fr)_104px_34px]",

            // Order column
            div { class: "flex items-center gap-1.5 text-muted-foreground",
                span {
                    title: "Drag to reorder",
                    class: "inline-flex cursor-grab text-muted-foreground/50 group-hover:text-muted-foreground active:cursor-grabbing",
                    onmousedown: move |evt| {
                        evt.stop_propagation();
                        on_arm_drag.call(());
                    },
                    onmouseup: move |evt| {
                        evt.stop_propagation();
                        on_disarm_drag.call(());
                    },
                    onclick: move |evt| evt.stop_propagation(),
                    Icon { name: IconName::GripVertical, size: IconSize::Xs }
                }
                span { class: "font-mono text-xs tabular-nums", "{idx_label}" }
                if has_error {
                    StatusDot {
                        tone: StatusTone::Destructive,
                        tooltip: Some("Rule has validation errors — click to inspect".to_owned()),
                        tooltip_side: TooltipSide::Right,
                    }
                } else if has_warning {
                    StatusDot {
                        tone: StatusTone::Warning,
                        tooltip: Some("Rule has warnings — click to inspect".to_owned()),
                        tooltip_side: TooltipSide::Right,
                    }
                }
            }

            // Scannable natural-language LogicFlow sentence strip
            div { class: "flex min-w-0 items-center gap-1.5 overflow-hidden text-xs",
                LedgerExprSummary { node: entry.root.clone(), depth: 0 }
                if let Some(comment) = entry.comment.as_deref() {
                    span { class: "hidden truncate text-[11px] text-muted-foreground/70 xl:inline",
                        "· {comment}"
                    }
                }
            }

            // Action badge column
            div { class: "flex justify-end sm:justify-start",
                ActionPill { action: entry.action }
            }

            // Row overflow menu
            div {
                class: "flex justify-end",
                onclick: move |evt| evt.stop_propagation(),
                DropdownMenu {
                    aria_label: menu_label,
                    DropdownItem {
                        icon: Some(IconName::Pencil),
                        onclick: move |_| on_select.call(()),
                        "Edit rule"
                    }
                    DropdownItem {
                        icon: Some(IconName::Copy),
                        onclick: move |_| on_duplicate.call(()),
                        "Duplicate"
                    }
                    DropdownSeparator {}
                    DropdownItem {
                        icon: Some(IconName::ArrowUp),
                        disabled: idx == 0,
                        onclick: move |_| {
                            draft.write().move_item(LedgerItemId::Rule(rule_id), -1);
                            on_edit.call(());
                        },
                        "Move up"
                    }
                    DropdownItem {
                        icon: Some(IconName::ArrowDown),
                        disabled: idx + 1 >= total,
                        onclick: move |_| {
                            draft.write().move_item(LedgerItemId::Rule(rule_id), 1);
                            on_edit.call(());
                        },
                        "Move down"
                    }
                    DropdownSeparator {}
                    DropdownItem {
                        icon: Some(IconName::Trash),
                        destructive: true,
                        onclick: move |_| on_remove.call(()),
                        "Remove rule"
                    }
                }
            }
        }
    }
}

#[component]
fn LedgerExprSummary(node: ExprNode, depth: usize) -> Element {
    // Same-kind ANY group collapses cleanly into multi-value token chips
    if let Some((kind, chips)) = node.same_kind_any_chips() {
        let (subj, tone) = matcher_subject(kind);
        let op = matcher_any_operator(kind);
        let shown: Vec<String> = chips
            .iter()
            .take(2)
            .map(|(_, val)| {
                if val.trim().is_empty() {
                    "(empty)".to_owned()
                } else {
                    val.clone()
                }
            })
            .collect();
        let extra = chips.len().saturating_sub(shown.len());

        return rsx! {
            span { class: "shrink-0 rounded-md px-1.5 py-0.5 text-[11.5px] font-medium {tone}",
                "{subj}"
            }
            span { class: "shrink-0 text-muted-foreground", "{op}" }
            for val in shown {
                span { class: "max-w-44 truncate rounded-md border border-border/80 bg-secondary/45 px-1.5 py-0.5 font-mono text-[11.5px] text-foreground",
                    "{val}"
                }
            }
            if extra > 0 {
                span { class: "shrink-0 rounded-md bg-secondary/70 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground",
                    "+{extra} more"
                }
            }
        };
    }

    match &node.kind {
        ExprKind::Wildcard => rsx! {
            span { class: "rounded-md bg-secondary/70 px-2 py-0.5 font-mono text-[11.5px] font-medium text-foreground",
                "All traffic (*)"
            }
        },
        ExprKind::Leaf(leaf) => render_ledger_leaf(leaf, false),
        ExprKind::Not(inner) => match &inner.kind {
            ExprKind::Leaf(leaf) => render_ledger_leaf(leaf, true),
            ExprKind::Group { children, .. } => rsx! {
                span { class: "shrink-0 rounded-full border border-destructive/35 bg-destructive/12 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-destructive",
                    "NOT"
                }
                span { class: "shrink-0 rounded-md border border-border bg-secondary/45 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground",
                    "({children.len()} conditions)"
                }
            },
            _ => rsx! {
                span { class: "shrink-0 rounded-full border border-destructive/35 bg-destructive/12 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-destructive",
                    "NOT"
                }
                LedgerExprSummary { node: *inner.clone(), depth: depth + 1 }
            },
        },
        ExprKind::Group {
            combinator,
            children,
        } => {
            if depth > 0 {
                let comb_tag = match combinator {
                    Combinator::All => "AND",
                    Combinator::Any => "OR",
                };
                return rsx! {
                    span { class: "shrink-0 rounded-md border border-border bg-secondary/45 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground",
                        "({children.len()} · {comb_tag})"
                    }
                };
            }

            let pill_class = match combinator {
                Combinator::All => "border-warning/30 bg-warning/12 text-warning",
                Combinator::Any => "border-primary/35 bg-primary/12 text-primary",
            };
            let pill_text = match combinator {
                Combinator::All => "AND",
                Combinator::Any => "OR",
            };
            let shown_count = children.len().min(2);
            let extra = children.len().saturating_sub(shown_count);

            rsx! {
                for (i, child) in children.iter().take(shown_count).enumerate() {
                    if i > 0 {
                        span { class: "shrink-0 rounded-full border px-1.5 py-0.5 font-mono text-[10px] font-semibold {pill_class}",
                            "{pill_text}"
                        }
                    }
                    LedgerExprSummary { node: child.clone(), depth: depth + 1 }
                }
                if extra > 0 {
                    span { class: "shrink-0 rounded-md bg-secondary/70 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground",
                        "+{extra} more"
                    }
                }
            }
        }
    }
}

fn render_ledger_leaf(leaf: &LeafData, negated: bool) -> Element {
    let (subj, tone) = matcher_subject(leaf.kind);
    let op = matcher_operator(leaf.kind, negated);
    let val_empty = leaf.value.trim().is_empty();
    let val_class = if leaf.kind == MatcherKind::RuleSet {
        "text-success"
    } else if val_empty {
        "italic text-muted-foreground"
    } else {
        "text-foreground"
    };
    let display_val = if val_empty {
        "(empty)"
    } else {
        leaf.value.as_str()
    };

    rsx! {
        span { class: "shrink-0 rounded-md px-1.5 py-0.5 text-[11.5px] font-medium {tone}",
            "{subj}"
        }
        span {
            class: if negated {
                "shrink-0 font-medium text-destructive"
            } else {
                "shrink-0 text-muted-foreground"
            },
            "{op}"
        }
        span { class: "max-w-52 truncate rounded-md border border-border/80 bg-secondary/45 px-1.5 py-0.5 font-mono text-[11.5px] {val_class}",
            "{display_val}"
        }
        for opt in &leaf.options {
            span {
                key: "{opt.dsl_name()}",
                class: "hidden shrink-0 rounded-md bg-secondary/70 px-1.5 py-0.5 font-mono text-[10.5px] text-muted-foreground md:inline",
                "{opt.dsl_name()}"
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Expanded In-Place LogicFlow Focus Surface
// ---------------------------------------------------------------------------

#[component]
fn ExpandedRuleFlow(
    editor: Store<RuleEditorState>,
    idx: usize,
    total: usize,
    entry: RuleEntry,
    line_span: Option<(usize, usize)>,
    diagnostics: BlockDiagnostics,
    available_rule_sets: Vec<String>,
    unpacked_chip_groups: Signal<HashSet<NodeId>>,
    show_done: bool,
    on_collapse: EventHandler<()>,
    on_duplicate: EventHandler<()>,
    on_remove: EventHandler<()>,
    on_edit: EventHandler<()>,
    on_input_edit: EventHandler<NodeId>,
    #[props(default)] on_jump_to_line: Option<EventHandler<(usize, usize)>>,
) -> Element {
    let mut draft = editor.draft();
    let rule_id = entry.id;
    let root_id = entry.root.id;
    let idx_label = format!("{:02}", idx + 1);
    let is_wildcard = matches!(entry.root.kind, ExprKind::Wildcard);
    let is_root_group = matches!(entry.root.kind, ExprKind::Group { .. });
    let is_chip_bar = entry.root.same_kind_any_chips().is_some()
        && !unpacked_chip_groups.read().contains(&root_id)
        && !diagnostics.rule_has_error(&entry);

    let line_jump = line_span.map(|(start, end)| {
        let label = if start == end {
            format!("L{start}")
        } else {
            format!("L{start}–{end}")
        };
        let tip = if start == end {
            format!("Jump to code line {start}")
        } else {
            format!("Jump to code lines {start}–{end}")
        };

        rsx! {
            button {
                r#type: "button",
                title: "{tip}",
                aria_label: "{tip}",
                class: "ui-transition inline-flex cursor-pointer items-center gap-1 rounded-md px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground tabular-nums hover:bg-primary/10 hover:text-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                onclick: move |_| {
                    if let Some(handler) = on_jump_to_line {
                        handler.call((start, end));
                    }
                },
                Icon { name: IconName::FileCode, size: IconSize::Xs }
                "{label}"
            }
        }
    });

    rsx! {
        div {
            role: "group",
            aria_label: "Editing rule {idx + 1}",
            class: "relative border-b border-border bg-card px-4 py-3.5 sm:px-5",
            // Focus bar header
            div { class: "mb-3 flex flex-wrap items-center justify-between gap-2",
                div { class: "flex min-w-0 items-center gap-2",
                    span { class: "rounded-md border border-primary/40 bg-primary/10 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-primary tabular-nums",
                        "#{idx_label}"
                    }
                    if let Some(comment) = entry.comment.as_deref() {
                        span { class: "truncate text-xs text-muted-foreground", "{comment}" }
                    }
                }

                div { class: "flex items-center gap-1",
                    button {
                        r#type: "button",
                        title: "Move up",
                        aria_label: "Move rule up",
                        disabled: idx == 0,
                        class: "ui-transition inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground disabled:cursor-not-allowed disabled:opacity-30",
                        onclick: move |_| {
                            draft.write().move_item(LedgerItemId::Rule(rule_id), -1);
                            on_edit.call(());
                        },
                        Icon { name: IconName::ArrowUp, size: IconSize::Xs }
                    }
                    button {
                        r#type: "button",
                        title: "Move down",
                        aria_label: "Move rule down",
                        disabled: idx + 1 >= total,
                        class: "ui-transition inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground disabled:cursor-not-allowed disabled:opacity-30",
                        onclick: move |_| {
                            draft.write().move_item(LedgerItemId::Rule(rule_id), 1);
                            on_edit.call(());
                        },
                        Icon { name: IconName::ArrowDown, size: IconSize::Xs }
                    }
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        class: "h-7 px-2 text-xs".to_owned(),
                        onclick: move |_| on_duplicate.call(()),
                        Icon { name: IconName::Copy, size: IconSize::Xs }
                        "Duplicate"
                    }
                    button {
                        r#type: "button",
                        title: "Remove rule",
                        aria_label: "Remove rule",
                        class: "ui-transition inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-destructive/15 hover:text-destructive",
                        onclick: move |_| on_remove.call(()),
                        Icon { name: IconName::Trash, size: IconSize::Xs }
                    }
                    if show_done {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            class: "h-7 px-2.5 text-xs".to_owned(),
                            onclick: move |_| on_collapse.call(()),
                            "Done"
                        }
                    }
                }
            }

            // WHEN section kicker
            div { class: "mb-2 flex flex-wrap items-center gap-2",
                span { class: "rounded-md bg-secondary/70 px-1.5 py-0.5 font-mono text-[10.5px] font-semibold tracking-wider text-muted-foreground uppercase",
                    "When"
                }
            }

            // Root LogicFlow Spine
            LogicSpine {
                LogicExprEditor {
                    editor,
                    rule_id,
                    node: entry.root.clone(),
                    is_root: true,
                    diagnostics: diagnostics.clone(),
                    available_rule_sets: available_rule_sets.clone(),
                    unpacked_chip_groups,
                    on_remove_self: None,
                    on_edit,
                    on_input_edit,
                }
            }

            // Outer WHEN footer controls
            if !is_wildcard {
                div { class: "mt-2 flex flex-wrap items-center gap-1.5 pl-10",
                    if is_root_group && !is_chip_bar {
                        button {
                            r#type: "button",
                            class: add_rail_btn_class(),
                            onclick: move |_| {
                                draft.write().add_group_child(root_id);
                                on_edit.call(());
                            },
                            Icon { name: IconName::Plus, size: IconSize::Xs }
                            "Add condition"
                        }
                        button {
                            r#type: "button",
                            class: add_rail_btn_class(),
                            onclick: move |_| {
                                draft.write().add_nested_group(rule_id, root_id);
                                on_edit.call(());
                            },
                            Icon { name: IconName::Plus, size: IconSize::Xs }
                            "Add group"
                        }
                    } else {
                        button {
                            r#type: "button",
                            class: add_rail_btn_class(),
                            onclick: move |_| {
                                draft.write().wrap_in_group(rule_id, root_id, Combinator::All);
                                on_edit.call(());
                            },
                            "+ AND"
                        }
                        button {
                            r#type: "button",
                            class: add_rail_btn_class(),
                            onclick: move |_| {
                                draft.write().wrap_in_group(rule_id, root_id, Combinator::Any);
                                on_edit.call(());
                            },
                            "+ OR"
                        }
                        button {
                            r#type: "button",
                            class: add_rail_btn_class(),
                            onclick: move |_| {
                                draft.write().add_nested_group(rule_id, root_id);
                                on_edit.call(());
                            },
                            Icon { name: IconName::Plus, size: IconSize::Xs }
                            "Add group"
                        }
                    }
                }
            }

            // THEN causal footer with 1-click semantic routing action switcher
            LogicThenBar { meta: line_jump,
                span { class: "text-xs text-muted-foreground", "Route traffic via" }
                div {
                    role: "group",
                    aria_label: "Routing action",
                    class: "inline-flex items-center gap-1 rounded-lg border border-border bg-card p-0.5",
                    for action in RouteAction::VARIANTS.iter().copied() {
                        {
                            let selected = entry.action == action;
                            let label = action.label();
                            let tone = action_segment_class(action, selected);

                            rsx! {
                                button {
                                    key: "{label}",
                                    r#type: "button",
                                    aria_pressed: selected,
                                    class: "ui-transition inline-flex h-6 cursor-pointer items-center gap-1.5 rounded-md border px-2 text-xs font-medium {tone}",
                                    onclick: move |_| {
                                        draft.write().set_rule_action(rule_id, action);
                                        on_edit.call(());
                                    },
                                    Icon { name: action_icon(action), size: IconSize::Xs }
                                    "{label}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Recursive LogicFlow Expression Primitives
// ---------------------------------------------------------------------------

#[component]
fn LogicExprEditor(
    editor: Store<RuleEditorState>,
    rule_id: RuleId,
    node: ExprNode,
    #[props(default)] is_root: bool,
    diagnostics: BlockDiagnostics,
    available_rule_sets: Vec<String>,
    mut unpacked_chip_groups: Signal<HashSet<NodeId>>,
    #[props(default)] on_remove_self: Option<EventHandler<()>>,
    on_edit: EventHandler<()>,
    on_input_edit: EventHandler<NodeId>,
) -> Element {
    let mut draft = editor.draft();
    let target_caps = editor.target_capabilities().cloned();
    let outer_id = node.id;

    // Unwrap direct NOT around a leaf or group so polarity sits cleanly inline
    let (negated, display_node) = match &node.kind {
        ExprKind::Not(inner) => (true, inner.as_ref().clone()),
        _ => (false, node.clone()),
    };
    let display_id = display_node.id;

    let collect_node_diags = |id: NodeId| -> Vec<(DiagnosticSeverity, String, Option<String>)> {
        let mut out = Vec::new();
        if outer_id != id {
            out.extend(
                diagnostics
                    .for_node(outer_id)
                    .map(|d| (d.severity, d.message.clone(), d.help.clone())),
            );
        }
        out.extend(
            diagnostics
                .for_node(id)
                .map(|d| (d.severity, d.message.clone(), d.help.clone())),
        );
        out
    };

    // Check if this node is a same-kind ANY multi-value chip bar
    let has_child_err = match &display_node.kind {
        ExprKind::Group { children, .. } => children.iter().any(|c| {
            diagnostics
                .for_node(c.id)
                .any(|d| d.severity == DiagnosticSeverity::Error)
        }),
        _ => false,
    };

    if !negated
        && !has_child_err
        && !unpacked_chip_groups.read().contains(&display_id)
        && let Some((chip_kind, chips)) = display_node.same_kind_any_chips()
    {
        let chip_diags = collect_node_diags(display_id);

        return rsx! {
            LogicNode {
                div { class: "min-w-0 flex-1 space-y-1.5",
                    ChipGroupClause {
                        editor,
                        rule_id,
                        group_id: display_id,
                        kind: chip_kind,
                        chips,
                        on_split: move |_| {
                            unpacked_chip_groups.write().insert(display_id);
                        },
                        on_remove_self,
                        on_edit,
                    }
                    DiagnosticList { diags: chip_diags }
                }
            }
        };
    }

    match &display_node.kind {
        ExprKind::Wildcard => {
            let diags = collect_node_diags(display_id);

            rsx! {
                LogicNode {
                    div { class: "min-w-0 flex-1 space-y-1.5",
                        LogicClauseRow {
                            div { class: "w-36 shrink-0 sm:w-40",
                                Select {
                                    value: "*".to_owned(),
                                    onchange: move |val: String| {
                                        if let Some(kind) = MatcherKind::from_dsl_name(&val) {
                                            draft.write().set_wildcard_to_leaf(rule_id, kind);
                                            on_edit.call(());
                                        }
                                    },
                                    SelectTrigger {
                                        aria_label: Some("Condition type".to_owned()),
                                        size: SelectSize::Sm,
                                        SelectValue {
                                            label: Some("Match all (*)".to_owned()),
                                            placeholder: "Condition",
                                        }
                                    }
                                    SelectContent {
                                        SelectGroup {
                                            for desc in MatcherKind::DESCRIPTORS {
                                                {
                                                    let opt_label = matcher_option_label(
                                                        desc.kind,
                                                        desc.label,
                                                        target_caps.as_ref(),
                                                    );
                                                    rsx! {
                                                        SelectOption {
                                                            key: "{desc.kind.dsl_name()}",
                                                            value: desc.kind.dsl_name(),
                                                            "{opt_label}"
                                                        }
                                                    }
                                                }
                                            }
                                            SelectOption { value: "*", "Match all (*)" }
                                        }
                                    }
                                }
                            }
                            span { class: "text-xs text-muted-foreground",
                                "Matches all remaining traffic (terminal fallback)"
                            }
                        }
                        DiagnosticList { diags }
                    }
                }
            }
        }
        ExprKind::Leaf(leaf) => {
            let kind = leaf.kind;
            let desc = kind.descriptor();
            let allowed_options = kind.allowed_options();
            let is_network = kind == MatcherKind::Network;
            let is_rule_set = kind == MatcherKind::RuleSet;
            let active_options = leaf.options.clone();
            let value = leaf.value.clone();
            let value_diags = collect_node_diags(display_id);
            let has_error = value_diags
                .iter()
                .any(|(sev, _, _)| *sev == DiagnosticSeverity::Error);

            let protocol_value = TransportProtocol::VARIANTS
                .iter()
                .find(|p| p.as_ref().eq_ignore_ascii_case(&value))
                .map(|p| p.as_ref().to_owned())
                .unwrap_or_else(|| value.clone());

            rsx! {
                LogicNode {
                    div { class: "min-w-0 flex-1 space-y-1.5",
                        LogicClauseRow { invalid: has_error,
                            // Matcher kind picker
                            div { class: "w-36 shrink-0 sm:w-40",
                                Select {
                                    value: kind.dsl_name().to_owned(),
                                    onchange: move |val: String| {
                                        if val == "*" && is_root && !negated {
                                            draft.write().set_rule_wildcard(rule_id);
                                        } else if let Some(next_kind) = MatcherKind::from_dsl_name(&val) {
                                            draft.write().set_leaf_kind(display_id, next_kind);
                                        }
                                        on_edit.call(());
                                    },
                                    SelectTrigger {
                                        aria_label: Some("Condition type".to_owned()),
                                        size: SelectSize::Sm,
                                        SelectValue {
                                            label: Some(desc.label.to_owned()),
                                            placeholder: "Condition",
                                        }
                                    }
                                    SelectContent {
                                        SelectGroup {
                                            for item in MatcherKind::DESCRIPTORS {
                                                {
                                                    let opt_label = matcher_option_label(
                                                        item.kind,
                                                        item.label,
                                                        target_caps.as_ref(),
                                                    );
                                                    rsx! {
                                                        SelectOption {
                                                            key: "{item.kind.dsl_name()}",
                                                            value: item.kind.dsl_name(),
                                                            "{opt_label}"
                                                        }
                                                    }
                                                }
                                            }
                                            if is_root && !negated {
                                                SelectOption { value: "*", "Match all (*)" }
                                            }
                                        }
                                    }
                                }
                            }

                            // Inline polarity toggle (is / is not)
                            button {
                                r#type: "button",
                                title: "Toggle NOT negation",
                                aria_pressed: negated,
                                class: not_toggle_class(negated),
                                onclick: move |_| {
                                    draft.write().toggle_not(rule_id, outer_id);
                                    on_edit.call(());
                                },
                                if negated { "NOT" } else { "is" }
                            }

                            // Typed value input
                            div { class: "min-w-36 flex-1",
                                if is_network {
                                    Select {
                                        value: protocol_value,
                                        onchange: move |val: String| {
                                            draft.write().update_leaf(display_id, |l| l.value = val);
                                            on_edit.call(());
                                        },
                                        SelectTrigger {
                                            aria_label: Some(desc.label.to_owned()),
                                            size: SelectSize::Sm,
                                            invalid: has_error,
                                            SelectValue { placeholder: "Protocol" }
                                        }
                                        SelectContent {
                                            SelectGroup {
                                                for proto in TransportProtocol::VARIANTS {
                                                    {
                                                        let label = proto.as_ref();
                                                        rsx! {
                                                            SelectOption {
                                                                key: "{label}",
                                                                value: label,
                                                                "{label}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else if is_rule_set && !available_rule_sets.is_empty() {
                                    Combobox {
                                        aria_label: Some(desc.label.to_owned()),
                                        value,
                                        options: available_rule_sets.clone(),
                                        placeholder: desc.placeholder.to_owned(),
                                        borderless: true,
                                        invalid: has_error,
                                        onchange: move |val: String| {
                                            draft.write().set_rule_set_leaf(display_id, val);
                                            on_edit.call(());
                                        },
                                    }
                                } else {
                                    Input {
                                        value,
                                        placeholder: desc.placeholder.to_owned(),
                                        aria_label: Some(desc.label.to_owned()),
                                        class: if has_error {
                                            "h-7 border-destructive/60 bg-transparent px-2 font-mono text-xs shadow-none focus-visible:border-destructive focus-visible:bg-background/80".to_owned()
                                        } else {
                                            "h-7 border-transparent bg-transparent px-2 font-mono text-xs shadow-none focus-visible:border-border focus-visible:bg-background/80".to_owned()
                                        },
                                        oninput: move |evt: FormEvent| {
                                            draft.write().update_leaf(display_id, |l| l.value = evt.value());
                                            on_input_edit.call(display_id);
                                        },
                                    }
                                }
                            }

                            // Allowed modifier option pill toggles
                            for &opt in allowed_options {
                                {
                                    let is_active = active_options.contains(&opt);
                                    let opt_desc = opt.descriptor();

                                    rsx! {
                                        button {
                                            key: "{opt.dsl_name()}",
                                            r#type: "button",
                                            aria_pressed: is_active,
                                            title: "{opt_desc.description}",
                                            class: if is_active {
                                                "ui-transition shrink-0 cursor-pointer rounded-md border border-primary/35 bg-primary/12 px-1.5 py-0.5 font-mono text-[10.5px] font-medium text-primary"
                                            } else {
                                                "ui-transition shrink-0 cursor-pointer rounded-md border border-border bg-secondary/40 px-1.5 py-0.5 font-mono text-[10.5px] text-muted-foreground hover:text-foreground"
                                            },
                                            onclick: move |_| {
                                                draft.write().update_leaf(display_id, |l| l.toggle_option(opt));
                                                on_edit.call(());
                                            },
                                            "{opt_desc.label}"
                                        }
                                    }
                                }
                            }

                            // Remove clause button inside groups
                            if let Some(on_remove) = on_remove_self {
                                button {
                                    r#type: "button",
                                    title: "Remove condition",
                                    aria_label: "Remove condition",
                                    class: "ui-transition inline-flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-destructive/15 hover:text-destructive",
                                    onclick: move |_| on_remove.call(()),
                                    Icon { name: IconName::Close, size: IconSize::Xs }
                                }
                            }
                        }

                        DiagnosticList { diags: value_diags }
                    }
                }
            }
        }
        ExprKind::Group {
            combinator,
            children,
        } => {
            let combinator = *combinator;
            let connector_kind = match combinator {
                Combinator::All => LogicConnectorKind::And,
                Combinator::Any => LogicConnectorKind::Or,
            };
            let next_combinator = combinator.toggle();
            let child_count = children.len();
            let toggle_hint = format!(
                "Click to switch group from {} to {}",
                combinator.label(),
                next_combinator.label()
            );

            let children_nodes = rsx! {
                for (c_idx, child) in children.iter().enumerate() {
                    {
                        let child_id = child.id;
                        let toggle_hint_i = toggle_hint.clone();

                        rsx! {
                            div { key: "branch-{display_id.0}-{child_id.0}", class: "contents",
                                if c_idx > 0 {
                                    LogicConnector {
                                        kind: connector_kind,
                                        aria_label: Some(toggle_hint_i.clone()),
                                        title: Some(toggle_hint_i),
                                        onclick: move |_| {
                                            draft.write().set_group_combinator(display_id, next_combinator);
                                            on_edit.call(());
                                        },
                                    }
                                }
                                LogicExprEditor {
                                    editor,
                                    rule_id,
                                    node: child.clone(),
                                    is_root: false,
                                    diagnostics: diagnostics.clone(),
                                    available_rule_sets: available_rule_sets.clone(),
                                    unpacked_chip_groups,
                                    on_remove_self: Some(EventHandler::new(move |_| {
                                        draft.write().remove_group_child(rule_id, display_id, child_id);
                                        on_edit.call(());
                                    })),
                                    on_edit,
                                    on_input_edit,
                                }
                            }
                        }
                    }
                }
            };

            let group_diags = collect_node_diags(display_id);

            // Root group renders directly on the rule's outer `LogicSpine` unless negated
            if is_root && !negated {
                return rsx! {
                    {children_nodes}
                    if !group_diags.is_empty() {
                        div { class: "pl-10 pt-1",
                            DiagnosticList { diags: group_diags }
                        }
                    }
                };
            }

            let badge = format!(
                "{child_count} condition{} · {}",
                if child_count == 1 { "" } else { "s" },
                match combinator {
                    Combinator::All => "ALL",
                    Combinator::Any => "ANY",
                }
            );

            let group_header_actions = rsx! {
                button {
                    r#type: "button",
                    title: "Wrap or unwrap group with NOT",
                    class: not_toggle_class(negated),
                    onclick: move |_| {
                        draft.write().toggle_not(rule_id, outer_id);
                        on_edit.call(());
                    },
                    if negated { "NOT" } else { "Wrap NOT" }
                }
                if let Some(on_remove) = on_remove_self {
                    button {
                        r#type: "button",
                        title: "Remove group",
                        aria_label: "Remove group",
                        class: "ui-transition inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-destructive/15 hover:text-destructive",
                        onclick: move |_| on_remove.call(()),
                        Icon { name: IconName::Close, size: IconSize::Xs }
                    }
                }
            };

            let group_footer = rsx! {
                button {
                    r#type: "button",
                    class: add_rail_btn_class(),
                    onclick: move |_| {
                        draft.write().add_group_child(display_id);
                        on_edit.call(());
                    },
                    Icon { name: IconName::Plus, size: IconSize::Xs }
                    "Add condition"
                }
                button {
                    r#type: "button",
                    class: add_rail_btn_class(),
                    onclick: move |_| {
                        draft.write().add_nested_group(rule_id, display_id);
                        on_edit.call(());
                    },
                    Icon { name: IconName::Plus, size: IconSize::Xs }
                    "Add group"
                }
            };

            rsx! {
                LogicNode {
                    div { class: "min-w-0 flex-1 space-y-1.5",
                        LogicGroup {
                            title: "Group".to_owned(),
                            badge: Some(badge),
                            negated,
                            header_actions: Some(group_header_actions),
                            footer: Some(group_footer),
                            LogicSpine { {children_nodes} }
                        }
                        DiagnosticList { diags: group_diags }
                    }
                }
            }
        }
        ExprKind::Not(_) => rsx! {},
    }
}

// ---------------------------------------------------------------------------
// LogicFlow Multi-Value Chip Row (same-kind ANY groups)
// ---------------------------------------------------------------------------

#[component]
fn ChipGroupClause(
    editor: Store<RuleEditorState>,
    rule_id: RuleId,
    group_id: NodeId,
    kind: MatcherKind,
    chips: Vec<(NodeId, String)>,
    on_split: EventHandler<()>,
    #[props(default)] on_remove_self: Option<EventHandler<()>>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut draft = editor.draft();
    let mut pending = use_signal(String::new);
    let desc = kind.descriptor();
    let op = matcher_any_operator(kind);
    let pending_val = pending.read().clone();

    let mut commit_chip = move || {
        let raw = pending.read().trim().to_owned();

        if raw.is_empty() {
            return;
        }

        draft.write().append_chip_to_group(group_id, kind, raw);
        pending.set(String::new());
        on_edit.call(());
    };

    rsx! {
        LogicClauseRow {
            span { class: "shrink-0 rounded-md px-2 py-0.5 text-xs font-medium {matcher_subject(kind).1}",
                "{desc.label}"
            }
            span { class: "shrink-0 rounded-md bg-secondary/60 px-1.5 py-0.5 text-[11px] text-muted-foreground",
                "{op}"
            }

            div { class: "flex min-w-0 flex-1 flex-wrap items-center gap-1.5",
                for (chip_id, value) in chips {
                    span {
                        key: "{chip_id.0}",
                        class: "inline-flex h-6 items-center gap-1 rounded-md border border-border-strong/70 bg-secondary/60 pl-2 pr-1 font-mono text-[11.5px] text-foreground",
                        span { class: "max-w-44 truncate", "{value}" }
                        button {
                            r#type: "button",
                            aria_label: "Remove {value}",
                            class: "ui-transition inline-flex h-4 w-4 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-destructive/15 hover:text-destructive",
                            onclick: move |_| {
                                draft.write().remove_group_child(rule_id, group_id, chip_id);
                                on_edit.call(());
                            },
                            Icon { name: IconName::Close, size: IconSize::Xs }
                        }
                    }
                }

                // Inline quick chip input
                div { class: "inline-flex items-center gap-1",
                    input {
                        r#type: "text",
                        value: "{pending_val}",
                        placeholder: "+ {desc.placeholder}",
                        aria_label: "Add value to {desc.label}",
                        class: "h-6 w-32 rounded-md border border-dashed border-border-strong bg-transparent px-2 font-mono text-[11.5px] text-foreground placeholder:text-muted-foreground/70 focus:border-primary focus:outline-none",
                        oninput: move |evt| pending.set(evt.value()),
                        onkeydown: move |evt| {
                            if evt.key() == Key::Enter {
                                evt.prevent_default();
                                commit_chip();
                            }
                        },
                    }
                    if !pending_val.trim().is_empty() {
                        button {
                            r#type: "button",
                            class: "ui-transition inline-flex h-6 cursor-pointer items-center rounded-md bg-primary/15 px-1.5 text-[11px] font-medium text-primary hover:bg-primary/25",
                            onclick: move |_| commit_chip(),
                            "Add"
                        }
                    }
                }
            }

            button {
                r#type: "button",
                title: "Edit as separate condition rows",
                class: "ui-transition shrink-0 cursor-pointer rounded-md px-1.5 py-0.5 text-[11px] text-muted-foreground hover:bg-secondary hover:text-foreground",
                onclick: move |_| on_split.call(()),
                "Split rows"
            }

            if let Some(on_remove) = on_remove_self {
                button {
                    r#type: "button",
                    title: "Remove group",
                    aria_label: "Remove group",
                    class: "ui-transition inline-flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-destructive/15 hover:text-destructive",
                    onclick: move |_| on_remove.call(()),
                    Icon { name: IconName::Close, size: IconSize::Xs }
                }
            }
        }
    }
}

#[component]
fn DiagnosticList(diags: Vec<(DiagnosticSeverity, String, Option<String>)>) -> Element {
    if diags.is_empty() {
        return rsx! {};
    }

    rsx! {
        div { class: "space-y-0.5 pl-1",
            for (severity, msg, help) in diags {
                p {
                    class: if severity == DiagnosticSeverity::Warning {
                        "text-xs text-warning"
                    } else {
                        "text-xs text-destructive"
                    },
                    "{msg}"
                    if let Some(hint) = help {
                        span { class: "ml-1.5 text-muted-foreground", "({hint})" }
                    }
                }
            }
        }
    }
}

#[component]
fn ActionPill(action: RouteAction) -> Element {
    let label = action.label();
    let tone = match action {
        RouteAction::Proxy => "border-primary/30 bg-card text-primary",
        RouteAction::Direct => "border-success/30 bg-card text-success",
        RouteAction::Reject => "border-destructive/30 bg-card text-destructive",
    };

    rsx! {
        span { class: "inline-flex h-6 items-center gap-1.5 rounded-md border px-2 text-[11.5px] font-medium {tone}",
            Icon { name: action_icon(action), size: IconSize::Xs }
            "{label}"
        }
    }
}

// ---------------------------------------------------------------------------
// Semantic styling & natural-language grammar helpers
// ---------------------------------------------------------------------------

fn matcher_subject(kind: MatcherKind) -> (&'static str, &'static str) {
    match kind {
        MatcherKind::DomainSuffix
        | MatcherKind::Domain
        | MatcherKind::DomainKeyword
        | MatcherKind::DomainRegex => ("Domain", "bg-primary/12 text-primary"),
        MatcherKind::RuleSet => ("Rule-set", "bg-success/12 text-success"),
        MatcherKind::IpCidr => ("IP / CIDR", "bg-secondary/80 text-foreground"),
        MatcherKind::SrcIpCidr => ("Source IP", "bg-secondary/80 text-foreground"),
        MatcherKind::DstPort => ("Dst port", "bg-secondary/80 text-foreground"),
        MatcherKind::SrcPort => ("Src port", "bg-secondary/80 text-foreground"),
        MatcherKind::Network => ("Network", "bg-secondary/80 text-foreground"),
        MatcherKind::ProcessName => ("Process", "bg-secondary/80 text-foreground"),
    }
}

fn matcher_operator(kind: MatcherKind, negated: bool) -> &'static str {
    match (kind, negated) {
        (MatcherKind::DomainSuffix, false) => "ends with",
        (MatcherKind::DomainSuffix, true) => "does not end with",
        (MatcherKind::Domain, false) => "equals",
        (MatcherKind::Domain, true) => "is not",
        (MatcherKind::DomainKeyword, false) => "contains",
        (MatcherKind::DomainKeyword, true) => "does not contain",
        (MatcherKind::DomainRegex, false) => "matches regex",
        (MatcherKind::DomainRegex, true) => "does not match regex",
        (MatcherKind::IpCidr | MatcherKind::SrcIpCidr, false) => "in range",
        (MatcherKind::IpCidr | MatcherKind::SrcIpCidr, true) => "outside range",
        (MatcherKind::DstPort | MatcherKind::SrcPort | MatcherKind::ProcessName, false) => "equals",
        (MatcherKind::DstPort | MatcherKind::SrcPort | MatcherKind::ProcessName, true) => "is not",
        (MatcherKind::Network, false) => "is",
        (MatcherKind::Network, true) => "is not",
        (MatcherKind::RuleSet, false) => "matches",
        (MatcherKind::RuleSet, true) => "excludes",
    }
}

fn matcher_any_operator(kind: MatcherKind) -> &'static str {
    match kind {
        MatcherKind::DomainSuffix => "ends with any of",
        MatcherKind::DomainKeyword => "contains any of",
        MatcherKind::DomainRegex => "matches any regex",
        MatcherKind::IpCidr | MatcherKind::SrcIpCidr => "in any range",
        MatcherKind::RuleSet => "matches any of",
        _ => "is any of",
    }
}

fn action_segment_class(action: RouteAction, selected: bool) -> &'static str {
    if !selected {
        return "border-transparent text-muted-foreground hover:bg-secondary/60 hover:text-foreground";
    }

    match action {
        RouteAction::Proxy => "border-primary/35 bg-card text-primary",
        RouteAction::Direct => "border-success/35 bg-card text-success",
        RouteAction::Reject => "border-destructive/35 bg-card text-destructive",
    }
}

fn not_toggle_class(active: bool) -> &'static str {
    if active {
        "ui-transition shrink-0 cursor-pointer rounded-md border border-destructive/45 bg-destructive/15 px-2 py-0.5 font-mono text-[11px] font-semibold text-destructive"
    } else {
        "ui-transition shrink-0 cursor-pointer rounded-md border border-border bg-secondary/45 px-2 py-0.5 font-mono text-[11px] text-muted-foreground hover:border-border-strong hover:text-foreground"
    }
}

fn add_rail_btn_class() -> &'static str {
    "ui-transition inline-flex h-6 cursor-pointer items-center gap-1 rounded-md border border-dashed border-border-strong/80 px-2 text-[11.5px] font-medium text-muted-foreground hover:border-primary/50 hover:bg-primary/8 hover:text-foreground"
}

fn matcher_option_label(
    kind: MatcherKind,
    base_label: &str,
    caps: Option<&RuleCapabilities>,
) -> String {
    if caps.is_some_and(|c| !c.supports_matcher(kind)) {
        format!("{base_label} (unsupported)")
    } else {
        base_label.to_owned()
    }
}
