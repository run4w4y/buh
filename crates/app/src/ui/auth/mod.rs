mod login;
mod navigation;
mod server;

use std::collections::BTreeSet;

use dioxus::prelude::*;
use domain::{ClientFormatInfo, DeviceSummary, NodeView, RuleBundle, RuleSetView, SessionInfo};
use serde::{Deserialize, Serialize};
use ui_kit::browser::{storage_get_raw, storage_set};
use ui_kit::{
    Alert, AlertVariant, AppShell, Breadcrumb, BreadcrumbItem, BreadcrumbSeparator, Button,
    ButtonSize, ButtonVariant, CommandPalette, DropdownItem, DropdownMenu, Icon, IconName,
    IconSize, Item, ItemActions, ItemContent, ItemMedia, ItemTitle, Kbd, NavigationGuardMessages,
    Skeleton, Spinner, SpinnerSize, StatusDot, StatusTone, TableSkeleton, ThemeToggle, Toaster,
    sidebar_item_class, sync_dsl_worker_context, use_confirm_unsaved_changes, use_theme,
    use_toaster_provider,
};

use crate::ui::bundles::server::list_bundles;
use crate::ui::bundles::sorted_bundles;
use crate::ui::devices::server::{list_client_formats, list_device_summaries};
use crate::ui::nodes::server::list_nodes_overview;
use crate::ui::nodes::sorted_nodes;
use crate::ui::rule_sets::server::list_rule_sets;
use crate::ui::rule_sets::sorted_rule_sets;
use crate::ui::rules::{StudioControls, StudioToolbar};
use crate::ui::state::{
    ConsoleCache, ConsoleData, ConsoleDataStoreExt, SessionState, SessionStateStoreExt,
    SessionStateStoreImplExt,
};
use crate::ui::topbar::{TopbarAction, use_topbar_provider};
use crate::ui::{ConsoleSection, Route};

use self::login::LoginScreen;
use self::navigation::{
    CommandAction, SIDEBAR_STORAGE_KEY, SidebarChildItem, SidebarEmptyAction, SidebarNavSection,
    SidebarSections, build_command_entries, device_tone, node_tone, rule_set_tone,
    section_needs_expanded_list, sorted_devices,
};
use self::server::{get_session, logout};

fn persist_sidebar_sections(sections: &SidebarSections) {
    storage_set(SIDEBAR_STORAGE_KEY, sections);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct InitialConsoleData {
    devices: Vec<DeviceSummary>,
    bundles: Vec<RuleBundle>,
    rule_sets: Vec<RuleSetView>,
    client_formats: Vec<ClientFormatInfo>,
    nodes: Vec<NodeView>,
    can_manage_nodes: bool,
    has_node_sources: bool,
    initial_error: Option<String>,
}

async fn load_session() -> Result<SessionInfo, ServerFnError> {
    Ok(get_session().await.unwrap_or(SessionInfo {
        authenticated: false,
        username: None,
        csrf_token: None,
    }))
}

fn unwrap_or_record<T: Default>(
    res: Result<T, ServerFnError>,
    first_error: &mut Option<String>,
) -> T {
    match res {
        Ok(value) => value,
        Err(err) => {
            if first_error.is_none() {
                *first_error = Some(err.to_string());
            }

            T::default()
        }
    }
}

async fn load_console_data() -> Result<InitialConsoleData, ServerFnError> {
    let (devices_res, bundles_res, rule_sets_res, formats_res, nodes_res) = futures::join!(
        list_device_summaries(),
        list_bundles(),
        list_rule_sets(),
        list_client_formats(),
        list_nodes_overview()
    );

    let mut initial_error = None;
    let devices = unwrap_or_record(devices_res, &mut initial_error);
    let bundles = unwrap_or_record(bundles_res, &mut initial_error);
    let rule_sets = unwrap_or_record(rule_sets_res, &mut initial_error);
    let client_formats = unwrap_or_record(formats_res, &mut initial_error);
    let overview = unwrap_or_record(nodes_res, &mut initial_error);

    Ok(InitialConsoleData {
        devices,
        bundles,
        rule_sets,
        client_formats,
        nodes: overview.nodes,
        can_manage_nodes: overview.can_manage_nodes,
        has_node_sources: !overview.sources.is_empty(),
        initial_error,
    })
}

#[component]
pub fn ConsoleLayout() -> Element {
    rsx! {
        SuspenseBoundary {
            fallback: |_| rsx! { ConsoleLoading {} },
            ConsoleGate {}
        }
    }
}

#[component]
fn ConsoleLoading() -> Element {
    rsx! {
        div { class: "obsidian-canvas flex min-h-screen items-center justify-center p-6",
            div { class: "w-full max-w-2xl space-y-4",
                div { class: "flex items-center justify-between",
                    div { class: "flex items-center gap-3",
                        Skeleton { class: "h-8 w-8 rounded-lg".to_owned() }
                        Skeleton { class: "h-4 w-36".to_owned() }
                    }
                    Skeleton { class: "h-8 w-28 rounded-lg".to_owned() }
                }
                TableSkeleton { rows: 4, columns: 4 }
            }
        }
    }
}

#[component]
fn ConsoleGate() -> Element {
    let initial_session = use_loader(load_session)?;

    rsx! {
        ConsoleSession { initial: initial_session.cloned() }
    }
}

#[component]
fn ConsoleSession(initial: SessionInfo) -> Element {
    let session = use_store(move || SessionState::from(initial));

    use_context_provider(move || session);

    if !session.authenticated().cloned() {
        return rsx! { LoginScreen {} };
    }

    rsx! {
        SuspenseBoundary {
            fallback: |_| rsx! { ConsoleLoading {} },
            AuthenticatedGate {}
        }
    }
}

#[component]
fn AuthenticatedGate() -> Element {
    let initial = use_loader(load_console_data)?;

    rsx! {
        AuthenticatedConsole { initial: initial.cloned() }
    }
}

#[component]
fn AuthenticatedConsole(initial: InitialConsoleData) -> Element {
    let mut session = use_context::<Store<SessionState>>();
    let route = use_route::<Route>();
    let nav = use_navigator();
    let mut toaster = use_toaster_provider();
    let mut theme = use_theme();
    let confirm_unsaved = use_confirm_unsaved_changes();
    let mut command_open = use_signal(|| false);
    let mut mobile_open = use_signal(|| false);
    let mut sidebar_sections = use_signal(|| SidebarSections::for_active_section(route.section()));

    let mut initial_error = use_signal(move || initial.initial_error);
    use_effect(move || {
        if let Some(message) = initial_error.write().take() {
            toaster.error(message);
        }
    });

    let data = use_store(move || ConsoleData {
        devices: initial.devices,
        bundles: initial.bundles,
        rule_sets: initial.rule_sets,
        client_formats: initial.client_formats,
        nodes: initial.nodes,
        can_manage_nodes: initial.can_manage_nodes,
        has_node_sources: initial.has_node_sources,
    });

    let refresh_rule_sets = use_action(move || async move {
        match list_rule_sets().await {
            Ok(list) => {
                data.rule_sets().set(list);
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let pending_bundle_import = use_signal(|| None);
    let cache = ConsoleCache::new(data, refresh_rule_sets, pending_bundle_import);
    let topbar = use_topbar_provider();
    let studio = use_context_provider(|| Signal::new(None::<StudioControls>));

    use_context_provider(move || cache);

    // Keep the shared off-main-thread DSL IDE Web Worker synchronized with workspace modules.
    use_effect(move || {
        let bundles_store = data.bundles();
        let rule_sets_store = data.rule_sets();
        let bundles = bundles_store.read();
        let rule_sets = rule_sets_store.read();

        if let Ok(json) = serde_json::to_string(&serde_json::json!({
            "bundles": &*bundles,
            "rule_sets": &*rule_sets,
        })) {
            sync_dsl_worker_context(&json);
        }
    });

    // Hydrate persisted sidebar expand/collapse state after mount to keep SSR deterministic.
    let active_section_on_mount = route.section();
    use_effect(move || {
        if let Some(raw) = storage_get_raw(SIDEBAR_STORAGE_KEY) {
            let merged = SidebarSections::merge_persisted(&raw, active_section_on_mount);
            sidebar_sections.set(merged);
        }
    });

    let device_items: Vec<SidebarChildItem> = sorted_devices(&data.devices().read())
        .into_iter()
        .map(|dev| {
            let active = matches!(&route, Route::ConsoleDeviceDetail { id } if *id == dev.id);
            SidebarChildItem {
                key: format!("sb-dev-{}", dev.id),
                label: dev.name.clone(),
                route: Route::ConsoleDeviceDetail { id: dev.id.clone() },
                active,
                tone: device_tone(&dev),
            }
        })
        .collect();

    let bundle_items: Vec<SidebarChildItem> = sorted_bundles(&data.bundles().read())
        .into_iter()
        .map(|bundle| {
            let active =
                matches!(&route, Route::ConsoleBundleDetail { slug } if *slug == bundle.slug);
            SidebarChildItem {
                key: format!("sb-bundle-{}", bundle.slug),
                label: bundle.name.clone(),
                route: Route::ConsoleBundleDetail {
                    slug: bundle.slug.clone(),
                },
                active,
                tone: StatusTone::Primary,
            }
        })
        .collect();

    let rule_set_items: Vec<SidebarChildItem> = sorted_rule_sets(&data.rule_sets().read())
        .into_iter()
        .map(|rs| {
            let active = matches!(
                &route,
                Route::ConsoleRuleSetDetail { slug } | Route::ConsoleRuleSetContents { slug }
                    if *slug == rs.spec.slug
            );
            SidebarChildItem {
                key: format!("sb-rs-{}", rs.spec.slug),
                label: rs.spec.name.clone(),
                route: Route::ConsoleRuleSetDetail {
                    slug: rs.spec.slug.clone(),
                },
                active,
                tone: rule_set_tone(&rs),
            }
        })
        .collect();

    let node_items: Vec<SidebarChildItem> = sorted_nodes(&data.nodes().read())
        .into_iter()
        .map(|node| {
            let active = matches!(&route, Route::ConsoleNodeDetail { id } if *id == node.config.id);
            SidebarChildItem {
                key: format!("sb-node-{}", node.config.id),
                label: node.config.label.clone(),
                route: Route::ConsoleNodeDetail {
                    id: node.config.id.clone(),
                },
                active,
                tone: node_tone(&node),
            }
        })
        .collect();

    let active_overflow_section = if section_needs_expanded_list(&device_items) {
        Some(ConsoleSection::Devices)
    } else if section_needs_expanded_list(&bundle_items) {
        Some(ConsoleSection::Bundles)
    } else if section_needs_expanded_list(&rule_set_items) {
        Some(ConsoleSection::RuleSets)
    } else if section_needs_expanded_list(&node_items) {
        Some(ConsoleSection::Nodes)
    } else {
        None
    };

    let mut expanded_lists = use_signal(|| {
        let mut initial_set = BTreeSet::<ConsoleSection>::new();
        if let Some(sec) = active_overflow_section {
            initial_set.insert(sec);
        }
        initial_set
    });

    let mut last_route = use_signal(|| route.clone());
    let route_for_effect = route.clone();

    use_effect(use_reactive!(|(
        route_for_effect,
        active_overflow_section,
    )| {
        let prev = last_route.peek().clone();

        if prev != route_for_effect {
            let next_section = route_for_effect.section();
            let same_section = prev.section() == next_section;
            last_route.set(route_for_effect);
            mobile_open.set(false);

            if let Some(sec) = next_section
                && !sidebar_sections.peek().is_expanded(sec)
            {
                let mut updated = sidebar_sections.peek().clone();
                updated.expand(sec);
                persist_sidebar_sections(&updated);
                sidebar_sections.set(updated);
            }

            if !same_section {
                toaster.clear();
            }
        }

        if let Some(sec) = active_overflow_section
            && !expanded_lists.peek().contains(&sec)
        {
            expanded_lists.write().insert(sec);
        }
    }));

    let mut logout_action = use_action(move |token: String| async move {
        let _ = logout(token).await;
        session.clear();
        Ok::<(), ServerFnError>(())
    });

    let perform_logout = use_callback(move |()| {
        logout_action.call(session.csrf_token().cloned());
    });

    let request_logout = {
        let confirm_unsaved = confirm_unsaved.clone();
        move || {
            confirm_unsaved.confirm(
                Some(NavigationGuardMessages {
                    title: "Discard unsaved changes and sign out?".to_owned(),
                    description: "You have unsaved changes in the console. Signing out now will discard them.".to_owned(),
                    stay_label: "Keep editing".to_owned(),
                    leave_label: "Discard & sign out".to_owned(),
                }),
                perform_logout,
            );
        }
    };

    let user_label = session.username().cloned();
    let user_initial = user_label
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('A');
    let active_section = route.section();
    let section_key = active_section.map_or("not-found", ConsoleSection::id);
    let section_title = active_section.map_or("Not found", ConsoleSection::title);
    let can_manage_nodes = data.can_manage_nodes().cloned();
    let studio_controls = studio.cloned();
    let is_studio_route = (active_section == Some(ConsoleSection::Devices)
        && studio_controls.is_some())
        || matches!(
            route,
            Route::ConsoleBundleNew {}
                | Route::ConsoleBundleDetail { .. }
                | Route::ConsoleRuleSetContents { .. }
        );

    let active_topbar = topbar.read().clone().filter(|state| state.route == route);
    let extra_crumbs = active_topbar
        .as_ref()
        .map(|state| state.extra_crumbs.clone())
        .unwrap_or_default();
    let crumb_status = active_topbar
        .as_ref()
        .and_then(|state| state.crumb_status.clone());
    let topbar_search = active_topbar
        .as_ref()
        .and_then(|state| state.search.clone());
    let overflow_actions = active_topbar
        .as_ref()
        .map(|state| state.overflow_actions.clone())
        .unwrap_or_default();
    let topbar_actions = active_topbar.map(|state| state.actions).unwrap_or_default();

    let has_sub_crumbs = !extra_crumbs.is_empty();
    let last_extra_idx = extra_crumbs.len().saturating_sub(1);
    let primary_split_idx = topbar_actions
        .iter()
        .position(|action| action.variant == ButtonVariant::Default)
        .unwrap_or(topbar_actions.len());

    let topbar_left = rsx! {
        div { class: "flex min-w-0 items-center gap-2.5",
            Breadcrumb {
                BreadcrumbItem { class: "hidden shrink-0 sm:inline-flex".to_owned(),
                    Link {
                        to: Route::Console {},
                        class: "ui-transition hover:text-foreground",
                        "Console"
                    }
                }
                BreadcrumbSeparator { class: "hidden sm:inline-flex".to_owned() }

                if has_sub_crumbs {
                    BreadcrumbItem { class: "shrink-0".to_owned(),
                        if let Some(sec) = active_section.filter(|s| *s != ConsoleSection::Overview) {
                            Link {
                                to: sec.index_route(),
                                class: "ui-transition hover:text-foreground",
                                h1 { class: "text-[13.5px] font-medium", "{section_title}" }
                            }
                        } else {
                            h1 { class: "text-[13.5px] font-medium text-muted-foreground",
                                "{section_title}"
                            }
                        }
                    }

                    for (idx, crumb) in extra_crumbs.iter().enumerate() {
                        Fragment { key: "crumb-{idx}",
                            BreadcrumbSeparator {}
                            BreadcrumbItem {
                                current: idx == last_extra_idx,
                                class: "truncate".to_owned(),
                                if let Some(target) = crumb.route.clone()
                                    && idx < last_extra_idx
                                {
                                    Link {
                                        to: target,
                                        class: "ui-transition truncate hover:text-foreground",
                                        "{crumb.label}"
                                    }
                                } else {
                                    span { class: "truncate", "{crumb.label}" }
                                }
                            }
                        }
                    }
                } else {
                    BreadcrumbItem { current: true, class: "truncate".to_owned(),
                        h1 { class: "truncate text-[13.5px] font-semibold tracking-tight text-foreground",
                            "{section_title}"
                        }
                    }
                }
            }

            if let Some(status) = crumb_status {
                {
                    let status_text_cls = match status.tone {
                        StatusTone::Warning => "text-warning",
                        StatusTone::Destructive => "text-destructive",
                        StatusTone::Success => "text-success",
                        StatusTone::Primary => "text-primary",
                        StatusTone::Neutral => "text-muted-foreground",
                    };

                    rsx! {
                        span { class: "hidden shrink-0 items-center gap-2 text-xs font-medium sm:inline-flex {status_text_cls}",
                            StatusDot { tone: status.tone }
                            "{status.label}"
                        }
                    }
                }
            }
        }
    };

    let render_topbar_action = |action: TopbarAction| {
        let on_click = action.on_click;
        let label = action.label;
        let compact = action.compact_on_mobile;
        let is_loading = action.loading;

        rsx! {
            Button {
                key: "{action.id}",
                variant: action.variant,
                size: ButtonSize::Sm,
                disabled: action.disabled,
                aria_label: compact.then(|| label.clone()),
                title: compact.then(|| label.clone()),
                class: if compact { "px-2 sm:px-3".to_owned() } else { String::new() },
                onclick: move |_| on_click.call(()),
                if is_loading {
                    Spinner { size: SpinnerSize::Sm }
                } else {
                    Icon { name: action.icon, size: IconSize::Sm }
                }
                if compact {
                    span { class: "hidden sm:inline", "{label}" }
                } else {
                    "{label}"
                }
            }
        }
    };

    let leading_actions: Vec<_> = topbar_actions[..primary_split_idx].to_vec();
    let trailing_actions: Vec<_> = topbar_actions[primary_split_idx..].to_vec();

    let topbar_right = rsx! {
        if let Some(search) = topbar_search {
            {
                let on_change = search.on_change;
                let has_val = !search.value.is_empty();
                let badge = search.badge;

                rsx! {
                    div {
                        class: "surface-input ui-transition hidden h-8 w-56 items-center gap-1.5 rounded-lg border border-border px-2.5 focus-within:border-primary/60 focus-within:ring-2 focus-within:ring-ring/20 md:flex lg:w-72",
                        Icon {
                            name: IconName::Radar,
                            size: IconSize::Sm,
                            class: if has_val { "text-primary".to_owned() } else { "text-muted-foreground".to_owned() },
                        }
                        input {
                            r#type: "text",
                            value: "{search.value}",
                            placeholder: "{search.placeholder}",
                            aria_label: "{search.aria_label}",
                            class: "min-w-0 flex-1 bg-transparent font-mono text-xs text-foreground placeholder:font-sans placeholder:text-muted-foreground focus:outline-none",
                            oninput: move |evt: FormEvent| on_change.call(evt.value()),
                        }
                        if let Some((badge_text, tone)) = badge {
                            {
                                let badge_cls = match tone {
                                    StatusTone::Primary => "bg-primary/15 text-primary border-primary/30",
                                    StatusTone::Success => "bg-success/15 text-success border-success/30",
                                    StatusTone::Destructive => "bg-destructive/15 text-destructive border-destructive/30",
                                    StatusTone::Warning => "bg-warning/15 text-warning border-warning/30",
                                    StatusTone::Neutral => "bg-secondary text-muted-foreground border-border",
                                };

                                rsx! {
                                    span { class: "shrink-0 rounded border px-1.5 py-0.5 text-[10.5px] font-semibold tabular-nums {badge_cls}",
                                        "{badge_text}"
                                    }
                                }
                            }
                        }
                        if has_val {
                            button {
                                r#type: "button",
                                aria_label: "Clear host test",
                                class: "ui-transition inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground hover:text-foreground",
                                onclick: move |_| on_change.call(String::new()),
                                Icon { name: IconName::Close, size: IconSize::Xs }
                            }
                        }
                    }
                }
            }
        }

        for action in leading_actions {
            {render_topbar_action(action)}
        }

        if !overflow_actions.is_empty() {
            DropdownMenu {
                aria_label: "More actions".to_owned(),
                for item in overflow_actions {
                    {
                        let on_click = item.on_click;
                        rsx! {
                            DropdownItem {
                                key: "{item.id}",
                                icon: Some(item.icon),
                                destructive: item.destructive,
                                disabled: item.disabled,
                                onclick: move |_| on_click.call(()),
                                "{item.label}"
                            }
                        }
                    }
                }
            }
        }

        for action in trailing_actions {
            {render_topbar_action(action)}
        }
    };

    let brand = rsx! {
        div { class: "flex items-center gap-2.5",
            div { class: "flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-primary/30 bg-primary/15 text-primary shadow-[inset_0_1px_0_rgba(255,255,255,0.14)]",
                Icon {
                    name: IconName::BrandSm,
                    size: IconSize::Md,
                }
            }
            div { class: "leading-tight",
                div { class: "text-[15px] font-semibold tracking-tight text-foreground", "buh" }
                div { class: "text-xs text-muted-foreground", "Edge console" }
            }
        }
    };

    let sections_state = sidebar_sections.read().clone();
    let expanded_lists_state = expanded_lists.read().clone();

    let mut toggle_section = move |sec: ConsoleSection| {
        let mut next = sidebar_sections.peek().clone();
        next.toggle(sec);
        persist_sidebar_sections(&next);
        sidebar_sections.set(next);
    };

    let mut toggle_list_expand = move |sec: ConsoleSection| {
        let mut next = expanded_lists.peek().clone();
        if !next.remove(&sec) {
            next.insert(sec);
        }
        expanded_lists.set(next);
    };

    let sidebar_top = rsx! {
        button {
            r#type: "button",
            class: "ui-transition flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border border-border bg-secondary/50 px-2.5 py-1.5 text-xs text-muted-foreground hover:border-border-strong hover:bg-secondary hover:text-foreground",
            onclick: move |_| {
                mobile_open.set(false);
                command_open.set(true);
            },
            span { class: "flex items-center gap-2 truncate",
                Icon { name: IconName::Command, size: IconSize::Sm }
                span { class: "truncate", "Quick jump…" }
            }
            Kbd { "⌘K" }
        }
    };

    let nodes_empty_action = if can_manage_nodes {
        SidebarEmptyAction {
            label: "New node".to_owned(),
            route: Route::ConsoleNodeNew {},
            is_create: true,
        }
    } else {
        SidebarEmptyAction {
            label: "No nodes discovered".to_owned(),
            route: Route::ConsoleNodes {},
            is_create: false,
        }
    };

    let is_overview_route = active_section == Some(ConsoleSection::Overview);

    let sidebar_nav = rsx! {
        Link {
            to: Route::Console {},
            class: sidebar_item_class(is_overview_route),
            Icon {
                name: IconName::Overview,
                size: IconSize::Md,
                class: if is_overview_route { "text-primary".to_owned() } else { String::new() },
            }
            span { class: "flex-1 truncate", "Overview" }
        }

        SidebarNavSection {
            section_id: ConsoleSection::Devices.id(),
            title: ConsoleSection::Devices.title().to_owned(),
            icon: IconName::Devices,
            section_route: Route::ConsoleDevices {},
            active: active_section == Some(ConsoleSection::Devices),
            expanded: sections_state.devices,
            show_all: expanded_lists_state.contains(&ConsoleSection::Devices),
            items: device_items,
            empty_action: SidebarEmptyAction {
                label: "New device".to_owned(),
                route: Route::ConsoleDeviceNew {},
                is_create: true,
            },
            on_toggle_expand: move |()| toggle_section(ConsoleSection::Devices),
            on_toggle_show_all: move |()| toggle_list_expand(ConsoleSection::Devices),
        }

        SidebarNavSection {
            section_id: ConsoleSection::Bundles.id(),
            title: ConsoleSection::Bundles.title().to_owned(),
            icon: IconName::Bundles,
            section_route: Route::ConsoleBundles {},
            active: active_section == Some(ConsoleSection::Bundles),
            expanded: sections_state.bundles,
            show_all: expanded_lists_state.contains(&ConsoleSection::Bundles),
            items: bundle_items,
            empty_action: SidebarEmptyAction {
                label: "New bundle".to_owned(),
                route: Route::ConsoleBundleNew {},
                is_create: true,
            },
            on_toggle_expand: move |()| toggle_section(ConsoleSection::Bundles),
            on_toggle_show_all: move |()| toggle_list_expand(ConsoleSection::Bundles),
        }

        SidebarNavSection {
            section_id: ConsoleSection::RuleSets.id(),
            title: ConsoleSection::RuleSets.title().to_owned(),
            icon: IconName::Sources,
            section_route: Route::ConsoleRuleSets {},
            active: active_section == Some(ConsoleSection::RuleSets),
            expanded: sections_state.rule_sets,
            show_all: expanded_lists_state.contains(&ConsoleSection::RuleSets),
            items: rule_set_items,
            empty_action: SidebarEmptyAction {
                label: "New rule set".to_owned(),
                route: Route::ConsoleRuleSetNew {},
                is_create: true,
            },
            on_toggle_expand: move |()| toggle_section(ConsoleSection::RuleSets),
            on_toggle_show_all: move |()| toggle_list_expand(ConsoleSection::RuleSets),
        }

        SidebarNavSection {
            section_id: ConsoleSection::Nodes.id(),
            title: ConsoleSection::Nodes.title().to_owned(),
            icon: IconName::Nodes,
            section_route: Route::ConsoleNodes {},
            active: active_section == Some(ConsoleSection::Nodes),
            expanded: sections_state.nodes,
            show_all: expanded_lists_state.contains(&ConsoleSection::Nodes),
            items: node_items,
            empty_action: nodes_empty_action,
            on_toggle_expand: move |()| toggle_section(ConsoleSection::Nodes),
            on_toggle_show_all: move |()| toggle_list_expand(ConsoleSection::Nodes),
        }
    };

    let request_logout_footer = request_logout.clone();
    let sidebar_footer = rsx! {
        div { class: "flex flex-col gap-2.5",
            ThemeToggle { class: "w-full".to_owned() }

            Item { class: "px-2.5 py-2".to_owned(),
                ItemMedia {
                    span {
                        aria_hidden: "true",
                        class: "flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-primary/30 bg-primary/15 text-xs font-semibold text-primary",
                        "{user_initial}"
                    }
                }
                ItemContent {
                    ItemTitle { class: "text-xs".to_owned(), "{user_label}" }
                }
                ItemActions {
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        class: "h-7 px-2 text-xs".to_owned(),
                        disabled: logout_action.pending(),
                        onclick: move |_| request_logout_footer(),
                        if logout_action.pending() {
                            Spinner { size: SpinnerSize::Xs }
                        } else {
                            Icon { name: IconName::SignOut, size: IconSize::Sm }
                        }
                        "Sign out"
                    }
                }
            }
        }
    };

    let is_command_open = *command_open.read();
    let command_entries = if is_command_open {
        build_command_entries(&data.read(), &user_label)
    } else {
        Vec::new()
    };

    let panel_outlet = rsx! {
        ErrorBoundary {
            key: "{section_key}",
            handle_error: |errors: ErrorContext| {
                let msg = errors
                    .error()
                    .map(|err| err.to_string())
                    .unwrap_or_else(|| "Failed to load panel.".to_owned());

                rsx! {
                    Alert { variant: AlertVariant::Destructive, "{msg}" }
                }
            },
            SuspenseBoundary {
                fallback: |_| rsx! {
                    div { class: "p-4 sm:p-6",
                        TableSkeleton { rows: 5, columns: 4 }
                    }
                },
                Outlet::<Route> {}
            }
        }
    };

    rsx! {
        AppShell {
            brand,
            sidebar_top: Some(sidebar_top),
            sidebar_nav,
            sidebar_footer,
            topbar_left,
            topbar_right,
            topbar_tools: studio_controls.map(|controls| rsx! { StudioToolbar { controls } }),
            full_bleed: is_studio_route,
            mobile_open: Some(mobile_open),
            div { class: if is_studio_route { "flex min-h-0 flex-1 flex-col" } else { "space-y-6" },
                {panel_outlet}
            }
        }

        CommandPalette {
            open: is_command_open,
            entries: command_entries,
            onopenchange: move |next| {
                if next {
                    mobile_open.set(false);
                }
                command_open.set(next);
            },
            onselect: move |id: String| match CommandAction::parse(&id) {
                Some(CommandAction::Navigate(target)) => {
                    nav.push(target);
                }
                Some(CommandAction::SetTheme(pref)) => {
                    theme.set(pref);
                    toaster.info(format!("Switched to {} theme.", pref.as_ref()));
                }
                Some(CommandAction::Logout) => {
                    request_logout();
                }
                None => {}
            },
        }

        Toaster {}
    }
}
