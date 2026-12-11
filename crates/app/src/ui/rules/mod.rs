mod code;
mod diagnostics;
mod draft;
mod visual;

use std::collections::HashMap;

use dioxus::prelude::*;
use domain::{BundleItem, RuleCapabilities};
use dsl_cst::ast::DocumentNode;
use dsl_fmt::format_bundle_items;
use dsl_ide::{
    Analysis, DiagnosticSeverity, IdeContext, IncrementalCst, LineIndex, analyze_incremental,
    format_cst,
};
use rules_opt::{CanonicalId, WorkspaceResolver};
use strum::{AsRefStr, EnumString};
use ui_kit::{
    AddonAlign, Button, ButtonGroup, ButtonSize, ButtonVariant, EditorReveal, Icon, IconName,
    IconSize, InputGroup, InputGroupAddon, InputGroupInput, Popover, PopoverAlign, ResizableSplit,
    ToggleGroup, ToggleGroupItem, Tooltip, TooltipSide, use_grouped_history, use_media_query,
};

use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt};

use code::CodeModePanel;
use diagnostics::StudioFooter;
use draft::{DraftDocument, NodeId, RuleId};
use visual::VisualModePanel;

fn format_editor_counts(rule_count: usize, include_count: usize) -> String {
    match (include_count, rule_count) {
        (0, r) => format!("{r} {}", if r == 1 { "rule" } else { "rules" }),
        (b, 0) => format!("{b} {}", if b == 1 { "bundle" } else { "bundles" }),
        (b, r) => format!(
            "{b} {} · {r} {}",
            if b == 1 { "bundle" } else { "bundles" },
            if r == 1 { "rule" } else { "rules" },
        ),
    }
}

#[component]
fn IncludeBundlePicker(
    editor: Store<RuleEditorState>,
    available_bundles: Vec<String>,
    #[props(default)] button_class: String,
    on_select: EventHandler<String>,
) -> Element {
    let mut open = use_signal(|| false);
    let mut query = use_signal(String::new);

    if available_bundles.is_empty() {
        return rsx! {};
    }

    let bundle_meta: HashMap<String, (String, String)> = try_use_context::<ConsoleCache>()
        .map(|cache| {
            cache
                .data
                .bundles()
                .read()
                .iter()
                .map(|b| (b.slug.clone(), (b.name.clone(), b.description.clone())))
                .collect()
        })
        .unwrap_or_default();

    let needle = query.read().trim().to_lowercase();
    let matches: Vec<_> = available_bundles
        .into_iter()
        .filter(|slug| {
            format!("@{slug}").to_lowercase().contains(&needle)
                || bundle_meta.get(slug).is_some_and(|(name, description)| {
                    name.to_lowercase().contains(&needle)
                        || description.to_lowercase().contains(&needle)
                })
        })
        .collect();

    let is_open = *open.read();

    rsx! {
        Popover {
            open: is_open,
            onopenchange: move |next| open.set(next),
            align: PopoverAlign::End,
            content_class: "w-72 p-1.5".to_owned(),
            trigger: rsx! {
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    class: button_class,
                    onclick: move |_| {
                        let next = !*open.read();
                        query.set(String::new());
                        open.set(next);
                    },
                    Icon { name: IconName::Bundles, size: IconSize::Sm }
                    "Include bundle"
                    Icon { name: IconName::ChevronDown, size: IconSize::Xs }
                }
            },
            input {
                r#type: "search",
                value: "{query}",
                placeholder: "Search bundles…",
                aria_label: "Search bundles",
                class: "surface-input mb-1 h-8 w-full rounded-md border border-border px-2 text-xs text-foreground focus-visible:outline-ring",
                onmounted: move |evt| async move { let _ = evt.set_focus(true).await; },
                oninput: move |evt: FormEvent| query.set(evt.value()),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Enter { evt.prevent_default(); }
                },
            }
            div { class: "max-h-72 space-y-0.5 overflow-y-auto",
                div { class: "px-2 py-1 text-[11px] font-medium text-muted-foreground",
                    "Insert `@bundle` include"
                }
                if matches.is_empty() {
                    p { class: "p-2 text-xs text-muted-foreground", "No matching bundles" }
                }
                for slug in matches {
                    {
                        let included = editor.draft().with(|d| d.has_include(&slug));
                        let (title, desc) = bundle_meta
                            .get(&slug)
                            .cloned()
                            .unwrap_or_else(|| (slug.clone(), String::new()));
                        let slug_click = slug.clone();

                        rsx! {
                            button {
                                key: "{slug}",
                                r#type: "button",
                                disabled: included,
                                class: "ui-transition flex w-full cursor-pointer items-start justify-between gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-accent disabled:cursor-default disabled:opacity-55",
                                onclick: move |_| {
                                    on_select.call(slug_click.clone());
                                    open.set(false);
                                },
                                div { class: "min-w-0 flex-1 space-y-0.5",
                                    div { class: "flex items-center gap-1.5",
                                        span { class: "truncate text-xs font-medium text-foreground",
                                            "{title}"
                                        }
                                        code { class: "shrink-0 font-mono text-[10.5px] text-primary",
                                            "@{slug}"
                                        }
                                    }
                                    if !desc.is_empty() {
                                        p { class: "truncate text-[11px] text-muted-foreground",
                                            "{desc}"
                                        }
                                    }
                                }
                                if included {
                                    span { class: "inline-flex shrink-0 items-center gap-1 text-[10.5px] font-medium text-muted-foreground",
                                        Icon { name: IconName::Check, size: IconSize::Xs }
                                        "Included"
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditGroup {
    CodeInput,
    LeafValue(NodeId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum EditorMode {
    #[default]
    Split,
    Visual,
    Code,
}

#[component]
fn EditorLayoutSwitcher(
    mode: EditorMode,
    split_enabled: bool,
    onselect: EventHandler<EditorMode>,
) -> Element {
    rsx! {
        ToggleGroup { aria_label: "Editor layout".to_owned(),
            if split_enabled {
                Tooltip { content: "Split view".to_owned(), side: TooltipSide::Bottom,
                    ToggleGroupItem {
                        active: mode == EditorMode::Split,
                        aria_label: Some("Split view".to_owned()),
                        class: "h-6 w-7 justify-center px-0".to_owned(),
                        onclick: move |_| onselect.call(EditorMode::Split),
                        Icon { name: IconName::LayoutSplit, size: IconSize::Sm }
                    }
                }
            }
            Tooltip { content: "Visual only".to_owned(), side: TooltipSide::Bottom,
                ToggleGroupItem {
                    active: mode == EditorMode::Visual,
                    aria_label: Some("Visual only".to_owned()),
                    class: "h-6 w-7 justify-center px-0".to_owned(),
                    onclick: move |_| onselect.call(EditorMode::Visual),
                    Icon { name: IconName::Blocks, size: IconSize::Sm }
                }
            }
            Tooltip { content: "Code only".to_owned(), side: TooltipSide::Bottom,
                ToggleGroupItem {
                    active: mode == EditorMode::Code,
                    aria_label: Some("Code only".to_owned()),
                    class: "h-6 w-7 justify-center px-0".to_owned(),
                    onclick: move |_| onselect.call(EditorMode::Code),
                    Icon { name: IconName::FileCode, size: IconSize::Sm }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct StudioControls {
    mode: EditorMode,
    narrow: bool,
    can_undo: bool,
    can_redo: bool,
    undo: Callback<()>,
    redo: Callback<()>,
    set_layout: Callback<EditorMode>,
}

#[component]
pub(crate) fn StudioToolbar(controls: StudioControls) -> Element {
    rsx! {
        ButtonGroup {
            Tooltip { content: "Undo last rule edit".to_owned(), side: TooltipSide::Bottom,
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    class: "h-7 px-2".to_owned(),
                    disabled: !controls.can_undo,
                    aria_label: Some("Undo".to_owned()),
                    onclick: move |_| controls.undo.call(()),
                    Icon { name: IconName::Undo, size: IconSize::Sm }
                }
            }
            Tooltip { content: "Redo rule edit".to_owned(), side: TooltipSide::Bottom,
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    class: "h-7 px-2".to_owned(),
                    disabled: !controls.can_redo,
                    aria_label: Some("Redo".to_owned()),
                    onclick: move |_| controls.redo.call(()),
                    Icon { name: IconName::Redo, size: IconSize::Sm }
                }
            }
        }
        EditorLayoutSwitcher {
            mode: controls.mode,
            split_enabled: !controls.narrow,
            onselect: controls.set_layout,
        }
    }
}

#[derive(Store)]
pub(super) struct RuleEditorState {
    draft: DraftDocument,
    cst: IncrementalCst,
    applied_revision: u64,
    resolver: WorkspaceResolver,
    document_id: Option<CanonicalId>,
    available_rule_sets: Vec<String>,
    available_bundles: Vec<String>,
    target_capabilities: Option<RuleCapabilities>,
}

fn ide_ctx<'a>(
    resolver: &'a WorkspaceResolver,
    from: Option<&'a CanonicalId>,
    caps: Option<&'a RuleCapabilities>,
) -> IdeContext<'a> {
    IdeContext {
        resolver,
        from,
        target_capabilities: caps,
        ..IdeContext::default()
    }
}

impl RuleEditorState {
    fn new(
        initial_items: &[BundleItem],
        sync_revision: u64,
        resolver: WorkspaceResolver,
        document_id: Option<CanonicalId>,
        available_rule_sets: Vec<String>,
        available_bundles: Vec<String>,
        target_capabilities: Option<RuleCapabilities>,
    ) -> Self {
        let formatted = format_bundle_items(initial_items);
        let cst = IncrementalCst::new(&formatted);

        Self {
            draft: DraftDocument::from_bundle_items(initial_items),
            cst,
            applied_revision: sync_revision,
            resolver,
            document_id,
            available_rule_sets,
            available_bundles,
            target_capabilities,
        }
    }
}

fn analysis_to_result(analysis: &Analysis) -> Result<Vec<BundleItem>, String> {
    if !analysis.has_errors() {
        return Ok(analysis.items.clone());
    }

    let first_msg = analysis
        .diagnostics
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message.as_str())
        .unwrap_or("invalid rule");

    Err(format!(
        "Fix {} DSL error(s): {first_msg}",
        analysis.error_count()
    ))
}

#[store]
impl<Lens> Store<RuleEditorState, Lens> {
    fn sync_context(
        &mut self,
        next_resolver: WorkspaceResolver,
        next_doc_id: Option<CanonicalId>,
        next_sets: Vec<String>,
        next_bundles: Vec<String>,
        next_caps: Option<RuleCapabilities>,
    ) {
        if *self.resolver().peek() == next_resolver
            && *self.document_id().peek() == next_doc_id
            && *self.available_rule_sets().peek() == next_sets
            && *self.available_bundles().peek() == next_bundles
            && *self.target_capabilities().peek() == next_caps
        {
            return;
        }

        self.resolver().set(next_resolver);
        self.document_id().set(next_doc_id);
        self.available_rule_sets().set(next_sets);
        self.available_bundles().set(next_bundles);
        self.target_capabilities().set(next_caps);
    }

    fn sync_external_items(&mut self, sync_revision: u64, items: &[BundleItem]) {
        if sync_revision == *self.applied_revision().peek() {
            return;
        }

        self.applied_revision().set(sync_revision);

        let formatted = format_bundle_items(items);
        self.draft().set(DraftDocument::from_bundle_items(items));

        self.cst().write().update(&formatted);
    }

    fn sync_draft_to_code(&mut self) {
        let formatted = self.draft().with(|d| d.to_code());
        self.cst().write().update(&formatted);
    }

    fn validate_draft(&mut self) -> Result<Vec<BundleItem>, String> {
        self.sync_draft_to_code();

        let resolver_store = self.resolver();
        let doc_id_store = self.document_id();
        let caps_store = self.target_capabilities();
        let cst_store = self.cst();
        let resolver = resolver_store.read();
        let doc_id = doc_id_store.read();
        let caps = caps_store.read();
        let cst = cst_store.read();
        let ctx = ide_ctx(&resolver, doc_id.as_ref(), caps.as_ref());
        let analysis = analyze_incremental(&cst, &ctx);
        let diagnostics = self
            .draft()
            .read()
            .map_analysis_diagnostics(cst.root(), &analysis);

        if let Some(first) = diagnostics.first_error() {
            Err(format!(
                "Fix {} rule error(s): {}",
                diagnostics.error_count(),
                first.message
            ))
        } else {
            Ok(analysis.items)
        }
    }

    fn update_code(&mut self, next: String) -> Result<Vec<BundleItem>, String> {
        let resolver = self.resolver().cloned();
        let doc_id = self.document_id().cloned();
        let caps = self.target_capabilities().cloned();
        let (analysis, maybe_draft) = self.cst().with_mut(|session| {
            session.update(&next);

            let ctx = ide_ctx(&resolver, doc_id.as_ref(), caps.as_ref());
            let analysis = analyze_incremental(session, &ctx);
            let synced_draft = if !analysis.has_errors() {
                DraftDocument::from_cst(session.source(), session.root())
            } else {
                None
            };
            (analysis, synced_draft)
        });

        if let Some(next_draft) = maybe_draft {
            self.draft().set(next_draft);
        }

        analysis_to_result(&analysis)
    }

    fn format_code(&mut self) -> Option<Vec<BundleItem>> {
        let formatted = self
            .cst()
            .with(|session| format_cst(session.source(), session.root()));
        self.update_code(formatted).ok()
    }

    fn add_empty_rule(&mut self) -> (RuleId, Result<Vec<BundleItem>, String>) {
        let id = self.draft().write().add_empty_rule();
        (id, self.validate_draft())
    }

    fn add_include(&mut self, slug: &str) -> Result<Vec<BundleItem>, String> {
        self.draft().write().add_include(slug);
        self.validate_draft()
    }

    fn current_source(&self) -> String {
        self.cst().read().source().to_owned()
    }
}

#[component]
pub fn RuleStudio(
    initial_items: Vec<BundleItem>,
    #[props(default)] sync_revision: u64,
    #[props(default)] document_id: Option<CanonicalId>,
    #[props(default)] available_rule_sets: Vec<String>,
    #[props(default)] available_bundles: Vec<String>,
    #[props(default)] target_capabilities: Option<RuleCapabilities>,
    compatibility_targets: Vec<(String, RuleCapabilities)>,
    #[props(default)] initial_layout: Option<EditorMode>,
    #[props(default)] on_layout_change: Option<EventHandler<EditorMode>>,
    #[props(default)] initial_filter: String,
    #[props(default)] on_filter_change: Option<EventHandler<String>>,
    #[props(default)] initial_reveal_item: Option<usize>,
    #[props(default = 480.0)] default_right_px: f64,
    #[props(default = Some("buh-bundle-studio-split"))] split_storage_key: Option<&'static str>,
    #[props(default = "Routing rules".to_owned())] aria_label: String,
    onchange: EventHandler<Result<Vec<BundleItem>, String>>,
) -> Element {
    let cache = try_use_context::<ConsoleCache>();
    let current_resolver = move || cache.map(|c| c.resolver()).unwrap_or_default();

    let mut editor = use_store(|| {
        RuleEditorState::new(
            &initial_items,
            sync_revision,
            current_resolver(),
            document_id.clone(),
            available_rule_sets.clone(),
            available_bundles.clone(),
            target_capabilities.clone(),
        )
    });
    let mut history =
        use_grouped_history::<String, EditGroup>(|| format_bundle_items(&initial_items));
    let mut last_sync_rev = use_signal(|| sync_revision);
    let mut layout = use_signal(|| initial_layout.unwrap_or(EditorMode::Split));
    let mut active_rule = use_signal(|| None::<RuleId>);
    let mut expand_all = use_signal(|| false);
    let mut rule_filter = use_signal(move || initial_filter);
    let mut reveal = use_signal(|| Option::<EditorReveal>::None);
    let mut reveal_seq = use_signal(|| 0u64);
    let mut applied_initial_reveal = use_signal(|| false);
    let is_narrow = use_media_query("(max-width: 1279px)");

    use_effect(use_reactive!(|(initial_reveal_item,)| {
        if *applied_initial_reveal.peek() {
            return;
        }

        let Some(item_idx) = initial_reveal_item else {
            return;
        };

        let line_span = {
            let cst = editor.cst();
            let session = cst.read();
            statement_line_spans(&session).nth(item_idx)
        };

        if let Some((start_line, end_line)) = line_span {
            applied_initial_reveal.set(true);
            let next_seq = *reveal_seq.peek() + 1;
            reveal_seq.set(next_seq);
            reveal.set(Some(EditorReveal {
                seq: next_seq,
                start_line,
                end_line,
            }));
        }
    }));

    let doc_id_for_ctx = document_id.clone();
    let sets_for_ctx = available_rule_sets.clone();
    let bundles_for_ctx = available_bundles.clone();
    let caps_for_ctx = target_capabilities.clone();
    use_effect(use_reactive!(|(
        doc_id_for_ctx,
        sets_for_ctx,
        bundles_for_ctx,
        caps_for_ctx,
    )| {
        let next_resolver = cache.map(|c| c.resolver()).unwrap_or_default();
        editor.sync_context(
            next_resolver,
            doc_id_for_ctx,
            sets_for_ctx,
            bundles_for_ctx,
            caps_for_ctx,
        );
    }));

    use_effect(use_reactive!(|(sync_revision, initial_items)| {
        editor.sync_external_items(sync_revision, &initial_items);
        if *last_sync_rev.peek() != sync_revision {
            last_sync_rev.set(sync_revision);
            history.reset(format_bundle_items(&initial_items));
            active_rule.set(None);
        }
    }));

    let show_compatibility = use_signal(|| true);
    let base_analysis = use_memo(move || {
        let cst_store = editor.cst();
        let resolver_store = editor.resolver();
        let doc_id_store = editor.document_id();
        let cst = cst_store.read();
        let resolver = resolver_store.read();
        let doc_id = doc_id_store.read();
        let ctx = ide_ctx(&resolver, doc_id.as_ref(), None);

        analyze_incremental(&cst, &ctx)
    });

    let report = use_memo(use_reactive!(|(compatibility_targets,)| {
        diagnostics::report_with_analysis(
            &editor.cst().read(),
            &base_analysis.read(),
            &*editor.resolver().read(),
            editor.document_id().read().as_ref(),
            &compatibility_targets,
        )
    }));

    let visual_diagnostics = use_memo(move || {
        let cst_store = editor.cst();
        let resolver_store = editor.resolver();
        let doc_id_store = editor.document_id();
        let caps_store = editor.target_capabilities();
        let cst = cst_store.read();
        let resolver = resolver_store.read();
        let doc_id = doc_id_store.read();
        let caps = caps_store.read();

        if caps.is_some() {
            let ctx = ide_ctx(&resolver, doc_id.as_ref(), caps.as_ref());
            let target_analysis = analyze_incremental(&cst, &ctx);
            editor
                .draft()
                .read()
                .map_analysis_diagnostics(cst.root(), &target_analysis)
        } else {
            editor
                .draft()
                .read()
                .map_analysis_diagnostics(cst.root(), &base_analysis.read())
        }
    });

    let emit_from_draft = move |_| {
        let res = editor.validate_draft();
        history.push(editor.current_source());
        onchange.call(res);
    };

    let emit_leaf_input = move |node_id: NodeId| {
        let res = editor.validate_draft();
        history.push_grouped(editor.current_source(), Some(EditGroup::LeafValue(node_id)));
        onchange.call(res);
    };

    let on_code_input = move |next: String| {
        history.push_grouped(next.clone(), Some(EditGroup::CodeInput));
        onchange.call(editor.update_code(next));
    };

    let on_format_code = move |_| {
        if let Some(rules) = editor.format_code() {
            history.push(editor.current_source());
            onchange.call(Ok(rules));
        }
    };

    let do_undo = use_callback(move |()| {
        if let Some(prev) = history.undo() {
            onchange.call(editor.update_code(prev));
        }
    });

    let do_redo = use_callback(move |()| {
        if let Some(next) = history.redo() {
            onchange.call(editor.update_code(next));
        }
    });

    let source = editor.cst().read().source().to_owned();
    let can_undo = history.can_undo();
    let can_redo = history.can_redo();
    let narrow = *is_narrow.read();
    let raw_layout = *layout.read();
    let effective_layout = if narrow && raw_layout == EditorMode::Split {
        EditorMode::Visual
    } else {
        raw_layout
    };
    let filter_text = rule_filter.read().clone();
    let rule_count = editor.draft().read().rule_count();
    let studio_picker_bundles = editor.available_bundles().read().clone();
    let current_reveal = *reveal.read();

    let set_layout = use_callback(move |next: EditorMode| {
        layout.set(next);
        if let Some(handler) = on_layout_change {
            handler.call(next);
        }
    });

    let on_jump_to_line = EventHandler::new(move |(start_line, end_line): (usize, usize)| {
        if *layout.peek() == EditorMode::Visual || narrow {
            set_layout.call(if narrow {
                EditorMode::Code
            } else {
                EditorMode::Split
            });
        }
        let next_seq = *reveal_seq.peek() + 1;
        reveal_seq.set(next_seq);
        reveal.set(Some(EditorReveal {
            seq: next_seq,
            start_line,
            end_line,
        }));
    });

    let controls = StudioControls {
        mode: effective_layout,
        narrow,
        can_undo,
        can_redo,
        undo: do_undo,
        redo: do_redo,
        set_layout,
    };
    let mut toolbar = use_context::<Signal<Option<StudioControls>>>();
    use_effect(use_reactive!(|(controls,)| toolbar.set(Some(controls))));
    use_drop(move || {
        if toolbar.peek().is_some_and(|active| active.undo == do_undo) {
            toolbar.set(None);
        }
    });

    let rules_pane = rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            // Left studio sub-bar
            div { class: "flex min-h-11 shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border bg-secondary/15 px-4 py-1.5",
                div { class: "flex flex-wrap items-center gap-2",
                    InputGroup { class: "w-44".to_owned(),
                        InputGroupAddon { align: AddonAlign::Start,
                            Icon { name: IconName::Search, size: IconSize::Xs }
                        }
                        InputGroupInput {
                            value: filter_text.clone(),
                            placeholder: "Filter rules…".to_owned(),
                            aria_label: Some("Filter rules".to_owned()),
                            class: "h-7 text-xs".to_owned(),
                            oninput: move |evt: FormEvent| {
                                let next = evt.value();
                                rule_filter.set(next.clone());
                                if let Some(handler) = on_filter_change {
                                    handler.call(next);
                                }
                            },
                        }
                    }
                }

                div { class: "flex items-center gap-2",
                    if rule_count > 0 {
                        {
                            let all_open = *expand_all.read();
                            rsx! {
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Sm,
                                    class: "h-7 px-2 text-xs text-muted-foreground hover:text-foreground".to_owned(),
                                    onclick: move |_| expand_all.set(!all_open),
                                    Icon { name: IconName::ChevronsUpDown, size: IconSize::Xs }
                                    if all_open { "Collapse all" } else { "Expand all" }
                                }
                            }
                        }
                    }

                    IncludeBundlePicker {
                        editor,
                        available_bundles: studio_picker_bundles,
                        button_class: "h-7 px-2.5 text-xs".to_owned(),
                        on_select: move |slug: String| {
                            let res = editor.add_include(&slug);
                            history.push(editor.current_source());
                            onchange.call(res);
                        },
                    }

                    Button {
                        variant: ButtonVariant::Default,
                        size: ButtonSize::Sm,
                        class: "h-7 px-2.5 text-xs".to_owned(),
                        onclick: move |_| {
                            let (new_id, res) = editor.add_empty_rule();
                            active_rule.set(Some(new_id));
                            history.push(editor.current_source());
                            onchange.call(res);
                        },
                        Icon { name: IconName::Plus, size: IconSize::Sm }
                        "Add rule"
                    }
                }
            }

            // Scrollable Clause Ledger + in-place LogicFlow focus
            div { class: "ui-scrollbar min-h-0 flex-1 overflow-y-auto",
                VisualModePanel {
                    editor,
                    diagnostics: visual_diagnostics.cloned(),
                    available_rule_sets: editor.available_rule_sets().read().clone(),
                    studio: true,
                    filter_query: filter_text,
                    active_rule: Some(active_rule),
                    expand_all: *expand_all.read(),
                    on_jump_to_line: Some(on_jump_to_line),
                    on_edit: emit_from_draft,
                    on_input_edit: emit_leaf_input,
                }
            }
        }
    };

    let dsl_pane = rsx! {
        div { class: "surface-code flex min-h-0 flex-1 flex-col",
            div { class: "flex min-h-11 shrink-0 items-center justify-between gap-2 border-b border-border bg-secondary/15 px-4 py-1.5",
                div { class: "flex items-center gap-2",
                    span { class: "text-xs font-medium text-muted-foreground", "DSL Code" }
                }

                div { class: "flex items-center gap-2",
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        class: "h-7 px-2.5 text-xs".to_owned(),
                        onclick: on_format_code,
                        Icon { name: IconName::Sparkles, size: IconSize::Sm }
                        "Format"
                    }
                }
            }

            CodeModePanel {
                value: source,
                diagnostics: report.read().inline_compatibility(*show_compatibility.read()),
                canonical_id: editor.document_id().read().as_ref().map(|id| id.0.clone()),
                aria_label,
                reveal: current_reveal,
                oninput: on_code_input,
                onundo: do_undo,
                onredo: do_redo,
            }
        }
    };

    let panes = match effective_layout {
        EditorMode::Split => rsx! {
            ResizableSplit {
                left: rules_pane,
                right: dsl_pane,
                default_right_px,
                min_right_px: 340.0,
                max_right_px: 740.0,
                collapsed: false,
                storage_key: split_storage_key,
            }
        },
        EditorMode::Visual => rules_pane,
        EditorMode::Code => dsl_pane,
    };

    rsx! {
        {panes}
        StudioFooter { report, show_compatibility }
    }
}

fn statement_line_spans(cst: &IncrementalCst) -> impl Iterator<Item = (usize, usize)> + '_ {
    let source = cst.source();
    let index = LineIndex::new(source);

    DocumentNode::cast(cst.root())
        .into_iter()
        .flat_map(DocumentNode::items)
        .filter(|it| it.use_decl().is_some() || it.expr_stmt().is_some() || it.rule().is_some())
        .map(move |item| {
            let span = item.span();
            let (start_line, _) = index.line_col(source, span.start as usize);
            let end = (span.end as usize)
                .saturating_sub(1)
                .max(span.start as usize);
            let (end_line, _) = index.line_col(source, end);

            (start_line, end_line.max(start_line))
        })
}
