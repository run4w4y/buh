pub(crate) mod server;

use std::collections::BTreeMap;

use dioxus::fullstack::Loader;
use dioxus::prelude::*;
use domain::{
    BundleItem, DevicePreset, DeviceShareInfo, DeviceSummary, EdgeProtocol, EdgeSyncStatus,
    NodeHealth, NodeView, NodesOverview, RuleBundle, RuleSetSource, RuleSetView,
};
use ui_kit::{
    BarSegment, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconName, IconSize,
    SegmentedBar, Spinner, SpinnerSize, StatusDot, StatusTone, Timestamp, Tooltip, TooltipSide,
    use_toaster,
};

use crate::ui::Route;
use crate::ui::bundles::{action_counts, sorted_bundles};
use crate::ui::devices::DeviceShareSheet;
use crate::ui::devices::server::get_device_share;
use crate::ui::nodes::server::{refresh_nodes, trigger_edge_reconcile};
use crate::ui::rule_sets::server::sync_rule_set;
use crate::ui::state::{
    ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt, find_protocol_sync,
};
use crate::ui::topbar::{TopbarAction, TopbarOverride, use_topbar};

use self::server::{DashboardData, get_dashboard_data};

const MAX_ATTENTION_ITEMS: usize = 5;
const MAX_VISIBLE_NODES: usize = 8;
const MAX_RECENT_DEVICES: usize = 6;
const MAX_PIPELINE_BUNDLES: usize = 6;
const MAX_DASHBOARD_RULE_SETS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttentionSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AttentionAction {
    RetryRuleSet(String),
    RefreshSources,
    SyncEdges,
    InspectNodes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AttentionItem {
    key: String,
    severity: AttentionSeverity,
    subject_prefix: &'static str,
    subject_code: String,
    subject_suffix: &'static str,
    detail: Option<String>,
    timestamp: Option<String>,
    action: AttentionAction,
}

#[component]
pub fn DashboardPanel() -> Element {
    let dashboard = use_loader(get_dashboard_data)?;

    rsx! {
        DashboardBody { dashboard }
    }
}

#[component]
fn DashboardBody(mut dashboard: Loader<DashboardData>) -> Element {
    let nav = use_navigator();
    let mut cache = use_context::<ConsoleCache>();
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();

    let mut share_sheet = use_signal(|| Option::<DeviceShareInfo>::None);
    let mut loading_share_id = use_signal(|| Option::<String>::None);
    let mut syncing_rule_set = use_signal(|| Option::<String>::None);

    let synced_snapshot = dashboard.read().clone();
    use_effect(use_reactive!(|(synced_snapshot,)| {
        cache.set_devices(synced_snapshot.devices);
        cache.set_nodes_overview(&synced_snapshot.nodes_overview);
    }));

    let mut reconcile_action = use_action(move || async move {
        let csrf = session.csrf_token().cloned();

        match trigger_edge_reconcile(csrf).await {
            Ok(list) => {
                let failures: Vec<String> = list
                    .iter()
                    .filter(|st| !st.healthy)
                    .map(|st| {
                        format!(
                            "{}: {}",
                            st.label,
                            st.last_error.as_deref().unwrap_or("degraded")
                        )
                    })
                    .collect();

                if let Ok(fresh) = get_dashboard_data().await {
                    cache.set_devices(fresh.devices.clone());
                    cache.set_nodes_overview(&fresh.nodes_overview);
                    dashboard.set(fresh);
                }

                if failures.is_empty() {
                    toaster.success("Edge reconciliation completed.");
                } else {
                    toaster.error(format!("Reconcile warnings: {}", failures.join("; ")));
                }

                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut refresh_sources_action = use_action(move || async move {
        let csrf = session.csrf_token().cloned();

        match refresh_nodes(csrf).await {
            Ok(fresh_nodes) => {
                cache.set_nodes(fresh_nodes.nodes.clone());
                dashboard.write().nodes_overview = fresh_nodes;
                toaster.success("Refreshed node discovery sources.");
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut sync_rule_set_action = use_action(move |slug: String| async move {
        let csrf = session.csrf_token().cloned();
        syncing_rule_set.set(Some(slug.clone()));

        let res = sync_rule_set(csrf, slug.clone()).await;
        syncing_rule_set.set(None);

        match res {
            Ok(updated) => {
                cache.upsert_rule_set(updated.clone());

                if let Some(err) = updated.status.last_error {
                    toaster.error(format!("Rule set `{slug}` sync failed: {err}"));
                } else {
                    toaster.success(format!(
                        "Synced rule set `{slug}` ({} entries).",
                        updated.status.compacted_count
                    ));
                }

                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut open_share_action = use_action(move |device_id: String| async move {
        loading_share_id.set(Some(device_id.clone()));
        let res = get_device_share(device_id).await;
        loading_share_id.set(None);

        match res {
            Ok(info) => {
                share_sheet.set(Some(info));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let on_sync_edges = use_callback(move |()| {
        reconcile_action.call();
    });

    let on_add_device = use_callback(move |()| {
        nav.push(Route::ConsoleDeviceNew {});
    });

    let reconciling = reconcile_action.pending();

    use_topbar(TopbarOverride {
        actions: vec![
            TopbarAction {
                id: "sync-edges",
                label: if reconciling {
                    "Syncing…".to_owned()
                } else {
                    "Sync edges".to_owned()
                },
                icon: IconName::Sync,
                variant: ButtonVariant::Outline,
                disabled: reconciling,
                loading: reconciling,
                compact_on_mobile: true,
                on_click: on_sync_edges,
            },
            TopbarAction {
                id: "add-device",
                label: "Add device".to_owned(),
                icon: IconName::Plus,
                variant: ButtonVariant::Default,
                disabled: false,
                loading: false,
                compact_on_mobile: false,
                on_click: on_add_device,
            },
        ],
        ..TopbarOverride::new(Route::Console {})
    });

    let snapshot = dashboard.read().clone();
    let bundles = sorted_bundles(&cache.data.bundles().cloned());
    let rule_sets = cache.data.rule_sets().cloned();

    // Band 1: Fleet & node metrics
    let total_nodes = snapshot.nodes_overview.nodes.len();
    let enabled_nodes = snapshot
        .nodes_overview
        .nodes
        .iter()
        .filter(|n| n.config.enabled)
        .count();
    let (nodes_tone, nodes_health_label, nodes_health_cls, nodes_health_tooltip) =
        nodes_health_summary(&snapshot.nodes_overview.nodes);
    let unhealthy_edge_count = count_unhealthy_edges(&snapshot.nodes_overview);

    // Band 1: Device metrics
    let total_devices = snapshot.devices.len();
    let enabled_devices = snapshot.devices.iter().filter(|d| d.enabled).count();
    let seen_24h = count_seen_since(&snapshot.devices, &snapshot.cutoff_24h);

    // Band 1: Routing pipeline metrics
    let bundle_count = bundles.len();
    let bundle_count_label = if bundle_count == 1 {
        "1 bundle".to_owned()
    } else {
        format!("{bundle_count} bundles")
    };
    let (total_proxy, total_direct, total_reject) = aggregate_action_counts(&bundles);
    let direct_rule_count = total_proxy + total_direct + total_reject;
    let compacted_rule_set_entries: usize =
        rule_sets.iter().map(|s| s.status.compacted_count).sum();
    let total_pipeline_entries = compacted_rule_set_entries + direct_rule_count;
    let compact_entries_label = format_compact_count(total_pipeline_entries);
    let pipeline_subline = format_pipeline_subline(direct_rule_count, rule_sets.len());

    let pipeline_segments = vec![
        BarSegment::new(total_proxy, StatusTone::Primary, "Proxy"),
        BarSegment::new(total_direct, StatusTone::Success, "Direct"),
        BarSegment::new(total_reject, StatusTone::Destructive, "Reject"),
    ];

    // Band 1: Control-plane sync metrics
    let latest_sync_at = latest_control_plane_sync(&snapshot.nodes_overview, &rule_sets);
    let failed_feeds = rule_sets
        .iter()
        .filter(|s| s.status.last_error.is_some())
        .count();
    let synced_feed_total = rule_sets
        .iter()
        .filter(|s| matches!(s.spec.source, RuleSetSource::Synced { .. }))
        .count();
    let synced_feed_ok = rule_sets
        .iter()
        .filter(|s| {
            matches!(s.spec.source, RuleSetSource::Synced { .. })
                && s.status.synced
                && s.status.last_error.is_none()
        })
        .count();
    let pending_feeds = rule_sets
        .iter()
        .filter(|s| {
            matches!(s.spec.source, RuleSetSource::Synced { .. })
                && !s.status.synced
                && s.status.last_error.is_none()
        })
        .count();
    let unhealthy_sources = snapshot
        .nodes_overview
        .sources
        .iter()
        .filter(|s| !s.healthy)
        .count();

    let (sync_tone, sync_status, sync_tooltip) = control_plane_sync_summary(
        failed_feeds,
        unhealthy_edge_count,
        unhealthy_sources,
        pending_feeds,
        latest_sync_at.is_some(),
    );

    // Conditional Attention Rail
    let all_attention = collect_attention_items(&snapshot.nodes_overview, &rule_sets);
    let hidden_attention_count = all_attention.len().saturating_sub(MAX_ATTENTION_ITEMS);
    let visible_attention: Vec<AttentionItem> = all_attention
        .into_iter()
        .take(MAX_ATTENTION_ITEMS)
        .collect();

    // Band 2 Left: Edge fleet & sync
    let mut fleet_nodes = snapshot.nodes_overview.nodes.clone();
    fleet_nodes.sort_by(|a, b| {
        a.config
            .label
            .to_ascii_lowercase()
            .cmp(&b.config.label.to_ascii_lowercase())
    });
    let extra_nodes_count = fleet_nodes.len().saturating_sub(MAX_VISIBLE_NODES);
    let visible_nodes: Vec<NodeView> = fleet_nodes.into_iter().take(MAX_VISIBLE_NODES).collect();

    // Band 2 Right: Recent device check-ins + Client mix
    let recent_devices = select_recent_devices(&snapshot.devices, MAX_RECENT_DEVICES);
    let client_mix = count_client_mix(&snapshot.devices);

    // Band 3: Rule bundles & Rule sets vertical cards
    let visible_bundles: Vec<RuleBundle> =
        bundles.iter().take(MAX_PIPELINE_BUNDLES).cloned().collect();
    let extra_bundles_count = bundles.len().saturating_sub(MAX_PIPELINE_BUNDLES);

    let mut ordered_rule_sets = rule_sets.clone();
    ordered_rule_sets.sort_by(|a, b| {
        let rank = |rs: &RuleSetView| -> u8 {
            if rs.status.last_error.is_some() {
                0
            } else if !rs.status.synced {
                1
            } else {
                2
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.status.compacted_count.cmp(&a.status.compacted_count))
            .then_with(|| a.spec.slug.cmp(&b.spec.slug))
    });
    let extra_rule_sets_count = ordered_rule_sets
        .len()
        .saturating_sub(MAX_DASHBOARD_RULE_SETS);
    let visible_rule_sets: Vec<RuleSetView> = ordered_rule_sets
        .into_iter()
        .take(MAX_DASHBOARD_RULE_SETS)
        .collect();

    let active_syncing_slug = syncing_rule_set.read().clone();
    let active_share_id = loading_share_id.read().clone();
    let refreshing_sources = refresh_sources_action.pending();

    rsx! {
        div { class: "mx-auto max-w-6xl space-y-5",
            // Band 1: Unified Telemetry Strip
            section {
                aria_label: "Fleet telemetry",
                class: "glass-panel rounded-2xl border border-border",
                div { class: "grid grid-cols-2 lg:grid-cols-4",
                    // Cell 1: Active edge nodes
                    div { class: "space-y-1 border-b border-r border-border p-4 lg:border-b-0",
                        div { class: "flex items-center justify-between gap-2 text-xs text-muted-foreground",
                            span { "Active edge nodes" }
                            StatusDot {
                                tone: nodes_tone,
                                tooltip: Some(nodes_health_tooltip),
                                tooltip_side: TooltipSide::Bottom,
                            }
                        }
                        div { class: "text-2xl font-semibold tracking-tight text-foreground tabular-nums",
                            "{enabled_nodes}"
                            span { class: "text-base font-normal text-muted-foreground", "/{total_nodes}" }
                        }
                        div { class: "truncate text-[11.5px] tabular-nums {nodes_health_cls}",
                            "{nodes_health_label}"
                        }
                    }

                    // Cell 2: Active devices
                    div { class: "space-y-1 border-b border-border p-4 lg:border-b-0 lg:border-r",
                        div { class: "text-xs text-muted-foreground", "Active devices" }
                        div { class: "text-2xl font-semibold tracking-tight text-foreground tabular-nums",
                            "{enabled_devices}"
                            span { class: "text-base font-normal text-muted-foreground", "/{total_devices}" }
                        }
                        div { class: "truncate text-[11.5px] text-muted-foreground tabular-nums",
                            if total_devices > 0 {
                                "{seen_24h} seen in last 24h"
                            } else {
                                "No devices"
                            }
                        }
                    }

                    // Cell 3: Routing pipeline
                    div { class: "space-y-1 border-r border-border p-4",
                        div { class: "flex items-center justify-between gap-2 text-xs text-muted-foreground",
                            span { "Routing pipeline" }
                            span { class: "font-mono text-[11px] text-muted-foreground tabular-nums",
                                "{bundle_count_label}"
                            }
                        }
                        div {
                            Tooltip { content: pipeline_subline,
                                span { tabindex: "0", class: "text-2xl font-semibold tracking-tight text-foreground tabular-nums",
                                    "{compact_entries_label}"
                                }
                            }
                        }
                        div { class: "pt-1",
                            if direct_rule_count > 0 {
                                SegmentedBar {
                                    segments: pipeline_segments,
                                    aria_label: Some(format!(
                                        "{total_proxy} proxy, {total_direct} direct, {total_reject} reject rules"
                                    )),
                                }
                            } else {
                                div { class: "text-[11.5px] text-muted-foreground", "No rules authored yet" }
                            }
                        }
                    }

                    // Cell 4: Control-plane sync
                    div { class: "space-y-1 p-4",
                        div { class: "flex items-center justify-between gap-2 text-xs text-muted-foreground",
                            span { "Control-plane sync" }
                            StatusDot {
                                tone: sync_tone,
                                tooltip: Some(sync_tooltip),
                                tooltip_side: TooltipSide::Left,
                            }
                        }
                        div {
                            if let Some(ts) = latest_sync_at {
                                Timestamp {
                                    value: ts,
                                    class: "block text-2xl font-semibold tracking-tight text-foreground tabular-nums".to_owned(),
                                }
                            } else {
                                span { class: "block text-2xl font-semibold tracking-tight text-muted-foreground tabular-nums",
                                    "Never"
                                }
                            }
                        }
                        div { class: "truncate text-[11.5px] text-muted-foreground tabular-nums",
                            if let Some((status_label, status_cls)) = sync_status {
                                span { class: status_cls, "{status_label}" }
                                if synced_feed_total > 0 {
                                    " · "
                                }
                            }
                            if synced_feed_total > 0 {
                                "{synced_feed_ok}/{synced_feed_total} feeds"
                            }
                        }
                    }
                }
            }

            // Conditional Attention Rail (only rendered when anomalies exist)
            if !visible_attention.is_empty() {
                section {
                    aria_label: "Attention notices",
                    class: "glass-panel rounded-xl border border-warning/30 bg-warning/5 px-4 py-2.5",
                    div { class: "flex flex-col gap-2",
                        for (idx, item) in visible_attention.iter().enumerate() {
                            Fragment { key: "{item.key}",
                                if idx > 0 {
                                    div { class: "h-px bg-border/70" }
                                }
                                {
                                    let is_error = item.severity == AttentionSeverity::Error;
                                    let icon_name = if is_error {
                                        IconName::AlertCircle
                                    } else {
                                        IconName::AlertTriangle
                                    };
                                    let icon_cls = if is_error {
                                        "text-destructive"
                                    } else {
                                        "text-warning"
                                    };
                                    let action = item.action.clone();

                                    rsx! {
                                        div { class: "flex flex-wrap items-center justify-between gap-2 text-xs",
                                            div { class: "flex min-w-0 items-center gap-2",
                                                Icon {
                                                    name: icon_name,
                                                    size: IconSize::Sm,
                                                    class: icon_cls.to_owned(),
                                                }
                                                span { class: "font-medium text-foreground",
                                                    "{item.subject_prefix} "
                                                    code { class: "font-mono", "{item.subject_code}" }
                                                    " {item.subject_suffix}"
                                                }
                                                if let Some(detail) = &item.detail {
                                                    span { class: "truncate text-muted-foreground", "— {detail}" }
                                                }
                                                if let Some(ts) = &item.timestamp {
                                                    span { class: "hidden shrink-0 text-muted-foreground sm:inline",
                                                        "("
                                                        Timestamp { value: ts.clone() }
                                                        ")"
                                                    }
                                                }
                                            }
                                            {
                                                match action {
                                                    AttentionAction::RetryRuleSet(slug) => {
                                                        let busy = active_syncing_slug.as_deref() == Some(slug.as_str());
                                                        let slug_click = slug.clone();

                                                        rsx! {
                                                            Button {
                                                                variant: ButtonVariant::Outline,
                                                                size: ButtonSize::Sm,
                                                                class: "h-7 px-2.5 text-xs".to_owned(),
                                                                disabled: busy,
                                                                onclick: move |_| sync_rule_set_action.call(slug_click.clone()),
                                                                if busy {
                                                                    Spinner { size: SpinnerSize::Sm }
                                                                    "Syncing…"
                                                                } else {
                                                                    Icon { name: IconName::Refresh, size: IconSize::Xs }
                                                                    "Retry sync"
                                                                }
                                                            }
                                                        }
                                                    }
                                                    AttentionAction::RefreshSources => rsx! {
                                                        Button {
                                                            variant: ButtonVariant::Outline,
                                                            size: ButtonSize::Sm,
                                                            class: "h-7 px-2.5 text-xs".to_owned(),
                                                            disabled: refreshing_sources,
                                                            onclick: move |_| refresh_sources_action.call(),
                                                            if refreshing_sources {
                                                                Spinner { size: SpinnerSize::Sm }
                                                                "Refreshing…"
                                                            } else {
                                                                Icon { name: IconName::Refresh, size: IconSize::Xs }
                                                                "Refresh"
                                                            }
                                                        }
                                                    },
                                                    AttentionAction::SyncEdges => rsx! {
                                                        Button {
                                                            variant: ButtonVariant::Outline,
                                                            size: ButtonSize::Sm,
                                                            class: "h-7 px-2.5 text-xs".to_owned(),
                                                            disabled: reconciling,
                                                            onclick: move |_| reconcile_action.call(),
                                                            if reconciling {
                                                                Spinner { size: SpinnerSize::Sm }
                                                                "Syncing…"
                                                            } else {
                                                                Icon { name: IconName::Sync, size: IconSize::Xs }
                                                                "Sync edges"
                                                            }
                                                        }
                                                    },
                                                    AttentionAction::InspectNodes => rsx! {
                                                        Button {
                                                            variant: ButtonVariant::Outline,
                                                            size: ButtonSize::Sm,
                                                            class: "h-7 px-2.5 text-xs".to_owned(),
                                                            onclick: move |_| {
                                                                nav.push(Route::ConsoleNodes {});
                                                            },
                                                            "Inspect node"
                                                            Icon { name: IconName::ArrowRight, size: IconSize::Xs }
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if hidden_attention_count > 0 {
                            div { class: "border-t border-border/70 pt-1.5 text-[11.5px] text-muted-foreground",
                                "+{hidden_attention_count} more notice(s) across "
                                Link {
                                    to: Route::ConsoleNodes {},
                                    class: "font-medium text-primary hover:underline",
                                    "Edge nodes"
                                }
                                " and "
                                Link {
                                    to: Route::ConsoleRuleSets {},
                                    class: "font-medium text-primary hover:underline",
                                    "Rule sets"
                                }
                                "."
                            }
                        }
                    }
                }
            }

            // Band 2: Asymmetric 7 / 5 Grid
            div { class: "grid grid-cols-1 gap-5 lg:grid-cols-12",
                // Left (7 cols): Edge Fleet & Sync Matrix
                section {
                    aria_label: "Edge fleet and sync",
                    class: "glass-panel flex flex-col overflow-hidden rounded-2xl border border-border lg:col-span-7",
                    div { class: "flex items-center justify-between gap-3 border-b border-border px-4 py-3",
                        h2 { class: "truncate text-sm font-semibold tracking-tight text-foreground",
                            "Edge fleet & sync"
                        }
                        Link {
                            to: Route::ConsoleNodes {},
                            class: "ui-transition inline-flex shrink-0 items-center gap-1 text-xs font-medium text-primary hover:underline",
                            "Manage nodes"
                            Icon { name: IconName::ChevronRight, size: IconSize::Xs }
                        }
                    }

                    if visible_nodes.is_empty() {
                        div { class: "flex flex-1 items-center justify-center p-6",
                            EmptyState {
                                icon: IconName::EmptyNodes,
                                title: "No edge nodes yet".to_owned(),
                                description: Some(
                                    "Add a manual node or configure discovery to sync client endpoints."
                                        .to_owned(),
                                ),
                                action: Some(rsx! {
                                    Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::Sm,
                                        onclick: move |_| {
                                            nav.push(Route::ConsoleNodes {});
                                        },
                                        Icon { name: IconName::Plus, size: IconSize::Sm }
                                        "Configure nodes"
                                    }
                                }),
                            }
                        }
                    } else {
                        div { class: "flex-1 overflow-x-auto",
                            table {
                                aria_label: "Edge fleet and sync",
                                class: "w-full text-left text-xs",
                                thead {
                                    tr { class: "border-b border-border text-[11px] font-medium text-muted-foreground",
                                        th { class: "px-4 py-2.5", "Node" }
                                        th { class: "px-3 py-2.5", "Protocols" }
                                        th { class: "px-3 py-2.5 text-right", "Synced" }
                                        th { class: "px-4 py-2.5 text-right", "Last sync" }
                                    }
                                }
                                tbody { class: "divide-y divide-border",
                                    for node in visible_nodes {
                                        {
                                            let (tone, node_tip) = node_status_presentation(&node);
                                            let muted = !node.config.enabled || node.health == NodeHealth::Missing;
                                            let xray_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Xray);
                                            let hy2_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Hysteria2);
                                            let xray_tip = protocol_sync_tooltip("Xray VLESS-REALITY", xray_sync);
                                            let hy2_tip = protocol_sync_tooltip("Hysteria 2", hy2_sync);
                                            let synced_users = node
                                                .sync_statuses
                                                .iter()
                                                .map(|s| s.active_users)
                                                .max();
                                            let last_sync = node
                                                .sync_statuses
                                                .iter()
                                                .filter_map(|s| s.last_sync_at.as_deref())
                                                .max()
                                                .map(str::to_owned);
                                            let row_cls = if muted {
                                                "ui-transition cursor-pointer opacity-70 hover:bg-secondary/35"
                                            } else {
                                                "ui-transition cursor-pointer hover:bg-secondary/35"
                                            };

                                            let node_id = node.config.id.clone();

                                            rsx! {
                                                tr {
                                                    key: "dash-node-{node.config.id}",
                                                    class: "{row_cls}",
                                                    onclick: move |_| {
                                                        nav.push(Route::ConsoleNodeDetail {
                                                            id: node_id.clone(),
                                                        });
                                                    },
                                                    td { class: "px-4 py-2.5",
                                                        div { class: "flex items-center gap-3.5",
                                                            StatusDot {
                                                                tone,
                                                                tooltip: Some(node_tip),
                                                                tooltip_side: TooltipSide::Right,
                                                            }
                                                            div { class: "min-w-0",
                                                                div { class: "truncate font-medium text-foreground",
                                                                    "{node.config.label}"
                                                                }
                                                                div { class: "truncate font-mono text-[11px] text-muted-foreground",
                                                                    "{node.config.address}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                    td { class: "px-3 py-2.5",
                                                        div { class: "flex flex-wrap items-center gap-1.5",
                                                            if node.config.xray.is_some() {
                                                                Tooltip { content: xray_tip,
                                                                    span { class: "inline-flex items-center gap-2 rounded-md border border-border bg-secondary/50 px-1.5 py-0.5 font-mono text-[10.5px] text-foreground",
                                                                        if let Some(st) = xray_sync {
                                                                            StatusDot {
                                                                                tone: if st.healthy { StatusTone::Success } else { StatusTone::Warning },
                                                                                class: "h-1.5 w-1.5".to_owned(),
                                                                            }
                                                                        }
                                                                        "Xray"
                                                                    }
                                                                }
                                                            }
                                                            if node.config.hysteria.is_some() {
                                                                Tooltip { content: hy2_tip,
                                                                    span { class: "inline-flex items-center gap-2 rounded-md border border-border bg-secondary/50 px-1.5 py-0.5 font-mono text-[10.5px] text-foreground",
                                                                        if let Some(st) = hy2_sync {
                                                                            StatusDot {
                                                                                tone: if st.healthy { StatusTone::Success } else { StatusTone::Warning },
                                                                                class: "h-1.5 w-1.5".to_owned(),
                                                                            }
                                                                        }
                                                                        "Hy2"
                                                                    }
                                                                }
                                                            }
                                                            if node.config.xray.is_none() && node.config.hysteria.is_none() {
                                                                span { class: "text-muted-foreground", "—" }
                                                            }
                                                        }
                                                    }
                                                    td { class: "px-3 py-2.5 text-right font-mono text-foreground tabular-nums",
                                                        if let Some(users) = synced_users {
                                                            "{users}"
                                                        } else {
                                                            span { class: "text-muted-foreground", "—" }
                                                        }
                                                    }
                                                    td { class: "px-4 py-2.5 text-right text-muted-foreground tabular-nums",
                                                        if let Some(ts) = last_sync {
                                                            Timestamp { value: ts }
                                                        } else {
                                                            "Never"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if extra_nodes_count > 0 {
                            div { class: "border-t border-border bg-secondary/20 px-4 py-2 text-[11.5px] text-muted-foreground",
                                Link {
                                    to: Route::ConsoleNodes {},
                                    class: "font-medium text-primary hover:underline",
                                    "+{extra_nodes_count} more nodes"
                                }
                            }
                        }
                    }
                }

                // Right (5 cols): Recent Device Check-ins
                section {
                    aria_label: "Recent device check-ins",
                    class: "glass-panel flex flex-col overflow-hidden rounded-2xl border border-border lg:col-span-5",
                    div { class: "flex items-center justify-between gap-3 border-b border-border px-4 py-3",
                        h2 { class: "truncate text-sm font-semibold tracking-tight text-foreground",
                            "Recent device check-ins"
                        }
                        Link {
                            to: Route::ConsoleDevices {},
                            class: "ui-transition inline-flex shrink-0 items-center gap-1 text-xs font-medium text-primary hover:underline",
                            "All devices"
                            Icon { name: IconName::ChevronRight, size: IconSize::Xs }
                        }
                    }

                    if recent_devices.is_empty() {
                        div { class: "flex flex-1 items-center justify-center p-6",
                            EmptyState {
                                icon: IconName::EmptyDevices,
                                title: "No devices yet".to_owned(),
                                description: Some(
                                    "Create a device profile to generate its subscription link and QR code."
                                        .to_owned(),
                                ),
                                action: Some(rsx! {
                                    Button {
                                        variant: ButtonVariant::Default,
                                        size: ButtonSize::Sm,
                                        onclick: move |_| {
                                            nav.push(Route::ConsoleDeviceNew {});
                                        },
                                        Icon { name: IconName::Plus, size: IconSize::Sm }
                                        "Add device"
                                    }
                                }),
                            }
                        }
                    } else {
                        div { class: "flex-1 divide-y divide-border",
                            for device in recent_devices {
                                {
                                    let device_id = device.id.clone();
                                    let share_id = device.id.clone();
                                    let is_loading_qr = active_share_id.as_deref() == Some(device.id.as_str());
                                    let ua_line = device
                                        .last_seen_ua
                                        .clone()
                                        .filter(|ua| !ua.trim().is_empty())
                                        .unwrap_or_else(|| {
                                            if device.enabled {
                                                "Never fetched".to_owned()
                                            } else {
                                                "Disabled".to_owned()
                                            }
                                        });
                                    let preset_icon = match device.preset {
                                        DevicePreset::Desktop => IconName::PresetDesktop,
                                        DevicePreset::Mobile => IconName::PresetMobile,
                                    };
                                    let row_opacity = if device.enabled { "" } else { "opacity-70" };

                                    rsx! {
                                        div {
                                            key: "dash-dev-{device.id}",
                                            class: "ui-transition flex items-center justify-between gap-3 px-4 py-2.5 hover:bg-secondary/35 {row_opacity}",
                                            Link {
                                                to: Route::ConsoleDeviceDetail { id: device_id },
                                                class: "min-w-0 flex-1",
                                                div { class: "flex items-center gap-2",
                                                    Icon {
                                                        name: preset_icon,
                                                        size: IconSize::Sm,
                                                        class: "text-muted-foreground".to_owned(),
                                                    }
                                                    span { class: "truncate text-xs font-medium text-foreground",
                                                        "{device.name}"
                                                    }
                                                }
                                                div { class: "mt-0.5 truncate font-mono text-[11px] text-muted-foreground",
                                                    "{device.client_format} · {ua_line}"
                                                }
                                            }
                                            div { class: "flex shrink-0 items-center gap-2",
                                                if let Some(ts) = device.last_seen_at.clone() {
                                                    Timestamp {
                                                        value: ts,
                                                        class: "text-[11.5px] text-muted-foreground tabular-nums".to_owned(),
                                                    }
                                                } else if device.enabled {
                                                    span { class: "text-[11.5px] font-medium text-warning tabular-nums",
                                                        "Pending"
                                                    }
                                                } else {
                                                    span { class: "text-[11.5px] text-muted-foreground tabular-nums",
                                                        "Paused"
                                                    }
                                                }
                                                Button {
                                                    variant: ButtonVariant::Outline,
                                                    size: ButtonSize::Icon,
                                                    class: "h-7 w-7".to_owned(),
                                                    disabled: is_loading_qr,
                                                    aria_label: Some(format!("Share QR for {}", device.name)),
                                                    title: Some("Share / QR".to_owned()),
                                                    onclick: move |_| open_share_action.call(share_id.clone()),
                                                    if is_loading_qr {
                                                        Spinner { size: SpinnerSize::Sm }
                                                    } else {
                                                        Icon { name: IconName::QrCode, size: IconSize::Sm }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "flex flex-wrap items-center justify-between gap-2 border-t border-border bg-secondary/20 px-4 py-2.5 text-[11.5px] text-muted-foreground tabular-nums",
                            span { "Client mix" }
                            div { class: "flex flex-wrap items-center gap-2.5 font-mono text-[11px]",
                                for (format_id, count) in client_mix {
                                    span { key: "mix-{format_id}",
                                        strong { class: "text-foreground", "{count}" }
                                        " {format_id}"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Band 3: Vertical Rule Bundles + Rule Sets & Feeds Cards
            div { class: "grid grid-cols-1 gap-4 lg:grid-cols-12",
                // Band 3 Left: Rule bundles (vertical list)
                section {
                    aria_label: "Rule bundles",
                    class: "glass-panel flex flex-col overflow-hidden rounded-2xl border border-border lg:col-span-6",
                    div { class: "flex items-center justify-between gap-3 border-b border-border px-4 py-3",
                        h2 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Rule bundles"
                        }
                        Link {
                            to: Route::ConsoleBundles {},
                            class: "ui-transition inline-flex shrink-0 items-center gap-1 text-xs font-medium text-primary hover:underline",
                            "Open studio"
                            Icon { name: IconName::ChevronRight, size: IconSize::Xs }
                        }
                    }

                    if visible_bundles.is_empty() {
                        div { class: "p-6",
                            EmptyState {
                                icon: IconName::EmptyBundles,
                                title: "No rule bundles yet".to_owned(),
                                description: Some(
                                    "Create a reusable routing bundle to share rules across devices."
                                        .to_owned(),
                                ),
                                action: Some(rsx! {
                                    Button {
                                        size: ButtonSize::Sm,
                                        onclick: move |_| {
                                            nav.push(Route::ConsoleBundleNew {});
                                        },
                                        Icon { name: IconName::Plus, size: IconSize::Sm }
                                        "New bundle"
                                    }
                                }),
                            }
                        }
                    } else {
                        div { class: "flex-1 divide-y divide-border/70",
                            for bundle in visible_bundles {
                                {
                                    let slug = bundle.slug.clone();
                                    let (proxy_n, direct_n, reject_n) = action_counts(&bundle.items);
                                    let rule_n = proxy_n + direct_n + reject_n;
                                    let ref_n = count_bundle_refs(&bundle.items);
                                    let counts_text = format_bundle_counts(rule_n, ref_n);
                                    let segments = vec![
                                        BarSegment::new(proxy_n, StatusTone::Primary, "Proxy"),
                                        BarSegment::new(direct_n, StatusTone::Success, "Direct"),
                                        BarSegment::new(reject_n, StatusTone::Destructive, "Reject"),
                                    ];

                                    rsx! {
                                        Link {
                                            key: "dash-bundle-{slug}",
                                            to: Route::ConsoleBundleDetail { slug: slug.clone() },
                                            class: "ui-transition flex items-center justify-between gap-4 px-4 py-2.5 hover:bg-secondary/35",
                                            div { class: "min-w-0 flex-1",
                                                div { class: "truncate text-xs font-medium text-foreground",
                                                    "{bundle.name}"
                                                }
                                                div { class: "mt-0.5 truncate font-mono text-[11px] text-muted-foreground",
                                                    "@{slug}"
                                                }
                                            }
                                            div { class: "w-28 shrink-0 space-y-1 text-right",
                                                SegmentedBar { segments }
                                                div { class: "font-mono text-[10.5px] text-muted-foreground tabular-nums",
                                                    "{counts_text}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "flex flex-wrap items-center justify-between gap-2 border-t border-border bg-secondary/20 px-4 py-2 text-[11px] text-muted-foreground",
                            div { class: "flex items-center gap-3",
                                span { class: "inline-flex items-center gap-1.5",
                                    span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-primary" }
                                    "Proxy"
                                }
                                span { class: "inline-flex items-center gap-1.5",
                                    span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-success" }
                                    "Direct"
                                }
                                span { class: "inline-flex items-center gap-1.5",
                                    span { aria_hidden: "true", class: "inline-block h-1.5 w-3 rounded-xs bg-destructive" }
                                    "Reject"
                                }
                            }
                            if extra_bundles_count > 0 {
                                Link {
                                    to: Route::ConsoleBundles {},
                                    class: "font-medium text-primary hover:underline",
                                    "+{extra_bundles_count} more"
                                }
                            }
                        }
                    }
                }

                // Band 3 Right: Rule sets & feeds (vertical list with 1-click sync)
                section {
                    aria_label: "Rule sets and feeds",
                    class: "glass-panel flex flex-col overflow-hidden rounded-2xl border border-border lg:col-span-6",
                    div { class: "flex items-center justify-between gap-3 border-b border-border px-4 py-3",
                        h2 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Rule sets & feeds"
                        }
                        Link {
                            to: Route::ConsoleRuleSets {},
                            class: "ui-transition inline-flex shrink-0 items-center gap-1 text-xs font-medium text-primary hover:underline",
                            "Manage"
                            Icon { name: IconName::ChevronRight, size: IconSize::Xs }
                        }
                    }

                    if visible_rule_sets.is_empty() {
                        div { class: "p-6",
                            EmptyState {
                                icon: IconName::EmptyRuleSets,
                                title: "No rule sets yet".to_owned(),
                                description: Some(
                                    "Subscribe to community geosite/geoip catalogs or author custom matcher sets."
                                        .to_owned(),
                                ),
                                action: Some(rsx! {
                                    Button {
                                        variant: ButtonVariant::Outline,
                                        size: ButtonSize::Sm,
                                        onclick: move |_| {
                                            nav.push(Route::ConsoleRuleSets {});
                                        },
                                        Icon { name: IconName::Catalog, size: IconSize::Sm }
                                        "Browse rule sets"
                                    }
                                }),
                            }
                        }
                    } else {
                        div { class: "flex-1 divide-y divide-border/70",
                            for rs in visible_rule_sets {
                                {
                                    let slug = rs.spec.slug.clone();
                                    let slug_for_sync = slug.clone();
                                    let is_synced = matches!(rs.spec.source, RuleSetSource::Synced { .. });
                                    let is_syncing = active_syncing_slug.as_deref() == Some(slug.as_str());
                                    let (status_tone, status_tip) = rule_set_status_presentation(&rs);
                                    let source_meta = match &rs.spec.source {
                                        RuleSetSource::Synced { geo_alias: Some(tag), .. } => {
                                            format!("@{slug} · {tag}")
                                        }
                                        RuleSetSource::Synced { .. } => format!("@{slug} · feed"),
                                        RuleSetSource::Authored { .. } => format!("@{slug} · authored"),
                                    };
                                    let count_label = format_compact_count(rs.status.compacted_count);

                                    rsx! {
                                        div {
                                            key: "dash-rs-{slug}",
                                            class: "ui-transition flex items-center justify-between gap-3 px-4 py-2.5 hover:bg-secondary/35",
                                            div { class: "flex min-w-0 flex-1 items-center gap-3.5",
                                                StatusDot {
                                                    tone: status_tone,
                                                    tooltip: Some(status_tip),
                                                    tooltip_side: TooltipSide::Right,
                                                }
                                                div { class: "min-w-0 flex-1",
                                                    div { class: "truncate text-xs font-medium text-foreground",
                                                        "{rs.spec.name}"
                                                    }
                                                    div { class: "mt-0.5 truncate font-mono text-[11px] text-muted-foreground",
                                                        "{source_meta}"
                                                    }
                                                }
                                            }
                                            div { class: "flex shrink-0 items-center gap-2.5",
                                                div { class: "text-right tabular-nums",
                                                    div { class: "font-mono text-xs font-medium text-foreground",
                                                        "{count_label}"
                                                    }
                                                    if let Some(ts) = rs.status.last_synced_at.clone() {
                                                        Timestamp {
                                                            value: ts,
                                                            class: "block text-[10.5px] text-muted-foreground".to_owned(),
                                                        }
                                                    } else if rs.status.last_error.is_some() {
                                                        span { class: "block text-[10.5px] text-destructive",
                                                            "Sync error"
                                                        }
                                                    }
                                                }
                                                if is_synced {
                                                    Button {
                                                        variant: ButtonVariant::Outline,
                                                        size: ButtonSize::Icon,
                                                        class: "h-7 w-7".to_owned(),
                                                        disabled: is_syncing,
                                                        aria_label: Some(format!("Sync rule set {}", rs.spec.name)),
                                                        title: Some("Sync now".to_owned()),
                                                        onclick: move |_| sync_rule_set_action.call(slug_for_sync.clone()),
                                                        if is_syncing {
                                                            Spinner { size: SpinnerSize::Sm }
                                                        } else {
                                                            Icon { name: IconName::Refresh, size: IconSize::Sm }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if extra_rule_sets_count > 0 {
                            div { class: "border-t border-border bg-secondary/20 px-4 py-2 text-right text-[11px] text-muted-foreground",
                                Link {
                                    to: Route::ConsoleRuleSets {},
                                    class: "font-medium text-primary hover:underline",
                                    "+{extra_rule_sets_count} more rule sets"
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(info) = share_sheet.read().clone() {
            DeviceShareSheet {
                info,
                onclose: move |()| share_sheet.set(None),
            }
        }
    }
}

fn node_status_presentation(node: &NodeView) -> (StatusTone, String) {
    if !node.config.enabled && node.health != NodeHealth::Missing {
        return (
            StatusTone::Neutral,
            "Disabled — excluded from client subscriptions".to_owned(),
        );
    }

    match node.health {
        NodeHealth::Online => (
            StatusTone::Success,
            "Online — healthy in discovery and included in subscriptions".to_owned(),
        ),
        NodeHealth::Manual => (
            StatusTone::Success,
            "Active — manual node included in subscriptions (no discovery probe)".to_owned(),
        ),
        NodeHealth::Degraded => (
            StatusTone::Warning,
            "Degraded — discovery reports partial or unhealthy allocations".to_owned(),
        ),
        NodeHealth::Draining => (
            StatusTone::Warning,
            "Draining — node is draining workloads in discovery".to_owned(),
        ),
        NodeHealth::Missing => (
            StatusTone::Destructive,
            "Offline — no longer reported by its discovery source".to_owned(),
        ),
    }
}

fn protocol_sync_tooltip(protocol_name: &str, status: Option<&EdgeSyncStatus>) -> String {
    match status {
        Some(st) if st.healthy => format!("{protocol_name} — edge sync healthy"),
        Some(st) => {
            let detail = st.last_error.as_deref().unwrap_or("sync degraded");
            format!("{protocol_name} — {detail}")
        }
        None => format!("{protocol_name} — configured (no live edge sync)"),
    }
}

fn rule_set_status_presentation(rs: &RuleSetView) -> (StatusTone, String) {
    if let Some(err) = &rs.status.last_error {
        if rs.status.stale {
            return (
                StatusTone::Warning,
                format!("Stale (serving cached snapshot) — {err}"),
            );
        }

        return (StatusTone::Destructive, format!("Sync error — {err}"));
    }

    match rs.spec.source {
        RuleSetSource::Authored { .. } => (
            StatusTone::Success,
            "Authored — locally managed rule set".to_owned(),
        ),
        RuleSetSource::Synced { .. } if rs.status.synced => (
            StatusTone::Success,
            "Synced — feed entries are up to date".to_owned(),
        ),
        RuleSetSource::Synced { .. } => (
            StatusTone::Warning,
            "Pending sync — feed has not been fetched yet".to_owned(),
        ),
    }
}

fn count_unhealthy_edges(overview: &NodesOverview) -> usize {
    let node_unhealthy = overview
        .nodes
        .iter()
        .flat_map(|n| &n.sync_statuses)
        .filter(|st| !st.healthy)
        .count();
    let global_unhealthy = overview
        .edge_statuses
        .iter()
        .filter(|st| st.node_id.is_none() && !st.healthy)
        .count();

    node_unhealthy + global_unhealthy
}

fn nodes_health_summary(nodes: &[NodeView]) -> (StatusTone, String, &'static str, String) {
    if nodes.is_empty() {
        return (
            StatusTone::Neutral,
            "None configured".to_owned(),
            "text-muted-foreground",
            "No edge nodes configured".to_owned(),
        );
    }

    let enabled_nodes = nodes.iter().filter(|n| n.config.enabled).count();
    let healthy_active = nodes
        .iter()
        .filter(|n| n.config.enabled && matches!(n.health, NodeHealth::Online | NodeHealth::Manual))
        .count();
    let missing_nodes = nodes
        .iter()
        .filter(|n| n.health == NodeHealth::Missing)
        .count();
    let degraded_active = nodes
        .iter()
        .filter(|n| n.config.enabled && n.health == NodeHealth::Degraded)
        .count();
    let draining_active = nodes
        .iter()
        .filter(|n| n.config.enabled && n.health == NodeHealth::Draining)
        .count();

    if missing_nodes > 0 {
        let label = if enabled_nodes > 0 {
            format!("{healthy_active}/{enabled_nodes} healthy · {missing_nodes} missing")
        } else {
            format!("{missing_nodes} missing")
        };
        let tip = if enabled_nodes > 0 {
            format!(
                "{healthy_active} of {enabled_nodes} active nodes healthy — {missing_nodes} missing from discovery"
            )
        } else {
            format!("{missing_nodes} node(s) missing from discovery")
        };

        return (
            StatusTone::Destructive,
            label,
            "font-medium text-destructive",
            tip,
        );
    }

    if enabled_nodes == 0 {
        return (
            StatusTone::Neutral,
            "No active nodes".to_owned(),
            "text-muted-foreground",
            "All configured edge nodes are disabled".to_owned(),
        );
    }

    if degraded_active > 0 || draining_active > 0 {
        let mut issues = Vec::new();
        if degraded_active > 0 {
            issues.push(format!("{degraded_active} degraded"));
        }
        if draining_active > 0 {
            issues.push(format!("{draining_active} draining"));
        }
        let detail = issues.join(", ");

        return (
            StatusTone::Warning,
            format!("{healthy_active}/{enabled_nodes} healthy · {detail}"),
            "font-medium text-warning",
            format!("{healthy_active} of {enabled_nodes} active nodes healthy — {detail}"),
        );
    }

    let noun = if enabled_nodes == 1 { "node" } else { "nodes" };

    (
        StatusTone::Success,
        format!("{healthy_active}/{enabled_nodes} healthy"),
        "font-medium text-success",
        format!("{healthy_active} of {enabled_nodes} active edge {noun} healthy"),
    )
}

fn control_plane_sync_summary(
    failed_feeds: usize,
    unhealthy_edges: usize,
    unhealthy_sources: usize,
    pending_feeds: usize,
    has_synced: bool,
) -> (StatusTone, Option<(String, &'static str)>, String) {
    let mut errors = Vec::new();
    if failed_feeds > 0 {
        let noun = if failed_feeds == 1 { "error" } else { "errors" };
        errors.push(format!("{failed_feeds} feed {noun}"));
    }
    if unhealthy_edges > 0 {
        let noun = if unhealthy_edges == 1 {
            "error"
        } else {
            "errors"
        };
        errors.push(format!("{unhealthy_edges} edge {noun}"));
    }
    if unhealthy_sources > 0 {
        let noun = if unhealthy_sources == 1 {
            "error"
        } else {
            "errors"
        };
        errors.push(format!("{unhealthy_sources} source {noun}"));
    }

    if !errors.is_empty() {
        let joined = errors.join(" · ");
        return (
            StatusTone::Destructive,
            Some((joined.clone(), "font-medium text-destructive")),
            format!("Control-plane sync degraded — {joined}"),
        );
    }

    if pending_feeds > 0 {
        let noun = if pending_feeds == 1 { "feed" } else { "feeds" };
        return (
            StatusTone::Warning,
            Some((
                format!("{pending_feeds} {noun} pending"),
                "font-medium text-warning",
            )),
            format!("{pending_feeds} synced rule-set {noun} awaiting initial fetch"),
        );
    }

    if has_synced {
        return (
            StatusTone::Success,
            Some(("Healthy".to_owned(), "font-medium text-success")),
            "Healthy — all control-plane sync targets are up to date".to_owned(),
        );
    }

    (
        StatusTone::Neutral,
        None,
        "No control-plane sync runs recorded yet".to_owned(),
    )
}

fn format_pipeline_subline(direct_rule_count: usize, rule_set_count: usize) -> String {
    let rules_part = if direct_rule_count == 1 {
        "1 rule".to_owned()
    } else {
        format!("{direct_rule_count} rules")
    };
    let sets_part = if rule_set_count == 1 {
        "1 rule set".to_owned()
    } else {
        format!("{rule_set_count} rule sets")
    };

    if rule_set_count > 0 && direct_rule_count > 0 {
        format!("{rules_part} · {sets_part}")
    } else if rule_set_count > 0 {
        sets_part
    } else {
        rules_part
    }
}

fn count_seen_since(devices: &[DeviceSummary], cutoff_rfc3339: &str) -> usize {
    if cutoff_rfc3339.is_empty() {
        return devices.iter().filter(|d| d.last_seen_at.is_some()).count();
    }

    devices
        .iter()
        .filter(|d| {
            d.last_seen_at
                .as_deref()
                .is_some_and(|seen| seen >= cutoff_rfc3339)
        })
        .count()
}

fn aggregate_action_counts(bundles: &[RuleBundle]) -> (usize, usize, usize) {
    bundles.iter().fold((0, 0, 0), |(p, d, r), bundle| {
        let (bp, bd, br) = action_counts(&bundle.items);
        (p + bp, d + bd, r + br)
    })
}

fn format_compact_count(count: usize) -> String {
    if count >= 1_000_000 {
        format!("{:.1}m", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

fn latest_control_plane_sync(
    overview: &NodesOverview,
    rule_sets: &[RuleSetView],
) -> Option<String> {
    let edge_ts = overview
        .nodes
        .iter()
        .flat_map(|n| &n.sync_statuses)
        .chain(overview.edge_statuses.iter())
        .filter_map(|st| st.last_sync_at.as_deref());
    let source_ts = overview
        .sources
        .iter()
        .filter_map(|src| src.last_refresh_at.as_deref());
    let rule_set_ts = rule_sets
        .iter()
        .filter_map(|rs| rs.status.last_synced_at.as_deref());

    edge_ts
        .chain(source_ts)
        .chain(rule_set_ts)
        .max()
        .map(str::to_owned)
}

fn collect_attention_items(
    overview: &NodesOverview,
    rule_sets: &[RuleSetView],
) -> Vec<AttentionItem> {
    let mut items = Vec::new();

    // 1. Failed rule-set syncs (errors)
    for rs in rule_sets {
        if let Some(err) = &rs.status.last_error {
            items.push(AttentionItem {
                key: format!("rs-err-{}", rs.spec.slug),
                severity: AttentionSeverity::Error,
                subject_prefix: "Rule set",
                subject_code: rs.spec.slug.clone(),
                subject_suffix: "failed last sync",
                detail: Some(err.clone()),
                timestamp: rs.status.last_synced_at.clone(),
                action: AttentionAction::RetryRuleSet(rs.spec.slug.clone()),
            });
        }
    }

    // 2. Unhealthy discovery sources (errors)
    for src in &overview.sources {
        if !src.healthy {
            items.push(AttentionItem {
                key: format!("src-err-{}", src.id),
                severity: AttentionSeverity::Error,
                subject_prefix: "Source",
                subject_code: src.label.clone(),
                subject_suffix: "is unhealthy",
                detail: src
                    .last_error
                    .clone()
                    .or_else(|| Some("Discovery refresh failed".to_owned())),
                timestamp: src.last_refresh_at.clone(),
                action: AttentionAction::RefreshSources,
            });
        }
    }

    // 3. Unhealthy edge sync backends (errors)
    for st in overview.nodes.iter().flat_map(|n| &n.sync_statuses).chain(
        overview
            .edge_statuses
            .iter()
            .filter(|s| s.node_id.is_none()),
    ) {
        if !st.healthy {
            items.push(AttentionItem {
                key: format!("edge-err-{}", st.id),
                severity: AttentionSeverity::Error,
                subject_prefix: "Edge backend",
                subject_code: st.label.clone(),
                subject_suffix: "sync failed",
                detail: st
                    .last_error
                    .clone()
                    .or_else(|| st.detail.clone())
                    .or_else(|| Some("Reconciliation reported unhealthy".to_owned())),
                timestamp: st.last_sync_at.clone(),
                action: AttentionAction::SyncEdges,
            });
        }
    }

    // 4. Missing / Draining / Degraded nodes
    for node in &overview.nodes {
        let (severity, suffix, detail) = match node.health {
            NodeHealth::Missing => (
                AttentionSeverity::Error,
                "is missing from discovery",
                "excluded from active subscriptions until restored".to_owned(),
            ),
            NodeHealth::Draining => (
                AttentionSeverity::Warning,
                "is draining",
                node.config.address.clone(),
            ),
            NodeHealth::Degraded => (
                AttentionSeverity::Warning,
                "is degraded",
                node.config.address.clone(),
            ),
            NodeHealth::Online | NodeHealth::Manual => continue,
        };

        items.push(AttentionItem {
            key: format!("node-health-{}", node.config.id),
            severity,
            subject_prefix: "Node",
            subject_code: node.config.label.clone(),
            subject_suffix: suffix,
            detail: Some(detail),
            timestamp: None,
            action: AttentionAction::InspectNodes,
        });
    }

    items.sort_by_key(|item| match item.severity {
        AttentionSeverity::Error => 0_u8,
        AttentionSeverity::Warning => 1_u8,
    });

    items
}

fn select_recent_devices(devices: &[DeviceSummary], limit: usize) -> Vec<DeviceSummary> {
    if limit == 0 || devices.is_empty() {
        return Vec::new();
    }

    let mut seen: Vec<DeviceSummary> = devices
        .iter()
        .filter(|d| d.last_seen_at.is_some())
        .cloned()
        .collect();
    seen.sort_by(|a, b| {
        b.last_seen_at
            .cmp(&a.last_seen_at)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut pending: Vec<DeviceSummary> = devices
        .iter()
        .filter(|d| d.last_seen_at.is_none() && d.enabled)
        .cloned()
        .collect();
    pending.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    let mut disabled_unseen: Vec<DeviceSummary> = devices
        .iter()
        .filter(|d| d.last_seen_at.is_none() && !d.enabled)
        .cloned()
        .collect();
    disabled_unseen.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    // Surface one pending enabled device alongside recent check-ins when space allows.
    let reserve_pending = usize::from(!pending.is_empty() && limit > 1);
    let seen_take = limit.saturating_sub(reserve_pending);
    let mut selected: Vec<DeviceSummary> = seen.into_iter().take(seen_take).collect();

    for dev in pending.into_iter().chain(disabled_unseen) {
        if selected.len() >= limit {
            break;
        }
        selected.push(dev);
    }

    selected
}

fn count_client_mix(devices: &[DeviceSummary]) -> Vec<(String, usize)> {
    let mut counts = BTreeMap::<String, usize>::new();

    for dev in devices {
        *counts.entry(dev.client_format.clone()).or_insert(0) += 1;
    }

    let mut list: Vec<(String, usize)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

fn count_bundle_refs(items: &[BundleItem]) -> usize {
    items
        .iter()
        .filter(|item| matches!(item, BundleItem::Include { .. }))
        .count()
}

fn format_bundle_counts(rules: usize, refs: usize) -> String {
    let rule_part = if rules == 1 {
        Some("1 rule".to_owned())
    } else if rules > 1 {
        Some(format!("{rules} rules"))
    } else {
        None
    };

    let ref_part = if refs == 1 {
        Some("1 ref".to_owned())
    } else if refs > 1 {
        Some(format!("{refs} refs"))
    } else {
        None
    };

    match (rule_part, ref_part) {
        (Some(r), Some(f)) => format!("{r} · {f}"),
        (Some(r), None) => r,
        (None, Some(f)) => f,
        (None, None) => "Empty".to_owned(),
    }
}

#[cfg(test)]
mod test {
    use domain::{
        DeviceSummary, EdgeSyncStatus, NodeConfig, NodeHealth, NodeOrigin, NodeSourceStatus,
        NodeView, NodesOverview, RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView,
    };

    use super::*;

    fn mk_device(
        id: &str,
        name: &str,
        client_format: &str,
        enabled: bool,
        last_seen_at: Option<&str>,
    ) -> DeviceSummary {
        DeviceSummary::builder()
            .id(id)
            .name(name)
            .client_format(client_format)
            .enabled(enabled)
            .created_at("2026-12-01T00:00:00Z")
            .updated_at("2026-12-01T00:00:00Z")
            .maybe_last_seen_at(last_seen_at.map(str::to_owned))
            .build()
    }

    fn mk_node(id: &str, label: &str, health: NodeHealth) -> NodeView {
        NodeView::builder()
            .config(
                NodeConfig::builder()
                    .id(id)
                    .code(id)
                    .label(label)
                    .address("198.51.100.1")
                    .build(),
            )
            .origin(NodeOrigin::Manual)
            .health(health)
            .build()
    }

    #[test]
    fn compact_count_formats_boundaries() {
        assert_eq!(format_compact_count(0), "0");
        assert_eq!(format_compact_count(999), "999");
        assert_eq!(format_compact_count(18_420), "18.4k");
        assert_eq!(format_compact_count(1_250_000), "1.2m");
    }

    #[test]
    fn nodes_health_summary_reports_active_health_without_disabled_noise() {
        let mut disabled = mk_node("n-off", "us-nyc-01", NodeHealth::Manual);
        disabled.config.enabled = false;

        let healthy = vec![
            mk_node("n1", "fi-hel-01", NodeHealth::Online),
            disabled.clone(),
        ];
        let (tone, label, _, _) = nodes_health_summary(&healthy);
        assert_eq!(tone, StatusTone::Success);
        assert_eq!(label, "1/1 healthy");

        let degraded = vec![
            mk_node("n1", "fi-hel-01", NodeHealth::Online),
            mk_node("n2", "jp-tok-01", NodeHealth::Degraded),
            disabled,
        ];
        let (tone, label, _, _) = nodes_health_summary(&degraded);
        assert_eq!(tone, StatusTone::Warning);
        assert_eq!(label, "1/2 healthy · 1 degraded");

        let missing = vec![
            mk_node("n1", "fi-hel-01", NodeHealth::Online),
            mk_node("n2", "de-fra-01", NodeHealth::Missing),
        ];
        let (tone, label, _, _) = nodes_health_summary(&missing);
        assert_eq!(tone, StatusTone::Destructive);
        assert_eq!(label, "1/2 healthy · 1 missing");
    }

    #[test]
    fn control_plane_sync_summary_prioritizes_errors_pending_and_healthy() {
        let (tone, status, _) = control_plane_sync_summary(1, 0, 0, 1, true);
        assert_eq!(tone, StatusTone::Destructive);
        assert_eq!(
            status.as_ref().map(|(s, _)| s.as_str()),
            Some("1 feed error")
        );

        let (tone, status, _) = control_plane_sync_summary(0, 0, 0, 2, true);
        assert_eq!(tone, StatusTone::Warning);
        assert_eq!(
            status.as_ref().map(|(s, _)| s.as_str()),
            Some("2 feeds pending")
        );

        let (tone, status, _) = control_plane_sync_summary(0, 0, 0, 0, true);
        assert_eq!(tone, StatusTone::Success);
        assert_eq!(status.as_ref().map(|(s, _)| s.as_str()), Some("Healthy"));

        let (tone, status, _) = control_plane_sync_summary(0, 0, 0, 0, false);
        assert_eq!(tone, StatusTone::Neutral);
        assert!(status.is_none());
    }

    #[test]
    fn attention_items_order_errors_before_warnings_and_empty_when_healthy() {
        let healthy = NodesOverview::builder()
            .nodes(vec![mk_node("n1", "fi-hel-01", NodeHealth::Online)])
            .sources(vec![
                NodeSourceStatus::builder()
                    .id("nomad")
                    .label("Nomad")
                    .healthy(true)
                    .build(),
            ])
            .build();

        assert!(collect_attention_items(&healthy, &[]).is_empty());

        let degraded = NodesOverview::builder()
            .nodes(vec![
                mk_node("n1", "jp-tokyo-01", NodeHealth::Draining),
                mk_node("n2", "de-fra-01", NodeHealth::Missing),
            ])
            .edge_statuses(vec![
                EdgeSyncStatus::builder()
                    .id("global-xray")
                    .label("Xray")
                    .healthy(false)
                    .last_error("connection refused")
                    .build(),
            ])
            .build();

        let errored_set = RuleSetView::builder()
            .spec(
                RuleSetSpec::builder()
                    .slug("ru-ads")
                    .name("RU Ads")
                    .source(RuleSetSource::Synced {
                        url: "https://example.test/ads.list".to_owned(),
                        format: domain::FeedFormat::Auto,
                        refresh_interval_secs: 3600,
                        geo_alias: None,
                    })
                    .build(),
            )
            .status(
                RuleSetStatus::builder()
                    .synced(false)
                    .last_error("HTTP 502")
                    .raw_count(0)
                    .compacted_count(0)
                    .domain_count(0)
                    .ip_cidr_count(0)
                    .other_count(0)
                    .build(),
            )
            .build();

        let items = collect_attention_items(&degraded, &[errored_set]);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].severity, AttentionSeverity::Error);
        assert_eq!(items[1].severity, AttentionSeverity::Error);
        assert_eq!(items[2].severity, AttentionSeverity::Error);
        assert_eq!(items[3].severity, AttentionSeverity::Warning);
        assert_eq!(items[3].subject_code, "jp-tokyo-01");
    }

    #[test]
    fn recent_devices_surfaces_newest_seen_and_pending_device() {
        let devices = vec![
            mk_device("d1", "older", "mihomo", true, Some("2026-12-08T10:00:00Z")),
            mk_device(
                "d2",
                "newest",
                "sing-box",
                true,
                Some("2026-12-09T06:00:00Z"),
            ),
            mk_device("d3", "middle", "happ", true, Some("2026-12-09T01:00:00Z")),
            mk_device("d4", "pending-phone", "happ", true, None),
        ];

        let picked = select_recent_devices(&devices, 3);
        let ids: Vec<&str> = picked.iter().map(|d| d.id.as_str()).collect();

        assert_eq!(ids, vec!["d2", "d3", "d4"]);
        assert_eq!(count_seen_since(&devices, "2026-12-08T12:00:00Z"), 2);
        assert_eq!(
            count_client_mix(&devices),
            vec![
                ("happ".to_owned(), 2),
                ("mihomo".to_owned(), 1),
                ("sing-box".to_owned(), 1),
            ]
        );
    }

    #[test]
    fn count_bundle_refs_ignores_use_declarations() {
        let items = vec![
            BundleItem::Use(domain::UseDecl {
                target: domain::ImportTarget::Slug("block-ads".to_owned()),
                alias: None,
            }),
            BundleItem::Include {
                name: "block-ads".to_owned(),
            },
        ];

        assert_eq!(count_bundle_refs(&items), 1);
    }
}
