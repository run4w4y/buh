mod contents;
mod page;
pub(crate) mod server;

use dioxus::prelude::*;
use domain::{
    CatalogEntry, CatalogSourceSpec, DEFAULT_REFRESH_INTERVAL_SECS, RuleSetSource, RuleSetSpec,
    RuleSetView,
};
use strum::{AsRefStr, EnumString};
use ui_kit::{
    AddonAlign, Alert, AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    DataTable, DataTablePagination, DataTableSortHead, DataTableToolbar, DropdownItem,
    DropdownMenu, DropdownSeparator, EmptyState, FilterBuilder, FilterChips, FilterField,
    FilterOption, FilterRule, FilterToggleButton, Icon, IconName, IconSize, InputGroup,
    InputGroupAddon, InputGroupInput, ScrollArea, Select, SelectContent, SelectGroup, SelectOption,
    SelectTrigger, SelectValue, Sheet, SheetBody, SheetDescription, SheetFooter, SheetHeader,
    SheetSize, SheetTitle, SortDirection, Spinner, SpinnerSize, StatusDot, StatusTone, Table,
    TableBody, TableCell, TableHead, TableHeader, TableRow, active_filter_count, use_toaster,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::table_state::{TABLE_PAGE_SIZE, paginate_slice, use_table_state};
use crate::ui::topbar::{TopbarAction, TopbarOverride, use_topbar};

use self::server::{
    delete_rule_set, list_catalog_sources, save_rule_set, search_catalog_entries, sync_rule_set,
};

pub use self::contents::RuleSetContentsPage;
pub use self::page::{RuleSetDetailPage, RuleSetNewPage};

pub(crate) fn sorted_rule_sets(sets: &[RuleSetView]) -> Vec<RuleSetView> {
    let mut sorted = sets.to_vec();
    sorted.sort_by(|a, b| {
        a.spec
            .name
            .to_ascii_lowercase()
            .cmp(&b.spec.name.to_ascii_lowercase())
            .then_with(|| a.spec.slug.cmp(&b.spec.slug))
    });
    sorted
}

#[derive(Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumString)]
#[strum(serialize_all = "snake_case")]
enum RuleSetSortColumn {
    #[default]
    Name,
    Matchers,
    Status,
}

fn rule_set_filter_fields(
    authored_count: usize,
    synced_count: usize,
    ready_count: usize,
    pending_count: usize,
    error_count: usize,
) -> Vec<FilterField> {
    vec![
        FilterField::select(
            "source",
            "Source",
            vec![
                FilterOption::new("authored", "Authored", Some(authored_count)),
                FilterOption::new("synced", "Synced feed", Some(synced_count)),
            ],
        )
        .with_icon(IconName::Sources),
        FilterField::select(
            "status",
            "Status",
            vec![
                FilterOption::new("ready", "Ready", Some(ready_count)),
                FilterOption::new("pending", "Pending sync", Some(pending_count)),
                FilterOption::new("error", "Error", Some(error_count)),
            ],
        )
        .with_icon(IconName::CheckCircle),
        FilterField::text("geo", "Geo alias", "e.g. geosite:cn").with_icon(IconName::Catalog),
    ]
}

#[component]
pub fn RuleSetsPanel() -> Element {
    let nav = use_navigator();
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();
    let mut cache = use_context::<ConsoleCache>();

    let initial_schema = use_hook(|| rule_set_filter_fields(0, 0, 0, 0, 0));
    let mut table = use_table_state::<RuleSetSortColumn>(true, &initial_schema);
    let mut catalog_open = use_signal(|| false);
    let mut pending_delete = use_signal(|| Option::<String>::None);

    let mut save_action = use_action(move |spec: RuleSetSpec| async move {
        let csrf = session.csrf_token().cloned();

        match save_rule_set(csrf, spec).await {
            Ok(saved) => {
                let slug = saved.spec.slug.clone();
                cache.upsert_rule_set(saved);
                cache.invalidate_rule_sets();
                catalog_open.set(false);
                toaster.success(format!("Saved rule set `@{slug}`."));
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut sync_action = use_action(move |slug: String| async move {
        let csrf = session.csrf_token().cloned();

        match sync_rule_set(csrf, slug.clone()).await {
            Ok(synced) => {
                let count = synced.status.compacted_count;
                cache.upsert_rule_set(synced);
                cache.invalidate_rule_sets();
                toaster.success(format!("Synced `@{slug}` ({count} canonical matchers)."));
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut delete_action = use_action(move |slug: String| async move {
        let csrf = session.csrf_token().cloned();

        match delete_rule_set(csrf, slug.clone()).await {
            Ok(()) => {
                cache.remove_rule_set(&slug);
                cache.invalidate_rule_sets();
                pending_delete.set(None);
                toaster.success(format!("Deleted rule set `@{slug}`."));
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let on_open_catalog = use_callback(move |()| catalog_open.set(true));
    let on_new_rule_set = use_callback(move |()| {
        nav.push(Route::ConsoleRuleSetNew {});
    });

    use_topbar(TopbarOverride {
        actions: vec![
            TopbarAction {
                id: "catalog",
                label: "Browse catalogs".to_owned(),
                icon: IconName::Catalog,
                variant: ButtonVariant::Outline,
                disabled: false,
                loading: false,
                compact_on_mobile: true,
                on_click: on_open_catalog,
            },
            TopbarAction {
                id: "add",
                label: "New rule set".to_owned(),
                icon: IconName::Plus,
                variant: ButtonVariant::Default,
                disabled: false,
                loading: false,
                compact_on_mobile: false,
                on_click: on_new_rule_set,
            },
        ],
        ..TopbarOverride::new(Route::ConsoleRuleSets {})
    });

    let (total_sets, filter_fields) = {
        let rule_sets_store = cache.data.rule_sets();
        let all_sets = rule_sets_store.read();
        let total = all_sets.len();
        let authored = all_sets
            .iter()
            .filter(|v| matches!(v.spec.source, RuleSetSource::Authored { .. }))
            .count();
        let synced = total.saturating_sub(authored);
        let errors = all_sets
            .iter()
            .filter(|v| v.status.last_error.is_some())
            .count();
        let ready = all_sets
            .iter()
            .filter(|v| v.status.last_error.is_none() && v.status.synced)
            .count();
        let pending = total.saturating_sub(errors).saturating_sub(ready);

        (
            total,
            rule_set_filter_fields(authored, synced, ready, pending, errors),
        )
    };

    let needle = table.query.read().trim().to_ascii_lowercase();
    let current_rules = table.filter_rules.read().clone();
    let active_rules_count = active_filter_count(&current_rules);
    let has_active_filters = !needle.is_empty() || active_rules_count > 0;

    let filtered = use_memo(move || {
        let rule_sets_store = cache.data.rule_sets();
        let all_sets = rule_sets_store.read();
        let needle = table.query.read().trim().to_ascii_lowercase();
        let current_rules = table.filter_rules.read();
        let active_sort_col = *table.sort_col.read();
        let active_sort_dir = *table.sort_dir.read();

        let mut list: Vec<RuleSetView> = all_sets
            .iter()
            .filter(|view| {
                for rule in current_rules.iter() {
                    let matched = match rule.field.as_str() {
                        "source" => {
                            let key = match view.spec.source {
                                RuleSetSource::Authored { .. } => "authored",
                                RuleSetSource::Synced { .. } => "synced",
                            };
                            rule.matches_single(key)
                        }
                        "status" => {
                            let key = if view.status.last_error.is_some() {
                                "error"
                            } else if view.status.synced {
                                "ready"
                            } else {
                                "pending"
                            };
                            rule.matches_single(key)
                        }
                        "geo" => {
                            let alias = match &view.spec.source {
                                RuleSetSource::Synced {
                                    geo_alias: Some(tag),
                                    ..
                                } => tag.to_string(),
                                _ => String::new(),
                            };
                            rule.matches_single(&alias)
                        }
                        _ => true,
                    };

                    if !matched {
                        return false;
                    }
                }

                if needle.is_empty() {
                    return true;
                }

                view.spec.slug.to_ascii_lowercase().contains(&needle)
                    || view.spec.name.to_ascii_lowercase().contains(&needle)
                    || view.spec.description.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect();

        list.sort_by(|a, b| {
            let ord = match active_sort_col {
                RuleSetSortColumn::Name => a
                    .spec
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.spec.name.to_ascii_lowercase())
                    .then_with(|| a.spec.slug.cmp(&b.spec.slug)),
                RuleSetSortColumn::Matchers => {
                    a.status.compacted_count.cmp(&b.status.compacted_count)
                }
                RuleSetSortColumn::Status => {
                    let rank = |v: &RuleSetView| -> u8 {
                        if v.status.last_error.is_some() {
                            2
                        } else if v.status.synced {
                            0
                        } else {
                            1
                        }
                    };
                    rank(a).cmp(&rank(b))
                }
            };

            match active_sort_dir {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            }
        });

        list
    });

    let filtered_ref = filtered.read();
    let filtered_total = filtered_ref.len();
    let (current_page, page_slice) = paginate_slice(&filtered_ref, *table.page.read());

    rsx! {
        div { class: "space-y-4",
            if total_sets > 0 {
                div { class: "space-y-2.5",
                    DataTableToolbar {
                        div { class: "flex flex-1 flex-wrap items-center gap-2",
                            InputGroup { class: "w-full sm:max-w-xs".to_owned(),
                                InputGroupAddon { align: AddonAlign::Start,
                                    Icon { name: IconName::Search, size: IconSize::Sm }
                                }
                                InputGroupInput {
                                    value: "{table.query}",
                                    aria_label: Some("Filter rule sets".to_owned()),
                                    placeholder: "Filter by name, slug, or description…".to_owned(),
                                    oninput: move |evt: FormEvent| {
                                        table.query.set(evt.value());
                                        table.page.set(0);
                                    },
                                }
                                if !needle.is_empty() {
                                    InputGroupAddon { align: AddonAlign::End,
                                        button {
                                            r#type: "button",
                                            aria_label: "Clear search",
                                            class: "inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded text-muted-foreground hover:text-foreground",
                                            onclick: move |_| {
                                                table.query.set(String::new());
                                                table.page.set(0);
                                            },
                                            Icon { name: IconName::Close, size: IconSize::Xs }
                                        }
                                    }
                                }
                            }

                            FilterToggleButton {
                                open: *table.filters_open.read(),
                                active_count: active_rules_count,
                                onclick: move |()| {
                                    let next = !*table.filters_open.peek();
                                    table.filters_open.set(next);
                                },
                            }

                            if has_active_filters {
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    size: ButtonSize::Sm,
                                    onclick: move |_| table.clear_filters(),
                                    Icon { name: IconName::Close, size: IconSize::Sm }
                                    "Reset"
                                }
                            }
                        }

                        span { class: "hidden text-xs text-muted-foreground tabular-nums md:inline",
                            "{filtered_total} of {total_sets} rule sets"
                        }
                    }

                    if *table.filters_open.read() {
                        FilterBuilder {
                            fields: filter_fields.clone(),
                            rules: current_rules.clone(),
                            onchange: move |next: Vec<FilterRule>| {
                                table.filter_rules.set(next);
                                table.page.set(0);
                            },
                        }
                    } else if active_rules_count > 0 {
                        FilterChips {
                            fields: filter_fields.clone(),
                            rules: current_rules.clone(),
                            onedit: Some(EventHandler::new(move |()| table.filters_open.set(true))),
                            onchange: move |next: Vec<FilterRule>| {
                                table.filter_rules.set(next);
                                table.page.set(0);
                            },
                        }
                    }
                }
            }

            if filtered_total == 0 {
                EmptyState {
                    icon: if total_sets == 0 {
                        IconName::EmptyRuleSets
                    } else {
                        IconName::EmptySearch
                    },
                    title: if total_sets == 0 {
                        "No rule sets yet".to_owned()
                    } else {
                        "No matching rule sets".to_owned()
                    },
                    description: Some(if total_sets == 0 {
                        "Create an authored matcher set or subscribe to a community geosite/geoip list."
                            .to_owned()
                    } else {
                        "Try adjusting your search or filter criteria.".to_owned()
                    }),
                    action: Some(if total_sets == 0 {
                        rsx! {
                            div { class: "flex items-center gap-2",
                                Button {
                                    variant: ButtonVariant::Outline,
                                    onclick: move |_| catalog_open.set(true),
                                    Icon { name: IconName::Catalog, size: IconSize::Sm }
                                    "Browse catalogs"
                                }
                                Button {
                                    onclick: move |_| {
                                        nav.push(Route::ConsoleRuleSetNew {});
                                    },
                                    Icon { name: IconName::Plus, size: IconSize::Sm }
                                    "New rule set"
                                }
                            }
                        }
                    } else {
                        rsx! {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| table.clear_filters(),
                                Icon { name: IconName::Close, size: IconSize::Sm }
                                "Clear filters"
                            }
                        }
                    }),
                }
            } else {
                DataTable {
                    footer: Some(rsx! {
                        DataTablePagination {
                            total_items: filtered_total,
                            page: current_page,
                            page_size: TABLE_PAGE_SIZE,
                            onpagechange: move |next| table.page.set(next),
                        }
                    }),
                    Table { aria_label: Some("Rule sets".to_owned()),
                        TableHeader {
                            TableRow {
                                DataTableSortHead {
                                    label: "Rule set".to_owned(),
                                    active: table.sort_direction_for(RuleSetSortColumn::Name),
                                    onclick: move |()| table.toggle_sort(RuleSetSortColumn::Name),
                                }
                                TableHead { "Source" }
                                DataTableSortHead {
                                    label: "Matchers".to_owned(),
                                    active: table.sort_direction_for(RuleSetSortColumn::Matchers),
                                    onclick: move |()| table.toggle_sort(RuleSetSortColumn::Matchers),
                                }
                                DataTableSortHead {
                                    label: "Status".to_owned(),
                                    active: table.sort_direction_for(RuleSetSortColumn::Status),
                                    onclick: move |()| table.toggle_sort(RuleSetSortColumn::Status),
                                }
                                TableHead { class: "text-right".to_owned(), "Actions" }
                            }
                        }
                        TableBody {
                            for view in page_slice {
                                {
                                    let slug = view.spec.slug.clone();
                                    let is_synced = matches!(view.spec.source, RuleSetSource::Synced { .. });
                                    let geo_alias = match &view.spec.source {
                                        RuleSetSource::Synced { geo_alias, .. } => geo_alias.clone(),
                                        RuleSetSource::Authored { .. } => None,
                                    };
                                    let slug_for_row = slug.clone();
                                    let slug_for_open = slug.clone();
                                    let slug_for_sync = slug.clone();
                                    let slug_for_edit = slug.clone();
                                    let slug_for_contents = slug.clone();
                                    let slug_for_delete = slug.clone();

                                    let status_tone = if view.status.stale {
                                        StatusTone::Warning
                                    } else if view.status.last_error.is_some() {
                                        StatusTone::Destructive
                                    } else if view.status.synced {
                                        StatusTone::Success
                                    } else {
                                        StatusTone::Warning
                                    };
                                    let status_tooltip = if view.status.stale {
                                        format!(
                                            "Stale — serving {} cached matchers; retrying ({})",
                                            view.status.compacted_count,
                                            view.status.last_error.as_deref().unwrap_or("sync error")
                                        )
                                    } else if let Some(err) = &view.status.last_error {
                                        format!("Sync error — {err}")
                                    } else if is_synced && view.status.synced {
                                        "Synced — feed entries are up to date".to_owned()
                                    } else if view.status.synced {
                                        "Authored — locally managed rule set".to_owned()
                                    } else {
                                        "Pending sync — feed has not been fetched yet".to_owned()
                                    };
                                    let status_text = if view.status.stale {
                                        "Stale (cached)".to_owned()
                                    } else if let Some(err) = &view.status.last_error {
                                        format!("Error: {err}")
                                    } else if view.status.synced {
                                        "Ready".to_owned()
                                    } else {
                                        "Pending sync".to_owned()
                                    };

                                    rsx! {
                                        TableRow {
                                            key: "{slug}",
                                            class: "cursor-pointer".to_owned(),
                                            onclick: move |_| {
                                                nav.push(Route::ConsoleRuleSetDetail {
                                                    slug: slug_for_row.clone(),
                                                });
                                            },
                                            TableCell { class: "min-w-52".to_owned(),
                                                div { class: "min-w-0 space-y-0.5",
                                                    div { class: "truncate text-sm font-medium text-foreground",
                                                        "{view.spec.name}"
                                                    }
                                                    div { class: "truncate text-xs text-muted-foreground",
                                                        span { class: "font-mono", "@{slug}" }
                                                        if !view.spec.description.is_empty() {
                                                            " · {view.spec.description}"
                                                        }
                                                    }
                                                }
                                            }
                                            TableCell { class: "whitespace-nowrap".to_owned(),
                                                div { class: "space-y-0.5 text-xs",
                                                    div { class: "inline-flex items-center gap-1.5 font-medium text-foreground",
                                                        Icon {
                                                            name: if is_synced { IconName::Sources } else { IconName::FileCode },
                                                            size: IconSize::Xs,
                                                            class: "text-muted-foreground".to_owned(),
                                                        }
                                                        if is_synced { "Synced feed" } else { "Authored" }
                                                    }
                                                    if let Some(tag) = geo_alias {
                                                        div { class: "font-mono text-[11px] text-muted-foreground",
                                                            "{tag}"
                                                        }
                                                    }
                                                }
                                            }
                                            TableCell {
                                                div { class: "flex flex-col text-xs tabular-nums",
                                                    span { class: "font-medium text-foreground", "{view.status.compacted_count} canonical" }
                                                    if view.status.raw_count > view.status.compacted_count {
                                                        span { class: "text-muted-foreground", "from {view.status.raw_count} raw" }
                                                    }
                                                }
                                            }
                                            TableCell {
                                                div { class: "flex items-center gap-2.5 text-xs",
                                                    StatusDot {
                                                        tone: status_tone,
                                                        tooltip: Some(status_tooltip),
                                                    }
                                                    span { class: "max-w-[220px] truncate text-muted-foreground", "{status_text}" }
                                                }
                                            }
                                            TableCell { class: "text-right".to_owned(),
                                                div {
                                                    class: "flex items-center justify-end gap-1.5",
                                                    onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                    if is_synced {
                                                        Button {
                                                            variant: ButtonVariant::Outline,
                                                            size: ButtonSize::Sm,
                                                            onclick: move |_| sync_action.call(slug_for_sync.clone()),
                                                            Icon { name: IconName::Refresh, size: IconSize::Sm }
                                                            "Sync"
                                                        }
                                                    } else {
                                                        Button {
                                                            variant: ButtonVariant::Outline,
                                                            size: ButtonSize::Sm,
                                                            onclick: move |_| {
                                                                nav.push(Route::ConsoleRuleSetDetail {
                                                                    slug: slug_for_open.clone(),
                                                                });
                                                            },
                                                            Icon { name: IconName::Pencil, size: IconSize::Sm }
                                                            "Open"
                                                        }
                                                    }
                                                    DropdownMenu { aria_label: format!("Actions for {slug}"),
                                                        DropdownItem {
                                                            icon: Some(IconName::Pencil),
                                                            onclick: move |_| {
                                                                nav.push(Route::ConsoleRuleSetDetail {
                                                                    slug: slug_for_edit.clone(),
                                                                });
                                                            },
                                                            "View & edit"
                                                        }
                                                        DropdownItem {
                                                            icon: Some(IconName::FileCode),
                                                            onclick: move |_| {
                                                                nav.push(Route::ConsoleRuleSetContents {
                                                                    slug: slug_for_contents.clone(),
                                                                });
                                                            },
                                                            "Inspect contents"
                                                        }
                                                        DropdownSeparator {}
                                                        DropdownItem {
                                                            icon: Some(IconName::Trash),
                                                            destructive: true,
                                                            onclick: move |_| pending_delete.set(Some(slug_for_delete.clone())),
                                                            "Delete"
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
        }

        if *catalog_open.read() {
            CatalogBrowserSheet {
                onclose: move |_| catalog_open.set(false),
                onadd: move |spec| save_action.call(spec),
            }
        }

        if let Some(slug) = pending_delete() {
            AlertDialog {
                oncancel: move |_| pending_delete.set(None),
                AlertDialogHeader {
                    AlertDialogTitle { "Delete rule set `@{slug}`?" }
                    AlertDialogDescription {
                        "Bundles referencing `@{slug}` will emit a warning until updated."
                    }
                }
                AlertDialogFooter {
                    Button {
                        variant: ButtonVariant::Outline,
                        onclick: move |_| pending_delete.set(None),
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Destructive,
                        onclick: move |_| delete_action.call(slug.clone()),
                        "Delete"
                    }
                }
            }
        }
    }
}

#[component]
fn CatalogBrowserSheet(onclose: EventHandler<()>, onadd: EventHandler<RuleSetSpec>) -> Element {
    let mut query = use_signal(String::new);
    let mut selected_source = use_signal(|| "all".to_owned());
    let mut entries = use_signal(Vec::<CatalogEntry>::new);
    let mut sources = use_signal(Vec::<CatalogSourceSpec>::new);
    let mut error_msg = use_signal(|| Option::<String>::None);

    let mut search_action = use_action(move |src: Option<String>, q: String| async move {
        error_msg.set(None);
        match search_catalog_entries(src, Some(q), 50).await {
            Ok(list) => {
                entries.set(list);
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                error_msg.set(Some(err.to_string()));
                Err(err)
            }
        }
    });

    use_effect(move || {
        spawn(async move {
            if let Ok(list) = list_catalog_sources().await {
                sources.set(list);
            }
            search_action.call(None, String::new());
        });
    });

    let current_source = selected_source();
    let current_source_label = if current_source == "all" {
        "All catalogs".to_owned()
    } else {
        sources()
            .iter()
            .find(|s| s.id == current_source)
            .map_or_else(|| current_source.clone(), |s| s.name.clone())
    };

    rsx! {
        Sheet {
            size: SheetSize::Xl,
            onclose: move |_| onclose.call(()),

            SheetHeader { onclose: move |_| onclose.call(()),
                SheetTitle { "Browse community catalogs" }
                SheetDescription { "Subscribe to MetaCubeX, Loyalsoldier, or blackmatrix7 lists as synced global rule sets." }
            }

            SheetBody { class: "space-y-4".to_owned(),
                div { class: "flex flex-wrap items-center gap-2",
                    Select {
                        value: current_source,
                        onchange: move |val: String| {
                            selected_source.set(val.clone());
                            let src = (val != "all").then_some(val);
                            search_action.call(src, query());
                        },
                        SelectTrigger {
                            class: "w-56".to_owned(),
                            SelectValue { label: Some(current_source_label) }
                        }
                        SelectContent {
                            SelectGroup {
                                SelectOption { value: "all".to_owned(), "All catalogs" }
                                for src in sources() {
                                    SelectOption { key: "{src.id}", value: src.id.clone(), "{src.name}" }
                                }
                            }
                        }
                    }
                    InputGroup { class: "flex-1".to_owned(),
                        InputGroupAddon { align: AddonAlign::Start,
                            Icon { name: IconName::Search, size: IconSize::Sm }
                        }
                        InputGroupInput {
                            value: query(),
                            placeholder: "Search youtube, ads, openai, ru…".to_owned(),
                            oninput: move |evt: FormEvent| query.set(evt.value()),
                        }
                    }
                    Button {
                        variant: ButtonVariant::Outline,
                        disabled: search_action.pending(),
                        onclick: move |_| {
                            let current = selected_source();
                            let src = (current != "all").then_some(current);
                            search_action.call(src, query());
                        },
                        if search_action.pending() {
                            Spinner { size: SpinnerSize::Sm }
                        } else {
                            Icon { name: IconName::Search, size: IconSize::Sm }
                        }
                        "Search"
                    }
                }

                if let Some(err) = error_msg() {
                    Alert { variant: AlertVariant::Destructive, "{err}" }
                }

                ScrollArea { class: "max-h-[60vh] space-y-2".to_owned(),
                    for entry in entries() {
                        {
                            let e = entry.clone();
                            rsx! {
                                div {
                                    key: "{entry.id}",
                                    class: "flex items-center justify-between gap-3 rounded-xl border border-border bg-card/50 px-3.5 py-2.5",
                                    div { class: "min-w-0 flex-1",
                                        div { class: "flex flex-wrap items-center gap-2",
                                            code { class: "font-mono text-xs font-medium text-foreground", "@{entry.slug}" }
                                            Badge { variant: BadgeVariant::Outline, "{entry.source_name}" }
                                            if let Some(tag) = &entry.geo_alias {
                                                Badge { variant: BadgeVariant::Secondary, "{tag}" }
                                            }
                                        }
                                        p { class: "truncate text-xs text-muted-foreground", "{entry.description}" }
                                    }
                                    Button {
                                        size: ButtonSize::Sm,
                                        onclick: move |_| {
                                            onadd.call(RuleSetSpec {
                                                slug: e.slug.clone(),
                                                name: e.slug.clone(),
                                                description: e.description.clone(),
                                                source: RuleSetSource::Synced {
                                                    url: e.url.clone(),
                                                    format: e.format,
                                                    refresh_interval_secs: DEFAULT_REFRESH_INTERVAL_SECS,
                                                    geo_alias: e.geo_alias.clone(),
                                                },
                                            });
                                        },
                                        Icon { name: IconName::Plus, size: IconSize::Sm }
                                        "Add"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            SheetFooter {
                Button {
                    variant: ButtonVariant::Outline,
                    onclick: move |_| onclose.call(()),
                    "Close"
                }
            }
        }
    }
}
