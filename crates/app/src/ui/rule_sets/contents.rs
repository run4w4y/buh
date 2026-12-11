use dioxus::prelude::*;
use domain::{CompiledRuleSetFormat, RuleSetSource};
use strum::VariantArray;
use ui_kit::browser::download_text;
use ui_kit::{
    Alert, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, CodeEditor,
    EditorLanguage, EmptyState, Icon, IconName, IconSize, Spinner, SpinnerSize, StatusDot,
    StatusTone, Timestamp, use_clipboard, use_toaster,
};

use crate::ui::Route;
use crate::ui::query::QueryParams;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::topbar::{TopbarAction, TopbarCrumb, TopbarOverride, TopbarStatus, use_topbar};

use super::server::{CompiledRuleSetData, get_compiled_rule_set, sync_rule_set};

fn editor_language_for_format(format: CompiledRuleSetFormat) -> EditorLanguage {
    match format {
        CompiledRuleSetFormat::Buh => EditorLanguage::Dsl,
        CompiledRuleSetFormat::Mihomo => EditorLanguage::Plain,
        CompiledRuleSetFormat::SingBox => EditorLanguage::Json,
    }
}

#[component]
pub fn RuleSetContentsPage(slug: String) -> Element {
    let key = format!("rule-set-contents-{slug}");
    let content = rsx! {
        RuleSetContentsView { key: "{key}", slug }
    };

    rsx! { {content} }
}

#[component]
fn RuleSetContentsView(slug: String) -> Element {
    let session = use_context::<Store<SessionState>>();
    let mut cache = use_context::<ConsoleCache>();
    let mut clipboard = use_clipboard();
    let mut toaster = use_toaster();
    let nav = use_navigator();

    let initial_query = use_hook(QueryParams::current);
    let mut format = use_signal(|| {
        initial_query
            .get("format")
            .and_then(|raw| raw.parse::<CompiledRuleSetFormat>().ok())
            .unwrap_or(CompiledRuleSetFormat::Buh)
    });
    let mut reload_rev = use_signal(|| 0u64);
    let mut search_seq = use_signal(|| 0u64);
    let mut loaded = use_signal(|| Option::<CompiledRuleSetData>::None);
    let mut load_error = use_signal(|| Option::<String>::None);

    let view = cache
        .data
        .rule_sets()
        .read()
        .iter()
        .find(|rs| rs.spec.slug == slug)
        .cloned();

    use_effect(move || {
        let fmt = *format.read();

        QueryParams::update_current(|params| {
            params.set_non_default("format", fmt.as_ref(), CompiledRuleSetFormat::Buh.as_ref());
        });
    });

    let slug_for_load = slug.clone();
    let mut load_action = use_action(move |fmt: CompiledRuleSetFormat| {
        let slug = slug_for_load.clone();
        async move {
            load_error.set(None);

            match get_compiled_rule_set(slug, fmt).await {
                Ok(data) => {
                    loaded.set(Some(data));
                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    load_error.set(Some(err.to_string()));
                    Err(err)
                }
            }
        }
    });

    let active_format = *format.read();
    let active_rev = *reload_rev.read();

    use_effect(use_reactive!(|(active_format, active_rev)| {
        let _ = active_rev;
        load_action.call(active_format);
    }));

    let mut sync_action = use_action(move |target: String| async move {
        let csrf = session.csrf_token().cloned();

        match sync_rule_set(csrf, target.clone()).await {
            Ok(updated) => {
                let count = updated.status.compacted_count;
                let last_error = updated.status.last_error.clone();
                cache.upsert_rule_set(updated);
                let next = reload_rev.peek().wrapping_add(1);
                reload_rev.set(next);

                if let Some(err) = last_error {
                    toaster.error(format!("Sync failed for `@{target}`: {err}"));
                } else {
                    toaster.success(format!("Synced `@{target}` ({count} canonical matchers)."));
                }

                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let slug_for_sync = slug.clone();
    let on_sync = use_callback(move |()| {
        sync_action.call(slug_for_sync.clone());
    });

    let on_find = use_callback(move |()| {
        let next = search_seq.peek().wrapping_add(1);
        search_seq.set(next);
    });

    let on_copy = use_callback(move |()| {
        if let Some(data) = loaded.read().as_ref()
            && !data.content.is_empty()
        {
            clipboard.copy(data.content.clone());
            toaster.info(format!(
                "Copied {} ({} matchers) to clipboard.",
                data.filename, data.compacted_count
            ));
        }
    });

    let on_download = use_callback(move |()| {
        if let Some(data) = loaded.read().as_ref()
            && !data.content.is_empty()
        {
            download_text(&data.filename, &data.content_type, &data.content);
        }
    });

    let is_synced_source = view
        .as_ref()
        .is_some_and(|v| matches!(v.spec.source, RuleSetSource::Synced { .. }));
    let syncing = sync_action.pending();
    let loading = load_action.pending();
    let current_data = loaded.read().clone();
    let has_content = current_data.as_ref().is_some_and(|d| !d.content.is_empty());

    let display_name = view
        .as_ref()
        .map_or_else(|| format!("@{slug}"), |v| v.spec.name.clone());

    let crumb_status = current_data.as_ref().and_then(|d| {
        if d.stale {
            Some(TopbarStatus {
                label: "Stale cache".to_owned(),
                tone: StatusTone::Warning,
            })
        } else {
            None
        }
    });

    let mut actions = vec![
        TopbarAction {
            id: "find-contents",
            label: "Find".to_owned(),
            icon: IconName::Search,
            variant: ButtonVariant::Outline,
            disabled: !has_content,
            loading: false,
            compact_on_mobile: true,
            on_click: on_find,
        },
        TopbarAction {
            id: "copy-contents",
            label: if clipboard.copied() {
                "Copied".to_owned()
            } else {
                "Copy all".to_owned()
            },
            icon: if clipboard.copied() {
                IconName::Check
            } else {
                IconName::Copy
            },
            variant: ButtonVariant::Outline,
            disabled: !has_content,
            loading: false,
            compact_on_mobile: true,
            on_click: on_copy,
        },
        TopbarAction {
            id: "download-contents",
            label: "Download".to_owned(),
            icon: IconName::Download,
            variant: ButtonVariant::Outline,
            disabled: !has_content,
            loading: false,
            compact_on_mobile: true,
            on_click: on_download,
        },
    ];

    if is_synced_source {
        actions.push(TopbarAction {
            id: "sync-contents",
            label: if syncing {
                "Syncing…".to_owned()
            } else {
                "Sync now".to_owned()
            },
            icon: IconName::Refresh,
            variant: ButtonVariant::Default,
            disabled: syncing,
            loading: syncing,
            compact_on_mobile: false,
            on_click: on_sync,
        });
    }

    use_topbar(TopbarOverride {
        extra_crumbs: vec![
            TopbarCrumb::link(
                display_name,
                Route::ConsoleRuleSetDetail { slug: slug.clone() },
            ),
            TopbarCrumb::label("Contents"),
        ],
        crumb_status,
        actions,
        ..TopbarOverride::new(Route::ConsoleRuleSetContents { slug: slug.clone() })
    });

    if view.is_none() {
        return rsx! {
            div { class: "mx-auto flex w-full max-w-2xl flex-1 items-center justify-center py-12",
                EmptyState {
                    icon: IconName::EmptyNotFound,
                    title: format!("Rule set `@{slug}` not found"),
                    description: Some(
                        "It may have been deleted or renamed. Return to the rule sets index."
                            .to_owned(),
                    ),
                    action: Some(rsx! {
                        Button {
                            size: ButtonSize::Sm,
                            onclick: move |_| {
                                nav.push(Route::ConsoleRuleSets {});
                            },
                            Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                            "Back to rule sets"
                        }
                    }),
                }
            }
        };
    }

    let detail_slug = slug.clone();

    rsx! {
        div { class: "flex min-h-[calc(100vh-3.5rem)] flex-1 flex-col xl:h-[calc(100vh-3.5rem)]",
            // Compact IDE toolbar: format switcher + snapshot telemetry
            div { class: "flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border bg-secondary/15 px-4 py-2 text-xs",
                div { class: "flex flex-wrap items-center gap-1.5",
                    Link {
                        to: Route::ConsoleRuleSetDetail { slug: detail_slug },
                        class: "ui-transition mr-1 inline-flex items-center gap-1 rounded-md border border-border bg-background/60 px-2 py-1 text-[11px] font-medium text-muted-foreground hover:border-border-strong hover:text-foreground",
                        Icon { name: IconName::ArrowLeft, size: IconSize::Xs }
                        "Settings"
                    }

                    for fmt_opt in CompiledRuleSetFormat::VARIANTS.iter().copied() {
                        {
                            let is_active = active_format == fmt_opt;
                            rsx! {
                                button {
                                    key: "{fmt_opt.as_ref()}",
                                    r#type: "button",
                                    aria_pressed: is_active,
                                    class: if is_active {
                                        "ui-transition inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-primary/40 bg-primary/12 px-2.5 py-1 text-[11px] font-medium text-primary"
                                    } else {
                                        "ui-transition inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-border bg-background/60 px-2.5 py-1 text-[11px] text-muted-foreground hover:text-foreground"
                                    },
                                    onclick: move |_| format.set(fmt_opt),
                                    "{fmt_opt.label()}"
                                }
                            }
                        }
                    }
                }

                div { class: "flex flex-wrap items-center gap-2.5 text-[11px] text-muted-foreground tabular-nums",
                    if loading {
                        Spinner { size: SpinnerSize::Sm }
                    }
                    if let Some(data) = &current_data {
                        span { class: "font-mono text-foreground",
                            "{data.compacted_count} canonical"
                        }
                        if data.raw_count > data.compacted_count {
                            span { "from {data.raw_count} raw" }
                        }
                        if let Some(sha) = &data.content_sha256 {
                            Badge { variant: BadgeVariant::Outline,
                                span { class: "font-mono", "{&sha[..sha.len().min(10)]}" }
                            }
                        }
                        if let Some(ts) = data.last_synced_at.clone() {
                            span { class: "hidden sm:inline-flex items-center gap-1",
                                StatusDot {
                                    tone: if data.stale {
                                        StatusTone::Warning
                                    } else {
                                        StatusTone::Success
                                    },
                                }
                                Timestamp { value: ts }
                            }
                        }
                    }
                    span { class: "hidden font-mono text-[10.5px] opacity-75 md:inline",
                        "Ctrl/⌘+F to search"
                    }
                }
            }

            if let Some(err) = load_error.read().clone() {
                div { class: "shrink-0 border-b border-border px-4 py-2",
                    Alert { variant: AlertVariant::Destructive, "{err}" }
                }
            }

            if let Some(data) = current_data {
                if !data.synced && !data.stale && is_synced_source {
                    div { class: "flex flex-1 items-center justify-center p-8",
                        EmptyState {
                            icon: IconName::EmptyRuleSets,
                            title: "Feed not synced yet".to_owned(),
                            description: Some(
                                "Fetch and compact the upstream feed to inspect its full contents."
                                    .to_owned(),
                            ),
                            action: Some(rsx! {
                                Button {
                                    size: ButtonSize::Sm,
                                    disabled: syncing,
                                    onclick: move |_| on_sync.call(()),
                                    Icon { name: IconName::Refresh, size: IconSize::Sm }
                                    "Sync now"
                                }
                            }),
                        }
                    }
                } else if data.content.is_empty() {
                    div { class: "flex flex-1 items-center justify-center p-8",
                        EmptyState {
                            icon: IconName::EmptyRuleSets,
                            title: "No canonical matchers".to_owned(),
                            description: Some(
                                "This rule set currently compiles to zero matchers.".to_owned(),
                            ),
                        }
                    }
                } else {
                    CodeEditor {
                        key: "rs-contents-{slug}-{active_format.as_ref()}",
                        language: editor_language_for_format(active_format),
                        value: data.content,
                        read_only: true,
                        search_seq: *search_seq.read(),
                        height_class: "min-h-0 flex-1".to_owned(),
                        aria_label: format!("Compiled contents of @{slug}"),
                        borderless: true,
                    }
                }
            } else {
                div { class: "flex flex-1 items-center justify-center py-16",
                    Spinner { size: SpinnerSize::Md }
                }
            }
        }
    }
}
