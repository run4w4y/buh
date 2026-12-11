use dioxus::prelude::*;
use domain::{RouteAction, RuleBundle};
use ui_kit::{
    AddonAlign, AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconName, IconSize,
    InputGroup, InputGroupAddon, InputGroupInput, StatusTone, use_toaster,
};

use crate::ui::Route;
use crate::ui::query::QueryParams;
use crate::ui::state::{
    ConsoleCache, ConsoleDataStoreExt, ImportedDslPayload, SessionState, SessionStateStoreExt,
    action_icon, action_tone,
};
use crate::ui::topbar::{TopbarAction, TopbarOverride, TopbarSearch, use_topbar};

use super::import_dialog::ImportRulesSheet;
use super::matcher_eval::evaluate_pipeline;
use super::server::{delete_bundle, save_bundle};
use super::sorted_bundles;
use super::table::BundlesTable;

fn action_pill_class(action: RouteAction) -> &'static str {
    match action {
        RouteAction::Proxy => "border-primary/30 bg-primary/12 text-primary",
        RouteAction::Direct => "border-success/30 bg-success/12 text-success",
        RouteAction::Reject => "border-destructive/30 bg-destructive/12 text-destructive",
    }
}

#[component]
pub fn BundlesIndex() -> Element {
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();
    let mut cache = use_context::<ConsoleCache>();
    let nav = use_navigator();

    let initial_query = use_hook(QueryParams::current);
    let mut probe_query = use_signal(|| initial_query.get_string("probe"));
    let mut import_open = use_signal(|| false);
    let mut confirm_delete = use_signal(|| Option::<(String, String)>::None);

    use_effect(move || {
        let val = probe_query.read().trim().to_owned();
        QueryParams::update_current(|params| params.set("probe", val));
    });

    let mut duplicate_action = use_action(move |copy: RuleBundle| async move {
        let csrf = session.csrf_token().cloned();

        match save_bundle(csrf, copy).await {
            Ok(saved) => {
                let saved_slug = saved.slug.clone();
                cache.upsert_bundle(saved);
                toaster.success(format!("Duplicated bundle as `{saved_slug}`."));
                nav.push(Route::ConsoleBundleDetail { slug: saved_slug });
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

        match delete_bundle(csrf, slug.clone()).await {
            Ok(()) => {
                cache.remove_bundle(&slug);
                toaster.success(format!("Deleted bundle `{slug}`."));
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let bundles = sorted_bundles(&cache.data.bundles().read());
    let probe_val = probe_query.read().clone();
    let trace = evaluate_pipeline(&bundles, &probe_val);
    let matched_slug = trace
        .as_ref()
        .and_then(|t| t.hit.as_ref().map(|h| h.bundle_slug.clone()));

    let search_badge = trace.as_ref().map(|t| match &t.hit {
        Some(hit) => (
            format!("@{} → {}", hit.bundle_slug, hit.action.label()),
            action_tone(hit.action),
        ),
        None => ("No match".to_owned(), StatusTone::Neutral),
    });

    let on_probe_change = use_callback(move |next: String| probe_query.set(next));
    let on_open_import = use_callback(move |()| import_open.set(true));
    let on_new_bundle = use_callback(move |()| {
        nav.push(Route::ConsoleBundleNew {});
    });

    use_topbar(TopbarOverride {
        search: Some(TopbarSearch {
            value: probe_val.clone(),
            placeholder: "Test host, IP, or port…".to_owned(),
            aria_label: "Test host or domain against routing pipeline".to_owned(),
            badge: search_badge,
            on_change: on_probe_change,
        }),
        actions: vec![
            TopbarAction {
                id: "import-bundle",
                label: "Import".to_owned(),
                icon: IconName::Import,
                variant: ButtonVariant::Outline,
                disabled: false,
                loading: false,
                compact_on_mobile: true,
                on_click: on_open_import,
            },
            TopbarAction {
                id: "new-bundle",
                label: "New bundle".to_owned(),
                icon: IconName::Plus,
                variant: ButtonVariant::Default,
                disabled: false,
                loading: false,
                compact_on_mobile: false,
                on_click: on_new_bundle,
            },
        ],
        ..TopbarOverride::new(Route::ConsoleBundles {})
    });

    rsx! {
        div { class: "space-y-4",
            // Mobile host tester (shown below md where topbar search collapses)
            div { class: "md:hidden",
                InputGroup {
                    InputGroupAddon { align: AddonAlign::Start,
                        Icon { name: IconName::Radar, size: IconSize::Sm }
                    }
                    InputGroupInput {
                        value: probe_val.clone(),
                        placeholder: "Test host, IP, or port (e.g. api.openai.com)…".to_owned(),
                        aria_label: Some("Test host or domain against routing pipeline".to_owned()),
                        oninput: move |evt: FormEvent| probe_query.set(evt.value()),
                    }
                    if !probe_val.is_empty() {
                        InputGroupAddon { align: AddonAlign::End,
                            button {
                                r#type: "button",
                                aria_label: "Clear host test",
                                class: "ui-transition cursor-pointer text-muted-foreground hover:text-foreground",
                                onclick: move |_| probe_query.set(String::new()),
                                Icon { name: IconName::Close, size: IconSize::Xs }
                            }
                        }
                    }
                }
            }

            // Live match trace banner when testing a host / IP / port
            if let Some(ref trace) = trace {
                {
                    let border_cls = match &trace.hit {
                        Some(_) => "border-primary/35 bg-primary/8",
                        None => "border-border bg-secondary/45",
                    };

                    rsx! {
                        div {
                            role: "status",
                            class: "glass-panel flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-2.5 text-xs {border_cls}",
                            div { class: "flex min-w-0 flex-wrap items-center gap-2",
                                Icon {
                                    name: IconName::Radar,
                                    size: IconSize::Sm,
                                    class: "text-muted-foreground".to_owned(),
                                }
                                if let Some(hit) = &trace.hit {
                                    span { class: "text-muted-foreground", "Match for" }
                                    span { class: "font-mono font-medium text-foreground", "{trace.query}" }
                                    span { class: "text-muted-foreground", "·" }
                                    span { class: "text-foreground",
                                        "Bundle "
                                        strong { class: "font-mono", "@{hit.bundle_slug}" }
                                        " ({hit.bundle_name}) · Rule "
                                        strong { class: "font-mono tabular-nums", "#{hit.rule_position:02}" }
                                    }
                                    code { class: "hidden max-w-xs truncate rounded bg-secondary/80 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground lg:inline",
                                        "{hit.rule_preview}"
                                    }
                                } else {
                                    span { class: "text-muted-foreground", "No rule matched" }
                                    span { class: "font-mono font-medium text-foreground", "{trace.query}" }
                                    span { class: "text-muted-foreground", "· defaults to direct" }
                                }
                                if trace.skipped_rule_sets > 0 {
                                    span { class: "text-muted-foreground",
                                        "({trace.skipped_rule_sets} external rule-set(s) not evaluated locally)"
                                    }
                                }
                            }

                            div { class: "flex shrink-0 items-center gap-2",
                                if let Some(hit) = &trace.hit {
                                    {
                                        let target_slug = hit.bundle_slug.clone();
                                        let pill = action_pill_class(hit.action);

                                        rsx! {
                                            span { class: "inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-[11.5px] font-medium {pill}",
                                                Icon { name: action_icon(hit.action), size: IconSize::Xs }
                                                "{hit.action.label()}"
                                            }
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                size: ButtonSize::Sm,
                                                class: "h-7 px-2.5 text-xs".to_owned(),
                                                onclick: move |_| {
                                                    nav.push(Route::ConsoleBundleDetail {
                                                        slug: target_slug.clone(),
                                                    });
                                                },
                                                "Open studio"
                                                Icon { name: IconName::ArrowRight, size: IconSize::Xs }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if bundles.is_empty() {
                EmptyState {
                    icon: IconName::EmptyBundles,
                    title: "No rule bundles yet".to_owned(),
                    description: Some(
                        "Create your first bundle to compose reusable routing rules and external rule-sets."
                            .to_owned(),
                    ),
                    action: Some(rsx! {
                        div { class: "flex flex-wrap items-center justify-center gap-2",
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| import_open.set(true),
                                Icon { name: IconName::Import, size: IconSize::Sm }
                                "Import rules"
                            }
                            Button {
                                size: ButtonSize::Sm,
                                onclick: move |_| {
                                    nav.push(Route::ConsoleBundleNew {});
                                },
                                Icon { name: IconName::Plus, size: IconSize::Sm }
                                "New bundle"
                            }
                        }
                    }),
                }
            } else {
                BundlesTable {
                    bundles,
                    matched_slug,
                    duplicate_pending: duplicate_action.pending(),
                    on_open: EventHandler::new(move |slug| {
                        nav.push(Route::ConsoleBundleDetail { slug });
                    }),
                    on_duplicate: EventHandler::new(move |copy| {
                        duplicate_action.call(copy);
                    }),
                    on_delete: EventHandler::new(move |target| {
                        confirm_delete.set(Some(target));
                    }),
                }
            }

            if *import_open.read() {
                ImportRulesSheet {
                    onclose: move |()| import_open.set(false),
                    onimport: move |payload: ImportedDslPayload| {
                        import_open.set(false);
                        cache.set_pending_bundle_import(payload);
                        nav.push(Route::ConsoleBundleNew {});
                    },
                }
            }

            if let Some((slug, name)) = confirm_delete.read().clone() {
                AlertDialog {
                    oncancel: move |()| confirm_delete.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle { "Delete bundle?" }
                        AlertDialogDescription {
                            "Delete rule bundle `"
                            span { class: "font-medium text-foreground", "{name}" }
                            "` (`{slug}`)? Devices referencing this bundle will lose its routing rules on next sync."
                        }
                    }
                    AlertDialogFooter {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| confirm_delete.set(None),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Destructive,
                            size: ButtonSize::Sm,
                            disabled: delete_action.pending(),
                            onclick: move |_| {
                                confirm_delete.set(None);
                                delete_action.call(slug.clone());
                            },
                            "Delete bundle"
                        }
                    }
                }
            }
        }
    }
}
