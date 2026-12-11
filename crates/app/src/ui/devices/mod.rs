mod card;
mod page;
mod preview_dialog;
pub(crate) mod server;
mod share_dialog;

use std::collections::BTreeMap;

use dioxus::prelude::*;
use domain::{DevicePreset, DevicePreview, DeviceShareInfo, DeviceSummary, RuleEngine};
use strum::{AsRefStr, EnumString};
use ui_kit::{
    ActionBar, AddonAlign, AlertDialog, AlertDialogDescription, AlertDialogFooter,
    AlertDialogHeader, AlertDialogTitle, Button, ButtonSize, ButtonVariant, Checkbox, ColumnOption,
    DataTable, DataTableColumnToggle, DataTablePagination, DataTableSortHead, DataTableToolbar,
    EmptyState, FilterBuilder, FilterChips, FilterField, FilterOption, FilterRule,
    FilterToggleButton, Icon, IconName, IconSize, InputGroup, InputGroupAddon, InputGroupInput,
    SortDirection, Table, TableBody, TableHead, TableHeader, TableRow, active_filter_count,
    use_toaster,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt, SessionState, SessionStateStoreExt};
use crate::ui::table_state::{TABLE_PAGE_SIZE, paginate_slice, use_table_state};
use crate::ui::topbar::{TopbarAction, TopbarOverride, use_topbar};

use self::card::DeviceRow;
use self::preview_dialog::DevicePreviewSheet;
use self::server::{
    delete_device, get_device_share, list_device_summaries, preview_device_config,
    rotate_device_credentials, rotate_device_subscription, toggle_device,
};

pub use self::page::{DeviceDetailPage, DeviceNewPage};
pub(crate) use self::share_dialog::DeviceShareSheet;

#[derive(Clone, Copy, PartialEq, Eq, Default, AsRefStr, EnumString)]
#[strum(serialize_all = "snake_case")]
enum DeviceSortColumn {
    #[default]
    Name,
    Client,
    LastSeen,
}

fn device_filter_fields(
    client_options: Vec<FilterOption>,
    enabled_count: usize,
    disabled_count: usize,
    desktop_count: usize,
    mobile_count: usize,
) -> Vec<FilterField> {
    vec![
        FilterField::multi_select("client", "Client", client_options).with_icon(IconName::FileCode),
        FilterField::select(
            "status",
            "Status",
            vec![
                FilterOption::new("enabled", "Enabled", Some(enabled_count)),
                FilterOption::new("disabled", "Disabled", Some(disabled_count)),
            ],
        )
        .with_icon(IconName::CheckCircle),
        FilterField::select(
            "preset",
            "Preset",
            vec![
                FilterOption::new("desktop", "Desktop", Some(desktop_count)),
                FilterOption::new("mobile", "Mobile", Some(mobile_count)),
            ],
        )
        .with_icon(IconName::PresetDesktop),
        FilterField::text("note", "Note", "Contains…").with_icon(IconName::Pencil),
    ]
}

#[derive(Clone, PartialEq)]
pub(super) enum DeviceModal {
    Share(DeviceShareInfo),
    Preview {
        device_id: String,
        name: String,
        preview: DevicePreview,
    },
}

#[derive(Clone, PartialEq)]
pub(super) enum DeviceConfirm {
    Delete { id: String, name: String },
    RotateUrl { id: String, name: String },
    RotateCreds { id: String, name: String },
}

#[component]
pub(super) fn DeviceOverlays(
    modal: Signal<Option<DeviceModal>>,
    confirm: Signal<Option<DeviceConfirm>>,
    formats: Vec<domain::ClientFormatInfo>,
    delete_pending: bool,
    rotate_sub_pending: bool,
    rotate_cred_pending: bool,
    on_delete: EventHandler<(String, String)>,
    on_rotate_sub: EventHandler<String>,
    on_rotate_cred: EventHandler<String>,
) -> Element {
    let mut modal = modal;
    let mut confirm = confirm;

    rsx! {
        match modal.read().clone() {
            Some(DeviceModal::Share(info)) => rsx! {
                DeviceShareSheet {
                    info,
                    onclose: move |_| modal.set(None),
                }
            },
            Some(DeviceModal::Preview {
                device_id,
                name,
                preview,
            }) => rsx! {
                DevicePreviewSheet {
                    device_id,
                    name,
                    initial_preview: preview,
                    formats,
                    onclose: move |_| modal.set(None),
                }
            },
            None => rsx! {},
        }

        match confirm.read().clone() {
            Some(DeviceConfirm::Delete { id, name }) => rsx! {
                AlertDialog { oncancel: move |_| confirm.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle { "Delete device `{name}`?" }
                        AlertDialogDescription {
                            "This permanently removes the device profile and revokes its Xray and Hysteria credentials on edge nodes."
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
                            disabled: delete_pending,
                            onclick: move |_| on_delete.call((id.clone(), name.clone())),
                            "Delete device"
                        }
                    }
                }
            },
            Some(DeviceConfirm::RotateUrl { id, name }) => rsx! {
                AlertDialog { oncancel: move |_| confirm.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle { "Rotate subscription URL for `{name}`?" }
                        AlertDialogDescription {
                            "The previous subscription link will stop working immediately. Re-import the new link or QR code on this device."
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
                            variant: ButtonVariant::Warning,
                            size: ButtonSize::Sm,
                            disabled: rotate_sub_pending,
                            onclick: move |_| on_rotate_sub.call(id.clone()),
                            "Rotate URL"
                        }
                    }
                }
            },
            Some(DeviceConfirm::RotateCreds { id, name }) => rsx! {
                AlertDialog { oncancel: move |_| confirm.set(None),
                    AlertDialogHeader {
                        AlertDialogTitle { "Rotate credentials for `{name}`?" }
                        AlertDialogDescription {
                            "Generates a fresh Xray UUID and Hysteria 2 password. Existing connections will drop until the client refreshes its subscription."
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
                            variant: ButtonVariant::Warning,
                            size: ButtonSize::Sm,
                            disabled: rotate_cred_pending,
                            onclick: move |_| on_rotate_cred.call(id.clone()),
                            "Rotate credentials"
                        }
                    }
                }
            },
            None => rsx! {},
        }
    }
}

#[component]
pub fn DevicesPanel() -> Element {
    let nav = use_navigator();
    let mut cache = use_context::<ConsoleCache>();
    let session = use_context::<Store<SessionState>>();
    let mut toaster = use_toaster();
    let mut modal = use_signal(|| Option::<DeviceModal>::None);
    let mut confirm = use_signal(|| Option::<DeviceConfirm>::None);

    // Refresh last-seen timestamps in the background without flashing a table skeleton.
    use_effect(move || {
        spawn(async move {
            if let Ok(fresh) = list_device_summaries().await {
                cache.set_devices(fresh);
            }
        });
    });

    let initial_schema = use_hook(|| {
        let initial_client_opts: Vec<FilterOption> = cache
            .data
            .client_formats()
            .read()
            .iter()
            .map(|fmt| FilterOption::new(fmt.id.clone(), fmt.id.clone(), None))
            .collect();
        device_filter_fields(initial_client_opts, 0, 0, 0, 0)
    });
    let mut table = use_table_state::<DeviceSortColumn>(true, &initial_schema);
    let mut selected_ids = use_signal(Vec::<String>::new);

    let mut show_client = use_signal(|| true);
    let mut show_routing = use_signal(|| true);
    let mut show_last_seen = use_signal(|| true);

    let on_add_device = use_callback(move |()| {
        nav.push(Route::ConsoleDeviceNew {});
    });

    use_topbar(TopbarOverride {
        actions: vec![TopbarAction {
            id: "add-device",
            label: "Add device".to_owned(),
            icon: IconName::Plus,
            variant: ButtonVariant::Default,
            disabled: false,
            loading: false,
            compact_on_mobile: false,
            on_click: on_add_device,
        }],
        ..TopbarOverride::new(Route::ConsoleDevices {})
    });

    let mut toggle_action = use_action(move |id: String, enabled: bool| async move {
        let csrf = session.csrf_token().cloned();

        match toggle_device(csrf, id, enabled).await {
            Ok(updated) => {
                cache.upsert_device(DeviceSummary::from(&updated));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut bulk_toggle_action = use_action(move |ids: Vec<String>, enabled: bool| async move {
        let csrf = session.csrf_token().cloned();
        let count = ids.len();

        for id in ids {
            match toggle_device(csrf.clone(), id, enabled).await {
                Ok(updated) => cache.upsert_device(DeviceSummary::from(&updated)),
                Err(err) => {
                    toaster.error(err.to_string());
                    return Err(err);
                }
            }
        }

        selected_ids.set(Vec::new());
        let verb = if enabled { "Enabled" } else { "Disabled" };
        toaster.success(format!("{verb} {count} device(s)."));
        Ok(())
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
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let mut delete_action = use_action(move |id: String, name: String| async move {
        let csrf = session.csrf_token().cloned();

        match delete_device(csrf, id.clone()).await {
            Ok(()) => {
                cache.remove_device(&id);
                confirm.set(None);
                selected_ids.with_mut(|list| list.retain(|item| item != &id));
                toaster.success(format!("Deleted device `{name}`."));
                Ok(())
            }
            Err(err) => {
                toaster.error(err.to_string());
                Err(err)
            }
        }
    });

    let formats = cache.data.client_formats().cloned();
    let (total_count, enabled_count, filter_fields) = {
        let devices_store = cache.data.devices();
        let all_devices = devices_store.read();
        let total = all_devices.len();
        let enabled = all_devices.iter().filter(|d| d.enabled).count();
        let disabled = total.saturating_sub(enabled);
        let desktop = all_devices
            .iter()
            .filter(|d| d.preset == DevicePreset::Desktop)
            .count();
        let mobile = total.saturating_sub(desktop);

        let mut format_counts = BTreeMap::<String, usize>::new();
        for dev in all_devices.iter() {
            *format_counts.entry(dev.client_format.clone()).or_insert(0) += 1;
        }

        let mut client_options: Vec<FilterOption> = formats
            .iter()
            .map(|fmt| {
                FilterOption::new(
                    fmt.id.clone(),
                    fmt.id.clone(),
                    Some(format_counts.get(&fmt.id).copied().unwrap_or(0)),
                )
            })
            .collect();

        for (fmt_id, count) in &format_counts {
            if !client_options.iter().any(|opt| opt.value == *fmt_id) {
                client_options.push(FilterOption::new(
                    fmt_id.clone(),
                    fmt_id.clone(),
                    Some(*count),
                ));
            }
        }

        (
            total,
            enabled,
            device_filter_fields(client_options, enabled, disabled, desktop, mobile),
        )
    };

    let needle = table.query.read().trim().to_ascii_lowercase();
    let current_rules = table.filter_rules.read().clone();
    let active_rules_count = active_filter_count(&current_rules);

    let filtered = use_memo(move || {
        let devices_store = cache.data.devices();
        let all_devices = devices_store.read();
        let needle = table.query.read().trim().to_ascii_lowercase();
        let current_rules = table.filter_rules.read();
        let active_sort_col = *table.sort_col.read();
        let active_sort_dir = *table.sort_dir.read();

        let mut list: Vec<DeviceSummary> = all_devices
            .iter()
            .filter(|dev| {
                for rule in current_rules.iter() {
                    let matched = match rule.field.as_str() {
                        "client" => rule.matches_single(&dev.client_format),
                        "status" => {
                            let status = if dev.enabled { "enabled" } else { "disabled" };
                            rule.matches_single(status)
                        }
                        "preset" => {
                            let preset = match dev.preset {
                                DevicePreset::Desktop => "desktop",
                                DevicePreset::Mobile => "mobile",
                            };
                            rule.matches_single(preset)
                        }
                        "note" => rule.matches_single(&dev.note),
                        _ => true,
                    };

                    if !matched {
                        return false;
                    }
                }

                if needle.is_empty() {
                    return true;
                }

                dev.name.to_ascii_lowercase().contains(&needle)
                    || dev.note.to_ascii_lowercase().contains(&needle)
                    || dev.client_format.to_ascii_lowercase().contains(&needle)
                    || dev
                        .included_refs
                        .iter()
                        .any(|name| name.to_ascii_lowercase().contains(&needle))
            })
            .cloned()
            .collect();

        list.sort_by(|a, b| {
            let ord = match active_sort_col {
                DeviceSortColumn::Name => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase()),
                DeviceSortColumn::Client => a
                    .client_format
                    .to_ascii_lowercase()
                    .cmp(&b.client_format.to_ascii_lowercase())
                    .then_with(|| {
                        a.name
                            .to_ascii_lowercase()
                            .cmp(&b.name.to_ascii_lowercase())
                    }),
                DeviceSortColumn::LastSeen => a.last_seen_at.cmp(&b.last_seen_at),
            };

            match active_sort_dir {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            }
        });

        list
    });

    let filtered_ref = filtered.read();
    let filtered_total = filtered_ref.len();
    let (current_page, page_slice) = paginate_slice(&filtered_ref, *table.page.read());

    let current_selected = selected_ids.read().clone();
    let page_ids: Vec<String> = page_slice.iter().map(|d| d.id.clone()).collect();
    let all_page_selected =
        !page_ids.is_empty() && page_ids.iter().all(|id| current_selected.contains(id));

    let has_active_filters = !needle.is_empty() || active_rules_count > 0;

    let column_options = vec![
        ColumnOption {
            id: "client".to_owned(),
            label: "Client".to_owned(),
            visible: *show_client.read(),
        },
        ColumnOption {
            id: "routing".to_owned(),
            label: "Routing".to_owned(),
            visible: *show_routing.read(),
        },
        ColumnOption {
            id: "last_seen".to_owned(),
            label: "Last seen".to_owned(),
            visible: *show_last_seen.read(),
        },
    ];

    rsx! {
        div { class: "space-y-4",
            if total_count > 0 {
                DataTableToolbar {
                    div { class: "flex flex-1 flex-wrap items-center gap-2",
                        InputGroup { class: "w-full sm:max-w-xs".to_owned(),
                            InputGroupAddon { align: AddonAlign::Start,
                                Icon { name: IconName::Search, size: IconSize::Sm }
                            }
                            InputGroupInput {
                                value: "{table.query}",
                                aria_label: Some("Filter devices".to_owned()),
                                placeholder: "Filter by name, note, or client…".to_owned(),
                                oninput: move |evt: FormEvent| {
                                    table.query.set(evt.value());
                                    table.page.set(0);
                                },
                            }
                            if !needle.is_empty() {
                                InputGroupAddon { align: AddonAlign::End,
                                    button {
                                        r#type: "button",
                                        aria_label: "Clear search",
                                        class: "inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded text-muted-foreground hover:text-foreground",
                                        onclick: move |_| {
                                            table.query.set(String::new());
                                            table.page.set(0);
                                        },
                                        Icon { name: IconName::Close, size: IconSize::Xs }
                                    }
                                }
                            }
                        }

                        FilterToggleButton {
                            open: *table.filters_open.read(),
                            active_count: active_rules_count,
                            onclick: move |()| {
                                let next = !*table.filters_open.peek();
                                table.filters_open.set(next);
                            },
                        }

                        if has_active_filters {
                            Button {
                                variant: ButtonVariant::Ghost,
                                size: ButtonSize::Sm,
                                onclick: move |_| table.clear_filters(),
                                Icon { name: IconName::Close, size: IconSize::Xs }
                                "Reset"
                            }
                        }
                    }

                    div { class: "flex items-center gap-2.5",
                        span { class: "hidden text-xs text-muted-foreground tabular-nums md:inline",
                            "{enabled_count} of {total_count} enabled"
                        }
                        DataTableColumnToggle {
                            columns: column_options,
                            ontoggle: move |col_id: String| match col_id.as_str() {
                                "client" => {
                                    let next = !*show_client.peek();
                                    show_client.set(next);
                                }
                                "routing" => {
                                    let next = !*show_routing.peek();
                                    show_routing.set(next);
                                }
                                "last_seen" => {
                                    let next = !*show_last_seen.peek();
                                    show_last_seen.set(next);
                                }
                                _ => {}
                            },
                        }
                    }
                }

                if *table.filters_open.read() {
                    FilterBuilder {
                        fields: filter_fields.clone(),
                        rules: current_rules.clone(),
                        onchange: move |next: Vec<FilterRule>| {
                            table.filter_rules.set(next);
                            table.page.set(0);
                        },
                    }
                } else if active_rules_count > 0 {
                    FilterChips {
                        fields: filter_fields.clone(),
                        rules: current_rules.clone(),
                        onedit: Some(EventHandler::new(move |()| table.filters_open.set(true))),
                        onchange: move |next: Vec<FilterRule>| {
                            table.filter_rules.set(next);
                            table.page.set(0);
                        },
                    }
                }
            }

            if total_count == 0 {
                EmptyState {
                    icon: IconName::EmptyDevices,
                    title: "No devices yet".to_owned(),
                    description: Some(
                        "Add a desktop, mobile, or VR device to generate a Mihomo, sing-box, Happ, or URI subscription with dedicated Xray and Hysteria 2 credentials.".to_owned(),
                    ),
                    action: Some(rsx! {
                        Button {
                            onclick: move |_| {
                                nav.push(Route::ConsoleDeviceNew {});
                            },
                            Icon { name: IconName::Plus, size: IconSize::Sm }
                            "Add device"
                        }
                    }),
                }
            } else if filtered_total == 0 {
                EmptyState {
                    icon: IconName::EmptySearch,
                    title: "No matching devices".to_owned(),
                    description: Some("Try adjusting your search query or filters.".to_owned()),
                    action: Some(rsx! {
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Sm,
                            onclick: move |_| table.clear_filters(),
                            Icon { name: IconName::Close, size: IconSize::Sm }
                            "Clear filters"
                        }
                    }),
                }
            } else {
                DataTable {
                    footer: Some(rsx! {
                        DataTablePagination {
                            total_items: filtered_total,
                            page: current_page,
                            page_size: TABLE_PAGE_SIZE,
                            selected_count: current_selected.len(),
                            onpagechange: move |next| table.page.set(next),
                        }
                    }),
                    Table { aria_label: Some("Devices".to_owned()),
                            TableHeader {
                                TableRow {
                                    TableHead { class: "w-10 pr-0".to_owned(),
                                        Checkbox {
                                            checked: all_page_selected,
                                            aria_label: "Select all devices on page".to_owned(),
                                            onchange: move |checked| {
                                                let ids = page_ids.clone();
                                                selected_ids.with_mut(|list| {
                                                    if checked {
                                                        for id in ids {
                                                            if !list.contains(&id) {
                                                                list.push(id);
                                                            }
                                                        }
                                                    } else {
                                                        list.retain(|id| !ids.contains(id));
                                                    }
                                                });
                                            },
                                        }
                                    }
                                    DataTableSortHead {
                                        label: "Device".to_owned(),
                                        active: table.sort_direction_for(DeviceSortColumn::Name),
                                        onclick: move |()| table.toggle_sort(DeviceSortColumn::Name),
                                    }
                                    if *show_client.read() {
                                        DataTableSortHead {
                                            label: "Client".to_owned(),
                                            active: table.sort_direction_for(DeviceSortColumn::Client),
                                            onclick: move |()| table.toggle_sort(DeviceSortColumn::Client),
                                        }
                                    }
                                    if *show_routing.read() {
                                        TableHead { "Routing" }
                                    }
                                    if *show_last_seen.read() {
                                        DataTableSortHead {
                                            label: "Last seen".to_owned(),
                                            active: table.sort_direction_for(DeviceSortColumn::LastSeen),
                                            onclick: move |()| table.toggle_sort(DeviceSortColumn::LastSeen),
                                        }
                                    }
                                    TableHead { class: "text-right".to_owned(), "Actions" }
                                }
                            }

                            TableBody {
                                for dev in page_slice {
                                    {
                                        let is_selected = current_selected.contains(&dev.id);
                                        let supports_rules = formats
                                            .iter()
                                            .find(|f| f.id == dev.client_format)
                                            .is_none_or(|f| {
                                                f.capabilities.rules.engine != RuleEngine::None
                                            });
                                        let id_sel = dev.id.clone();
                                        let id_toggle = dev.id.clone();
                                        let id_share = dev.id.clone();
                                        let id_preview = dev.id.clone();
                                        let name_preview = dev.name.clone();
                                        let id_edit = dev.id.clone();
                                        let id_rot_sub = dev.id.clone();
                                        let name_rot_sub = dev.name.clone();
                                        let id_rot_cred = dev.id.clone();
                                        let name_rot_cred = dev.name.clone();
                                        let id_del = dev.id.clone();
                                        let name_del = dev.name.clone();

                                        rsx! {
                                            DeviceRow {
                                                key: "{dev.id}",
                                                device: dev,
                                                selected: is_selected,
                                                supports_rules,
                                                show_client: *show_client.read(),
                                                show_routing: *show_routing.read(),
                                                show_last_seen: *show_last_seen.read(),
                                                onselect: move |checked| {
                                                    let id = id_sel.clone();
                                                    selected_ids.with_mut(|list| {
                                                        if checked {
                                                            if !list.contains(&id) {
                                                                list.push(id);
                                                            }
                                                        } else {
                                                            list.retain(|item| item != &id);
                                                        }
                                                    });
                                                },
                                                ontoggle: move |enabled| {
                                                    toggle_action.call(id_toggle.clone(), enabled);
                                                },
                                                onshare: move |_| {
                                                    share_action.call(id_share.clone());
                                                },
                                                onpreview: move |_| {
                                                    preview_action.call(
                                                        id_preview.clone(),
                                                        name_preview.clone(),
                                                    );
                                                },
                                                onedit: move |_| {
                                                    nav.push(Route::ConsoleDeviceDetail {
                                                        id: id_edit.clone(),
                                                    });
                                                },
                                                onrotate_url: move |_| {
                                                    confirm.set(Some(DeviceConfirm::RotateUrl {
                                                        id: id_rot_sub.clone(),
                                                        name: name_rot_sub.clone(),
                                                    }));
                                                },
                                                onrotate_creds: move |_| {
                                                    confirm.set(Some(DeviceConfirm::RotateCreds {
                                                        id: id_rot_cred.clone(),
                                                        name: name_rot_cred.clone(),
                                                    }));
                                                },
                                                ondelete: move |_| {
                                                    confirm.set(Some(DeviceConfirm::Delete {
                                                        id: id_del.clone(),
                                                        name: name_del.clone(),
                                                    }));
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

            if !current_selected.is_empty() {
                ActionBar {
                    message: format!("{} selected", current_selected.len()),
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        disabled: bulk_toggle_action.pending(),
                        onclick: move |_| {
                            bulk_toggle_action.call(selected_ids.read().clone(), true);
                        },
                        Icon { name: IconName::CheckMd, size: IconSize::Sm }
                        "Enable"
                    }
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        disabled: bulk_toggle_action.pending(),
                        onclick: move |_| {
                            bulk_toggle_action.call(selected_ids.read().clone(), false);
                        },
                        Icon { name: IconName::ActionReject, size: IconSize::Sm }
                        "Disable"
                    }
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Sm,
                        onclick: move |_| selected_ids.set(Vec::new()),
                        Icon { name: IconName::Close, size: IconSize::Sm }
                        "Clear"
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
