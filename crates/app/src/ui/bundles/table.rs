use dioxus::prelude::*;
use domain::{BundleItem, RouteAction, RuleBundle};
use strum::{AsRefStr, EnumString};
use ui_kit::{
    AddonAlign, Badge, BadgeVariant, BarSegment, Button, ButtonSize, ButtonVariant, DataTable,
    DataTableSortHead, DataTableToolbar, DropdownItem, DropdownMenu, EmptyState, FilterBuilder,
    FilterChips, FilterField, FilterOption, FilterRule, FilterToggleButton, Icon, IconName,
    IconSize, InputGroup, InputGroupAddon, InputGroupInput, SegmentedBar, SortDirection,
    StatusTone, Table, TableBody, TableCell, TableHead, TableHeader, TableRow, active_filter_count,
};

use crate::ui::table_state::{TABLE_PAGE_SIZE, paginate_slice, use_table_state};

use super::matcher_eval::action_counts;
use super::{duplicate_bundle_copy, sorted_bundles};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumString)]
#[strum(serialize_all = "snake_case")]
enum BundleSortColumn {
    #[default]
    Name,
    Rules,
}

fn bundle_filter_fields(
    proxy_bundles: usize,
    direct_bundles: usize,
    reject_bundles: usize,
    with_includes: usize,
    empty_bundles: usize,
) -> Vec<FilterField> {
    vec![
        FilterField::multi_select(
            "action",
            "Action",
            vec![
                FilterOption::new("proxy", "Proxy", Some(proxy_bundles)),
                FilterOption::new("direct", "Direct", Some(direct_bundles)),
                FilterOption::new("reject", "Reject", Some(reject_bundles)),
            ],
        )
        .with_icon(IconName::ActionProxy),
        FilterField::select(
            "composition",
            "Composition",
            vec![
                FilterOption::new("includes", "Includes bundles", Some(with_includes)),
                FilterOption::new("empty", "Empty", Some(empty_bundles)),
            ],
        )
        .with_icon(IconName::Bundles),
    ]
}

fn action_mix_label(proxy: usize, direct: usize, reject: usize) -> String {
    let mut parts = Vec::new();

    if proxy > 0 {
        parts.push(format!("{proxy}P"));
    }

    if direct > 0 {
        parts.push(format!("{direct}D"));
    }

    if reject > 0 {
        parts.push(format!("{reject}R"));
    }

    if parts.is_empty() {
        "Empty".to_owned()
    } else {
        parts.join(" · ")
    }
}

#[component]
pub(super) fn BundlesTable(
    bundles: Vec<RuleBundle>,
    matched_slug: Option<String>,
    duplicate_pending: bool,
    on_open: EventHandler<String>,
    on_duplicate: EventHandler<RuleBundle>,
    on_delete: EventHandler<(String, String)>,
) -> Element {
    let initial_schema = use_hook(|| bundle_filter_fields(0, 0, 0, 0, 0));
    let mut table = use_table_state::<BundleSortColumn>(true, &initial_schema);

    let ordered_bundles = sorted_bundles(&bundles);

    if ordered_bundles.is_empty() {
        return rsx! {};
    }

    let total_bundles = ordered_bundles.len();
    let total_rules: usize = ordered_bundles
        .iter()
        .map(|b| {
            b.items
                .iter()
                .filter(|item| matches!(item, BundleItem::Rule(_)))
                .count()
        })
        .sum();

    let mut proxy_bundles = 0usize;
    let mut direct_bundles = 0usize;
    let mut reject_bundles = 0usize;
    let mut with_includes = 0usize;
    let mut empty_bundles = 0usize;

    for bundle in &ordered_bundles {
        let (p, d, r) = action_counts(&bundle.items);
        if p > 0 {
            proxy_bundles += 1;
        }
        if d > 0 {
            direct_bundles += 1;
        }
        if r > 0 {
            reject_bundles += 1;
        }
        if bundle
            .items
            .iter()
            .any(|item| matches!(item, BundleItem::Include { .. }))
        {
            with_includes += 1;
        }
        if bundle.items.is_empty() {
            empty_bundles += 1;
        }
    }

    let filter_fields = bundle_filter_fields(
        proxy_bundles,
        direct_bundles,
        reject_bundles,
        with_includes,
        empty_bundles,
    );

    let filter_lc = table.query.read().trim().to_ascii_lowercase();
    let current_rules = table.filter_rules.read().clone();
    let active_rules_count = active_filter_count(&current_rules);
    let has_active_filters = !filter_lc.is_empty() || active_rules_count > 0;

    let ordered_for_memo = ordered_bundles.clone();
    let visible_bundles = use_memo(use_reactive!(|(ordered_for_memo,)| {
        let filter_lc = table.query.read().trim().to_ascii_lowercase();
        let current_rules = table.filter_rules.read();
        let active_sort_col = *table.sort_col.read();
        let active_sort_dir = *table.sort_dir.read();

        let mut visible: Vec<RuleBundle> = ordered_for_memo
            .iter()
            .filter(|bundle| {
                for rule in current_rules.iter() {
                    let matched = match rule.field.as_str() {
                        "action" => {
                            let (p, d, r) = action_counts(&bundle.items);
                            let mut actions = Vec::with_capacity(3);
                            if p > 0 {
                                actions.push("proxy");
                            }
                            if d > 0 {
                                actions.push("direct");
                            }
                            if r > 0 {
                                actions.push("reject");
                            }
                            rule.matches_any(&actions)
                        }
                        "composition" => {
                            let mut traits = Vec::new();
                            if bundle
                                .items
                                .iter()
                                .any(|item| matches!(item, BundleItem::Include { .. }))
                            {
                                traits.push("includes");
                            }
                            if bundle.items.is_empty() {
                                traits.push("empty");
                            }
                            rule.matches_any(&traits)
                        }
                        _ => true,
                    };

                    if !matched {
                        return false;
                    }
                }

                if filter_lc.is_empty() {
                    return true;
                }

                bundle.name.to_ascii_lowercase().contains(&filter_lc)
                    || bundle.slug.to_ascii_lowercase().contains(&filter_lc)
                    || bundle.description.to_ascii_lowercase().contains(&filter_lc)
            })
            .cloned()
            .collect();

        visible.sort_by(|a, b| {
            let ord = match active_sort_col {
                BundleSortColumn::Name => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.slug.cmp(&b.slug)),
                BundleSortColumn::Rules => {
                    let count = |bundle: &RuleBundle| {
                        bundle
                            .items
                            .iter()
                            .filter(|item| matches!(item, BundleItem::Rule(_)))
                            .count()
                    };
                    count(a).cmp(&count(b))
                }
            };

            match active_sort_dir {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            }
        });

        visible
    }));

    let visible_ref = visible_bundles.read();
    let filtered_total = visible_ref.len();
    let total_pages = filtered_total.div_ceil(TABLE_PAGE_SIZE).max(1);
    let (current_page, page_slice) = paginate_slice(&visible_ref, *table.page.read());
    let page_start = if filtered_total == 0 {
        0
    } else {
        current_page * TABLE_PAGE_SIZE + 1
    };
    let page_end = ((current_page + 1) * TABLE_PAGE_SIZE).min(filtered_total);

    rsx! {
        div { class: "space-y-3",
            div { class: "space-y-2.5",
                DataTableToolbar {
                    div { class: "flex flex-1 flex-wrap items-center gap-2",
                        InputGroup { class: "w-full sm:max-w-xs".to_owned(),
                            InputGroupAddon { align: AddonAlign::Start,
                                Icon { name: IconName::Search, size: IconSize::Sm }
                            }
                            InputGroupInput {
                                value: "{table.query}",
                                aria_label: Some("Filter rule bundles".to_owned()),
                                placeholder: "Filter bundles by name or @slug…".to_owned(),
                                oninput: move |evt: FormEvent| {
                                    table.query.set(evt.value());
                                    table.page.set(0);
                                },
                            }
                            if !filter_lc.is_empty() {
                                InputGroupAddon { align: AddonAlign::End,
                                    button {
                                        r#type: "button",
                                        aria_label: "Clear filter",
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
                                Icon { name: IconName::Close, size: IconSize::Xs }
                                "Reset"
                            }
                        }
                    }

                    span { class: "hidden text-xs text-muted-foreground tabular-nums md:inline",
                        "{total_bundles} bundles · {total_rules} rules"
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

            DataTable {
                footer: Some(rsx! {
                    div { class: "flex flex-wrap items-center justify-between gap-3 border-t border-border bg-secondary/25 px-4 py-2.5 text-xs text-muted-foreground sm:px-5",
                        div { class: "flex flex-wrap items-center gap-3.5",
                            span { class: "inline-flex items-center gap-1.5",
                                span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-primary" }
                                "{RouteAction::Proxy.label()}"
                            }
                            span { class: "inline-flex items-center gap-1.5",
                                span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-success" }
                                "{RouteAction::Direct.label()}"
                            }
                            span { class: "inline-flex items-center gap-1.5",
                                span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-destructive" }
                                "{RouteAction::Reject.label()}"
                            }
                        }
                        div { class: "flex items-center gap-3 tabular-nums",
                            if filtered_total > 0 {
                                span { "Showing {page_start}–{page_end} of {filtered_total}" }
                            } else {
                                span { "Showing 0 of {total_bundles}" }
                            }
                            if total_pages > 1 {
                                div { class: "flex items-center gap-2",
                                    span { "Page {current_page + 1} of {total_pages}" }
                                    div { class: "flex items-center gap-1",
                                        Button {
                                            variant: ButtonVariant::Outline,
                                            size: ButtonSize::Icon,
                                            class: "h-7 w-7".to_owned(),
                                            disabled: current_page == 0,
                                            aria_label: Some("Previous page".to_owned()),
                                            onclick: move |_| table.page.set(current_page.saturating_sub(1)),
                                            Icon { name: IconName::ChevronLeft, size: IconSize::Sm }
                                        }
                                        Button {
                                            variant: ButtonVariant::Outline,
                                            size: ButtonSize::Icon,
                                            class: "h-7 w-7".to_owned(),
                                            disabled: current_page + 1 >= total_pages,
                                            aria_label: Some("Next page".to_owned()),
                                            onclick: move |_| table.page.set(current_page + 1),
                                            Icon { name: IconName::ChevronRight, size: IconSize::Sm }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }),
                Table { aria_label: Some("Rule bundles".to_owned()),
                    TableHeader {
                        TableRow {
                            DataTableSortHead {
                                label: "Bundle".to_owned(),
                                active: table.sort_direction_for(BundleSortColumn::Name),
                                onclick: move |()| table.toggle_sort(BundleSortColumn::Name),
                            }
                            TableHead { class: "hidden w-44 md:table-cell".to_owned(), "Action mix" }
                            DataTableSortHead {
                                label: "Rules".to_owned(),
                                active: table.sort_direction_for(BundleSortColumn::Rules),
                                class: "hidden w-36 sm:table-cell".to_owned(),
                                onclick: move |()| table.toggle_sort(BundleSortColumn::Rules),
                            }
                            TableHead { class: "w-32 text-right".to_owned(), "Actions" }
                        }
                    }
                    TableBody {
                        if page_slice.is_empty() {
                            TableRow {
                                TableCell {
                                    colspan: 4,
                                    class: "p-6".to_owned(),
                                    EmptyState {
                                        icon: IconName::EmptySearch,
                                        title: "No matching bundles".to_owned(),
                                        description: Some("Try adjusting your search or filter criteria.".to_owned()),
                                        action: Some(rsx! {
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                size: ButtonSize::Sm,
                                                onclick: move |_| table.clear_filters(),
                                                Icon { name: IconName::Close, size: IconSize::Sm }
                                                "Clear filters"
                                            }
                                        }),
                                    }
                                }
                            }
                        }

                        for bundle in page_slice {
                            {
                                let slug = bundle.slug.clone();
                                let (proxy_n, direct_n, reject_n) = action_counts(&bundle.items);
                                let rule_n = proxy_n + direct_n + reject_n;
                                let include_n = bundle
                                    .items
                                    .iter()
                                    .filter(|item| matches!(item, BundleItem::Include { .. }))
                                    .count();
                                let mix_label = action_mix_label(proxy_n, direct_n, reject_n);
                                let segments = vec![
                                    BarSegment::new(proxy_n, StatusTone::Primary, "Proxy"),
                                    BarSegment::new(direct_n, StatusTone::Success, "Direct"),
                                    BarSegment::new(reject_n, StatusTone::Destructive, "Reject"),
                                ];

                                let is_matched = matched_slug.as_deref() == Some(slug.as_str());
                                let slug_open = slug.clone();
                                let slug_open_btn = slug.clone();
                                let bundle_for_dup = bundle.clone();
                                let bundles_for_dup = ordered_bundles.clone();
                                let slug_del = slug.clone();
                                let name_del = bundle.name.clone();
                                let row_highlight = if is_matched {
                                    "bg-primary/10 ring-1 ring-inset ring-primary/35"
                                } else {
                                    ""
                                };

                                rsx! {
                                    TableRow {
                                        key: "{slug}",
                                        class: format!("ui-transition cursor-pointer {row_highlight}"),
                                        onclick: move |_| on_open.call(slug_open.clone()),

                                        // Bundle identity stacked cleanly (name over @slug + description)
                                        TableCell { class: "max-w-md".to_owned(),
                                            div { class: "min-w-0 space-y-0.5",
                                                div { class: "flex items-center gap-2",
                                                    span { class: "truncate font-medium text-foreground",
                                                        "{bundle.name}"
                                                    }
                                                    if is_matched {
                                                        Badge { variant: BadgeVariant::Default, "Matched" }
                                                    }
                                                }
                                                div { class: "truncate text-xs text-muted-foreground",
                                                    span { class: "font-mono", "@{bundle.slug}" }
                                                    if !bundle.description.is_empty() {
                                                        " · {bundle.description}"
                                                    }
                                                }
                                            }
                                        }

                                        // Action mix
                                        TableCell { class: "hidden md:table-cell".to_owned(),
                                            div { class: "w-32 space-y-1.5",
                                                SegmentedBar { segments }
                                                div { class: "font-mono text-[11px] text-muted-foreground tabular-nums",
                                                    "{mix_label}"
                                                }
                                            }
                                        }

                                        // Rules & includes counts
                                        TableCell { class: "hidden tabular-nums sm:table-cell".to_owned(),
                                            div { class: "text-[13px] font-medium text-foreground",
                                                "{rule_n} rules"
                                            }
                                            if include_n > 0 {
                                                div { class: "text-[11.5px] text-muted-foreground",
                                                    "{include_n} includes"
                                                }
                                            }
                                        }

                                        // Actions
                                        TableCell { class: "text-right".to_owned(),
                                            div {
                                                class: "flex items-center justify-end gap-1.5",
                                                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                Button {
                                                    variant: ButtonVariant::Outline,
                                                    size: ButtonSize::Sm,
                                                    onclick: move |_| on_open.call(slug_open_btn.clone()),
                                                    Icon { name: IconName::Pencil, size: IconSize::Sm }
                                                    "Edit"
                                                }
                                                DropdownMenu { aria_label: format!("Actions for {}", bundle.name),
                                                    DropdownItem {
                                                        icon: Some(IconName::Copy),
                                                        disabled: duplicate_pending,
                                                        onclick: move |_| {
                                                            let copy = duplicate_bundle_copy(
                                                                &bundle_for_dup,
                                                                &bundles_for_dup,
                                                            );
                                                            on_duplicate.call(copy);
                                                        },
                                                        "Duplicate"
                                                    }
                                                    DropdownItem {
                                                        icon: Some(IconName::Trash),
                                                        destructive: true,
                                                        onclick: move |_| {
                                                            on_delete.call((slug_del.clone(), name_del.clone()));
                                                        },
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
}
