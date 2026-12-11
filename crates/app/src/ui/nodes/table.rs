use dioxus::prelude::*;
use domain::{NodeHealth, NodeOrigin, NodeView};
use strum::{AsRefStr, EnumString};
use ui_kit::{
    AddonAlign, Button, ButtonSize, ButtonVariant, Checkbox, ColumnOption, DataTable,
    DataTableColumnToggle, DataTablePagination, DataTableSortHead, DataTableToolbar, EmptyState,
    FilterBuilder, FilterChips, FilterField, FilterOption, FilterRule, FilterToggleButton, Icon,
    IconName, IconSize, InputGroup, InputGroupAddon, InputGroupInput, SortDirection, Table,
    TableBody, TableHead, TableHeader, TableRow, active_filter_count,
};

use crate::ui::state::{set_visible_selection, toggle_selection};
use crate::ui::table_state::{TABLE_PAGE_SIZE, paginate_slice, use_table_state};

use super::row::{NodeRow, NodeRowMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumString)]
#[strum(serialize_all = "snake_case")]
enum NodeSortColumn {
    #[default]
    Label,
    Origin,
    #[strum(serialize = "health", serialize = "status")]
    Health,
}

#[derive(Clone, PartialEq)]
pub enum NodesTableMode {
    Manage {
        can_manage_nodes: bool,
        on_add_node: EventHandler<()>,
        on_toggle: EventHandler<(String, bool)>,
        on_edit: EventHandler<NodeView>,
        on_reset_override: EventHandler<NodeView>,
        on_duplicate: EventHandler<NodeView>,
        on_delete: EventHandler<NodeView>,
    },
    Select {
        selected_ids: Vec<String>,
        on_change: EventHandler<Vec<String>>,
    },
}

fn node_filter_fields(nodes: &[NodeView]) -> Vec<FilterField> {
    let total = nodes.len();
    let discovered = nodes
        .iter()
        .filter(|n| matches!(n.origin, NodeOrigin::Discovered { .. }))
        .count();
    let manual = total.saturating_sub(discovered);
    let xray = nodes.iter().filter(|n| n.config.xray.is_some()).count();
    let hy2 = nodes.iter().filter(|n| n.config.hysteria.is_some()).count();
    let online = nodes
        .iter()
        .filter(|n| matches!(n.health, NodeHealth::Online | NodeHealth::Manual))
        .count();
    let degraded = nodes
        .iter()
        .filter(|n| matches!(n.health, NodeHealth::Degraded | NodeHealth::Draining))
        .count();
    let missing = nodes
        .iter()
        .filter(|n| n.health == NodeHealth::Missing)
        .count();
    let enabled = nodes.iter().filter(|n| n.config.enabled).count();
    let disabled = total.saturating_sub(enabled);

    vec![
        FilterField::select(
            "origin",
            "Origin",
            vec![
                FilterOption::new("discovered", "Discovered", Some(discovered)),
                FilterOption::new("manual", "Manual", Some(manual)),
            ],
        )
        .with_icon(IconName::Sources),
        FilterField::multi_select(
            "protocol",
            "Protocol",
            vec![
                FilterOption::new("xray", "Xray", Some(xray)),
                FilterOption::new("hysteria2", "Hysteria 2", Some(hy2)),
            ],
        )
        .with_icon(IconName::Sliders),
        FilterField::multi_select(
            "health",
            "Health",
            vec![
                FilterOption::new("online", "Online", Some(online)),
                FilterOption::new("degraded", "Degraded / Draining", Some(degraded)),
                FilterOption::new("missing", "Offline", Some(missing)),
            ],
        )
        .with_icon(IconName::CheckCircle),
        FilterField::select(
            "status",
            "Status",
            vec![
                FilterOption::new("enabled", "Enabled", Some(enabled)),
                FilterOption::new("disabled", "Disabled", Some(disabled)),
            ],
        )
        .with_icon(IconName::Nodes),
    ]
}

#[component]
pub fn NodesTable(
    nodes: Vec<NodeView>,
    mode: NodesTableMode,
    #[props(default)] sync_url: bool,
    #[props(default)] flush: bool,
) -> Element {
    let initial_schema = use_hook(|| node_filter_fields(&[]));
    let mut table = use_table_state::<NodeSortColumn>(sync_url, &initial_schema);

    let mut show_source = use_signal(|| true);
    let mut show_protocols = use_signal(|| true);
    let mut show_sync = use_signal(|| true);

    let total_nodes = nodes.len();
    let filter_fields = node_filter_fields(&nodes);

    let search_lower = table.query.read().trim().to_ascii_lowercase();
    let current_rules = table.filter_rules.read().clone();
    let active_rules_count = active_filter_count(&current_rules);

    let filtered_nodes = use_memo(use_reactive!(|(nodes,)| {
        let search_lower = table.query.read().trim().to_ascii_lowercase();
        let current_rules = table.filter_rules.read();
        let active_sort_col = *table.sort_col.read();
        let active_sort_dir = *table.sort_dir.read();

        let mut list: Vec<NodeView> = nodes
            .iter()
            .filter(|node| {
                for rule in current_rules.iter() {
                    let matched = match rule.field.as_str() {
                        "origin" => {
                            let key = match node.origin {
                                NodeOrigin::Manual => "manual",
                                NodeOrigin::Discovered { .. } => "discovered",
                            };
                            rule.matches_single(key)
                        }
                        "protocol" => {
                            let mut protos = Vec::with_capacity(2);
                            if node.config.xray.is_some() {
                                protos.push("xray");
                            }
                            if node.config.hysteria.is_some() {
                                protos.push("hysteria2");
                            }
                            rule.matches_any(&protos)
                        }
                        "health" => {
                            let key = match node.health {
                                NodeHealth::Online | NodeHealth::Manual => "online",
                                NodeHealth::Degraded | NodeHealth::Draining => "degraded",
                                NodeHealth::Missing => "missing",
                            };
                            rule.matches_single(key)
                        }
                        "status" => {
                            let key = if node.config.enabled {
                                "enabled"
                            } else {
                                "disabled"
                            };
                            rule.matches_single(key)
                        }
                        _ => true,
                    };

                    if !matched {
                        return false;
                    }
                }

                if search_lower.is_empty() {
                    return true;
                }

                node.config
                    .label
                    .to_ascii_lowercase()
                    .contains(&search_lower)
                    || node.config.id.to_ascii_lowercase().contains(&search_lower)
                    || node
                        .config
                        .code
                        .to_ascii_lowercase()
                        .contains(&search_lower)
                    || node
                        .config
                        .address
                        .to_ascii_lowercase()
                        .contains(&search_lower)
            })
            .cloned()
            .collect();

        list.sort_by(|a, b| {
            let ord = match active_sort_col {
                NodeSortColumn::Label => a
                    .config
                    .label
                    .to_ascii_lowercase()
                    .cmp(&b.config.label.to_ascii_lowercase()),
                NodeSortColumn::Health => health_rank(a.health).cmp(&health_rank(b.health)),
                NodeSortColumn::Origin => {
                    let oa = origin_sort_key(&a.origin);
                    let ob = origin_sort_key(&b.origin);
                    oa.cmp(ob)
                }
            };

            match active_sort_dir {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            }
        });

        list
    }));

    let filtered_ref = filtered_nodes.read();
    let filtered_total = filtered_ref.len();
    let (current_page, page_slice) = paginate_slice(&filtered_ref, *table.page.read());

    let has_active_filters = !search_lower.is_empty() || active_rules_count > 0;
    let is_manage = matches!(mode, NodesTableMode::Manage { .. });
    let show_sync_col = is_manage && *show_sync.read();

    let mut column_options = vec![
        ColumnOption {
            id: "source".to_owned(),
            label: "Source".to_owned(),
            visible: *show_source.read(),
        },
        ColumnOption {
            id: "protocols".to_owned(),
            label: "Protocols".to_owned(),
            visible: *show_protocols.read(),
        },
    ];

    if is_manage {
        column_options.push(ColumnOption {
            id: "sync".to_owned(),
            label: "Edge sync".to_owned(),
            visible: *show_sync.read(),
        });
    }

    let toolbar_pad = if flush { "px-5 pt-4 sm:px-6" } else { "" };

    rsx! {
    div { class: "space-y-3",
        if total_nodes > 0 {
            div { class: "space-y-2.5 {toolbar_pad}",
                DataTableToolbar {
                    div { class: "flex flex-1 flex-wrap items-center gap-2",
                        InputGroup { class: "w-full sm:max-w-xs".to_owned(),
                            InputGroupAddon { align: AddonAlign::Start,
                                Icon { name: IconName::Search, size: IconSize::Sm }
                            }
                            InputGroupInput {
                                value: "{table.query}",
                                aria_label: Some("Filter nodes".to_owned()),
                                placeholder: "Filter by name, ID, code, or address…".to_owned(),
                                oninput: move |evt: FormEvent| {
                                    table.query.set(evt.value());
                                    table.page.set(0);
                                },
                            }
                            if !search_lower.is_empty() {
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
                                Icon { name: IconName::Close, size: IconSize::Xs }
                                "Reset"
                            }
                        }
                    }

                    div { class: "flex items-center gap-2.5",
                        if let NodesTableMode::Select { selected_ids, on_change } = &mode {
                            {
                                let sel_count = selected_ids.len();
                                let on_change = *on_change;
                                let sel_label = if sel_count == 0 {
                                    "All active nodes".to_owned()
                                } else if sel_count == 1 {
                                    "1 selected".to_owned()
                                } else {
                                    format!("{sel_count} selected")
                                };

                                rsx! {
                                    span { class: "text-xs text-muted-foreground tabular-nums",
                                        "{sel_label}"
                                    }
                                    if sel_count > 0 {
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            size: ButtonSize::Sm,
                                            onclick: move |_| on_change.call(Vec::new()),
                                            "Use all nodes"
                                        }
                                    }
                                }
                            }
                        } else {
                            span { class: "hidden text-xs text-muted-foreground tabular-nums md:inline",
                                "{filtered_total} of {total_nodes} nodes"
                            }
                        }

                        DataTableColumnToggle {
                            columns: column_options,
                            ontoggle: move |col_id: String| match col_id.as_str() {
                                "source" => {
                                    let next = !*show_source.peek();
                                    show_source.set(next);
                                }
                                "protocols" => {
                                    let next = !*show_protocols.peek();
                                    show_protocols.set(next);
                                }
                                "sync" => {
                                    let next = !*show_sync.peek();
                                    show_sync.set(next);
                                }
                                _ => {}
                            },
                        }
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
            div { class: if flush { "p-6" } else { "" },
                EmptyState {
                    icon: if total_nodes == 0 {
                        IconName::EmptyNodes
                    } else {
                        IconName::EmptySearch
                    },
                    title: if total_nodes == 0 {
                        "No edge nodes configured".to_owned()
                    } else {
                        "No matching nodes".to_owned()
                    },
                    description: Some(if total_nodes == 0 {
                        "Configure a Nomad/Consul discovery source or add a manual edge node."
                            .to_owned()
                    } else {
                        "Try adjusting your search or filter criteria.".to_owned()
                    }),
                    action: if total_nodes == 0 {
                        match &mode {
                            NodesTableMode::Manage {
                                can_manage_nodes: true,
                                on_add_node,
                                ..
                            } => {
                                let on_add_node = *on_add_node;
                                Some(rsx! {
                                    Button {
                                        size: ButtonSize::Sm,
                                        onclick: move |_| on_add_node.call(()),
                                        Icon { name: IconName::Plus, size: IconSize::Sm }
                                        "Add node"
                                    }
                                })
                            }
                            _ => None,
                        }
                    } else {
                        Some(rsx! {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| table.clear_filters(),
                                Icon { name: IconName::Close, size: IconSize::Sm }
                                "Clear filters"
                            }
                        })
                    },
                }
            }
        } else {
            DataTable {
                flush,
                footer: Some(rsx! {
                    DataTablePagination {
                        total_items: filtered_total,
                        page: current_page,
                        page_size: TABLE_PAGE_SIZE,
                        onpagechange: move |next| table.page.set(next),
                    }
                }),
                Table { aria_label: Some("Edge nodes".to_owned()),
                        TableHeader {
                            TableRow {
                                match &mode {
                                    NodesTableMode::Manage { .. } => rsx! {
                                        TableHead { class: "w-14".to_owned(), "Enabled" }
                                    },
                                    NodesTableMode::Select {
                                        selected_ids,
                                        on_change,
                                    } => {
                                        let visible_ids: Vec<String> = page_slice
                                            .iter()
                                            .map(|n| n.config.id.clone())
                                            .collect();
                                        let all_page_selected = !visible_ids.is_empty()
                                            && visible_ids
                                                .iter()
                                                .all(|id| selected_ids.contains(id));
                                        let current = selected_ids.clone();
                                        let on_change = *on_change;

                                        rsx! {
                                            TableHead { class: "w-10 pr-0".to_owned(),
                                                Checkbox {
                                                    checked: all_page_selected,
                                                    aria_label: "Select all visible nodes".to_owned(),
                                                    onchange: move |checked| {
                                                        let next = set_visible_selection(
                                                            &current,
                                                            &visible_ids,
                                                            checked,
                                                        );
                                                        on_change.call(next);
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }

                                DataTableSortHead {
                                    label: "Node".to_owned(),
                                    active: table.sort_direction_for(NodeSortColumn::Label),
                                    onclick: move |()| table.toggle_sort(NodeSortColumn::Label),
                                }
                                if *show_source.read() {
                                    DataTableSortHead {
                                        label: "Source".to_owned(),
                                        active: table.sort_direction_for(NodeSortColumn::Origin),
                                        onclick: move |()| table.toggle_sort(NodeSortColumn::Origin),
                                    }
                                }
                                if *show_protocols.read() {
                                    TableHead { "Protocols" }
                                }
                                if show_sync_col {
                                    DataTableSortHead {
                                        label: "Edge sync".to_owned(),
                                        active: table.sort_direction_for(NodeSortColumn::Health),
                                        onclick: move |()| table.toggle_sort(NodeSortColumn::Health),
                                    }
                                }
                                if is_manage {
                                    TableHead { class: "text-right".to_owned(), "Actions" }
                                }
                            }
                        }

                        TableBody {
                            for node in page_slice {
                                {
                                    let row_mode = match &mode {
                                        NodesTableMode::Manage {
                                            can_manage_nodes,
                                            on_toggle,
                                            on_edit,
                                            on_reset_override,
                                            on_duplicate,
                                            on_delete,
                                            ..
                                        } => {
                                            let id_toggle = node.config.id.clone();
                                            let node_edit = node.clone();
                                            let node_reset = node.clone();
                                            let node_dup = node.clone();
                                            let node_del = node.clone();
                                            let on_toggle = *on_toggle;
                                            let on_edit = *on_edit;
                                            let on_reset_override = *on_reset_override;
                                            let on_duplicate = *on_duplicate;
                                            let on_delete = *on_delete;

                                            NodeRowMode::Manage {
                                                can_manage_nodes: *can_manage_nodes,
                                                ontoggle: EventHandler::new(move |enabled| {
                                                    on_toggle.call((id_toggle.clone(), enabled));
                                                }),
                                                onedit: EventHandler::new(move |()| {
                                                    on_edit.call(node_edit.clone());
                                                }),
                                                onreset_override: EventHandler::new(move |()| {
                                                    on_reset_override.call(node_reset.clone());
                                                }),
                                                onduplicate: EventHandler::new(move |()| {
                                                    on_duplicate.call(node_dup.clone());
                                                }),
                                                ondelete: EventHandler::new(move |()| {
                                                    on_delete.call(node_del.clone());
                                                }),
                                            }
                                        }
                                        NodesTableMode::Select {
                                            selected_ids,
                                            on_change,
                                        } => {
                                            let is_selected =
                                                selected_ids.contains(&node.config.id);
                                            let selected_for_row = selected_ids.clone();
                                            let id_for_row = node.config.id.clone();
                                            let on_change = *on_change;

                                            NodeRowMode::Select {
                                                selected: is_selected,
                                                ontoggle_select: EventHandler::new(move |()| {
                                                    let next = toggle_selection(
                                                        &selected_for_row,
                                                        &id_for_row,
                                                    );
                                                    on_change.call(next);
                                                }),
                                            }
                                        }
                                    };

                                    rsx! {
                                        NodeRow {
                                            key: "{node.config.id}",
                                            node,
                                            show_source: *show_source.read(),
                                            show_protocols: *show_protocols.read(),
                                            show_sync: show_sync_col,
                                            mode: row_mode,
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

fn origin_sort_key(origin: &NodeOrigin) -> &str {
    match origin {
        NodeOrigin::Manual => "Manual",
        NodeOrigin::Discovered { source_label, .. } => source_label.as_str(),
    }
}

fn health_rank(health: NodeHealth) -> u8 {
    match health {
        NodeHealth::Online => 0,
        NodeHealth::Manual => 1,
        NodeHealth::Degraded => 2,
        NodeHealth::Draining => 3,
        NodeHealth::Missing => 4,
    }
}
