use dioxus::prelude::*;
use domain::{DevicePreset, DeviceSummary, NodeHealth, NodeOrigin, NodeView};
use forms_ui::{
    Form, FormConfig, FormDescription, FormField, FormInput, FormMessage, FormRootError,
    FormSwitch, field, use_form_unsaved_changes_when, use_form_with_validator,
};
use ui_kit::{
    AddonAlign, Alert, AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    DataTable, DataTablePagination, EmptyState, Icon, IconName, IconSize, InputGroup,
    InputGroupAddon, InputGroupInput, StatusDot, StatusTone, Table, TableBody, TableCell,
    TableHead, TableHeader, TableRow, Timestamp, use_clipboard, use_toaster,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::topbar::{
    TopbarAction, TopbarCrumb, TopbarMenuItem, TopbarOverride, TopbarStatus, use_topbar,
};

use super::duplicate_node_copy;
use super::protocols::{
    FieldLabelWithDefault, NodeFormValues, NodeFormValuesStoreExt, NodeSavePayload,
    ProtocolsSection, ReadOnlyProtocolsSection, discovered_diff,
};
use super::server::{
    create_manual_node, delete_manual_node, list_nodes_overview, reset_node_override,
    save_node_override, trigger_edge_reconcile, update_manual_node,
};

#[derive(Clone)]
enum NodePageConfirm {
    Delete {
        id: String,
        label: String,
    },
    ResetOverride {
        id: String,
        label: String,
        missing: bool,
    },
}

#[component]
pub fn NodeNewPage() -> Element {
    rsx! {
        NodeWorkspace { target_id: None }
    }
}

#[component]
pub fn NodeDetailPage(id: String) -> Element {
    let key = format!("node-{id}");
    let content = rsx! {
        NodeWorkspace { key: "{key}", target_id: Some(id) }
    };

    rsx! { {content} }
}

#[component]
fn NodeWorkspace(target_id: Option<String>) -> Element {
    let nav = use_navigator();
    let session = use_context::<Store<SessionState>>();
    let mut cache = use_context::<ConsoleCache>();
    let mut toaster = use_toaster();
    let mut id_clipboard = use_clipboard();

    let mut confirm = use_signal(|| Option::<NodePageConfirm>::None);

    // Refresh live node health and edge sync telemetry in the background without flashing a skeleton.
    use_effect(move || {
        spawn(async move {
            if let Ok(fresh) = list_nodes_overview().await {
                cache.set_nodes_overview(&fresh);
            }
        });
    });

    let is_new = target_id.is_none();
    let can_manage_nodes = cache.data.can_manage_nodes().cloned();
    let editing = target_id.as_deref().and_then(|id| {
        cache
            .data
            .nodes()
            .read()
            .iter()
            .find(|node| node.config.id == id)
            .cloned()
    });

    let is_missing_node = target_id.is_some() && editing.is_none();
    let is_health_missing = editing
        .as_ref()
        .is_some_and(|v| v.health == NodeHealth::Missing);
    let is_manual = editing
        .as_ref()
        .is_some_and(|v| matches!(v.origin, NodeOrigin::Manual));
    let is_discovered = editing
        .as_ref()
        .is_some_and(|v| matches!(v.origin, NodeOrigin::Discovered { .. }));
    let is_editable = if is_new {
        can_manage_nodes
    } else {
        editing.is_some() && !is_health_missing && (!is_manual || can_manage_nodes)
    };
    let discovered_base = editing.as_ref().and_then(|v| v.discovered.clone());

    let form = use_form_with_validator(
        || match &editing {
            Some(view) => NodeFormValues::from_view(view),
            None => NodeFormValues::for_new_manual(),
        },
        FormConfig::default(),
        |values, errors| {
            if !values.xray.enabled && !values.hysteria.enabled {
                errors.add_root("Configure at least one protocol (Xray or Hysteria 2).");
            }
        },
    );

    let is_dirty = is_editable && form.is_dirty();
    let dirty_guard = use_form_unsaved_changes_when(form, is_editable, "this edge node");

    let dirty_guard_for_save = dirty_guard.clone();
    let mut save_action = use_action(move |payload: NodeSavePayload| {
        let dirty_guard = dirty_guard_for_save.clone();
        async move {
            let csrf = session.csrf_token().cloned();
            let is_create = matches!(payload, NodeSavePayload::CreateManual(_));

            let result = match payload {
                NodeSavePayload::CreateManual(node) => {
                    create_manual_node(csrf, node).await.map(|v| (v, "Added"))
                }
                NodeSavePayload::UpdateManual { id, node } => update_manual_node(csrf, id, node)
                    .await
                    .map(|v| (v, "Saved")),
                NodeSavePayload::SaveOverride {
                    node_id,
                    node_override,
                } => save_node_override(csrf, node_id, node_override)
                    .await
                    .map(|v| (v, "Updated overrides for")),
            };

            match result {
                Ok((view, verb)) => {
                    let saved_id = view.config.id.clone();
                    let saved_label = view.config.label.clone();

                    form.reset_to(NodeFormValues::from_view(&view));
                    dirty_guard.mark_clean();
                    cache.upsert_node(view);
                    toaster.success(format!("{verb} node `{saved_label}`."));

                    if is_create {
                        nav.replace(Route::ConsoleNodeDetail { id: saved_id });
                    }

                    Ok(())
                }
                Err(err) => {
                    if let Some(root_msg) = form.apply_server_fn_error(&err) {
                        toaster.error(root_msg);
                    }

                    Err(err)
                }
            }
        }
    });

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

                if let Ok(fresh) = list_nodes_overview().await {
                    cache.set_nodes_overview(&fresh);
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

    let mut duplicate_action = use_action(move |source: NodeView| async move {
        let csrf = session.csrf_token().cloned();
        let copy = duplicate_node_copy(&source.config, &cache.data.nodes().read());

        match create_manual_node(csrf, copy).await {
            Ok(created) => {
                let created_id = created.config.id.clone();
                let created_label = created.config.label.clone();

                cache.upsert_node(created);
                toaster.success(format!("Duplicated node as `{created_label}`."));
                nav.push(Route::ConsoleNodeDetail { id: created_id });
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let dirty_guard_for_reset = dirty_guard.clone();
    let mut reset_override_action = use_action(move |node_id: String| {
        let dirty_guard = dirty_guard_for_reset.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match reset_node_override(csrf, node_id.clone()).await {
                Ok(restored) => {
                    confirm.set(None);

                    match restored {
                        Some(view) => {
                            form.reset_to(NodeFormValues::from_view(&view));
                            dirty_guard.mark_clean();
                            cache.upsert_node(view);
                            toaster.success(format!("Reset overrides for `{node_id}`."));
                        }
                        None => {
                            dirty_guard.mark_clean();
                            cache.remove_node(&node_id);
                            toaster.success(format!("Removed stale override for `{node_id}`."));
                            nav.push(Route::ConsoleNodes {});
                        }
                    }

                    Ok(())
                }
                Err(err) => {
                    toaster.error(err.to_string());
                    Err(err)
                }
            }
        }
    });

    let dirty_guard_for_delete = dirty_guard.clone();
    let mut delete_action = use_action(move |node_id: String| {
        let dirty_guard = dirty_guard_for_delete.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match delete_manual_node(csrf, node_id.clone()).await {
                Ok(()) => {
                    confirm.set(None);
                    dirty_guard.mark_clean();
                    cache.remove_node(&node_id);
                    toaster.success(format!("Deleted node `{node_id}`."));
                    nav.push(Route::ConsoleNodes {});
                    Ok(())
                }
                Err(err) => {
                    toaster.error(err.to_string());
                    Err(err)
                }
            }
        }
    });

    let editing_for_submit = editing.clone();
    let discovered_for_submit = discovered_base.clone();
    let build_payload = move |values: &NodeFormValues| -> NodeSavePayload {
        if let Some(base) = &discovered_for_submit {
            NodeSavePayload::SaveOverride {
                node_id: base.id.clone(),
                node_override: values.build_override(base),
            }
        } else if let Some(view) = &editing_for_submit {
            NodeSavePayload::UpdateManual {
                id: view.config.id.clone(),
                node: values.build_manual(),
            }
        } else {
            NodeSavePayload::CreateManual(values.build_manual())
        }
    };

    let build_payload_for_btn = build_payload.clone();
    let on_save = use_callback(move |()| {
        if let Ok(values) = form.validate() {
            save_action.call(build_payload_for_btn(&values));
        }
    });

    let on_cancel = use_callback(move |()| {
        nav.push(Route::ConsoleNodes {});
    });

    let on_sync_edges = use_callback(move |()| {
        reconcile_action.call();
    });

    let id_for_discard = target_id.clone();
    let on_discard = use_callback(move |()| {
        let latest = id_for_discard.as_deref().and_then(|id| {
            cache
                .data
                .nodes()
                .read()
                .iter()
                .find(|n| n.config.id == id)
                .cloned()
        });

        let baseline = match &latest {
            Some(view) => NodeFormValues::from_view(view),
            None => NodeFormValues::for_new_manual(),
        };
        form.reset_to(baseline);
        toaster.success("Discarded unsaved node changes.");
    });

    let id_for_copy = target_id.clone();
    let on_copy_id = use_callback(move |()| {
        if let Some(id) = &id_for_copy {
            id_clipboard.copy(id.clone());
            toaster.info(format!("Copied `{id}` to clipboard."));
        }
    });

    let editing_for_dup = editing.clone();
    let on_duplicate = use_callback(move |()| {
        if let Some(view) = &editing_for_dup {
            duplicate_action.call(view.clone());
        }
    });

    let editing_for_delete = editing.clone();
    let on_request_delete = use_callback(move |()| {
        if let Some(view) = &editing_for_delete {
            confirm.set(Some(NodePageConfirm::Delete {
                id: view.config.id.clone(),
                label: view.config.label.clone(),
            }));
        }
    });

    let editing_for_reset = editing.clone();
    let on_request_reset = use_callback(move |()| {
        if let Some(view) = &editing_for_reset {
            confirm.set(Some(NodePageConfirm::ResetOverride {
                id: view.config.id.clone(),
                label: view.config.label.clone(),
                missing: view.health == NodeHealth::Missing,
            }));
        }
    });

    let saving = save_action.pending();
    let reconciling = reconcile_action.pending();
    let current_route = match &target_id {
        Some(id) => Route::ConsoleNodeDetail { id: id.clone() },
        None => Route::ConsoleNodeNew {},
    };

    let live_label = form.values().label().cloned();

    let topbar_override = if is_new && !can_manage_nodes {
        TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label("New node")],
            ..TopbarOverride::new(current_route)
        }
    } else if let Some(missing_id) = target_id.as_deref().filter(|_| is_missing_node) {
        TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label(missing_id)],
            ..TopbarOverride::new(current_route)
        }
    } else {
        let crumb_label = if is_new {
            "New node".to_owned()
        } else if is_editable && !live_label.trim().is_empty() {
            live_label.trim().to_owned()
        } else {
            editing
                .as_ref()
                .map(|v| v.config.label.clone())
                .or_else(|| target_id.clone())
                .unwrap_or_else(|| "Edge node".to_owned())
        };

        let mut topbar_actions = Vec::new();
        let mut overflow_actions = Vec::new();

        if is_new {
            topbar_actions.push(TopbarAction {
                id: "cancel-node",
                label: "Cancel".to_owned(),
                icon: IconName::ArrowLeft,
                variant: ButtonVariant::Outline,
                disabled: saving,
                loading: false,
                compact_on_mobile: true,
                on_click: on_cancel,
            });
            topbar_actions.push(TopbarAction {
                id: "save-node",
                label: if saving {
                    "Adding…".to_owned()
                } else {
                    "Add node".to_owned()
                },
                icon: IconName::Plus,
                variant: ButtonVariant::Default,
                disabled: saving,
                loading: saving,
                compact_on_mobile: false,
                on_click: on_save,
            });
        } else if let Some(view) = &editing {
            topbar_actions.push(TopbarAction {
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
            });

            if is_editable {
                overflow_actions.push(TopbarMenuItem {
                    id: "discard-node",
                    label: "Discard changes".to_owned(),
                    icon: IconName::RotateCcw,
                    destructive: false,
                    disabled: !is_dirty,
                    on_click: on_discard,
                });
            }

            overflow_actions.push(TopbarMenuItem {
                id: "copy-node-id",
                label: "Copy node ID".to_owned(),
                icon: IconName::Copy,
                destructive: false,
                disabled: false,
                on_click: on_copy_id,
            });

            if is_manual && can_manage_nodes {
                overflow_actions.push(TopbarMenuItem {
                    id: "duplicate-node",
                    label: "Duplicate node".to_owned(),
                    icon: IconName::Copy,
                    destructive: false,
                    disabled: duplicate_action.pending(),
                    on_click: on_duplicate,
                });
                overflow_actions.push(TopbarMenuItem {
                    id: "delete-node",
                    label: "Delete node".to_owned(),
                    icon: IconName::Trash,
                    destructive: true,
                    disabled: delete_action.pending(),
                    on_click: on_request_delete,
                });
            } else if is_discovered && view.customized {
                overflow_actions.push(TopbarMenuItem {
                    id: "reset-node-override",
                    label: if is_health_missing {
                        "Remove stale override".to_owned()
                    } else {
                        "Reset to discovered".to_owned()
                    },
                    icon: IconName::RotateCcw,
                    destructive: is_health_missing,
                    disabled: reset_override_action.pending(),
                    on_click: on_request_reset,
                });
            }

            if is_editable {
                topbar_actions.push(TopbarAction {
                    id: "save-node",
                    label: if saving {
                        "Saving…".to_owned()
                    } else if is_discovered {
                        "Save overrides".to_owned()
                    } else {
                        "Save changes".to_owned()
                    },
                    icon: IconName::Save,
                    variant: ButtonVariant::Default,
                    disabled: saving,
                    loading: saving,
                    compact_on_mobile: false,
                    on_click: on_save,
                });
            }
        }

        TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label(crumb_label)],
            crumb_status: is_dirty.then(|| TopbarStatus {
                label: "Unsaved".to_owned(),
                tone: StatusTone::Warning,
            }),
            actions: topbar_actions,
            overflow_actions,
            ..TopbarOverride::new(current_route)
        }
    };

    use_topbar(topbar_override);

    if is_new && !can_manage_nodes {
        return rsx! {
            div { class: "mx-auto flex w-full max-w-2xl flex-1 items-center justify-center py-12",
                EmptyState {
                    icon: IconName::Nodes,
                    title: "Read-only node inventory".to_owned(),
                    description: Some(
                        "Nodes are managed by external discovery in this environment. New nodes appear automatically once discovered."
                            .to_owned(),
                    ),
                    action: Some(rsx! {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| {
                                nav.push(Route::ConsoleNodes {});
                            },
                            Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                            "Back to nodes"
                        }
                    }),
                }
            }
        };
    }

    if let Some(missing_id) = target_id.as_deref()
        && is_missing_node
    {
        return rsx! {
            div { class: "mx-auto flex w-full max-w-2xl flex-1 items-center justify-center py-12",
                EmptyState {
                    icon: IconName::EmptyNotFound,
                    title: format!("Node `{missing_id}` not found"),
                    description: Some(
                        "It may have been removed or deregistered from discovery."
                            .to_owned(),
                    ),
                    action: Some(rsx! {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| {
                                nav.push(Route::ConsoleNodes {});
                            },
                            Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                            "Back to nodes"
                        }
                    }),
                }
            }
        };
    }

    let sync_statuses = editing
        .as_ref()
        .map(|v| v.sync_statuses.clone())
        .unwrap_or_default();
    let is_customized = editing.as_ref().is_some_and(|v| v.customized);

    let code_default = discovered_diff(
        discovered_base.as_ref().map(|d| d.code.as_str()),
        &form.values().code().cloned(),
    );
    let label_default = discovered_diff(
        discovered_base.as_ref().map(|d| d.label.as_str()),
        &form.values().label().cloned(),
    );
    let address_default = discovered_diff(
        discovered_base.as_ref().map(|d| d.address.as_str()),
        &form.values().address().cloned(),
    );

    let general_subtitle = if is_discovered {
        "Override discovered Nomad settings for this node. Reset anytime to restore discovered defaults."
    } else if is_new {
        "Configure a manually managed edge server node with Xray VLESS-REALITY, Hysteria 2, or both."
    } else {
        "Update node identity, public endpoint address, and subscription availability."
    };

    rsx! {
        div { class: "mx-auto w-full max-w-4xl space-y-6 pb-8",
            if let Some(view) = &editing {
                NodeOverviewCard {
                    node: view.clone(),
                    copied: id_clipboard.copied(),
                    reconciling,
                    on_copy_id: move |()| on_copy_id.call(()),
                    on_sync_edges: move |()| on_sync_edges.call(()),
                    on_reset_override: move |()| on_request_reset.call(()),
                }
            }

            if is_editable {
                Form {
                    form,
                    id: "node-form",
                    submitting: saving,
                    class: "space-y-6",
                    onsubmit: move |values: NodeFormValues| {
                        save_action.call(build_payload(&values));
                    },

                    FormRootError {}

                    section {
                        aria_label: "General node settings",
                        class: "glass-panel overflow-hidden rounded-2xl border border-border",
                        div { class: "flex flex-wrap items-start justify-between gap-3 border-b border-border px-5 py-4 sm:px-6",
                            div { class: "space-y-0.5",
                                h2 { class: "text-sm font-semibold tracking-tight text-foreground",
                                    "General"
                                }
                                p { class: "text-xs text-muted-foreground", "{general_subtitle}" }
                            }
                            if is_discovered && is_customized {
                                Badge { variant: BadgeVariant::Secondary, "Overrides active" }
                            }
                        }

                        div { class: "grid grid-cols-1 gap-4 p-5 sm:grid-cols-2 sm:p-6",
                            FormField {
                                field: field!(form, id),
                                required: is_new,
                                disabled: !is_new,
                                FieldLabelWithDefault {
                                    label: "Node ID",
                                    discovered_default: None,
                                }
                                FormInput {
                                    placeholder: "edge-us-1",
                                    class: "font-mono text-xs",
                                }
                                if is_new {
                                    FormDescription {
                                        "Letters, digits, '.', '_', or '-'."
                                    }
                                }
                                FormMessage {}
                            }

                            FormField { field: field!(form, code), required: true,
                                FieldLabelWithDefault {
                                    label: "Region / proxy code",
                                    discovered_default: code_default,
                                }
                                FormInput {
                                    placeholder: "us",
                                    class: "font-mono text-xs",
                                }
                                if is_new {
                                    FormDescription {
                                        "Used in proxy names (e.g. XRAY-US)."
                                    }
                                }
                                FormMessage {}
                            }

                            FormField { field: field!(form, label),
                                FieldLabelWithDefault {
                                    label: "Display label",
                                    discovered_default: label_default,
                                }
                                FormInput { placeholder: "US East" }
                                FormMessage {}
                            }

                            FormField { field: field!(form, address), required: true,
                                FieldLabelWithDefault {
                                    label: "Public host or IP",
                                    discovered_default: address_default,
                                }
                                FormInput {
                                    placeholder: "203.0.113.42",
                                    class: "font-mono text-xs",
                                }
                                FormMessage {}
                            }
                        }

                        div { class: "flex items-center justify-between gap-4 border-t border-border bg-secondary/15 px-5 py-4 sm:px-6",
                            div { class: "space-y-0.5",
                                div { class: "text-sm font-medium text-foreground",
                                    "Include in subscriptions"
                                }
                                p { class: "text-xs text-muted-foreground",
                                    "Disable to drain this node from newly rendered client profiles."
                                }
                            }
                            FormSwitch {
                                field: field!(form, enabled),
                                aria_label: "Enable node in subscriptions",
                            }
                        }
                    }

                    ProtocolsSection {
                        form,
                        is_discovered,
                        discovered_base: discovered_base.clone(),
                        sync_statuses,
                    }
                }
            } else if let Some(view) = &editing {
                ReadOnlyProtocolsSection { node: view.clone() }
            }

            if let Some(view) = &editing {
                NodeDevicesCard {
                    node_id: view.config.id.clone(),
                    node_enabled: view.config.enabled && !is_health_missing,
                }
            }
        }

        match confirm.read().clone() {
            Some(NodePageConfirm::Delete { id, label }) => rsx! {
                AlertDialog { oncancel: move |_| confirm.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle { "Delete node `{label}`?" }
                        AlertDialogDescription {
                            "Removes this manual edge node from client configurations and stops advertising its endpoints."
                        }
                    }
                    AlertDialogFooter {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| confirm.set(None),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Destructive,
                            size: ButtonSize::Sm,
                            disabled: delete_action.pending(),
                            onclick: move |_| delete_action.call(id.clone()),
                            "Delete node"
                        }
                    }
                }
            },
            Some(NodePageConfirm::ResetOverride { id, label, missing }) => rsx! {
                AlertDialog { oncancel: move |_| confirm.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle {
                            if missing {
                                "Remove stale override for `{label}`?"
                            } else {
                                "Reset `{label}` to discovered settings?"
                            }
                        }
                        AlertDialogDescription {
                            if missing {
                                "This node is no longer reported by discovery. Removing its override deletes the stale record."
                            } else {
                                "Discards all manual overrides on this discovered node and restores its Nomad-advertised configuration."
                            }
                        }
                    }
                    AlertDialogFooter {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| confirm.set(None),
                            "Cancel"
                        }
                        Button {
                            variant: if missing { ButtonVariant::Destructive } else { ButtonVariant::Warning },
                            size: ButtonSize::Sm,
                            disabled: reset_override_action.pending(),
                            onclick: move |_| reset_override_action.call(id.clone()),
                            if missing { "Remove override" } else { "Reset overrides" }
                        }
                    }
                }
            },
            None => rsx! {},
        }
    }
}

#[component]
fn NodeOverviewCard(
    node: NodeView,
    copied: bool,
    reconciling: bool,
    on_copy_id: EventHandler<()>,
    on_sync_edges: EventHandler<()>,
    on_reset_override: EventHandler<()>,
) -> Element {
    let is_missing = node.health == NodeHealth::Missing;
    let origin_label = match &node.origin {
        NodeOrigin::Manual => "Manual".to_owned(),
        NodeOrigin::Discovered { source_label, .. } => source_label.clone(),
    };

    let (health_tone, health_label) = if !node.config.enabled && !is_missing {
        (StatusTone::Neutral, "Disabled")
    } else {
        match node.health {
            NodeHealth::Online => (StatusTone::Success, "Online"),
            NodeHealth::Manual => (StatusTone::Primary, "Manual"),
            NodeHealth::Draining => (StatusTone::Warning, "Draining"),
            NodeHealth::Degraded => (StatusTone::Warning, "Degraded"),
            NodeHealth::Missing => (StatusTone::Destructive, "Missing from discovery"),
        }
    };

    let unhealthy_syncs: Vec<_> = node
        .sync_statuses
        .iter()
        .filter(|st| !st.healthy)
        .cloned()
        .collect();
    let latest_sync_at = node
        .sync_statuses
        .iter()
        .filter_map(|st| st.last_sync_at.as_deref())
        .max()
        .map(str::to_owned);

    let address_display = if node.config.address.trim().is_empty() {
        "No address".to_owned()
    } else {
        node.config.address.clone()
    };

    rsx! {
        section {
            aria_label: "Node overview",
            class: "glass-panel space-y-4 rounded-2xl border border-border p-5 sm:p-6",
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "min-w-0 space-y-1.5",
                    div { class: "flex flex-wrap items-center gap-2",
                        h1 { class: "truncate text-lg font-semibold tracking-tight text-foreground",
                            "{node.config.label}"
                        }
                        button {
                            r#type: "button",
                            title: "Copy node ID",
                            class: "ui-transition inline-flex cursor-pointer items-center gap-1 rounded-md border border-border bg-secondary/60 px-2 py-0.5 font-mono text-xs text-muted-foreground hover:border-border-strong hover:text-foreground",
                            onclick: move |_| on_copy_id.call(()),
                            "{node.config.id}"
                            Icon {
                                name: if copied { IconName::Check } else { IconName::Copy },
                                size: IconSize::Xs,
                            }
                        }
                        Badge {
                            variant: BadgeVariant::Outline,
                            class: "font-mono uppercase".to_owned(),
                            "{node.config.code}"
                        }
                        Badge { variant: BadgeVariant::Outline, "{origin_label}" }
                        if node.customized && !is_missing {
                            Badge { variant: BadgeVariant::Secondary, "Overrides active" }
                        }
                    }
                }

                div { class: "inline-flex items-center gap-1.5 rounded-lg border border-border bg-secondary/40 px-2.5 py-1 text-xs",
                    StatusDot { tone: health_tone }
                    span { class: "font-medium text-foreground", "{health_label}" }
                }
            }

            if is_missing {
                Alert { variant: AlertVariant::Destructive,
                    div { class: "flex flex-wrap items-center justify-between gap-3",
                        span {
                            "This node is no longer advertised by discovery and is shown read-only."
                        }
                        if node.customized {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| on_reset_override.call(()),
                                Icon { name: IconName::RotateCcw, size: IconSize::Sm }
                                "Remove stale override"
                            }
                        }
                    }
                }
            }

            if !unhealthy_syncs.is_empty() {
                Alert { variant: AlertVariant::Destructive,
                    div { class: "flex flex-wrap items-center justify-between gap-3",
                        div { class: "space-y-0.5 text-xs",
                            for st in &unhealthy_syncs {
                                div { key: "err-{st.id}",
                                    strong { "{st.label}: " }
                                    "{st.last_error.as_deref().unwrap_or(\"Edge sync degraded\")}"
                                }
                            }
                        }
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            disabled: reconciling,
                            onclick: move |_| on_sync_edges.call(()),
                            Icon { name: IconName::Sync, size: IconSize::Sm }
                            "Retry sync"
                        }
                    }
                }
            }

            dl { class: "grid grid-cols-1 gap-x-8 gap-y-3 text-xs sm:grid-cols-2 lg:grid-cols-3",
                div { class: "space-y-1",
                    dt { class: "text-muted-foreground", "Public address" }
                    dd { class: "font-mono text-foreground", "{address_display}" }
                }

                div { class: "space-y-1",
                    dt { class: "text-muted-foreground", "Edge sync" }
                    dd { class: "flex flex-wrap items-center gap-2 tabular-nums",
                        if node.sync_statuses.is_empty() {
                            span { class: "text-muted-foreground", "No edge API configured" }
                        } else {
                            for st in &node.sync_statuses {
                                span {
                                    key: "ov-sync-{st.id}",
                                    class: if st.healthy {
                                        "font-medium text-success"
                                    } else {
                                        "font-medium text-destructive"
                                    },
                                    if st.healthy {
                                        if let Some(detail) = &st.detail {
                                            "{detail}"
                                        } else {
                                            "{st.label}: Synced ({st.active_users})"
                                        }
                                    } else {
                                        "{st.label}: Degraded"
                                    }
                                }
                            }
                            if let Some(ts) = latest_sync_at {
                                span { class: "text-muted-foreground", "·" }
                                Timestamp {
                                    value: ts,
                                    class: "text-muted-foreground".to_owned(),
                                }
                            }
                        }
                    }
                }

                for (key, val) in &node.metadata {
                    div { key: "meta-{key}", class: "space-y-1",
                        dt { class: "text-muted-foreground", "{key}" }
                        dd { class: "truncate font-mono text-foreground", title: "{val}", "{val}" }
                    }
                }
            }
        }
    }
}

const RELATED_DEVICES_PAGE_SIZE: usize = 5;

#[component]
fn NodeDevicesCard(node_id: String, node_enabled: bool) -> Element {
    let nav = use_navigator();
    let cache = use_context::<ConsoleCache>();
    let mut query = use_signal(String::new);
    let mut page = use_signal(|| 0usize);

    let all_devices = cache.data.devices().cloned();
    let mut related: Vec<(DeviceSummary, bool)> = all_devices
        .into_iter()
        .filter_map(|dev| {
            let pinned = dev.node_ids.iter().any(|id| id == &node_id);

            if pinned || dev.node_ids.is_empty() {
                Some((dev, pinned))
            } else {
                None
            }
        })
        .collect();

    related.sort_by(|(a, a_pinned), (b, b_pinned)| {
        b_pinned
            .cmp(a_pinned)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });

    let total_related = related.len();
    let pinned_count = related.iter().filter(|(_, pinned)| *pinned).count();
    let all_nodes_count = total_related.saturating_sub(pinned_count);

    let needle = query.read().trim().to_ascii_lowercase();
    let filtered: Vec<(DeviceSummary, bool)> = if needle.is_empty() {
        related
    } else {
        related
            .into_iter()
            .filter(|(dev, _)| {
                dev.name.to_ascii_lowercase().contains(&needle)
                    || dev.note.to_ascii_lowercase().contains(&needle)
                    || dev.client_format.to_ascii_lowercase().contains(&needle)
            })
            .collect()
    };

    let filtered_total = filtered.len();
    let total_pages = filtered_total.div_ceil(RELATED_DEVICES_PAGE_SIZE).max(1);
    let current_page = (*page.read()).min(total_pages.saturating_sub(1));
    let page_slice: Vec<(DeviceSummary, bool)> = filtered
        .into_iter()
        .skip(current_page * RELATED_DEVICES_PAGE_SIZE)
        .take(RELATED_DEVICES_PAGE_SIZE)
        .collect();

    let subtitle = if !node_enabled {
        "Node is currently excluded from newly rendered client subscriptions.".to_owned()
    } else if total_related == 0 {
        "No devices currently include this node.".to_owned()
    } else if pinned_count > 0 && all_nodes_count > 0 {
        format!("{pinned_count} pinned · {all_nodes_count} using all active nodes")
    } else if pinned_count > 0 {
        format!(
            "{pinned_count} {} pinned to this node",
            if pinned_count == 1 {
                "device"
            } else {
                "devices"
            }
        )
    } else {
        format!(
            "{all_nodes_count} {} using all active nodes",
            if all_nodes_count == 1 {
                "device"
            } else {
                "devices"
            }
        )
    };

    rsx! {
        section {
            aria_label: "Related devices",
            class: "glass-panel overflow-hidden rounded-2xl border border-border",
            div { class: "flex flex-wrap items-center justify-between gap-3 px-5 py-4 sm:px-6",
                div { class: "space-y-0.5",
                    h2 { class: "text-sm font-semibold tracking-tight text-foreground",
                        "Devices"
                    }
                    p { class: "text-xs text-muted-foreground tabular-nums", "{subtitle}" }
                }

                if total_related > RELATED_DEVICES_PAGE_SIZE {
                    InputGroup { class: "w-full sm:w-56".to_owned(),
                        InputGroupAddon { align: AddonAlign::Start,
                            Icon { name: IconName::Search, size: IconSize::Sm }
                        }
                        InputGroupInput {
                            value: "{query}",
                            aria_label: Some("Filter related devices".to_owned()),
                            placeholder: "Filter devices…".to_owned(),
                            oninput: move |evt: FormEvent| {
                                query.set(evt.value());
                                page.set(0);
                            },
                        }
                        if !needle.is_empty() {
                            InputGroupAddon { align: AddonAlign::End,
                                button {
                                    r#type: "button",
                                    aria_label: "Clear search",
                                    class: "inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded text-muted-foreground hover:text-foreground",
                                    onclick: move |_| {
                                        query.set(String::new());
                                        page.set(0);
                                    },
                                    Icon { name: IconName::Close, size: IconSize::Xs }
                                }
                            }
                        }
                    }
                }
            }

            if total_related == 0 {
                div { class: "border-t border-border px-5 py-4 text-xs text-muted-foreground sm:px-6",
                    "Devices that select this node or target all active nodes will appear here."
                }
            } else if filtered_total == 0 {
                div { class: "flex items-center justify-between gap-3 border-t border-border px-5 py-4 text-xs text-muted-foreground sm:px-6",
                    span { "No matching devices." }
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        onclick: move |_| {
                            query.set(String::new());
                            page.set(0);
                        },
                        "Clear search"
                    }
                }
            } else {
                DataTable {
                    flush: true,
                    footer: (filtered_total > RELATED_DEVICES_PAGE_SIZE).then(|| rsx! {
                        DataTablePagination {
                            total_items: filtered_total,
                            page: current_page,
                            page_size: RELATED_DEVICES_PAGE_SIZE,
                            onpagechange: move |next| page.set(next),
                        }
                    }),
                    Table { aria_label: Some("Devices using this node".to_owned()),
                        TableHeader {
                            TableRow {
                                TableHead { "Device" }
                                TableHead { "Client" }
                                TableHead { "Selection" }
                                TableHead { class: "text-right".to_owned(), "Last seen" }
                            }
                        }
                        TableBody {
                            for (dev, pinned) in page_slice {
                                {
                                    let dev_id = dev.id.clone();
                                    let preset_icon = match dev.preset {
                                        DevicePreset::Desktop => IconName::PresetDesktop,
                                        DevicePreset::Mobile => IconName::PresetMobile,
                                    };
                                    let dot_tone = if dev.enabled {
                                        StatusTone::Success
                                    } else {
                                        StatusTone::Neutral
                                    };

                                    rsx! {
                                        TableRow {
                                            key: "node-rel-dev-{dev.id}",
                                            muted: !dev.enabled,
                                            class: "cursor-pointer".to_owned(),
                                            onclick: move |_| {
                                                nav.push(Route::ConsoleDeviceDetail {
                                                    id: dev_id.clone(),
                                                });
                                            },
                                            TableCell { class: "min-w-44".to_owned(),
                                                div { class: "flex items-center gap-3",
                                                    StatusDot { tone: dot_tone }
                                                    Icon {
                                                        name: preset_icon,
                                                        size: IconSize::Sm,
                                                        class: "text-muted-foreground".to_owned(),
                                                    }
                                                    div { class: "min-w-0",
                                                        div { class: "truncate text-xs font-medium text-foreground",
                                                            "{dev.name}"
                                                        }
                                                        if !dev.note.is_empty() {
                                                            div { class: "truncate text-[11px] text-muted-foreground",
                                                                "{dev.note}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            TableCell { class: "whitespace-nowrap".to_owned(),
                                                Badge {
                                                    variant: BadgeVariant::Outline,
                                                    class: "font-mono".to_owned(),
                                                    "{dev.client_format}"
                                                }
                                            }
                                            TableCell { class: "whitespace-nowrap".to_owned(),
                                                if pinned {
                                                    Badge { variant: BadgeVariant::Secondary, "Pinned" }
                                                } else {
                                                    span { class: "text-xs text-muted-foreground", "All nodes" }
                                                }
                                            }
                                            TableCell { class: "whitespace-nowrap text-right text-xs tabular-nums".to_owned(),
                                                if let Some(ts) = &dev.last_seen_at {
                                                    Timestamp {
                                                        value: ts.clone(),
                                                        class: "text-muted-foreground".to_owned(),
                                                    }
                                                } else {
                                                    span { class: "text-muted-foreground", "Never fetched" }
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
