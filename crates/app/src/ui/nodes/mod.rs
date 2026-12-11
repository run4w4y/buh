mod page;
mod protocols;
mod row;
pub(crate) mod server;
mod table;

use dioxus::prelude::*;
use domain::{NodeConfig, NodeHealth, NodeView};
use ui_kit::{
    AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
    Button, ButtonSize, ButtonVariant, IconName, use_toaster,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::topbar::{TopbarAction, TopbarOverride, use_topbar};

use self::server::{
    create_manual_node, delete_manual_node, list_nodes_overview, refresh_nodes,
    reset_node_override, toggle_node, trigger_edge_reconcile,
};

pub use self::page::{NodeDetailPage, NodeNewPage};
pub use self::table::{NodesTable, NodesTableMode};

pub(crate) fn sorted_nodes(nodes: &[NodeView]) -> Vec<NodeView> {
    let mut sorted = nodes.to_vec();
    sorted.sort_by(|a, b| {
        a.config
            .label
            .to_ascii_lowercase()
            .cmp(&b.config.label.to_ascii_lowercase())
            .then_with(|| a.config.id.cmp(&b.config.id))
    });
    sorted
}

pub(super) fn duplicate_node_copy(source: &NodeConfig, existing: &[NodeView]) -> NodeConfig {
    let base_id = format!("{}-copy", source.id);
    let mut candidate_id = base_id.clone();
    let mut candidate_code = format!("{}-copy", source.code);
    let mut suffix = 2u32;

    while existing
        .iter()
        .any(|node| node.config.id.eq_ignore_ascii_case(&candidate_id))
    {
        candidate_id = format!("{base_id}-{suffix}");
        candidate_code = format!("{}-copy-{suffix}", source.code);
        suffix += 1;
    }

    let mut copy = source.clone();
    copy.id = candidate_id;
    copy.code = candidate_code;
    copy.label = format!("{} (copy)", source.label);
    copy
}

#[derive(Clone)]
enum NodeConfirm {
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
pub fn NodesPanel() -> Element {
    let nav = use_navigator();
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();
    let mut cache = use_context::<ConsoleCache>();
    let mut confirm = use_signal(|| Option::<NodeConfirm>::None);

    // Refresh live node telemetry in the background without flashing a table skeleton.
    use_effect(move || {
        spawn(async move {
            if let Ok(fresh) = list_nodes_overview().await {
                cache.set_nodes_overview(&fresh);
            }
        });
    });

    let mut refresh_action = use_action(move || async move {
        let csrf = session.csrf_token().cloned();

        match refresh_nodes(csrf).await {
            Ok(data) => {
                cache.set_nodes_overview(&data);
                let source_err = data
                    .sources
                    .iter()
                    .find_map(|s| s.last_error.as_ref().map(|e| format!("{}: {e}", s.label)));

                if let Some(err) = source_err {
                    toaster.error(format!("Discovery warning: {err}"));
                } else {
                    toaster.success("Node discovery refreshed.");
                }

                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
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

    let mut toggle_action = use_action(move |node_id: String, enabled: bool| async move {
        let csrf = session.csrf_token().cloned();

        match toggle_node(csrf, node_id, enabled).await {
            Ok(updated) => {
                cache.upsert_node(updated);
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut reset_override_action = use_action(move |node_id: String| async move {
        let csrf = session.csrf_token().cloned();

        match reset_node_override(csrf, node_id.clone()).await {
            Ok(restored) => {
                confirm.set(None);
                match restored {
                    Some(view) => cache.upsert_node(view),
                    None => cache.remove_node(&node_id),
                }
                toaster.success(format!("Reset overrides for `{node_id}`."));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut delete_action = use_action(move |node_id: String| async move {
        let csrf = session.csrf_token().cloned();

        match delete_manual_node(csrf, node_id.clone()).await {
            Ok(()) => {
                confirm.set(None);
                cache.remove_node(&node_id);
                toaster.success(format!("Deleted node `{node_id}`."));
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
                let created_label = created.config.label.clone();
                cache.upsert_node(created);
                toaster.success(format!("Duplicated node as `{created_label}`."));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let on_discover = use_callback(move |()| {
        refresh_action.call();
    });
    let on_reconcile = use_callback(move |()| {
        reconcile_action.call();
    });
    let on_add_node = use_callback(move |()| {
        nav.push(Route::ConsoleNodeNew {});
    });

    let nodes = cache.data.nodes().cloned();
    let has_sources = cache.data.has_node_sources().cloned();
    let can_manage_nodes = cache.data.can_manage_nodes().cloned();

    let mut actions = Vec::new();

    if has_sources {
        actions.push(TopbarAction {
            id: "discover-nodes",
            label: if refresh_action.pending() {
                "Discovering…".to_owned()
            } else {
                "Discover".to_owned()
            },
            icon: IconName::Refresh,
            variant: ButtonVariant::Outline,
            disabled: refresh_action.pending(),
            loading: refresh_action.pending(),
            compact_on_mobile: true,
            on_click: on_discover,
        });
    }

    actions.push(TopbarAction {
        id: "sync-edges",
        label: if reconcile_action.pending() {
            "Syncing…".to_owned()
        } else {
            "Sync edges".to_owned()
        },
        icon: IconName::Sync,
        variant: ButtonVariant::Outline,
        disabled: reconcile_action.pending(),
        loading: reconcile_action.pending(),
        compact_on_mobile: true,
        on_click: on_reconcile,
    });

    if can_manage_nodes {
        actions.push(TopbarAction {
            id: "add-node",
            label: "Add node".to_owned(),
            icon: IconName::Plus,
            variant: ButtonVariant::Default,
            disabled: false,
            loading: false,
            compact_on_mobile: false,
            on_click: on_add_node,
        });
    }

    use_topbar(TopbarOverride {
        actions,
        ..TopbarOverride::new(Route::ConsoleNodes {})
    });

    rsx! {
        div { class: "space-y-5",
            NodesTable {
                nodes,
                sync_url: true,
                mode: NodesTableMode::Manage {
                    can_manage_nodes,
                    on_add_node: EventHandler::new(move |()| {
                        nav.push(Route::ConsoleNodeNew {});
                    }),
                    on_toggle: EventHandler::new(move |(id, enabled)| toggle_action.call(id, enabled)),
                    on_edit: EventHandler::new(move |node: NodeView| {
                        nav.push(Route::ConsoleNodeDetail { id: node.config.id });
                    }),
                    on_reset_override: EventHandler::new(move |node: NodeView| {
                        confirm.set(Some(NodeConfirm::ResetOverride {
                            id: node.config.id,
                            label: node.config.label,
                            missing: node.health == NodeHealth::Missing,
                        }));
                    }),
                    on_duplicate: EventHandler::new(move |node| duplicate_action.call(node)),
                    on_delete: EventHandler::new(move |node: NodeView| {
                        confirm.set(Some(NodeConfirm::Delete {
                            id: node.config.id,
                            label: node.config.label,
                        }));
                    }),
                },
            }

            match confirm.read().clone() {
                Some(NodeConfirm::Delete { id, label }) => rsx! {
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
                Some(NodeConfirm::ResetOverride { id, label, missing }) => rsx! {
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
}

#[cfg(test)]
mod test {
    use domain::NodeOrigin;

    use super::*;

    fn mk_node(id: &str, code: &str, label: &str) -> NodeView {
        NodeView::builder()
            .config(
                NodeConfig::builder()
                    .id(id)
                    .code(code)
                    .label(label)
                    .address("198.51.100.10")
                    .build(),
            )
            .origin(NodeOrigin::Manual)
            .health(NodeHealth::Manual)
            .build()
    }

    #[test]
    fn duplicate_node_copy_generates_unique_id_and_code() {
        let src = mk_node("eu-fra-1", "de", "Frankfurt");
        let existing = vec![
            src.clone(),
            mk_node("eu-fra-1-copy", "de-copy", "Frankfurt (copy)"),
        ];

        let copy = duplicate_node_copy(&src.config, &existing);

        assert_eq!(copy.id, "eu-fra-1-copy-2");
        assert_eq!(copy.code, "de-copy-2");
        assert_eq!(copy.label, "Frankfurt (copy)");
    }
}
