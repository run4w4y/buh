use dioxus::prelude::*;
use domain::{
    DevicePreset, DeviceSummary, NodeHealth, NodeOrigin, NodeView, RuleSetSource, RuleSetView,
};
use serde::{Deserialize, Serialize};
use ui_kit::{
    CommandEntry, Icon, IconName, IconSize, StatusDot, StatusTone, sidebar_child_item_class,
    sidebar_group_row_class,
};

use crate::ui::bundles::sorted_bundles;
use crate::ui::nodes::sorted_nodes;
use crate::ui::rule_sets::sorted_rule_sets;
use crate::ui::state::ConsoleData;
use crate::ui::{ConsoleSection, Route};

pub(super) const SIDEBAR_PREVIEW_LIMIT: usize = 5;
pub(super) const SIDEBAR_STORAGE_KEY: &str = "buh-sidebar-sections";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(super) struct SidebarSections {
    #[serde(default)]
    pub devices: bool,
    #[serde(default)]
    pub bundles: bool,
    #[serde(default, rename = "rule-sets")]
    pub rule_sets: bool,
    #[serde(default)]
    pub nodes: bool,
}

impl SidebarSections {
    pub(super) fn for_active_section(section: Option<ConsoleSection>) -> Self {
        let mut state = Self::default();
        if let Some(sec) = section {
            state.expand(sec);
        }
        state
    }

    pub(super) fn is_expanded(&self, section: ConsoleSection) -> bool {
        match section {
            ConsoleSection::Devices => self.devices,
            ConsoleSection::Bundles => self.bundles,
            ConsoleSection::RuleSets => self.rule_sets,
            ConsoleSection::Nodes => self.nodes,
            ConsoleSection::Overview => false,
        }
    }

    pub(super) fn expand(&mut self, section: ConsoleSection) {
        match section {
            ConsoleSection::Devices => self.devices = true,
            ConsoleSection::Bundles => self.bundles = true,
            ConsoleSection::RuleSets => self.rule_sets = true,
            ConsoleSection::Nodes => self.nodes = true,
            ConsoleSection::Overview => {}
        }
    }

    pub(super) fn toggle(&mut self, section: ConsoleSection) {
        match section {
            ConsoleSection::Devices => self.devices = !self.devices,
            ConsoleSection::Bundles => self.bundles = !self.bundles,
            ConsoleSection::RuleSets => self.rule_sets = !self.rule_sets,
            ConsoleSection::Nodes => self.nodes = !self.nodes,
            ConsoleSection::Overview => {}
        }
    }

    pub(super) fn merge_persisted(raw_json: &str, active_section: Option<ConsoleSection>) -> Self {
        let mut parsed = serde_json::from_str::<Self>(raw_json)
            .unwrap_or_else(|_| Self::for_active_section(active_section));

        if let Some(sec) = active_section {
            parsed.expand(sec);
        }

        parsed
    }
}

pub(super) enum CommandAction {
    Navigate(Route),
    SetTheme(ui_kit::ThemePreference),
    Logout,
}

impl CommandAction {
    pub(super) fn parse(id: &str) -> Option<Self> {
        match id {
            "nav:overview" => Some(Self::Navigate(Route::Console {})),
            "nav:devices" => Some(Self::Navigate(Route::ConsoleDevices {})),
            "nav:bundles" => Some(Self::Navigate(Route::ConsoleBundles {})),
            "nav:rule-sets" => Some(Self::Navigate(Route::ConsoleRuleSets {})),
            "nav:nodes" => Some(Self::Navigate(Route::ConsoleNodes {})),
            "action:new-device" => Some(Self::Navigate(Route::ConsoleDeviceNew {})),
            "action:new-bundle" => Some(Self::Navigate(Route::ConsoleBundleNew {})),
            "action:new-rule-set" => Some(Self::Navigate(Route::ConsoleRuleSetNew {})),
            "action:new-node" => Some(Self::Navigate(Route::ConsoleNodeNew {})),
            "session:logout" => Some(Self::Logout),
            other => {
                if let Some(mode) = other.strip_prefix("theme:") {
                    return mode.parse().ok().map(Self::SetTheme);
                }

                if let Some(id) = other.strip_prefix("device:") {
                    return Some(Self::Navigate(Route::ConsoleDeviceDetail {
                        id: id.to_owned(),
                    }));
                }

                if let Some(slug) = other.strip_prefix("bundle:") {
                    return Some(Self::Navigate(Route::ConsoleBundleDetail {
                        slug: slug.to_owned(),
                    }));
                }

                if let Some(slug) = other.strip_prefix("rule-set:") {
                    return Some(Self::Navigate(Route::ConsoleRuleSetDetail {
                        slug: slug.to_owned(),
                    }));
                }

                if let Some(id) = other.strip_prefix("node:") {
                    return Some(Self::Navigate(Route::ConsoleNodeDetail {
                        id: id.to_owned(),
                    }));
                }

                None
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SidebarChildItem {
    pub key: String,
    pub label: String,
    pub route: Route,
    pub active: bool,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SidebarEmptyAction {
    pub label: String,
    pub route: Route,
    pub is_create: bool,
}

pub(super) fn sorted_devices(devices: &[DeviceSummary]) -> Vec<DeviceSummary> {
    let mut sorted = devices.to_vec();
    sorted.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    sorted
}

pub(super) fn device_tone(device: &DeviceSummary) -> StatusTone {
    if device.enabled {
        StatusTone::Success
    } else {
        StatusTone::Neutral
    }
}

pub(super) fn rule_set_tone(view: &RuleSetView) -> StatusTone {
    if view.status.stale {
        StatusTone::Warning
    } else if view.status.last_error.is_some() {
        StatusTone::Destructive
    } else if view.status.synced {
        StatusTone::Success
    } else {
        StatusTone::Warning
    }
}

pub(super) fn node_tone(node: &NodeView) -> StatusTone {
    match node.health {
        NodeHealth::Online => {
            if node.config.enabled {
                StatusTone::Success
            } else {
                StatusTone::Neutral
            }
        }
        NodeHealth::Manual => {
            if node.config.enabled {
                StatusTone::Primary
            } else {
                StatusTone::Neutral
            }
        }
        NodeHealth::Draining => StatusTone::Warning,
        NodeHealth::Missing | NodeHealth::Degraded => StatusTone::Destructive,
    }
}

pub(super) fn section_needs_expanded_list(items: &[SidebarChildItem]) -> bool {
    items
        .iter()
        .position(|item| item.active)
        .is_some_and(|idx| idx >= SIDEBAR_PREVIEW_LIMIT)
}

#[component]
pub(super) fn SidebarNavSection(
    section_id: &'static str,
    title: String,
    icon: IconName,
    section_route: Route,
    active: bool,
    expanded: bool,
    show_all: bool,
    items: Vec<SidebarChildItem>,
    empty_action: SidebarEmptyAction,
    on_toggle_expand: EventHandler<()>,
    on_toggle_show_all: EventHandler<()>,
) -> Element {
    let panel_id = format!("sidebar-group-{section_id}");
    let total = items.len();
    let visible_count = if show_all {
        total
    } else {
        total.min(SIDEBAR_PREVIEW_LIMIT)
    };
    let remaining = total.saturating_sub(visible_count);
    let icon_class = if active {
        "text-primary".to_owned()
    } else {
        String::new()
    };

    rsx! {
        div { class: "space-y-0.5",
            div { class: sidebar_group_row_class(active),
                Link {
                    to: section_route,
                    class: "flex min-w-0 flex-1 items-center gap-2.5 px-2.5 py-2 text-[13.5px] font-medium",
                    Icon { name: icon, size: IconSize::Md, class: icon_class }
                    span { class: "flex-1 truncate", "{title}" }
                }
                button {
                    r#type: "button",
                    aria_label: "Toggle {title}",
                    aria_expanded: "{expanded}",
                    aria_controls: "{panel_id}",
                    class: "ui-transition mr-1 inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground",
                    onclick: move |_| on_toggle_expand.call(()),
                    Icon {
                        name: if expanded { IconName::ChevronDown } else { IconName::ChevronRight },
                        size: IconSize::Sm,
                    }
                }
            }

            if expanded {
                div {
                    id: "{panel_id}",
                    class: "ml-3.5 space-y-0.5 border-l border-border/80 py-0.5 pl-2.5",
                    if items.is_empty() {
                        Link {
                            to: empty_action.route,
                            class: if empty_action.is_create {
                                "ui-transition flex items-center gap-1.5 rounded-md px-2 py-1.5 text-[12px] font-medium text-muted-foreground hover:bg-secondary hover:text-foreground"
                            } else {
                                "ui-transition flex items-center gap-1.5 rounded-md px-2 py-1.5 text-[12px] text-muted-foreground/80 hover:bg-secondary/60 hover:text-foreground"
                            },
                            if empty_action.is_create {
                                Icon { name: IconName::Plus, size: IconSize::Xs }
                            }
                            span { class: "truncate", "{empty_action.label}" }
                        }
                    } else {
                        for item in items.into_iter().take(visible_count) {
                            Link {
                                key: "{item.key}",
                                to: item.route,
                                title: "{item.label}",
                                class: sidebar_child_item_class(item.active),
                                StatusDot { tone: item.tone }
                                span { class: "min-w-0 flex-1 truncate", "{item.label}" }
                            }
                        }

                        if total > SIDEBAR_PREVIEW_LIMIT {
                            button {
                                r#type: "button",
                                class: "ui-transition flex w-full cursor-pointer items-center gap-1.5 rounded-md px-2 py-1 text-left text-[11.5px] font-medium text-muted-foreground hover:bg-secondary/70 hover:text-foreground",
                                onclick: move |_| on_toggle_show_all.call(()),
                                if remaining > 0 {
                                    "Show {remaining} more"
                                } else {
                                    "Show less"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn build_command_entries(data: &ConsoleData, user_label: &str) -> Vec<CommandEntry> {
    let mut entries = vec![
        CommandEntry {
            id: "nav:overview".to_owned(),
            group: "Navigation".to_owned(),
            label: "Overview".to_owned(),
            description: Some("Fleet telemetry, active devices, and control-plane sync".to_owned()),
            icon: IconName::Overview,
            status_tone: None,
            shortcut: None,
            keywords: "overview dashboard home telemetry summary".to_owned(),
        },
        CommandEntry {
            id: "nav:devices".to_owned(),
            group: "Navigation".to_owned(),
            label: "Devices".to_owned(),
            description: Some("Manage subscriptions, QR codes, and client formats".to_owned()),
            icon: IconName::Devices,
            status_tone: None,
            shortcut: None,
            keywords: "devices phones laptops clients subscriptions qr".to_owned(),
        },
        CommandEntry {
            id: "nav:bundles".to_owned(),
            group: "Navigation".to_owned(),
            label: "Rule bundles".to_owned(),
            description: Some("Edit routing rules and evaluation priority".to_owned()),
            icon: IconName::Bundles,
            status_tone: None,
            shortcut: None,
            keywords: "bundles rules routing dsl visual code".to_owned(),
        },
        CommandEntry {
            id: "nav:rule-sets".to_owned(),
            group: "Navigation".to_owned(),
            label: "Rule sets".to_owned(),
            description: Some("Manage global authored and synced headless rule sets".to_owned()),
            icon: IconName::Sources,
            status_tone: None,
            shortcut: None,
            keywords: "rule sets catalogs geosite geoip feeds".to_owned(),
        },
        CommandEntry {
            id: "nav:nodes".to_owned(),
            group: "Navigation".to_owned(),
            label: "Edge nodes & sync".to_owned(),
            description: Some("Inspect discovered edge endpoints and reconcile".to_owned()),
            icon: IconName::Nodes,
            status_tone: None,
            shortcut: None,
            keywords: "nodes edge xray hysteria nomad sync reconcile".to_owned(),
        },
        CommandEntry {
            id: "action:new-device".to_owned(),
            group: "Quick actions".to_owned(),
            label: "New device".to_owned(),
            description: Some("Enroll a device and generate its subscription QR".to_owned()),
            icon: IconName::Plus,
            status_tone: None,
            shortcut: None,
            keywords: "create add enroll device subscription".to_owned(),
        },
        CommandEntry {
            id: "action:new-bundle".to_owned(),
            group: "Quick actions".to_owned(),
            label: "New rule bundle".to_owned(),
            description: Some("Author a composable routing bundle".to_owned()),
            icon: IconName::Plus,
            status_tone: None,
            shortcut: None,
            keywords: "create add rule bundle policy".to_owned(),
        },
        CommandEntry {
            id: "action:new-rule-set".to_owned(),
            group: "Quick actions".to_owned(),
            label: "New rule set".to_owned(),
            description: Some("Create an authored matcher list or synced feed".to_owned()),
            icon: IconName::Plus,
            status_tone: None,
            shortcut: None,
            keywords: "create add rule set geosite geoip feed".to_owned(),
        },
    ];

    if data.can_manage_nodes {
        entries.push(CommandEntry {
            id: "action:new-node".to_owned(),
            group: "Quick actions".to_owned(),
            label: "Add edge node".to_owned(),
            description: Some("Register a manual Xray or Hysteria 2 edge node".to_owned()),
            icon: IconName::Plus,
            status_tone: None,
            shortcut: None,
            keywords: "create add edge node server xray hysteria".to_owned(),
        });
    }

    for dev in sorted_devices(&data.devices) {
        let icon = match dev.preset {
            DevicePreset::Desktop => IconName::PresetDesktop,
            DevicePreset::Mobile => IconName::PresetMobile,
        };
        let detail = if dev.note.is_empty() {
            format!("{} · {}", dev.client_format, dev.preset.label())
        } else {
            format!("{} · {}", dev.client_format, dev.note)
        };
        let state_kw = if dev.enabled { "enabled" } else { "disabled" };

        entries.push(CommandEntry {
            id: format!("device:{}", dev.id),
            group: "Devices".to_owned(),
            label: dev.name.clone(),
            description: Some(detail),
            icon,
            status_tone: Some(device_tone(&dev)),
            shortcut: None,
            keywords: format!(
                "device {} {} {} {} {} {} {}",
                dev.id,
                dev.client_format,
                dev.preset.label(),
                dev.note,
                state_kw,
                dev.included_refs.join(" "),
                dev.node_ids.join(" "),
            ),
        });
    }

    for bundle in sorted_bundles(&data.bundles) {
        let desc = if bundle.description.is_empty() {
            format!("@{}", bundle.slug)
        } else {
            format!("@{} · {}", bundle.slug, bundle.description)
        };

        entries.push(CommandEntry {
            id: format!("bundle:{}", bundle.slug),
            group: "Rule bundles".to_owned(),
            label: bundle.name.clone(),
            description: Some(desc),
            icon: IconName::Bundles,
            status_tone: Some(StatusTone::Primary),
            shortcut: None,
            keywords: format!("bundle {} {}", bundle.slug, bundle.description),
        });
    }

    for rs in sorted_rule_sets(&data.rule_sets) {
        let (origin_label, geo_kw) = match &rs.spec.source {
            RuleSetSource::Authored { .. } => ("Authored", String::new()),
            RuleSetSource::Synced { geo_alias, .. } => (
                "Synced",
                geo_alias
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            ),
        };
        let desc = format!(
            "@{} · {} matchers · {}",
            rs.spec.slug, rs.status.compacted_count, origin_label
        );

        entries.push(CommandEntry {
            id: format!("rule-set:{}", rs.spec.slug),
            group: "Rule sets".to_owned(),
            label: rs.spec.name.clone(),
            description: Some(desc),
            icon: IconName::Sources,
            status_tone: Some(rule_set_tone(&rs)),
            shortcut: None,
            keywords: format!(
                "rule set {} {} {} {}",
                rs.spec.slug, rs.spec.description, origin_label, geo_kw
            ),
        });
    }

    for node in sorted_nodes(&data.nodes) {
        let origin_label = match &node.origin {
            NodeOrigin::Manual => "Manual".to_owned(),
            NodeOrigin::Discovered { source_label, .. } => source_label.clone(),
        };
        let mut protos = Vec::new();
        if node.config.xray.is_some() {
            protos.push("xray");
        }
        if node.config.hysteria.is_some() {
            protos.push("hysteria");
        }
        let meta_vals: Vec<&str> = node.metadata.values().map(String::as_str).collect();
        let desc = format!(
            "{} · {} · {}",
            node.config.code.to_ascii_uppercase(),
            node.config.address,
            origin_label
        );

        entries.push(CommandEntry {
            id: format!("node:{}", node.config.id),
            group: "Edge nodes".to_owned(),
            label: node.config.label.clone(),
            description: Some(desc),
            icon: IconName::Nodes,
            status_tone: Some(node_tone(&node)),
            shortcut: None,
            keywords: format!(
                "node edge {} {} {} {} {} {}",
                node.config.id,
                node.config.code,
                node.config.address,
                origin_label,
                protos.join(" "),
                meta_vals.join(" "),
            ),
        });
    }

    entries.extend([
        CommandEntry {
            id: "theme:dark".to_owned(),
            group: "Appearance".to_owned(),
            label: "Switch to Dark theme".to_owned(),
            description: None,
            icon: IconName::Moon,
            status_tone: None,
            shortcut: None,
            keywords: "theme dark obsidian night".to_owned(),
        },
        CommandEntry {
            id: "theme:light".to_owned(),
            group: "Appearance".to_owned(),
            label: "Switch to Light theme".to_owned(),
            description: None,
            icon: IconName::Sun,
            status_tone: None,
            shortcut: None,
            keywords: "theme light day".to_owned(),
        },
        CommandEntry {
            id: "theme:system".to_owned(),
            group: "Appearance".to_owned(),
            label: "Follow System theme".to_owned(),
            description: None,
            icon: IconName::Monitor,
            status_tone: None,
            shortcut: None,
            keywords: "theme system auto os".to_owned(),
        },
        CommandEntry {
            id: "session:logout".to_owned(),
            group: "Account".to_owned(),
            label: "Sign out".to_owned(),
            description: Some(format!("Signed in as {user_label}")),
            icon: IconName::SignOut,
            status_tone: None,
            shortcut: None,
            keywords: "logout sign out session exit".to_owned(),
        },
    ]);

    entries
}

#[cfg(test)]
mod test {
    use domain::{
        DeviceSummary, NodeConfig, NodeHealth, NodeView, RuleBundle, RuleSetSource, RuleSetSpec,
        RuleSetStatus, RuleSetView, XrayEndpoint,
    };

    use super::*;

    #[test]
    fn sidebar_sections_merge_persisted_always_keeps_active_section_open() {
        let merged = SidebarSections::merge_persisted(
            r#"{"devices":false,"bundles":true,"rule-sets":false,"nodes":false}"#,
            Some(ConsoleSection::RuleSets),
        );

        assert!(!merged.devices);
        assert!(merged.bundles);
        assert!(merged.rule_sets);
        assert!(!merged.nodes);

        let fallback = SidebarSections::merge_persisted("not-json", Some(ConsoleSection::Devices));
        assert!(fallback.devices);
        assert!(!fallback.bundles);
    }

    #[test]
    fn active_child_beyond_preview_limit_marks_section_for_full_expansion() {
        let items: Vec<SidebarChildItem> = (0..7)
            .map(|idx| SidebarChildItem {
                key: format!("dev-{idx}"),
                label: format!("Device {idx}"),
                route: Route::ConsoleDeviceDetail {
                    id: format!("dev-{idx}"),
                },
                active: idx == 6,
                tone: StatusTone::Success,
            })
            .collect();

        assert!(section_needs_expanded_list(&items));
        assert!(!section_needs_expanded_list(&items[..5]));
    }

    #[test]
    fn command_entries_index_all_entity_types_and_respect_node_management_flag() {
        let data = ConsoleData {
            devices: vec![
                DeviceSummary::builder()
                    .id("dev-1")
                    .name("Work Laptop")
                    .client_format("mihomo")
                    .created_at("2026-01-01T00:00:00Z")
                    .updated_at("2026-01-01T00:00:00Z")
                    .build(),
            ],
            bundles: vec![
                RuleBundle::builder()
                    .slug("default")
                    .name("Default Policy")
                    .build(),
            ],
            rule_sets: vec![
                RuleSetView::builder()
                    .spec(
                        RuleSetSpec::builder()
                            .slug("ads")
                            .name("Ads Block")
                            .source(RuleSetSource::Authored { items: Vec::new() })
                            .build(),
                    )
                    .status(RuleSetStatus {
                        synced: true,
                        compacted_count: 42,
                        ..RuleSetStatus::default()
                    })
                    .build(),
            ],
            client_formats: Vec::new(),
            nodes: vec![
                NodeView::builder()
                    .config(
                        NodeConfig::builder()
                            .id("eu-fra-1")
                            .code("de")
                            .label("Frankfurt")
                            .address("198.51.100.10")
                            .xray(XrayEndpoint::builder().sni("example.com").build())
                            .build(),
                    )
                    .origin(NodeOrigin::Manual)
                    .health(NodeHealth::Online)
                    .build(),
            ],
            can_manage_nodes: false,
            has_node_sources: true,
        };

        let entries = build_command_entries(&data, "admin");
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();

        assert!(ids.contains(&"device:dev-1"));
        assert!(ids.contains(&"bundle:default"));
        assert!(ids.contains(&"rule-set:ads"));
        assert!(ids.contains(&"node:eu-fra-1"));
        assert!(ids.contains(&"action:new-rule-set"));
        assert!(!ids.contains(&"action:new-node"));
    }
}
