use dioxus::prelude::*;
use domain::validate::{bundle_items_rule, not_whitespace_only, slug_chars};
use domain::{BundleItem, PolicyNode, RuleBundle, RuleEngine, RuleSetSource};
use forms_ui::{
    Form, FormConfig, FormField, FormInput, FormLabel, FormMessage, FormNormalize, FormRootError,
    field, path, use_form_unsaved_changes_when, use_form_with_validator,
};
use garde::Validate;
use rules_opt::CanonicalId;
use ui_kit::{
    Alert, AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, AlertVariant, Button, ButtonSize, ButtonVariant, EmptyState, Icon, IconName,
    IconSize, StatusTone, use_toaster,
};

use crate::ui::Route;
use crate::ui::query::QueryParams;
use crate::ui::rules::{EditorMode, RuleStudio};
use crate::ui::state::{
    ConsoleCache, ConsoleDataStoreExt, ImportedDslPayload, SessionState, SessionStateStoreExt,
};
use crate::ui::topbar::{
    TopbarAction, TopbarCrumb, TopbarMenuItem, TopbarOverride, TopbarStatus, use_topbar,
};

use super::import_dialog::ImportRulesSheet;
use super::server::{delete_bundle, save_bundle};
use super::settings_sheet::BundleSettingsSheet;
use super::{duplicate_bundle_copy, sorted_bundles};

#[derive(Debug, Clone, PartialEq, Store, Validate)]
struct BundleFormValues {
    #[garde(length(min = 1, max = 48), custom(slug_chars))]
    slug: String,
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    name: String,
    #[garde(skip)]
    description: String,
    #[garde(custom(bundle_items_rule))]
    items: Vec<BundleItem>,
}

impl FormNormalize for BundleFormValues {
    fn normalize(&mut self) {
        self.slug = self.slug.trim().to_owned();
        self.name = self.name.trim().to_owned();
        self.description = self.description.trim().to_owned();
    }
}

impl BundleFormValues {
    fn from_bundle(editing: Option<&RuleBundle>) -> Self {
        Self {
            slug: editing.map_or_else(String::new, |b| b.slug.clone()),
            name: editing.map_or_else(String::new, |b| b.name.clone()),
            description: editing.map_or_else(String::new, |b| b.description.clone()),
            items: editing.map_or_else(Vec::new, |b| b.items.clone()),
        }
    }

    fn into_bundle(self) -> RuleBundle {
        RuleBundle::builder()
            .slug(self.slug)
            .name(self.name)
            .description(self.description)
            .items(self.items)
            .build()
    }
}

#[component]
pub fn BundleNewPage() -> Element {
    rsx! {
        BundleStudio { target_slug: None }
    }
}

#[component]
pub fn BundleDetailPage(slug: String) -> Element {
    let key = format!("bundle-studio-{slug}");
    let content = rsx! {
        BundleStudio { key: "{key}", target_slug: Some(slug) }
    };

    rsx! { {content} }
}

#[component]
fn BundleStudio(target_slug: Option<String>) -> Element {
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();
    let mut cache = use_context::<ConsoleCache>();
    let nav = use_navigator();

    let is_new = target_slug.is_none();
    let bundles = sorted_bundles(&cache.data.bundles().read());
    let editing = target_slug
        .as_deref()
        .and_then(|slug| bundles.iter().find(|b| b.slug == slug).cloned());

    let initial_query = use_hook(QueryParams::current);
    let form = use_form_with_validator(
        || BundleFormValues::from_bundle(editing.as_ref()),
        FormConfig::default(),
        move |values, errors| {
            if is_new && values.slug.eq_ignore_ascii_case("new") {
                errors.insert(
                    path!(BundleFormValues, slug),
                    "Slug `new` is reserved; choose a different slug.",
                );
            }
        },
    );
    let mut import_open = use_signal(|| false);
    let mut settings_open = use_signal(|| false);
    let mut import_notice = use_signal(|| Option::<String>::None);
    let mut import_rev = use_signal(|| 0_u64);
    let mut confirm_delete = use_signal(|| false);

    let dirty_guard =
        use_form_unsaved_changes_when(form, is_new || editing.is_some(), "this rule bundle");
    let mut studio_layout = use_signal(|| {
        initial_query
            .get("layout")
            .and_then(|raw| raw.parse::<EditorMode>().ok())
            .unwrap_or(EditorMode::Split)
    });
    let mut studio_filter = use_signal(|| initial_query.get_string("q"));
    let initial_reveal_item = initial_query.get_usize("item");

    use_effect(move || {
        let layout = studio_layout.read().as_ref().to_owned();
        let q = studio_filter.read().trim().to_owned();

        QueryParams::update_current(|params| {
            params.set_non_default("layout", &layout, "split");
            params.set("q", q);
            params.set("client", "");
        });
    });

    let apply_import = use_callback(move |payload: ImportedDslPayload| {
        let parsed = match dsl_lower::parse_bundle_items(&payload.dsl) {
            Ok(items) => items,
            Err(errs) => {
                let summary = errs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                form.set_root_error(Some(format!("Imported DSL failed to parse: {summary}")));
                return;
            }
        };

        let mut current_items = form.values().items().cloned();
        let mut added = 0usize;

        for item in parsed {
            if !current_items.contains(&item) {
                current_items.push(item);
                added += 1;
            }
        }

        let items_field = field!(form, items);
        items_field.clear_parse_error();
        items_field.set(current_items);
        let next_rev = import_rev.peek().wrapping_add(1);
        import_rev.set(next_rev);
        form.set_root_error(None);

        let mut note = format!(
            "Imported {added} rule(s) ({} raw -> {} compacted)",
            payload.raw_count, payload.compacted_count
        );

        if !payload.diagnostics.is_empty() {
            note.push_str(&format!(" ({} diagnostic(s))", payload.diagnostics.len()));
        }

        import_notice.set(Some(note));
    });

    // Consume any pending import passed from View 1A ("Import" -> /console/bundles/new)
    use_effect(move || {
        if is_new && let Some(payload) = cache.take_pending_bundle_import() {
            apply_import.call(payload);
        }
    });

    let dirty_guard_for_save = dirty_guard.clone();
    let mut save_action = use_action(move |bundle: RuleBundle| {
        let dirty_guard = dirty_guard_for_save.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match save_bundle(csrf, bundle).await {
                Ok(saved) => {
                    let saved_slug = saved.slug.clone();
                    form.reset_to(BundleFormValues::from_bundle(Some(&saved)));
                    dirty_guard.mark_clean();
                    import_notice.set(None);
                    cache.upsert_bundle(saved);
                    toaster.success(format!("Saved bundle `{saved_slug}`."));

                    if is_new {
                        nav.replace(Route::ConsoleBundleDetail { slug: saved_slug });
                    }

                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    let root_msg = form.apply_server_fn_error_mapped(&err, |key| match key {
                        "rules_dsl" => path!(BundleFormValues, items),
                        other => other,
                    });

                    if let Some(msg) = root_msg {
                        toaster.error(msg);
                    } else if !is_new
                        && matches!(
                            form.first_error_path().as_deref(),
                            Some("slug" | "name" | "description")
                        )
                    {
                        settings_open.set(true);
                    }

                    Err(err)
                }
            }
        }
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

    let dirty_guard_for_delete = dirty_guard.clone();
    let mut delete_action = use_action(move |slug: String| {
        let dirty_guard = dirty_guard_for_delete.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match delete_bundle(csrf, slug.clone()).await {
                Ok(()) => {
                    dirty_guard.mark_clean();
                    cache.remove_bundle(&slug);
                    toaster.success(format!("Deleted bundle `{slug}`."));
                    nav.push(Route::ConsoleBundles {});
                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    toaster.error(err.to_string());
                    Err(err)
                }
            }
        }
    });

    // Missing bundle fallback (e.g. stale URL)
    if let Some(missing_slug) = target_slug.as_deref()
        && editing.is_none()
    {
        use_topbar(TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label(missing_slug)],
            ..TopbarOverride::new(Route::ConsoleBundleDetail {
                slug: missing_slug.to_owned(),
            })
        });

        return rsx! {
            div { class: "mx-auto flex w-full max-w-2xl flex-1 items-center justify-center p-8",
                EmptyState {
                    icon: IconName::EmptyNotFound,
                    title: format!("Bundle `{missing_slug}` not found"),
                    description: Some(
                        "It may have been deleted or renamed. Return to the pipeline index to select a bundle."
                            .to_owned(),
                    ),
                    action: Some(rsx! {
                        Button {
                            size: ButtonSize::Sm,
                            onclick: move |_| {
                                nav.push(Route::ConsoleBundles {});
                            },
                            Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                            "Back to rule bundles"
                        }
                    }),
                }
            }
        };
    }

    let on_open_import = use_callback(move |()| import_open.set(true));
    let on_open_settings = use_callback(move |()| settings_open.set(true));
    let on_save = use_callback(move |()| match form.validate() {
        Ok(values) => {
            import_notice.set(None);
            save_action.call(values.into_bundle());
        }
        Err(errs) => {
            if !is_new
                && matches!(
                    errs.first_field_path(),
                    Some("slug" | "name" | "description")
                )
            {
                settings_open.set(true);
            }
        }
    });

    let editing_for_discard = editing.clone();
    let on_discard = use_callback(move |()| {
        form.reset_to(BundleFormValues::from_bundle(editing_for_discard.as_ref()));
        import_notice.set(None);
        toaster.success("Discarded unsaved bundle changes.");
    });

    let editing_for_dup = editing.clone();
    let bundles_for_dup = bundles.clone();
    let on_duplicate = use_callback(move |()| {
        if let Some(source) = &editing_for_dup {
            let copy = duplicate_bundle_copy(source, &bundles_for_dup);
            duplicate_action.call(copy);
        }
    });

    let on_request_delete = use_callback(move |()| confirm_delete.set(true));
    let on_settings_delete = use_callback(move |()| {
        settings_open.set(false);
        confirm_delete.set(true);
    });

    let is_dirty = form.is_dirty();
    let saving = save_action.pending();
    let form_name = form.values().name().cloned();

    let crumb_label = if form_name.trim().is_empty() {
        if is_new {
            "New bundle".to_owned()
        } else {
            target_slug.clone().unwrap_or_else(|| "Bundle".to_owned())
        }
    } else {
        form_name.clone()
    };

    let mut overflow_actions = vec![TopbarMenuItem {
        id: "import-rules",
        label: "Import".to_owned(),
        icon: IconName::Import,
        destructive: false,
        disabled: false,
        on_click: on_open_import,
    }];
    if !is_new {
        overflow_actions.push(TopbarMenuItem {
            id: "discard-bundle",
            label: "Discard changes".to_owned(),
            icon: IconName::RotateCcw,
            destructive: false,
            disabled: !is_dirty,
            on_click: on_discard,
        });
        overflow_actions.push(TopbarMenuItem {
            id: "duplicate-bundle",
            label: "Duplicate bundle".to_owned(),
            icon: IconName::Copy,
            destructive: false,
            disabled: duplicate_action.pending(),
            on_click: on_duplicate,
        });
        overflow_actions.push(TopbarMenuItem {
            id: "delete-bundle",
            label: "Delete bundle".to_owned(),
            icon: IconName::Trash,
            destructive: true,
            disabled: delete_action.pending(),
            on_click: on_request_delete,
        });
    }

    let current_route = match &target_slug {
        Some(slug) => Route::ConsoleBundleDetail { slug: slug.clone() },
        None => Route::ConsoleBundleNew {},
    };

    use_topbar(TopbarOverride {
        extra_crumbs: vec![TopbarCrumb::label(crumb_label)],
        crumb_status: is_dirty.then(|| TopbarStatus {
            label: "Unsaved".to_owned(),
            tone: StatusTone::Warning,
        }),
        actions: vec![
            TopbarAction {
                id: "bundle-settings",
                label: "Settings".to_owned(),
                icon: IconName::Sliders,
                variant: ButtonVariant::Outline,
                disabled: false,
                loading: false,
                compact_on_mobile: true,
                on_click: on_open_settings,
            },
            TopbarAction {
                id: "save-bundle",
                label: if saving {
                    "Saving…".to_owned()
                } else {
                    "Save bundle".to_owned()
                },
                icon: IconName::Save,
                variant: ButtonVariant::Default,
                disabled: saving || (!is_new && !is_dirty),
                loading: saving,
                compact_on_mobile: false,
                on_click: on_save,
            },
        ],
        overflow_actions,
        ..TopbarOverride::new(current_route)
    });

    let available_rule_sets = cache.rule_set_slugs();
    let available_bundles: Vec<String> = bundles
        .iter()
        .filter(|b| target_slug.as_deref() != Some(b.slug.as_str()))
        .map(|b| b.slug.clone())
        .collect();
    let initial_items = form.values().items().cloned();
    let sync_rev = form
        .controller()
        .revision()
        .wrapping_add(*import_rev.read());

    let compatibility_targets = cache
        .data
        .client_formats()
        .read()
        .iter()
        .filter(|f| f.capabilities.rules.engine != RuleEngine::None)
        .map(|f| (f.display_name.clone(), f.capabilities.rules.clone()))
        .collect();

    let items_error = form.visible_error(path!(BundleFormValues, items));
    let bundle_graph = cache.policy_graph();
    let bundle_backlinks = target_slug
        .as_deref()
        .map(|slug| bundle_graph.backlinks(&PolicyNode::Bundle(slug.to_owned())))
        .unwrap_or_default();
    let degraded_rule_sets: Vec<(String, String, bool)> = target_slug
        .as_deref()
        .map(|slug| {
            let transitive =
                bundle_graph.transitive_rule_sets(&PolicyNode::Bundle(slug.to_owned()));
            cache
                .data
                .rule_sets()
                .read()
                .iter()
                .filter(|rs| {
                    matches!(rs.spec.source, RuleSetSource::Synced { .. })
                        && transitive.iter().any(|s| s == &rs.spec.slug)
                        && (!rs.status.synced || rs.status.last_error.is_some())
                })
                .map(|rs| (rs.spec.slug.clone(), rs.spec.name.clone(), rs.status.stale))
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        Form {
            form,
            submitting: saving,
            class: "flex min-h-[calc(100vh-3.5rem)] flex-1 flex-col xl:h-[calc(100vh-3.5rem)]",
            onsubmit: move |values: BundleFormValues| {
                import_notice.set(None);
                save_action.call(values.into_bundle());
            },

            // Vertical identity fields only while creating a new bundle
            if is_new {
                div { class: "shrink-0 border-b border-border bg-secondary/20 px-4 py-3 sm:px-5",
                    div { class: "max-w-md space-y-2.5",
                        FormField { field: field!(form, slug), required: true,
                            FormLabel { "Slug" }
                            FormInput {
                                placeholder: "ai-dev",
                                class: "h-8 font-mono text-xs",
                            }
                            FormMessage {}
                        }
                        FormField { field: field!(form, name), required: true,
                            FormLabel { "Display name" }
                            FormInput {
                                placeholder: "AI & Dev Tools",
                                class: "h-8 text-xs",
                            }
                            FormMessage {}
                        }
                    }
                }
            }

            // Inline error or import notice banner
            if form.root_error().is_some() {
                div { class: "shrink-0 border-b border-border px-4 py-2",
                    FormRootError {}
                }
            } else if let Some(err) = items_error {
                div { class: "shrink-0 border-b border-border px-4 py-2",
                    Alert { variant: AlertVariant::Destructive, "{err}" }
                }
            } else if let Some(notice) = import_notice.read().as_ref() {
                div { class: "shrink-0 border-b border-border px-4 py-2",
                    Alert { variant: AlertVariant::Success, "{notice}" }
                }
            }

            if !degraded_rule_sets.is_empty() {
                div { class: "shrink-0 border-b border-border px-4 py-2",
                    Alert { variant: AlertVariant::Default,
                        div { class: "flex flex-wrap items-center gap-1.5 text-xs",
                            span { "Referenced synced rule set(s) degraded or pending sync:" }
                            for (rs_slug, rs_name, is_stale) in &degraded_rule_sets {
                                Link {
                                    key: "deg-rs-{rs_slug}",
                                    to: Route::ConsoleRuleSetDetail { slug: rs_slug.clone() },
                                    class: "ui-transition inline-flex items-center gap-1 rounded border border-border bg-secondary/60 px-1.5 py-0.5 font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                    "{rs_name}"
                                    span { class: "font-mono text-[10.5px] text-muted-foreground",
                                        if *is_stale { "(stale)" } else { "(unsynced)" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            RuleStudio {
                initial_items,
                sync_revision: sync_rev,
                document_id: (!is_new)
                    .then(|| CanonicalId(format!("bundle:{}", form.values().slug().read()))),
                available_rule_sets,
                available_bundles,
                compatibility_targets,
                initial_layout: Some(*studio_layout.peek()),
                on_layout_change: Some(EventHandler::new(move |next| studio_layout.set(next))),
                initial_filter: studio_filter.peek().clone(),
                on_filter_change: Some(EventHandler::new(move |next| studio_filter.set(next))),
                initial_reveal_item,
                aria_label: "Bundle routing rules".to_owned(),
                onchange: move |res: Result<Vec<BundleItem>, String>| {
                    let items_field = field!(form, items);

                    match res {
                        Ok(items) => {
                            items_field.clear_parse_error();
                            items_field.set(items);
                        }
                        Err(err) => {
                            items_field.set_parse_error(Some(err));
                        }
                    }
                },
            }
        }

        // Bundle settings sheet
        if *settings_open.read() {
            BundleSettingsSheet {
                is_new,
                slug: field!(form, slug),
                name: field!(form, name),
                description: field!(form, description),
                backlinks: bundle_backlinks.clone(),
                on_delete: (!is_new).then_some(on_settings_delete),
                on_close: move |()| settings_open.set(false),
            }
        }

        // Import rules sheet
        if *import_open.read() {
            ImportRulesSheet {
                onclose: move |()| import_open.set(false),
                onimport: move |payload| {
                    apply_import.call(payload);
                    import_open.set(false);
                },
            }
        }

        // Delete confirmation dialog
        if *confirm_delete.read()
            && let Some(slug) = target_slug.clone()
        {
            {
                let display_name = if form_name.trim().is_empty() {
                    slug.clone()
                } else {
                    form_name.clone()
                };

                rsx! {
                    AlertDialog {
                        oncancel: move |()| confirm_delete.set(false),
                        AlertDialogHeader {
                            AlertDialogTitle { "Delete bundle?" }
                            AlertDialogDescription {
                                "Delete rule bundle `"
                                span { class: "font-medium text-foreground", "{display_name}" }
                                "` (`{slug}`)? Devices referencing this bundle will lose its routing rules on next sync."
                            }
                        }
                        AlertDialogFooter {
                            Button {
                                variant: ButtonVariant::Outline,
                                size: ButtonSize::Sm,
                                onclick: move |_| confirm_delete.set(false),
                                "Cancel"
                            }
                            Button {
                                variant: ButtonVariant::Destructive,
                                size: ButtonSize::Sm,
                                disabled: delete_action.pending(),
                                onclick: move |_| {
                                    confirm_delete.set(false);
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
}
