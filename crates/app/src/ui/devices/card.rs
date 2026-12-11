use dioxus::prelude::*;
use domain::{DevicePreset, DeviceSummary};
use ui_kit::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Checkbox, DropdownItem, DropdownMenu,
    DropdownSeparator, Icon, IconName, IconSize, Switch, TableCell, TableRow, Timestamp,
};

fn format_routing_label(include_count: usize, rule_count: usize, supports_rules: bool) -> String {
    if !supports_rules {
        return "—".to_owned();
    }

    match (include_count, rule_count) {
        (0, 0) => "Direct (default)".to_owned(),
        (b, 0) => format!("{b} {}", if b == 1 { "bundle" } else { "bundles" }),
        (0, r) => format!("{r} {}", if r == 1 { "rule" } else { "rules" }),
        (b, r) => format!(
            "{b} {} · {r} {}",
            if b == 1 { "bundle" } else { "bundles" },
            if r == 1 { "rule" } else { "rules" },
        ),
    }
}

#[component]
pub fn DeviceRow(
    device: DeviceSummary,
    selected: bool,
    supports_rules: bool,
    show_client: bool,
    show_routing: bool,
    show_last_seen: bool,
    onselect: EventHandler<bool>,
    ontoggle: EventHandler<bool>,
    onshare: EventHandler<()>,
    onpreview: EventHandler<()>,
    onedit: EventHandler<()>,
    onrotate_url: EventHandler<()>,
    onrotate_creds: EventHandler<()>,
    ondelete: EventHandler<()>,
) -> Element {
    let preset_icon = match device.preset {
        DevicePreset::Desktop => IconName::PresetDesktop,
        DevicePreset::Mobile => IconName::PresetMobile,
    };

    let routing_label =
        format_routing_label(device.include_count, device.rule_count, supports_rules);
    let routing_muted = !supports_rules || (device.include_count == 0 && device.rule_count == 0);
    let device_name = device.name.clone();

    rsx! {
        TableRow {
            selected,
            muted: !device.enabled,
            class: "cursor-pointer".to_owned(),
            onclick: move |_| onedit.call(()),

            TableCell { class: "w-10 pr-0".to_owned(),
                div {
                    onclick: move |evt: MouseEvent| evt.stop_propagation(),
                    Checkbox {
                        checked: selected,
                        aria_label: format!("Select {device_name}"),
                        onchange: move |next| onselect.call(next),
                    }
                }
            }

            // Device identity
            TableCell { class: "min-w-52".to_owned(),
                div { class: "flex min-w-0 items-center gap-3",
                    div {
                        onclick: move |evt: MouseEvent| evt.stop_propagation(),
                        Switch {
                            checked: device.enabled,
                            aria_label: format!("Toggle {device_name}"),
                            onchange: move |next| ontoggle.call(next),
                        }
                    }

                    div { class: "flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-primary/25 bg-primary/12 text-primary",
                        Icon { name: preset_icon, size: IconSize::Md }
                    }

                    div { class: "min-w-0 flex-1",
                        span { class: "block truncate text-sm font-semibold tracking-tight text-foreground",
                            "{device.name}"
                        }
                        if !device.note.is_empty() {
                            p { class: "max-w-xs truncate text-xs text-muted-foreground",
                                "{device.note}"
                            }
                        } else {
                            p { class: "truncate text-xs text-muted-foreground",
                                "{device.preset.label()}"
                            }
                        }
                    }
                }
            }

            // Client config format
            if show_client {
                TableCell { class: "whitespace-nowrap".to_owned(),
                    Badge {
                        variant: BadgeVariant::Outline,
                        class: "font-mono".to_owned(),
                        "{device.client_format}"
                    }
                }
            }

            // Routing summary
            if show_routing {
                TableCell { class: "whitespace-nowrap".to_owned(),
                    span {
                        class: if routing_muted {
                            "text-xs text-muted-foreground"
                        } else {
                            "text-xs font-medium text-foreground tabular-nums"
                        },
                        "{routing_label}"
                    }
                }
            }

            // Last fetch telemetry
            if show_last_seen {
                TableCell { class: "max-w-48 whitespace-nowrap".to_owned(),
                    if let Some(ts) = &device.last_seen_at {
                        div { class: "text-xs text-foreground tabular-nums",
                            Timestamp { value: ts.clone() }
                        }
                    } else {
                        div { class: "text-xs text-muted-foreground", "Never fetched" }
                    }
                    if let Some(ua) = &device.last_seen_ua {
                        p { class: "truncate text-xs text-muted-foreground", "{ua}" }
                    }
                }
            }

            // Actions: primary Share + frosted DropdownMenu
            TableCell { class: "w-44 text-right".to_owned(),
                div {
                    class: "flex items-center justify-end gap-2",
                    onclick: move |evt: MouseEvent| evt.stop_propagation(),

                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        onclick: move |_| onshare.call(()),
                        Icon { name: IconName::QrCode, size: IconSize::Sm }
                        "Share / QR"
                    }

                    DropdownMenu { aria_label: format!("More actions for {device_name}"),
                        DropdownItem {
                            icon: Some(IconName::FileCode),
                            onclick: move |_| onpreview.call(()),
                            "Preview config"
                        }
                        DropdownItem {
                            icon: Some(IconName::Pencil),
                            onclick: move |_| onedit.call(()),
                            "Edit"
                        }
                        DropdownSeparator {}
                        DropdownItem {
                            icon: Some(IconName::Link),
                            onclick: move |_| onrotate_url.call(()),
                            "Rotate subscription URL"
                        }
                        DropdownItem {
                            icon: Some(IconName::Key),
                            onclick: move |_| onrotate_creds.call(()),
                            "Rotate credentials"
                        }
                        DropdownSeparator {}
                        DropdownItem {
                            icon: Some(IconName::Trash),
                            destructive: true,
                            onclick: move |_| ondelete.call(()),
                            "Delete"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::format_routing_label;

    #[test]
    fn format_routing_label_handles_rule_support_and_counts() {
        assert_eq!(format_routing_label(3, 2, false), "—");
        assert_eq!(format_routing_label(0, 0, false), "—");
        assert_eq!(format_routing_label(0, 0, true), "Direct (default)");
        assert_eq!(format_routing_label(1, 0, true), "1 bundle");
        assert_eq!(format_routing_label(0, 2, true), "2 rules");
        assert_eq!(format_routing_label(2, 1, true), "2 bundles · 1 rule");
    }
}
