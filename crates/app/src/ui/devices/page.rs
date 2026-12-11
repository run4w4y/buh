use dioxus::prelude::*;
use domain::validate::{bundle_items_rule, ident_chars};
use domain::{
    BundleItem, DEFAULT_CLIENT_FORMAT, DevicePreset, DeviceShareInfo, DeviceSpec, DeviceSummary,
    DeviceView, EdgeProtocol, NodeHealth, PolicyNode, RuleEngine, RuleSetSource,
};
use forms_ui::{
    Form, FormDescription, FormEnumSelect, FormField, FormInput, FormLabel, FormMessage,
    FormNormalize, FormRootError, FormSelect, FormSwitch, field, path, use_form,
    use_form_unsaved_changes_when,
};
use garde::Validate;
use strum::{AsRefStr, EnumMessage, EnumString, IntoStaticStr};
use ui_kit::{
    Alert, AlertVariant, Button, ButtonVariant, CopyInput, EmptyState, Field, FieldLabel, Icon,
    IconName, IconSize, Select, SelectContent, SelectGroup, SelectOption, SelectTrigger,
    SelectValue, StatusTone, use_toaster,
};

use crate::ui::Route;
use crate::ui::nodes::{NodesTable, NodesTableMode};
use crate::ui::query::QueryParams;
use crate::ui::rules::{EditorMode, RuleStudio};
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::topbar::{
    TopbarAction, TopbarCrumb, TopbarMenuItem, TopbarOverride, TopbarStatus, use_topbar,
};

use super::server::{
    create_device, delete_device, get_device, get_device_share, preview_device_config,
    rotate_device_credentials, rotate_device_subscription, update_device,
};
use super::{DeviceConfirm, DeviceModal, DeviceOverlays};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumMessage, EnumString, IntoStaticStr,
)]
#[strum(serialize_all = "kebab-case")]
enum DeviceStep {
    #[default]
    #[strum(message = "General")]
    General,
    #[strum(message = "Nodes")]
    Nodes,
    #[strum(message = "Routing rules")]
    RoutingRules,
}

impl DeviceStep {
    const ALL_STEPS: &'static [Self] = &[Self::General, Self::Nodes, Self::RoutingRules];
    const NODES_ONLY_STEPS: &'static [Self] = &[Self::General, Self::Nodes];

    fn steps(supports_rules: bool) -> &'static [Self] {
        if supports_rules {
            Self::ALL_STEPS
        } else {
            Self::NODES_ONLY_STEPS
        }
    }

    fn label(self) -> &'static str {
        self.get_message().unwrap_or_else(|| self.into())
    }
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
struct DeviceFormValues {
    #[garde(length(min = 1, max = 48), custom(ident_chars))]
    name: String,
    #[garde(skip)]
    enabled: bool,
    #[garde(skip)]
    preset: DevicePreset,
    #[garde(skip)]
    client_format: String,
    #[garde(skip)]
    node_ids: Vec<String>,
    #[garde(skip)]
    note: String,
    #[garde(custom(bundle_items_rule))]
    rules: Vec<BundleItem>,
}

impl FormNormalize for DeviceFormValues {
    fn normalize(&mut self) {
        self.name = self.name.trim().to_owned();
        self.note = self.note.trim().to_owned();
        self.client_format = self.client_format.trim().to_owned();
    }
}

impl DeviceFormValues {
    fn from_view(editing: Option<&DeviceView>) -> Self {
        Self {
            name: editing.map_or_else(String::new, |d| d.spec.name.clone()),
            enabled: editing.is_none_or(|d| d.spec.enabled),
            preset: editing.map_or(DevicePreset::Desktop, |d| d.spec.preset),
            client_format: editing.map_or_else(
                || DEFAULT_CLIENT_FORMAT.to_owned(),
                |d| d.spec.client_format.clone(),
            ),
            node_ids: editing.map_or_else(Vec::new, |d| d.spec.node_ids.clone()),
            note: editing.map_or_else(String::new, |d| d.spec.note.clone()),
            rules: editing.map_or_else(Vec::new, |d| d.spec.rules.clone()),
        }
    }

    fn into_spec(self) -> DeviceSpec {
        DeviceSpec::builder()
            .name(self.name)
            .enabled(self.enabled)
            .preset(self.preset)
            .client_format(self.client_format)
            .node_ids(self.node_ids)
            .rules(self.rules)
            .note(self.note)
            .build()
    }
}

fn step_for_error_path(path: &str) -> DeviceStep {
    match path {
        "node_ids" => DeviceStep::Nodes,
        "rules" | "rules_dsl" => DeviceStep::RoutingRules,
        _ => DeviceStep::General,
    }
}

async fn load_device_optional(id: String) -> Result<Option<DeviceView>, ServerFnError> {
    Ok(get_device(id).await.ok())
}

#[component]
pub fn DeviceNewPage() -> Element {
    rsx! {
        DeviceWorkspace {
            route: Route::ConsoleDeviceNew {},
            initial_device: None,
        }
    }
}

#[component]
pub fn DeviceDetailPage(id: String) -> Element {
    // Wrap the keyed VNode in a dynamic fragment so Dioxus diffs its key
    // and remounts the loader/workspace when switching directly between devices.
    let content = rsx! {
        DeviceDetailLoader { key: "{id}", id }
    };

    rsx! { {content} }
}

#[component]
fn DeviceDetailLoader(id: String) -> Element {
    let nav = use_navigator();
    let id_for_load = id.clone();
    let loaded = use_loader(move || load_device_optional(id_for_load.clone()))?;
    let device = loaded.read().clone();

    let Some(device) = device else {
        use_topbar(TopbarOverride {
            extra_crumbs: vec![TopbarCrumb::label("Not found")],
            ..TopbarOverride::new(Route::ConsoleDeviceDetail { id: id.clone() })
        });

        return rsx! {
            div { class: "mx-auto max-w-xl py-10",
                EmptyState {
                    icon: IconName::EmptyNotFound,
                    title: "Device not found".to_owned(),
                    description: Some("This device may have been deleted or the link is invalid.".to_owned()),
                    action: Some(rsx! {
                        Button {
                            variant: ButtonVariant::Outline,
                            onclick: move |_| {
                                nav.push(Route::ConsoleDevices {});
                            },
                            Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                            "Back to devices"
                        }
                    }),
                }
            }
        };
    };

    rsx! {
        DeviceWorkspace {
            route: Route::ConsoleDeviceDetail { id },
            initial_device: Some(device),
        }
    }
}

#[component]
fn DeviceWorkspace(route: Route, initial_device: Option<DeviceView>) -> Element {
    let nav = use_navigator();
    let mut cache = use_context::<ConsoleCache>();
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();

    let formats = cache.data.client_formats().cloned();

    let is_new = initial_device.is_none();
    let mut saved_device = use_signal(move || initial_device);
    let initial_for_form = saved_device.peek().clone();
    let form = use_form(move || DeviceFormValues::from_view(initial_for_form.as_ref()));

    let initial_query = use_hook(QueryParams::current);
    let mut step = use_signal(|| {
        if is_new {
            DeviceStep::General
        } else {
            initial_query
                .get("step")
                .and_then(|raw| raw.parse::<DeviceStep>().ok())
                .unwrap_or(DeviceStep::General)
        }
    });
    let mut rule_layout = use_signal(|| {
        initial_query
            .get("layout")
            .and_then(|raw| raw.parse::<EditorMode>().ok())
            .unwrap_or(EditorMode::Split)
    });
    let mut created_share = use_signal(|| Option::<DeviceShareInfo>::None);
    let mut modal = use_signal(|| Option::<DeviceModal>::None);
    let mut confirm = use_signal(|| Option::<DeviceConfirm>::None);

    use_effect(move || {
        let step_id = step.read().as_ref().to_owned();
        let layout_id = rule_layout.read().as_ref().to_owned();

        QueryParams::update_current(|params| {
            params.set_non_default("step", &step_id, "general");
            params.set_non_default("layout", &layout_id, "split");
        });
    });

    let current_format = form.values().client_format().cloned();
    let selected_format_info = formats.iter().find(|f| f.id == current_format).cloned();
    let supports_preset = selected_format_info
        .as_ref()
        .is_none_or(|f| f.capabilities.supports_preset);
    let supported_protocols = selected_format_info
        .as_ref()
        .map(|f| f.capabilities.supported_protocols.clone())
        .unwrap_or_else(|| vec![EdgeProtocol::Xray, EdgeProtocol::Hysteria2]);
    let target_capabilities = selected_format_info
        .as_ref()
        .map(|f| f.capabilities.rules.clone());
    let supports_rules = target_capabilities
        .as_ref()
        .is_none_or(|c| c.engine != RuleEngine::None);
    let selected_format_name = selected_format_info
        .as_ref()
        .map(|f| f.display_name.clone())
        .unwrap_or_else(|| current_format.clone());

    let steps = DeviceStep::steps(supports_rules);
    let current_step = {
        let raw = *step.read();
        if steps.contains(&raw) {
            raw
        } else {
            DeviceStep::Nodes
        }
    };
    let step_idx = steps.iter().position(|s| *s == current_step).unwrap_or(0);
    let total_steps = steps.len();
    let is_last_step = step_idx + 1 >= total_steps;

    let is_dirty = form.is_dirty();
    let share_ready = created_share.read().clone();
    let dirty_guard = use_form_unsaved_changes_when(form, share_ready.is_none(), "this device");

    let dirty_guard_for_save = dirty_guard.clone();
    let mut save_action = use_action(move |editing_id: Option<String>, spec: DeviceSpec| {
        let dirty_guard = dirty_guard_for_save.clone();
        async move {
            let csrf = session.csrf_token().cloned();
            let is_create = editing_id.is_none();
            let result = match editing_id {
                Some(id) => update_device(csrf, id, spec).await,
                None => create_device(csrf, spec).await,
            };

            match result {
                Ok(dev) => {
                    let dev_id = dev.id.clone();
                    let dev_name = dev.spec.name.clone();
                    let saved_values = DeviceFormValues::from_view(Some(&dev));
                    cache.upsert_device(DeviceSummary::from(&dev));
                    saved_device.set(Some(dev));
                    form.reset_to(saved_values);
                    dirty_guard.mark_clean();
                    toaster.success(format!("Saved device `{dev_name}`."));

                    if is_create {
                        match get_device_share(dev_id).await {
                            Ok(info) => created_share.set(Some(info)),
                            Err(_) => {
                                nav.push(Route::ConsoleDevices {});
                            }
                        }
                    }

                    Ok(())
                }
                Err(err) => {
                    let root_msg = form.apply_server_fn_error_mapped(&err, |key| match key {
                        "rules_dsl" => path!(DeviceFormValues, rules),
                        other => other,
                    });

                    if let Some(msg) = root_msg {
                        toaster.error(msg);
                    } else if let Some(err_path) = form.first_error_path() {
                        step.set(step_for_error_path(&err_path));
                    }

                    Err(err)
                }
            }
        }
    });

    let mut share_action = use_action(move |id: String| async move {
        match get_device_share(id).await {
            Ok(info) => {
                modal.set(Some(DeviceModal::Share(info)));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut preview_action = use_action(move |id: String, name: String| async move {
        match preview_device_config(id.clone(), None).await {
            Ok(preview) => {
                modal.set(Some(DeviceModal::Preview {
                    device_id: id,
                    name,
                    preview,
                }));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut rotate_sub_action = use_action(move |id: String| async move {
        let csrf = session.csrf_token().cloned();

        match rotate_device_subscription(csrf, id).await {
            Ok(dev) => {
                cache.upsert_device(DeviceSummary::from(&dev));
                confirm.set(None);
                toaster.success(format!("Rotated subscription URL for `{}`.", dev.spec.name));
                saved_device.set(Some(dev));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut rotate_cred_action = use_action(move |id: String| async move {
        let csrf = session.csrf_token().cloned();

        match rotate_device_credentials(csrf, id).await {
            Ok(dev) => {
                cache.upsert_device(DeviceSummary::from(&dev));
                confirm.set(None);
                toaster.success(format!("Rotated credentials for `{}`.", dev.spec.name));
                saved_device.set(Some(dev));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let dirty_guard_for_delete = dirty_guard.clone();
    let mut delete_action = use_action(move |id: String, name: String| {
        let dirty_guard = dirty_guard_for_delete.clone();
        async move {
            let csrf = session.csrf_token().cloned();

            match delete_device(csrf, id.clone()).await {
                Ok(()) => {
                    cache.remove_device(&id);
                    confirm.set(None);
                    dirty_guard.mark_clean();
                    toaster.success(format!("Deleted device `{name}`."));
                    nav.push(Route::ConsoleDevices {});
                    Ok(())
                }
                Err(err) => {
                    toaster.error(err.to_string());
                    Err(err)
                }
            }
        }
    });

    let trigger_save = use_callback(move |()| match form.validate() {
        Ok(values) => {
            let editing_id = saved_device.peek().as_ref().map(|d| d.id.clone());
            save_action.call(editing_id, values.into_spec());
        }
        Err(errs) => {
            if let Some(first_path) = errs.first_field_path() {
                step.set(step_for_error_path(first_path));
            }
        }
    });

    let on_share_device = use_callback(move |()| {
        if let Some(dev) = saved_device.peek().as_ref() {
            share_action.call(dev.id.clone());
        }
    });
    let on_preview_device = use_callback(move |()| {
        if let Some(dev) = saved_device.peek().as_ref() {
            preview_action.call(dev.id.clone(), dev.spec.name.clone());
        }
    });
    let on_rotate_sub = use_callback(move |()| {
        if let Some(dev) = saved_device.peek().as_ref() {
            confirm.set(Some(DeviceConfirm::RotateUrl {
                id: dev.id.clone(),
                name: dev.spec.name.clone(),
            }));
        }
    });
    let on_rotate_creds = use_callback(move |()| {
        if let Some(dev) = saved_device.peek().as_ref() {
            confirm.set(Some(DeviceConfirm::RotateCreds {
                id: dev.id.clone(),
                name: dev.spec.name.clone(),
            }));
        }
    });
    let on_delete_device = use_callback(move |()| {
        if let Some(dev) = saved_device.peek().as_ref() {
            confirm.set(Some(DeviceConfirm::Delete {
                id: dev.id.clone(),
                name: dev.spec.name.clone(),
            }));
        }
    });

    let current_saved = saved_device.read().clone();
    let crumb_title = if let Some(share) = &share_ready {
        share.device_name.clone()
    } else if is_new {
        "New device".to_owned()
    } else {
        let live_name = form.values().name().read().trim().to_owned();
        if !live_name.is_empty() {
            live_name
        } else {
            current_saved
                .as_ref()
                .map(|d| d.spec.name.clone())
                .unwrap_or_else(|| "Edit device".to_owned())
        }
    };

    let mut topbar_actions = Vec::new();
    let mut overflow_actions = Vec::new();

    if !is_new && share_ready.is_none() && current_saved.is_some() {
        overflow_actions = vec![
            TopbarMenuItem {
                id: "share-device",
                label: "Share / QR".to_owned(),
                icon: IconName::QrCode,
                destructive: false,
                disabled: share_action.pending(),
                on_click: on_share_device,
            },
            TopbarMenuItem {
                id: "preview-device",
                label: "Preview config".to_owned(),
                icon: IconName::FileCode,
                destructive: false,
                disabled: preview_action.pending(),
                on_click: on_preview_device,
            },
            TopbarMenuItem {
                id: "rotate-sub",
                label: "Rotate subscription URL".to_owned(),
                icon: IconName::Link,
                destructive: false,
                disabled: rotate_sub_action.pending(),
                on_click: on_rotate_sub,
            },
            TopbarMenuItem {
                id: "rotate-creds",
                label: "Rotate credentials".to_owned(),
                icon: IconName::Key,
                destructive: false,
                disabled: rotate_cred_action.pending(),
                on_click: on_rotate_creds,
            },
            TopbarMenuItem {
                id: "delete-device",
                label: "Delete device".to_owned(),
                icon: IconName::Trash,
                destructive: true,
                disabled: delete_action.pending(),
                on_click: on_delete_device,
            },
        ];

        topbar_actions.push(TopbarAction {
            id: "save-device",
            label: "Save changes".to_owned(),
            icon: IconName::Save,
            variant: ButtonVariant::Default,
            disabled: save_action.pending(),
            loading: save_action.pending(),
            compact_on_mobile: false,
            on_click: trigger_save,
        });
    }

    let crumb_status = (is_dirty && share_ready.is_none()).then(|| TopbarStatus {
        label: "Unsaved".to_owned(),
        tone: StatusTone::Warning,
    });

    use_topbar(TopbarOverride {
        extra_crumbs: vec![TopbarCrumb::label(crumb_title)],
        crumb_status,
        actions: topbar_actions,
        overflow_actions,
        ..TopbarOverride::new(route)
    });

    if let Some(info) = share_ready {
        return rsx! {
            DeviceCreatedScreen {
                info,
                on_edit: move |id: String| {
                    nav.push(Route::ConsoleDeviceDetail { id });
                },
                on_done: move |()| {
                    nav.push(Route::ConsoleDevices {});
                },
            }
        };
    }

    let mut select_step = move |target: DeviceStep| {
        if is_new
            && target != DeviceStep::General
            && !form.validate_fields(&[path!(DeviceFormValues, name)])
        {
            step.set(DeviceStep::General);
            return;
        }

        step.set(target);
    };

    let progress_pct = ((step_idx + 1) * 100) / total_steps.max(1);
    let available_rule_sets = cache.rule_set_slugs();
    let available_bundles = cache.bundle_slugs();
    let selected_nodes = form.values().node_ids().cloned();
    let selectable_nodes: Vec<_> = cache
        .data
        .nodes()
        .cloned()
        .into_iter()
        .filter(|n| n.health != NodeHealth::Missing || selected_nodes.contains(&n.config.id))
        .collect();

    let protocol_hint = if supported_protocols.is_empty() {
        String::new()
    } else {
        let joined = supported_protocols
            .iter()
            .copied()
            .map(EdgeProtocol::label)
            .collect::<Vec<_>>()
            .join(", ");
        format!("Supports {joined}.")
    };

    rsx! {
        div { class: if current_step == DeviceStep::RoutingRules {
            "flex min-h-[calc(100dvh-3.5rem)] flex-1 flex-col gap-3 pt-3 xl:h-[calc(100dvh-3.5rem)]"
        } else {
            "mx-auto w-full max-w-5xl space-y-5 pb-6"
        },
            // Fixed-width centered desktop step bar so tabs never shift across steps
            nav {
                aria_label: "Device setup steps",
                class: "mx-auto hidden w-full max-w-2xl items-center gap-2 sm:flex",
                for (idx, item) in steps.iter().copied().enumerate() {
                    Fragment { key: "{item.as_ref()}",
                        {
                            let is_active = item == current_step;
                            let is_completed = is_new && idx < step_idx;
                            let pill_cls = if is_active {
                                "border-primary/40 bg-primary/12 text-foreground"
                            } else {
                                "border-border bg-secondary/25 text-muted-foreground hover:border-border-strong hover:text-foreground"
                            };
                            let circle_cls = if is_active {
                                "bg-primary text-primary-foreground"
                            } else if is_completed {
                                "bg-success/18 text-success"
                            } else {
                                "bg-secondary text-muted-foreground"
                            };

                            rsx! {
                                button {
                                    r#type: "button",
                                    aria_current: if is_active { Some("step") } else { None },
                                    class: "ui-transition inline-flex shrink-0 cursor-pointer items-center gap-2 rounded-full border py-1.5 pr-3.5 pl-2 text-xs font-medium {pill_cls}",
                                    onclick: move |_| select_step(item),
                                    span { class: "inline-flex h-5 w-5 items-center justify-center rounded-full text-[11px] font-semibold tabular-nums {circle_cls}",
                                        if is_completed {
                                            Icon { name: IconName::Check, size: IconSize::Xs }
                                        } else {
                                            "{idx + 1}"
                                        }
                                    }
                                    span { "{item.label()}" }
                                }
                            }
                        }
                        if idx + 1 < total_steps {
                            div { class: "h-px flex-1 bg-border" }
                        }
                    }
                }
            }

            // Mobile step header: compact progress on create, direct Select switcher on edit
            div { class: "sm:hidden",
                if is_new {
                    div { class: "space-y-2",
                        div { class: "flex items-center justify-between text-xs",
                            span { class: "font-semibold text-foreground", "{current_step.label()}" }
                            span { class: "text-muted-foreground tabular-nums",
                                "Step {step_idx + 1} of {total_steps}"
                            }
                        }
                        div { class: "h-1.5 w-full overflow-hidden rounded-full bg-secondary",
                            div {
                                class: "ui-transition h-full rounded-full bg-primary",
                                style: "width: {progress_pct}%",
                            }
                        }
                    }
                } else {
                    Select {
                        value: current_step.as_ref().to_owned(),
                        onchange: move |val: String| {
                            if let Ok(target) = val.parse::<DeviceStep>() {
                                select_step(target);
                            }
                        },
                        SelectTrigger {
                            aria_label: Some("Jump to device section".to_owned()),
                            SelectValue {
                                label: format!("{} / {} · {}", step_idx + 1, total_steps, current_step.label()),
                            }
                        }
                        SelectContent {
                            SelectGroup { aria_label: "Device sections",
                                for (idx, item) in steps.iter().copied().enumerate() {
                                    SelectOption {
                                        key: "{item.as_ref()}",
                                        value: item.as_ref(),
                                        "{idx + 1} / {total_steps} · {item.label()}"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Active screen content (unified Obsidian Glass card across all steps)
            Form {
                form,
                submitting: save_action.pending(),
                class: if current_step == DeviceStep::RoutingRules { "flex min-h-0 flex-1 flex-col" } else { "space-y-5" },
                onsubmit: move |values: DeviceFormValues| {
                    let editing_id = saved_device.peek().as_ref().map(|d| d.id.clone());
                    save_action.call(editing_id, values.into_spec());
                },

                FormRootError {}

                if let Some(dev_id) = saved_device.read().as_ref().map(|d| d.id.clone()) {
                    {
                        let transitive = cache
                            .policy_graph()
                            .transitive_rule_sets(&PolicyNode::Device(dev_id));
                        let degraded: Vec<(String, String, bool)> = cache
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
                            .collect();

                        rsx! {
                            if !degraded.is_empty() {
                                Alert { variant: AlertVariant::Default,
                                    div { class: "flex flex-wrap items-center gap-1.5 text-xs",
                                        span { "Synced rule set(s) used by this device are degraded or pending sync:" }
                                        for (rs_slug, rs_name, is_stale) in degraded {
                                            Link {
                                                key: "dev-deg-rs-{rs_slug}",
                                                to: Route::ConsoleRuleSetDetail { slug: rs_slug.clone() },
                                                class: "ui-transition inline-flex items-center gap-1 rounded border border-border bg-secondary/60 px-1.5 py-0.5 font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                                "{rs_name}"
                                                span { class: "font-mono text-[10.5px] text-muted-foreground",
                                                    if is_stale { "(stale)" } else { "(unsynced)" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                match current_step {
                    DeviceStep::General => rsx! {
                        section { class: "glass-panel overflow-hidden rounded-2xl border border-border",
                            div { class: "border-b border-border px-5 py-4 sm:px-6",
                                h2 { class: "text-base font-semibold tracking-tight text-foreground",
                                    "General"
                                }
                            }

                            div { class: "max-w-xl space-y-4 p-5 sm:p-6",
                                FormField { field: field!(form, name), required: true,
                                    FormLabel { "Device name" }
                                    FormInput {
                                        placeholder: "e.g. desktop-win, pixel-phone",
                                    }
                                    FormMessage {}
                                }

                                FormField { field: field!(form, note),
                                    FormLabel { "Note" }
                                    FormInput {
                                        placeholder: "Optional label (e.g. Alice's laptop)",
                                    }
                                    FormMessage {}
                                }

                                FormField { field: field!(form, client_format),
                                    FormLabel { "Client config format" }
                                    {
                                        let current_fmt = form.values().client_format().cloned();
                                        let current_fmt_label = formats
                                            .iter()
                                            .find(|fmt| fmt.id == current_fmt)
                                            .map(|fmt| fmt.display_name.clone())
                                            .unwrap_or_else(|| {
                                                if formats.is_empty() {
                                                    "Mihomo / Clash Meta (YAML)".to_owned()
                                                } else {
                                                    current_fmt.clone()
                                                }
                                            });

                                        rsx! {
                                            FormSelect {
                                                SelectTrigger {
                                                    SelectValue { label: current_fmt_label }
                                                }
                                                SelectContent {
                                                    SelectGroup { aria_label: "Client config format",
                                                        if formats.is_empty() {
                                                            SelectOption {
                                                                value: "mihomo",
                                                                "Mihomo / Clash Meta (YAML)"
                                                            }
                                                        } else {
                                                            for fmt in &formats {
                                                                SelectOption {
                                                                    key: "{fmt.id}",
                                                                    value: fmt.id.clone(),
                                                                    "{fmt.display_name}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if !protocol_hint.is_empty() {
                                        FormDescription { "{protocol_hint}" }
                                    }
                                    FormMessage {}
                                }

                                if supports_preset {
                                    FormField { field: field!(form, preset),
                                        FormLabel { "Device preset" }
                                        FormEnumSelect::<DevicePreset> {
                                            aria_label: "Device preset",
                                        }
                                        FormDescription {
                                            "TUN & DNS profile for this device class."
                                        }
                                        FormMessage {}
                                    }
                                }
                            }

                            if !supports_rules {
                                Alert { variant: AlertVariant::Default,
                                    "{selected_format_name} subscriptions export proxy endpoints only — routing bundles and custom rules are not supported by this format."
                                }
                            }

                            div { class: "flex items-center justify-between gap-4 border-t border-border px-5 py-4 sm:px-6",
                                div {
                                    div { class: "text-sm font-medium text-foreground", "Enabled" }
                                    p { class: "text-xs text-muted-foreground",
                                        "Allow this device to fetch its subscription."
                                    }
                                }
                                FormSwitch {
                                    field: field!(form, enabled),
                                    aria_label: "Enable device",
                                }
                            }
                        }
                    },

                    DeviceStep::Nodes => rsx! {
                        section { class: "glass-panel overflow-hidden rounded-2xl border border-border",
                            div { class: "border-b border-border px-5 py-4 sm:px-6",
                                h2 { class: "text-base font-semibold tracking-tight text-foreground",
                                    "Edge nodes"
                                }
                            }

                            NodesTable {
                                nodes: selectable_nodes,
                                flush: true,
                                mode: NodesTableMode::Select {
                                    selected_ids: selected_nodes,
                                    on_change: EventHandler::new(move |next| {
                                        field!(form, node_ids).set(next);
                                    }),
                                },
                            }
                        }
                    },

                    DeviceStep::RoutingRules => rsx! {
                        section { class: "flex min-h-0 flex-1 flex-col border-t border-border",
                            h2 { class: "sr-only", "Routing rules" }
                            RuleStudio {
                                initial_items: form.values().rules().cloned(),
                                sync_revision: form.controller().revision(),
                                available_rule_sets,
                                available_bundles,
                                compatibility_targets: target_capabilities.clone().map(|caps| (selected_format_name.clone(), caps)).into_iter().collect(),
                                target_capabilities,
                                initial_layout: Some(*rule_layout.peek()),
                                on_layout_change: Some(EventHandler::new(move |next| rule_layout.set(next))),
                                default_right_px: 380.0,
                                split_storage_key: Some("buh-device-rules-split"),
                                aria_label: "Device routing rules".to_owned(),
                                onchange: move |res: Result<Vec<BundleItem>, String>| {
                                    let rules_field = field!(form, rules);

                                    match res {
                                        Ok(items) => {
                                            rules_field.clear_parse_error();
                                            rules_field.set(items);
                                        }
                                        Err(err) => {
                                            rules_field.set_parse_error(Some(err));
                                        }
                                    }
                                },
                            }
                        }
                    },
                }

                if let Some(err) = form.visible_error(path!(DeviceFormValues, rules)) {
                    Alert { variant: AlertVariant::Destructive, "{err}" }
                }
            }

            // Step navigation footer
            div { class: if current_step == DeviceStep::RoutingRules { "flex shrink-0 items-center justify-between gap-3 border-t border-border px-4 py-2" } else { "flex items-center justify-between gap-3 border-t border-border pt-4" },
                if step_idx == 0 {
                    if is_new {
                        Button {
                            variant: ButtonVariant::Ghost,
                            onclick: move |_| {
                                nav.push(Route::ConsoleDevices {});
                            },
                            "Cancel"
                        }
                    } else {
                        div {}
                    }
                } else {
                    {
                        let prev = steps[step_idx - 1];
                        rsx! {
                            Button {
                                variant: ButtonVariant::Outline,
                                onclick: move |_| step.set(prev),
                                Icon { name: IconName::ChevronLeft, size: IconSize::Sm }
                                "{prev.label()}"
                            }
                        }
                    }
                }

                if !is_last_step {
                    {
                        let next = steps[step_idx + 1];
                        let next_variant = if is_new {
                            ButtonVariant::Default
                        } else {
                            ButtonVariant::Outline
                        };

                        rsx! {
                            Button {
                                variant: next_variant,
                                onclick: move |_| select_step(next),
                                if is_new {
                                    "Next: {next.label()}"
                                } else {
                                    "{next.label()}"
                                }
                                Icon { name: IconName::ChevronRight, size: IconSize::Sm }
                            }
                        }
                    }
                } else if is_new {
                    Button {
                        variant: ButtonVariant::Default,
                        disabled: save_action.pending(),
                        onclick: move |_| trigger_save.call(()),
                        Icon { name: IconName::Plus, size: IconSize::Sm }
                        "Create device"
                    }
                }
            }

            DeviceOverlays {
                modal,
                confirm,
                formats,
                delete_pending: delete_action.pending(),
                rotate_sub_pending: rotate_sub_action.pending(),
                rotate_cred_pending: rotate_cred_action.pending(),
                on_delete: move |(id, name)| delete_action.call(id, name),
                on_rotate_sub: move |id| rotate_sub_action.call(id),
                on_rotate_cred: move |id| rotate_cred_action.call(id),
            }
        }
    }
}

#[component]
fn DeviceCreatedScreen(
    info: DeviceShareInfo,
    on_edit: EventHandler<String>,
    on_done: EventHandler<()>,
) -> Element {
    let mut toaster = use_toaster();
    let device_id = info.device_id.clone();
    let install_label = info
        .install_action_label
        .clone()
        .unwrap_or_else(|| "Open in VPN client".to_owned());

    rsx! {
        div { class: "mx-auto w-full max-w-xl space-y-5 pb-6",
            section { class: "glass-panel space-y-5 rounded-2xl border border-border p-5 sm:p-6",
                div { class: "flex items-start gap-3",
                    div { class: "flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-success/30 bg-success/12 text-success",
                        Icon { name: IconName::CheckCircle, size: IconSize::Md }
                    }
                    div {
                        h2 { class: "text-base font-semibold tracking-tight text-foreground",
                            "Device `{info.device_name}` is ready"
                        }
                        p { class: "mt-0.5 text-xs text-muted-foreground",
                            "Scan the QR code or copy the subscription URL into your proxy client."
                        }
                    }
                }

                div { class: "flex justify-center py-1",
                    div {
                        class: "rounded-xl border border-border bg-white p-4 shadow-sm",
                        dangerous_inner_html: "{info.qr_svg}",
                    }
                }

                Field {
                    FieldLabel {
                        r#for: Some("created-subscription-url".to_owned()),
                        "Subscription URL"
                    }
                    CopyInput {
                        id: Some("created-subscription-url".to_owned()),
                        value: info.subscription_url.clone(),
                        copy_label: "Copy".to_owned(),
                        copied_label: "Copied".to_owned(),
                        oncopy: move |()| {
                            toaster.info("Copied subscription URL to clipboard.");
                        },
                    }
                }

                if let Some(install_uri) = &info.install_uri {
                    a {
                        class: "btn-primary-obsidian ui-transition inline-flex h-9 w-full items-center justify-center gap-2 rounded-lg px-4 text-sm font-medium text-primary-foreground",
                        href: "{install_uri}",
                        Icon { name: IconName::ExternalLink, size: IconSize::Sm }
                        "{install_label}"
                    }
                }

                p { class: "text-xs leading-relaxed text-muted-foreground",
                    "Import this URL in a supported VPN client. Direct browser requests are rejected with 404."
                }
            }

            div { class: "flex flex-wrap items-center justify-between gap-3",
                Button {
                    variant: ButtonVariant::Outline,
                    onclick: move |_| on_edit.call(device_id.clone()),
                    Icon { name: IconName::Pencil, size: IconSize::Sm }
                    "Edit device"
                }
                Button {
                    variant: ButtonVariant::Default,
                    onclick: move |_| on_done.call(()),
                    Icon { name: IconName::ArrowLeft, size: IconSize::Sm }
                    "Back to devices"
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::DeviceStep;

    #[test]
    fn steps_omit_rule_steps_when_format_is_nodes_only() {
        assert_eq!(
            DeviceStep::steps(true),
            &[
                DeviceStep::General,
                DeviceStep::Nodes,
                DeviceStep::RoutingRules,
            ]
        );
        assert_eq!(
            DeviceStep::steps(false),
            &[DeviceStep::General, DeviceStep::Nodes]
        );
    }
}
