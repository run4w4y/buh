use dioxus::prelude::*;
use domain::validate::{http_scheme, slug_chars};
use domain::{
    Backlinks, DEFAULT_REFRESH_INTERVAL_SECS, FeedFormat, GeoTag, GeoTagKind, PolicyNode,
    RuleSetItem, RuleSetSource, RuleSetSpec, RuleSetView,
};
use dsl_fmt::format_rule_set_items;
use dsl_lower::parse_rule_set_items;
use forms_ui::{
    Form, FormDescription, FormEnumSelect, FormField, FormInput, FormLabel, FormMessage,
    FormNormalize, FormNumberInput, FormRootError, FormSelect, field, path, use_form,
    use_form_unsaved_changes_when,
};
use garde::Validate;
use strum::{AsRefStr, EnumMessage, EnumString, VariantArray};
use ui_kit::{
    Alert, AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogTitle, AlertVariant, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    CodeEditor, EditorAnalysis, EditorDocKind, EditorIdeConfig, EditorLanguage, EmptyState,
    FieldDescription, FieldLabel, Icon, IconName, IconSize, SelectContent, SelectGroup,
    SelectOption, SelectTrigger, SelectValue, StatusDot, StatusTone, Timestamp, use_clipboard,
    use_toaster,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::topbar::{
    TopbarAction, TopbarCrumb, TopbarMenuItem, TopbarOverride, TopbarStatus, use_topbar,
};

use super::server::{delete_rule_set, save_rule_set, sync_rule_set};

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumString, EnumMessage, VariantArray, AsRefStr)]
#[strum(serialize_all = "kebab-case")]
enum RuleSetOrigin {
    #[strum(message = "Authored (.buh matchers)")]
    Authored,
    #[strum(message = "Synced HTTPS feed")]
    Synced,
}

fn valid_dsl_when_authored(origin: RuleSetOrigin) -> impl FnOnce(&str, &()) -> garde::Result {
    move |raw, _| {
        if origin != RuleSetOrigin::Authored || raw.trim().is_empty() {
            return Ok(());
        }

        if let Err(errors) = parse_rule_set_items(raw) {
            let msg = errors
                .into_iter()
                .map(|err| err.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(garde::Error::new(msg));
        }

        Ok(())
    }
}

fn valid_url_when_synced(origin: RuleSetOrigin) -> impl FnOnce(&str, &()) -> garde::Result {
    move |raw, _| {
        if origin != RuleSetOrigin::Synced {
            return Ok(());
        }

        let trimmed = raw.trim();

        if trimmed.is_empty() {
            return Err(garde::Error::new("Required for synced rule sets"));
        }

        garde::rules::url::apply(&trimmed, ())
            .map_err(|_| garde::Error::new("Enter a valid HTTPS or HTTP URL"))?;
        http_scheme(trimmed, &())?;

        Ok(())
    }
}

fn positive_when_synced(origin: RuleSetOrigin) -> impl FnOnce(&u64, &()) -> garde::Result {
    move |secs, _| {
        if origin == RuleSetOrigin::Synced && *secs == 0 {
            return Err(garde::Error::new("Must be at least 1 second"));
        }

        Ok(())
    }
}

fn required_when_geo_enabled<'a>(
    geo_kind: &'a str,
    origin: RuleSetOrigin,
) -> impl FnOnce(&str, &()) -> garde::Result + 'a {
    move |tag, _| {
        if origin == RuleSetOrigin::Synced && geo_kind != "none" && tag.trim().is_empty() {
            return Err(garde::Error::new("Required when a geo alias is selected"));
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
struct RuleSetFormValues {
    #[garde(length(min = 1, max = 48), custom(slug_chars))]
    slug: String,
    #[garde(skip)]
    name: String,
    #[garde(skip)]
    description: String,
    #[garde(skip)]
    origin: RuleSetOrigin,
    #[garde(custom(valid_dsl_when_authored(self.origin)))]
    dsl_text: String,
    #[garde(custom(valid_url_when_synced(self.origin)))]
    feed_url: String,
    #[garde(skip)]
    feed_format: FeedFormat,
    #[garde(custom(positive_when_synced(self.origin)))]
    refresh_interval_secs: u64,
    #[garde(skip)]
    geo_kind: String,
    #[garde(custom(required_when_geo_enabled(&self.geo_kind, self.origin)))]
    geo_tag: String,
}

impl FormNormalize for RuleSetFormValues {
    fn normalize(&mut self) {
        self.slug = self.slug.trim().to_owned();
        self.name = self.name.trim().to_owned();
        self.description = self.description.trim().to_owned();
        self.feed_url = self.feed_url.trim().to_owned();
        self.geo_tag = self.geo_tag.trim().to_owned();
    }
}

impl RuleSetFormValues {
    fn from_view(editing: Option<&RuleSetView>) -> Self {
        let slug = editing.map_or_else(String::new, |v| v.spec.slug.clone());
        let name = editing.map_or_else(String::new, |v| v.spec.name.clone());
        let description = editing.map_or_else(String::new, |v| v.spec.description.clone());

        let origin = editing.map_or(RuleSetOrigin::Authored, |v| match v.spec.source {
            RuleSetSource::Authored { .. } => RuleSetOrigin::Authored,
            RuleSetSource::Synced { .. } => RuleSetOrigin::Synced,
        });

        let dsl_text = editing
            .and_then(|v| match &v.spec.source {
                RuleSetSource::Authored { items } => Some(format_rule_set_items(items)),
                RuleSetSource::Synced { .. } => None,
            })
            .unwrap_or_default();

        let feed_url = editing
            .and_then(|v| match &v.spec.source {
                RuleSetSource::Synced { url, .. } => Some(url.clone()),
                RuleSetSource::Authored { .. } => None,
            })
            .unwrap_or_default();

        let feed_format = editing
            .and_then(|v| match &v.spec.source {
                RuleSetSource::Synced { format, .. } => Some(*format),
                RuleSetSource::Authored { .. } => None,
            })
            .unwrap_or(FeedFormat::Auto);

        let refresh_interval_secs = editing
            .and_then(|v| match &v.spec.source {
                RuleSetSource::Synced {
                    refresh_interval_secs,
                    ..
                } => Some(*refresh_interval_secs),
                RuleSetSource::Authored { .. } => None,
            })
            .unwrap_or(DEFAULT_REFRESH_INTERVAL_SECS);

        let (geo_kind, geo_tag) = editing
            .and_then(|v| match &v.spec.source {
                RuleSetSource::Synced {
                    geo_alias: Some(tag),
                    ..
                } => Some((tag.kind.as_ref().to_owned(), tag.tag.clone())),
                _ => None,
            })
            .unwrap_or_else(|| ("none".to_owned(), String::new()));

        Self {
            slug,
            name,
            description,
            origin,
            dsl_text,
            feed_url,
            feed_format,
            refresh_interval_secs,
            geo_kind,
            geo_tag,
        }
    }

    fn into_spec(self) -> RuleSetSpec {
        let display_name = if self.name.is_empty() {
            self.slug.clone()
        } else {
            self.name
        };

        let source = match self.origin {
            RuleSetOrigin::Authored => {
                let items: Vec<RuleSetItem> = if self.dsl_text.trim().is_empty() {
                    Vec::new()
                } else {
                    parse_rule_set_items(&self.dsl_text).unwrap_or_default()
                };

                RuleSetSource::Authored { items }
            }
            RuleSetOrigin::Synced => {
                let geo_alias = match self.geo_kind.as_str() {
                    "geosite" if !self.geo_tag.is_empty() => Some(GeoTag {
                        kind: GeoTagKind::Geosite,
                        tag: self.geo_tag,
                    }),
                    "geoip" if !self.geo_tag.is_empty() => Some(GeoTag {
                        kind: GeoTagKind::Geoip,
                        tag: self.geo_tag,
                    }),
                    _ => None,
                };

                RuleSetSource::Synced {
                    url: self.feed_url,
                    format: self.feed_format,
                    refresh_interval_secs: self.refresh_interval_secs,
                    geo_alias,
                }
            }
        };

        RuleSetSpec {
            slug: self.slug,
            name: display_name,
            description: self.description,
            source,
        }
    }
}

#[component]
pub fn RuleSetNewPage() -> Element {
    rsx! {
        RuleSetWorkspace { target_slug: None }
    }
}

#[component]
pub fn RuleSetDetailPage(slug: String) -> Element {
    let key = format!("rule-set-{slug}");
    let content = rsx! {
        RuleSetWorkspace { key: "{key}", target_slug: Some(slug) }
    };

    rsx! { {content} }
}

#[component]
fn RuleSetWorkspace(target_slug: Option<String>) -> Element {
    let session = use_context::<Store<SessionState>>();
    let mut cache = use_context::<ConsoleCache>();
    let mut toaster = use_toaster();
    let mut slug_clipboard = use_clipboard();
    let nav = use_navigator();

    let is_new = target_slug.is_none();
    let editing = target_slug.as_deref().and_then(|slug| {
        cache
            .data
            .rule_sets()
            .read()
            .iter()
            .find(|rs| rs.spec.slug == slug)
            .cloned()
    });

    let form = use_form(|| RuleSetFormValues::from_view(editing.as_ref()));
    let mut confirm_delete = use_signal(|| false);

    let is_dirty = (is_new || editing.is_some()) && form.is_dirty();
    let dirty_guard =
        use_form_unsaved_changes_when(form, is_new || editing.is_some(), "this rule set");

    let dirty_guard_for_save = dirty_guard.clone();
    let mut save_action = use_action(move |spec: RuleSetSpec| {
        let dirty_guard = dirty_guard_for_save.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match save_rule_set(csrf, spec).await {
                Ok(saved) => {
                    let saved_slug = saved.spec.slug.clone();
                    form.reset_to(RuleSetFormValues::from_view(Some(&saved)));
                    dirty_guard.mark_clean();
                    cache.upsert_rule_set(saved);
                    cache.invalidate_rule_sets();
                    toaster.success(format!("Saved rule set `@{saved_slug}`."));

                    if is_new {
                        nav.replace(Route::ConsoleRuleSetDetail { slug: saved_slug });
                    }

                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    let root_msg = form.apply_server_fn_error_mapped(&err, |key| match key {
                        "source.url" => path!(RuleSetFormValues, feed_url),
                        "source.refresh_interval_secs" => {
                            path!(RuleSetFormValues, refresh_interval_secs)
                        }
                        "source.geo_alias.tag" => path!(RuleSetFormValues, geo_tag),
                        "source.items" | "rules_dsl" => path!(RuleSetFormValues, dsl_text),
                        other => other,
                    });

                    if let Some(msg) = root_msg {
                        toaster.error(msg);
                    }

                    Err(err)
                }
            }
        }
    });

    let mut sync_action = use_action(move |slug: String| async move {
        let csrf = session.csrf_token().cloned();

        match sync_rule_set(csrf, slug.clone()).await {
            Ok(updated) => {
                let count = updated.status.compacted_count;
                let last_error = updated.status.last_error.clone();
                cache.upsert_rule_set(updated);
                cache.invalidate_rule_sets();

                if let Some(err) = last_error {
                    toaster.error(format!("Sync failed for `@{slug}`: {err}"));
                } else {
                    toaster.success(format!("Synced `@{slug}` ({count} canonical matchers)."));
                }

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

            match delete_rule_set(csrf, slug.clone()).await {
                Ok(()) => {
                    dirty_guard.mark_clean();
                    cache.remove_rule_set(&slug);
                    cache.invalidate_rule_sets();
                    toaster.success(format!("Deleted rule set `@{slug}`."));
                    nav.push(Route::ConsoleRuleSets {});
                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    toaster.error(err.to_string());
                    Err(err)
                }
            }
        }
    });

    let on_save = use_callback(move |()| {
        if let Ok(values) = form.validate() {
            save_action.call(values.into_spec());
        }
    });

    let slug_for_discard = target_slug.clone();
    let on_discard = use_callback(move |()| {
        let latest = slug_for_discard.as_deref().and_then(|slug| {
            cache
                .data
                .rule_sets()
                .read()
                .iter()
                .find(|rs| rs.spec.slug == slug)
                .cloned()
        });
        form.reset_to(RuleSetFormValues::from_view(latest.as_ref()));
        toaster.success("Discarded unsaved rule set changes.");
    });

    let slug_for_sync = target_slug.clone();
    let on_sync = use_callback(move |()| {
        if let Some(slug) = &slug_for_sync {
            sync_action.call(slug.clone());
        }
    });

    let slug_for_contents = target_slug.clone();
    let on_inspect_contents = use_callback(move |()| {
        if let Some(slug) = &slug_for_contents {
            nav.push(Route::ConsoleRuleSetContents { slug: slug.clone() });
        }
    });

    let slug_for_copy = target_slug.clone();
    let on_copy_ref = use_callback(move |()| {
        if let Some(slug) = &slug_for_copy {
            slug_clipboard.copy(format!("@{slug}"));
            toaster.info(format!("Copied `@{slug}` to clipboard."));
        }
    });

    let on_request_delete = use_callback(move |()| confirm_delete.set(true));

    let saving = save_action.pending();
    let syncing = sync_action.pending();
    let form_name = form.values().name().cloned();
    let current_origin = form.values().origin().cloned();
    let is_missing = target_slug.is_some() && editing.is_none();

    let current_route = match &target_slug {
        Some(slug) => Route::ConsoleRuleSetDetail { slug: slug.clone() },
        None => Route::ConsoleRuleSetNew {},
    };

    let topbar_override = if let Some(missing_slug) = target_slug.as_deref().filter(|_| is_missing)
    {
        TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label(format!("@{missing_slug}"))],
            ..TopbarOverride::new(current_route)
        }
    } else {
        let crumb_label = if form_name.trim().is_empty() {
            if is_new {
                "New rule set".to_owned()
            } else {
                target_slug
                    .as_deref()
                    .map_or_else(|| "Rule set".to_owned(), |s| format!("@{s}"))
            }
        } else {
            form_name.clone()
        };

        let mut topbar_actions = Vec::new();
        let mut overflow_actions = Vec::new();

        if let Some(view) = &editing {
            topbar_actions.push(TopbarAction {
                id: "inspect-rule-set-contents",
                label: "Inspect contents".to_owned(),
                icon: IconName::FileCode,
                variant: ButtonVariant::Outline,
                disabled: false,
                loading: false,
                compact_on_mobile: true,
                on_click: on_inspect_contents,
            });

            if matches!(view.spec.source, RuleSetSource::Synced { .. }) {
                topbar_actions.push(TopbarAction {
                    id: "sync-rule-set",
                    label: if syncing {
                        "Syncing…".to_owned()
                    } else {
                        "Sync now".to_owned()
                    },
                    icon: IconName::Refresh,
                    variant: ButtonVariant::Outline,
                    disabled: syncing,
                    loading: syncing,
                    compact_on_mobile: true,
                    on_click: on_sync,
                });
            }

            overflow_actions.push(TopbarMenuItem {
                id: "discard-rule-set",
                label: "Discard changes".to_owned(),
                icon: IconName::RotateCcw,
                destructive: false,
                disabled: !is_dirty,
                on_click: on_discard,
            });
            overflow_actions.push(TopbarMenuItem {
                id: "copy-rule-set-ref",
                label: "Copy @slug".to_owned(),
                icon: IconName::Copy,
                destructive: false,
                disabled: false,
                on_click: on_copy_ref,
            });
            overflow_actions.push(TopbarMenuItem {
                id: "delete-rule-set",
                label: "Delete rule set".to_owned(),
                icon: IconName::Trash,
                destructive: true,
                disabled: delete_action.pending(),
                on_click: on_request_delete,
            });
        }

        topbar_actions.push(TopbarAction {
            id: "save-rule-set",
            label: if saving {
                "Saving…".to_owned()
            } else if is_new {
                "Create rule set".to_owned()
            } else {
                "Save rule set".to_owned()
            },
            icon: IconName::Save,
            variant: ButtonVariant::Default,
            disabled: saving,
            loading: saving,
            compact_on_mobile: false,
            on_click: on_save,
        });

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

    if let Some(missing_slug) = target_slug.as_deref()
        && is_missing
    {
        return rsx! {
            div { class: "mx-auto flex w-full max-w-2xl flex-1 items-center justify-center py-12",
                EmptyState {
                    icon: IconName::EmptyNotFound,
                    title: format!("Rule set `@{missing_slug}` not found"),
                    description: Some(
                        "It may have been deleted or renamed. Return to the rule sets index to select one."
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

    let backlinks: Backlinks = target_slug
        .as_deref()
        .map(|slug| {
            cache
                .policy_graph()
                .backlinks(&PolicyNode::RuleSet(slug.to_owned()))
        })
        .unwrap_or_default();

    let current_geo_kind = form.values().geo_kind().cloned();
    let current_geo_kind_label = match current_geo_kind.as_str() {
        "geosite" => "geosite:<tag>",
        "geoip" => "geoip:<tag>",
        _ => "None",
    };

    let form_card = rsx! {
        Form {
            form,
            submitting: saving,
            class: "glass-panel space-y-5 rounded-2xl border border-border p-5",
            onsubmit: move |values: RuleSetFormValues| {
                save_action.call(values.into_spec());
            },

            div { class: "flex items-center justify-between gap-2 border-b border-border pb-3",
                div {
                    h2 { class: "text-sm font-semibold tracking-tight text-foreground",
                        if is_new { "Rule set configuration" } else { "Settings & source" }
                    }
                    p { class: "text-xs text-muted-foreground",
                        "Reusable headless matcher list referenced in bundles via @slug."
                    }
                }
            }

            FormRootError {}

            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                FormField {
                    field: field!(form, slug),
                    required: is_new,
                    disabled: !is_new,
                    FormLabel { "Slug" }
                    FormInput {
                        placeholder: "ads-block",
                        class: "font-mono",
                    }
                    FormDescription {
                        "Referenced in bundles as "
                        code { class: "font-mono text-foreground",
                            {
                                let current = form.values().slug().cloned();
                                if current.trim().is_empty() {
                                    "@<slug>".to_owned()
                                } else {
                                    format!("@{}", current.trim())
                                }
                            }
                        }
                        "."
                    }
                    FormMessage {}
                }

                FormField { field: field!(form, name),
                    FormLabel { "Display name" }
                    FormInput { placeholder: "Ad & tracker domains" }
                    FormMessage {}
                }
            }

            FormField { field: field!(form, description),
                FormLabel { "Description" }
                FormInput { placeholder: "Optional human-readable note" }
                FormMessage {}
            }

            FormField { field: field!(form, origin),
                FormLabel { "Origin" }
                FormEnumSelect::<RuleSetOrigin> { aria_label: "Origin" }
                FormMessage {}
            }

            match current_origin {
                RuleSetOrigin::Authored => rsx! {
                    FormField { field: field!(form, dsl_text),
                        RuleSetCodeEditor {
                            slug: target_slug.clone().unwrap_or_else(|| form.values().slug().cloned()),
                            value: form.values().dsl_text().cloned(),
                            oninput: move |next: String| field!(form, dsl_text).set(next),
                        }
                        FormMessage {}
                    }
                },
                RuleSetOrigin::Synced => rsx! {
                    FormField { field: field!(form, feed_url), required: true,
                        FormLabel { "HTTPS feed URL" }
                        FormInput {
                            placeholder: "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/category-ads-all.yaml",
                        }
                        FormMessage {}
                    }

                    div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                        FormField { field: field!(form, feed_format),
                            FormLabel { "Feed format" }
                            FormEnumSelect::<FeedFormat> { aria_label: "Feed format" }
                            FormMessage {}
                        }

                        FormField { field: field!(form, refresh_interval_secs), required: true,
                            FormLabel { "Refresh interval (sec)" }
                            FormNumberInput::<u64> {
                                placeholder: "86400",
                                min: "1",
                                invalid_message: "Must be a positive number of seconds",
                            }
                            FormMessage {}
                        }
                    }

                    div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                        FormField { field: field!(form, geo_kind),
                            FormLabel { "Geo alias (optional)" }
                            FormSelect {
                                SelectTrigger {
                                    aria_label: Some("Geo alias".to_owned()),
                                    SelectValue { label: Some(current_geo_kind_label.to_owned()) }
                                }
                                SelectContent {
                                    SelectGroup {
                                        SelectOption { value: "none".to_owned(), "None" }
                                        SelectOption { value: "geosite".to_owned(), "geosite:<tag>" }
                                        SelectOption { value: "geoip".to_owned(), "geoip:<tag>" }
                                    }
                                }
                            }
                            FormMessage {}
                        }

                        if current_geo_kind != "none" {
                            FormField { field: field!(form, geo_tag), required: true,
                                FormLabel { "Geo tag" }
                                FormInput { placeholder: "category-ads-all" }
                                FormMessage {}
                            }
                        }
                    }
                },
            }
        }
    };

    rsx! {
        div { class: "mx-auto max-w-4xl space-y-6",
            if let Some(view) = &editing {
                {
                    let slug = view.spec.slug.clone();
                    let is_synced = matches!(view.spec.source, RuleSetSource::Synced { .. });
                    let (status_tone, status_label) = if view.status.stale {
                        (StatusTone::Warning, "Stale (cached)")
                    } else if view.status.last_error.is_some() {
                        (StatusTone::Destructive, "Sync error")
                    } else if view.status.synced {
                        (StatusTone::Success, "Ready")
                    } else {
                        (StatusTone::Warning, "Pending sync")
                    };

                    rsx! {
                        section {
                            aria_label: "Rule set overview",
                            class: "glass-panel space-y-4 rounded-2xl border border-border p-5",
                            div { class: "flex flex-wrap items-start justify-between gap-3",
                                div { class: "min-w-0 space-y-1.5",
                                    div { class: "flex flex-wrap items-center gap-2",
                                        h1 { class: "truncate text-lg font-semibold tracking-tight text-foreground",
                                            "{view.spec.name}"
                                        }
                                        button {
                                            r#type: "button",
                                            title: "Copy reference",
                                            class: "ui-transition inline-flex cursor-pointer items-center gap-1 rounded-md border border-border bg-secondary/60 px-2 py-0.5 font-mono text-xs text-muted-foreground hover:border-border-strong hover:text-foreground",
                                            onclick: move |_| on_copy_ref.call(()),
                                            "@{slug}"
                                            Icon {
                                                name: if slug_clipboard.copied() { IconName::Check } else { IconName::Copy },
                                                size: IconSize::Xs,
                                            }
                                        }
                                        Badge {
                                            variant: if is_synced { BadgeVariant::Secondary } else { BadgeVariant::Outline },
                                            if is_synced { "Synced feed" } else { "Authored" }
                                        }
                                    }
                                    if !view.spec.description.is_empty() {
                                        p { class: "text-xs text-muted-foreground", "{view.spec.description}" }
                                    }
                                }

                                div { class: "flex flex-wrap items-center gap-2 text-xs",
                                    div { class: "inline-flex items-center gap-1.5 rounded-lg border border-border bg-secondary/40 px-2.5 py-1",
                                        StatusDot { tone: status_tone }
                                        span { class: "font-medium text-foreground", "{status_label}" }
                                        if let Some(ts) = view.status.last_synced_at.clone() {
                                            span { class: "text-muted-foreground", "·" }
                                            Timestamp {
                                                value: ts,
                                                class: "text-muted-foreground tabular-nums".to_owned(),
                                            }
                                        }
                                    }
                                }
                            }

                            if is_synced && (view.status.next_sync_at.is_some() || view.status.consecutive_failures > 0) {
                                div { class: "flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground tabular-nums",
                                    if let Some(next_ts) = view.status.next_sync_at.clone() {
                                        span { class: "inline-flex items-center gap-1.5",
                                            if view.status.consecutive_failures > 0 {
                                                "Next retry:"
                                            } else {
                                                "Next sync:"
                                            }
                                            Timestamp {
                                                value: next_ts,
                                                class: "font-medium text-foreground".to_owned(),
                                            }
                                        }
                                    }
                                    if view.status.consecutive_failures > 0 {
                                        span { class: "text-warning",
                                            "{view.status.consecutive_failures} consecutive failure(s)"
                                        }
                                    }
                                }
                            }

                            if let Some(err) = &view.status.last_error {
                                Alert {
                                    variant: if view.status.stale {
                                        AlertVariant::Default
                                    } else {
                                        AlertVariant::Destructive
                                    },
                                    div { class: "flex flex-wrap items-center justify-between gap-3",
                                        div { class: "space-y-0.5",
                                            div { "{err}" }
                                            if view.status.stale {
                                                div { class: "text-[11px] text-muted-foreground",
                                                    "Serving last cached snapshot ({view.status.compacted_count} matchers) while retrying with backoff."
                                                }
                                            } else {
                                                div { class: "text-[11px] opacity-85",
                                                    "No cached snapshot yet — clients receive 503 until upstream recovers."
                                                }
                                            }
                                        }
                                        if is_synced {
                                            Button {
                                                variant: ButtonVariant::Outline,
                                                size: ButtonSize::Sm,
                                                disabled: syncing,
                                                onclick: move |_| on_sync.call(()),
                                                Icon { name: IconName::Refresh, size: IconSize::Sm }
                                                "Retry sync"
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "grid grid-cols-2 gap-3 border-t border-border pt-4 sm:grid-cols-4",
                                div { class: "rounded-xl border border-border bg-secondary/25 px-3 py-2.5",
                                    div { class: "text-[11px] text-muted-foreground", "Canonical matchers" }
                                    div { class: "mt-0.5 font-mono text-base font-semibold text-foreground tabular-nums",
                                        "{view.status.compacted_count}"
                                    }
                                    if view.status.raw_count > view.status.compacted_count {
                                        div { class: "text-[11px] text-muted-foreground tabular-nums",
                                            "from {view.status.raw_count} raw"
                                        }
                                    }
                                }
                                div { class: "rounded-xl border border-border bg-secondary/25 px-3 py-2.5",
                                    div { class: "text-[11px] text-muted-foreground", "Domains" }
                                    div { class: "mt-0.5 font-mono text-base font-semibold text-foreground tabular-nums",
                                        "{view.status.domain_count}"
                                    }
                                }
                                div { class: "rounded-xl border border-border bg-secondary/25 px-3 py-2.5",
                                    div { class: "text-[11px] text-muted-foreground", "IP CIDRs" }
                                    div { class: "mt-0.5 font-mono text-base font-semibold text-foreground tabular-nums",
                                        "{view.status.ip_cidr_count}"
                                    }
                                }
                                div { class: "rounded-xl border border-border bg-secondary/25 px-3 py-2.5",
                                    div { class: "text-[11px] text-muted-foreground", "Other matchers" }
                                    div { class: "mt-0.5 font-mono text-base font-semibold text-foreground tabular-nums",
                                        "{view.status.other_count}"
                                    }
                                }
                            }

                            if !backlinks.is_empty() {
                                RuleSetBacklinksStrip { backlinks }
                            }
                        }
                    }
                }
            }

            {form_card}
        }

        if *confirm_delete.read()
            && let Some(slug) = target_slug.clone()
        {
            AlertDialog {
                oncancel: move |_| confirm_delete.set(false),
                AlertDialogHeader {
                    AlertDialogTitle { "Delete rule set `@{slug}`?" }
                    AlertDialogDescription {
                        "Bundles referencing `@{slug}` will emit a warning until updated."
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
                        "Delete rule set"
                    }
                }
            }
        }
    }
}

#[component]
fn RuleSetBacklinksStrip(backlinks: Backlinks) -> Element {
    let cache = use_context::<ConsoleCache>();
    let rule_sets = cache.data.rule_sets().cloned();
    let bundles = cache.data.bundles().cloned();
    let devices = cache.data.devices().cloned();

    let node_label = |node: &PolicyNode| -> String {
        match node {
            PolicyNode::RuleSet(slug) => rule_sets
                .iter()
                .find(|rs| rs.spec.slug == *slug)
                .map_or_else(|| format!("@{slug}"), |rs| rs.spec.name.clone()),
            PolicyNode::Bundle(slug) => bundles
                .iter()
                .find(|b| b.slug == *slug)
                .map_or_else(|| format!("@{slug}"), |b| b.name.clone()),
            PolicyNode::Device(id) => devices
                .iter()
                .find(|d| d.id == *id)
                .map_or_else(|| id.clone(), |d| d.name.clone()),
        }
    };

    let via_summary = |via: &[PolicyNode]| -> String {
        via.iter()
            .map(|n| format!("@{}", n.id()))
            .collect::<Vec<_>>()
            .join(" → ")
    };

    rsx! {
        div { class: "space-y-2.5 border-t border-border pt-3 text-xs",
            if !backlinks.direct.is_empty() {
                div { class: "space-y-1.5",
                    span { class: "text-muted-foreground", "Referenced by:" }
                    div { class: "flex flex-wrap items-center gap-1.5",
                        for dep in &backlinks.direct {
                            {
                                let label = node_label(&dep.node);
                                let first_site = dep.sites.first();
                                let extra_sites = dep.sites.len().saturating_sub(1);
                                let site_badge = first_site.map(|site| {
                                    let prefix = site
                                        .rule_number
                                        .map(|n| format!("#{n} · "))
                                        .unwrap_or_default();
                                    if extra_sites > 0 {
                                        format!("{prefix}{} (+{extra_sites})", site.snippet)
                                    } else {
                                        format!("{prefix}{}", site.snippet)
                                    }
                                });

                                match &dep.node {
                                    PolicyNode::RuleSet(rs_slug) => rsx! {
                                        Link {
                                            key: "bl-rs-{rs_slug}",
                                            to: Route::ConsoleRuleSetDetail { slug: rs_slug.clone() },
                                            class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border bg-secondary/50 px-2 py-0.5 text-xs font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                            Icon { name: IconName::Sources, size: IconSize::Xs }
                                            span { "{label}" }
                                            if let Some(detail) = site_badge {
                                                code { class: "font-mono text-[10.5px] text-muted-foreground", "{detail}" }
                                            }
                                        }
                                    },
                                    PolicyNode::Bundle(b_slug) => {
                                        let target_url = match first_site.and_then(|s| s.item_index) {
                                            Some(idx) => format!("/console/bundles/{b_slug}?item={idx}"),
                                            None => format!("/console/bundles/{b_slug}"),
                                        };
                                        rsx! {
                                            Link {
                                                key: "bl-bundle-{b_slug}",
                                                to: target_url,
                                                class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border bg-secondary/50 px-2 py-0.5 text-xs font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                                Icon { name: IconName::Bundles, size: IconSize::Xs }
                                                span { "{label}" }
                                                if let Some(detail) = site_badge {
                                                    code { class: "font-mono text-[10.5px] text-muted-foreground", "{detail}" }
                                                }
                                            }
                                        }
                                    }
                                    PolicyNode::Device(d_id) => rsx! {
                                        Link {
                                            key: "bl-dev-{d_id}",
                                            to: Route::ConsoleDeviceDetail { id: d_id.clone() },
                                            class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border bg-secondary/50 px-2 py-0.5 text-xs font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                            Icon { name: IconName::Devices, size: IconSize::Xs }
                                            span { "{label}" }
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }

            if !backlinks.transitive.is_empty() {
                div { class: "space-y-1.5",
                    span { class: "text-muted-foreground", "Transitively affects:" }
                    div { class: "flex flex-wrap items-center gap-1.5",
                        for dep in &backlinks.transitive {
                            {
                                let label = node_label(&dep.node);
                                let via = via_summary(&dep.via);

                                match &dep.node {
                                    PolicyNode::RuleSet(rs_slug) => rsx! {
                                        Link {
                                            key: "bl-tr-rs-{rs_slug}",
                                            to: Route::ConsoleRuleSetDetail { slug: rs_slug.clone() },
                                            class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-secondary/25 px-2 py-0.5 text-xs text-foreground hover:border-primary/40 hover:text-primary",
                                            Icon { name: IconName::Sources, size: IconSize::Xs }
                                            span { "{label}" }
                                            span { class: "font-mono text-[10.5px] text-muted-foreground", "via {via}" }
                                        }
                                    },
                                    PolicyNode::Bundle(b_slug) => rsx! {
                                        Link {
                                            key: "bl-tr-bundle-{b_slug}",
                                            to: Route::ConsoleBundleDetail { slug: b_slug.clone() },
                                            class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-secondary/25 px-2 py-0.5 text-xs text-foreground hover:border-primary/40 hover:text-primary",
                                            Icon { name: IconName::Bundles, size: IconSize::Xs }
                                            span { "{label}" }
                                            span { class: "font-mono text-[10.5px] text-muted-foreground", "via {via}" }
                                        }
                                    },
                                    PolicyNode::Device(d_id) => rsx! {
                                        Link {
                                            key: "bl-tr-dev-{d_id}",
                                            to: Route::ConsoleDeviceDetail { id: d_id.clone() },
                                            class: "ui-transition inline-flex items-center gap-1.5 rounded-md border border-border/70 bg-secondary/25 px-2 py-0.5 text-xs text-foreground hover:border-primary/40 hover:text-primary",
                                            Icon { name: IconName::Devices, size: IconSize::Xs }
                                            span { "{label}" }
                                            span { class: "font-mono text-[10.5px] text-muted-foreground", "via {via}" }
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RuleSetCodeEditor(slug: String, value: String, oninput: EventHandler<String>) -> Element {
    let mut format_seq = use_signal(|| 0u64);
    let mut analysis = use_signal(EditorAnalysis::default);

    let summary = analysis.read().clone();
    let (status_tone, status_label) = if summary.error_count > 0 {
        (
            StatusTone::Destructive,
            format!("{} error(s)", summary.error_count),
        )
    } else if summary.warning_count > 0 {
        (
            StatusTone::Warning,
            format!("{} warning(s)", summary.warning_count),
        )
    } else {
        (
            StatusTone::Success,
            format!(
                "Valid · {} {}",
                summary.matcher_count,
                if summary.matcher_count == 1 {
                    "matcher"
                } else {
                    "matchers"
                }
            ),
        )
    };

    let canonical_id = (!slug.trim().is_empty()).then(|| format!("rule-set:{}", slug.trim()));
    let ide_config = EditorIdeConfig {
        kind: EditorDocKind::RuleSet,
        canonical_id,
        target_capabilities: None,
    };

    rsx! {
        div { class: "space-y-1.5",
            div { class: "flex items-center justify-between gap-2",
                FieldLabel { "Matchers (.buh headless syntax)" }
                div { class: "flex items-center gap-2 text-xs text-muted-foreground tabular-nums",
                    StatusDot { tone: status_tone }
                    span { "{status_label}" }
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        class: "h-6 px-2 text-[11px]".to_owned(),
                        onclick: move |_| {
                            let next = format_seq.peek().wrapping_add(1);
                            format_seq.set(next);
                        },
                        Icon { name: IconName::Sparkles, size: IconSize::Xs }
                        "Format"
                    }
                }
            }

            CodeEditor {
                language: EditorLanguage::Dsl,
                value,
                ide: Some(ide_config),
                format_seq: *format_seq.read(),
                placeholder: "# One matcher per line (no => action)\ndomain-suffix:doubleclick.net\ndomain-suffix:googlesyndication.com\nip-cidr:198.51.100.0/24".to_owned(),
                height_class: "h-96".to_owned(),
                aria_label: "Rule set matchers DSL".to_owned(),
                oninput: Some(oninput),
                onanalysis: Some(EventHandler::new(move |next: EditorAnalysis| {
                    analysis.set(next);
                })),
            }

            FieldDescription {
                "Headless .buh matchers (domain, domain-suffix, ip-cidr, @other-set) without => action."
            }
        }
    }
}
