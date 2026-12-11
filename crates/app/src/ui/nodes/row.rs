use dioxus::prelude::*;
use domain::{EdgeProtocol, NodeHealth, NodeOrigin, NodeView};
use ui_kit::{
    Button, ButtonSize, ButtonVariant, Checkbox, DropdownItem, DropdownMenu, DropdownSeparator,
    Icon, IconName, IconSize, StatusDot, StatusTone, Switch, TableCell, TableRow, Timestamp,
    Tooltip, TooltipSide,
};

use crate::ui::state::find_protocol_sync;

#[derive(Clone, PartialEq)]
pub enum NodeRowMode {
    Manage {
        can_manage_nodes: bool,
        ontoggle: EventHandler<bool>,
        onedit: EventHandler<()>,
        onreset_override: EventHandler<()>,
        onduplicate: EventHandler<()>,
        ondelete: EventHandler<()>,
    },
    Select {
        selected: bool,
        ontoggle_select: EventHandler<()>,
    },
}

#[component]
pub fn NodeRow(
    node: NodeView,
    show_source: bool,
    show_protocols: bool,
    show_sync: bool,
    mode: NodeRowMode,
) -> Element {
    let is_manual = matches!(node.origin, NodeOrigin::Manual);
    let is_missing = node.health == NodeHealth::Missing;
    let node_label = node.config.label.clone();

    let (is_selected, row_onclick) = match &mode {
        NodeRowMode::Manage { onedit, .. } => {
            let onedit_row = *onedit;
            (false, Some(EventHandler::new(move |_| onedit_row.call(()))))
        }
        NodeRowMode::Select {
            selected,
            ontoggle_select,
        } => {
            let ontoggle_row = *ontoggle_select;
            (
                *selected,
                Some(EventHandler::new(move |_| ontoggle_row.call(()))),
            )
        }
    };

    let origin_label = match &node.origin {
        NodeOrigin::Manual => "Manual".to_owned(),
        NodeOrigin::Discovered { source_label, .. } => source_label.clone(),
    };

    let (status_tone, status_tooltip) = if !node.config.enabled && !is_missing {
        (
            StatusTone::Neutral,
            "Disabled — switch is off; excluded from client subscriptions",
        )
    } else {
        match node.health {
            NodeHealth::Online => (
                StatusTone::Success,
                "Online — healthy in discovery and included in subscriptions",
            ),
            NodeHealth::Manual => (
                StatusTone::Success,
                "Active — manual node included in subscriptions (no discovery probe)",
            ),
            NodeHealth::Degraded => (
                StatusTone::Warning,
                "Degraded — discovery reports partial or unhealthy allocations",
            ),
            NodeHealth::Draining => (
                StatusTone::Warning,
                "Draining — node is draining workloads in discovery",
            ),
            NodeHealth::Missing => (
                StatusTone::Destructive,
                "Offline — no longer reported by its discovery source",
            ),
        }
    };

    let show_customized = node.customized && !is_missing;

    let datacenter = node
        .metadata
        .get("nomad.datacenter")
        .or_else(|| node.metadata.get("nomad.node_name"))
        .cloned();

    let xray_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Xray);
    let hy2_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Hysteria2);

    let address_display = if node.config.address.trim().is_empty() {
        "No address".to_owned()
    } else {
        node.config.address.clone()
    };

    rsx! {
        TableRow {
            selected: is_selected,
            muted: !node.config.enabled || is_missing,
            class: "cursor-pointer".to_owned(),
            onclick: row_onclick,

            // Leading control: global enable switch (Manage) or device selection checkbox (Select)
            match &mode {
                NodeRowMode::Manage { ontoggle, .. } => {
                    let ontoggle = *ontoggle;
                    rsx! {
                        TableCell { class: "w-14".to_owned(),
                            div {
                                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                Switch {
                                    checked: node.config.enabled,
                                    disabled: is_missing,
                                    aria_label: format!("Enable {}", node.config.label),
                                    onchange: move |next| ontoggle.call(next),
                                }
                            }
                        }
                    }
                }
                NodeRowMode::Select {
                    selected,
                    ontoggle_select,
                } => {
                    let selected = *selected;
                    let ontoggle_select = *ontoggle_select;
                    rsx! {
                        TableCell { class: "w-11".to_owned(),
                            div {
                                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                Checkbox {
                                    checked: selected,
                                    aria_label: format!("Select {}", node.config.label),
                                    onchange: move |_| ontoggle_select.call(()),
                                }
                            }
                        }
                    }
                }
            }

            // Identity and address with health/availability status indicator
            TableCell { class: "min-w-52".to_owned(),
                div { class: "flex items-center gap-3.5",
                    StatusDot {
                        tone: status_tone,
                        tooltip: Some(status_tooltip.to_owned()),
                        tooltip_side: TooltipSide::Right,
                    }
                    div { class: "min-w-0 space-y-0.5",
                        div { class: "truncate text-sm font-semibold tracking-tight text-foreground",
                            "{node.config.label}"
                        }
                        div { class: "truncate font-mono text-xs text-muted-foreground tabular-nums",
                            "{address_display} · {node.config.code}"
                            if let Some(dc) = datacenter {
                                " · {dc}"
                            }
                        }
                    }
                }
            }

            // Source / provenance
            if show_source {
                TableCell { class: "whitespace-nowrap".to_owned(),
                    div { class: "space-y-0.5",
                        div { class: "text-xs font-medium text-foreground", "{origin_label}" }
                        if show_customized {
                            div { class: "text-[11px] text-muted-foreground", "Customized" }
                        }
                    }
                }
            }

            // Protocol endpoints
            if show_protocols {
                TableCell {
                    div { class: "flex flex-wrap items-center gap-2",
                        if let Some(xray) = &node.config.xray {
                            {
                                let sync_note = match xray_sync {
                                    Some(st) if st.healthy => " · edge sync healthy".to_owned(),
                                    Some(st) => format!(
                                        " · {}",
                                        st.last_error.as_deref().unwrap_or("sync degraded")
                                    ),
                                    None => String::new(),
                                };
                                let tip = format!(
                                    "Xray VLESS-REALITY · SNI {} · {}{sync_note}",
                                    xray.sni, xray.fingerprint
                                );

                                rsx! {
                                    Tooltip { content: tip,
                                        div {
                                            class: "inline-flex items-center gap-2 rounded-lg border border-border bg-secondary/50 px-2.5 py-1 text-xs tabular-nums",
                                            if let Some(st) = xray_sync {
                                                StatusDot {
                                                    tone: if st.healthy { StatusTone::Success } else { StatusTone::Warning },
                                                }
                                            }
                                            span { class: "font-medium text-foreground", "Xray" }
                                            span { class: "font-mono text-muted-foreground", ":{xray.port}" }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(hy2) = &node.config.hysteria {
                            {
                                let sync_note = match hy2_sync {
                                    Some(st) if st.healthy => " · edge sync healthy".to_owned(),
                                    Some(st) => format!(
                                        " · {}",
                                        st.last_error.as_deref().unwrap_or("sync degraded")
                                    ),
                                    None => String::new(),
                                };
                                let tip = format!("Hysteria 2 · SNI {}{sync_note}", hy2.sni);

                                rsx! {
                                    Tooltip { content: tip,
                                        div {
                                            class: "inline-flex items-center gap-2 rounded-lg border border-border bg-secondary/50 px-2.5 py-1 text-xs tabular-nums",
                                            if let Some(st) = hy2_sync {
                                                StatusDot {
                                                    tone: if st.healthy { StatusTone::Success } else { StatusTone::Warning },
                                                }
                                            }
                                            span { class: "font-medium text-foreground", "Hysteria 2" }
                                            span { class: "font-mono text-muted-foreground", ":{hy2.port}" }
                                        }
                                    }
                                }
                            }
                        }
                        if node.config.xray.is_none() && node.config.hysteria.is_none() {
                            span { class: "text-xs text-muted-foreground", "No protocols" }
                        }
                    }
                }
            }

            // Live edge sync summary
            if show_sync {
                TableCell { class: "max-w-52".to_owned(),
                    div { class: "min-w-0 space-y-0.5 text-xs",
                        if node.sync_statuses.is_empty() {
                            span { class: "text-muted-foreground", "No edge API" }
                        } else {
                            for st in &node.sync_statuses {
                                if st.healthy {
                                    div {
                                        key: "{st.id}",
                                        class: "flex items-center gap-1.5 truncate tabular-nums text-success",
                                        if let Some(detail) = &st.detail {
                                            "{detail}"
                                        } else {
                                            "Synced ({st.active_users})"
                                        }
                                    }
                                } else {
                                    {
                                        let err_text = st
                                            .last_error
                                            .as_deref()
                                            .unwrap_or("Degraded")
                                            .to_owned();

                                        rsx! {
                                            div { key: "{st.id}", class: "min-w-0",
                                                Tooltip { content: err_text.clone(),
                                                    span { class: "block truncate text-destructive",
                                                        "{err_text}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(last_sync) = node
                                .sync_statuses
                                .iter()
                                .find_map(|st| st.last_sync_at.as_ref())
                            {
                                div { class: "text-muted-foreground tabular-nums",
                                    Timestamp { value: last_sync.clone() }
                                }
                            }
                        }
                    }
                }
            }

            // Row actions (Manage mode only)
            if let NodeRowMode::Manage {
                can_manage_nodes,
                onedit,
                onreset_override,
                onduplicate,
                ondelete,
                ..
            } = mode
            {
                TableCell { class: "w-36 text-right".to_owned(),
                    div {
                        class: "flex items-center justify-end gap-2",
                        onclick: move |evt: MouseEvent| evt.stop_propagation(),
                        if !is_missing && (!is_manual || can_manage_nodes) {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| onedit.call(()),
                                Icon { name: IconName::Pencil, size: IconSize::Sm }
                                if is_manual { "Edit" } else { "Configure" }
                            }
                        }

                        if !is_manual || can_manage_nodes {
                            DropdownMenu { aria_label: format!("More actions for {node_label}"),
                                if is_manual {
                                    DropdownItem {
                                        icon: Some(IconName::Copy),
                                        onclick: move |_| onduplicate.call(()),
                                        "Duplicate node"
                                    }
                                    DropdownSeparator {}
                                    DropdownItem {
                                        icon: Some(IconName::Trash),
                                        destructive: true,
                                        onclick: move |_| ondelete.call(()),
                                        "Delete node"
                                    }
                                } else if node.customized {
                                    DropdownItem {
                                        icon: Some(IconName::RotateCcw),
                                        destructive: is_missing,
                                        onclick: move |_| onreset_override.call(()),
                                        if is_missing {
                                            "Remove stale override"
                                        } else {
                                            "Reset to discovered"
                                        }
                                    }
                                } else {
                                    DropdownItem {
                                        icon: Some(IconName::Pencil),
                                        onclick: move |_| onedit.call(()),
                                        "Override settings"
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
