use dioxus::prelude::*;

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::checkbox::Checkbox;
use crate::icon::{Icon, IconName, IconSize};
use crate::popover::{Popover, PopoverAlign};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    pub fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    pub fn aria_sort(self) -> &'static str {
        match self {
            Self::Asc => "ascending",
            Self::Desc => "descending",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnOption {
    pub id: String,
    pub label: String,
    pub visible: bool,
}

/// Frosted Obsidian Glass wrapper around a semantic HTML table.
///
/// Pass `flush: true` when embedding the table directly inside an existing `.glass-panel`
/// container to avoid nested card-in-card borders.
#[component]
pub fn DataTable(
    #[props(default)] flush: bool,
    #[props(default)] class: String,
    #[props(default)] footer: Option<Element>,
    children: Element,
) -> Element {
    let shell = if flush {
        "overflow-hidden border-t border-border"
    } else {
        "glass-panel overflow-hidden rounded-2xl border border-border"
    };

    rsx! {
        div { class: "{shell} {class}",
            div { class: "ui-scrollbar w-full overflow-x-auto",
                {children}
            }
            if let Some(foot) = footer {
                {foot}
            }
        }
    }
}

#[component]
pub fn DataTableToolbar(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "flex flex-wrap items-center justify-between gap-2.5 {class}",
            {children}
        }
    }
}

#[component]
pub fn Table(
    #[props(default)] aria_label: Option<String>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        table {
            aria_label: aria_label.as_deref(),
            class: "w-full caption-bottom border-collapse text-left text-[13px] {class}",
            {children}
        }
    }
}

#[component]
pub fn TableHeader(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        thead { class: "border-b border-border bg-secondary/40 {class}",
            {children}
        }
    }
}

#[component]
pub fn TableBody(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        tbody { class: "divide-y divide-border/70 {class}",
            {children}
        }
    }
}

#[component]
pub fn TableRow(
    #[props(default)] selected: bool,
    #[props(default)] muted: bool,
    #[props(default)] draggable: bool,
    #[props(default)] class: String,
    #[props(default)] onclick: Option<EventHandler<MouseEvent>>,
    #[props(default)] ondragstart: Option<EventHandler<DragEvent>>,
    #[props(default)] ondragover: Option<EventHandler<DragEvent>>,
    #[props(default)] ondrop: Option<EventHandler<DragEvent>>,
    #[props(default)] ondragend: Option<EventHandler<DragEvent>>,
    children: Element,
) -> Element {
    let selected_cls = if selected {
        "bg-primary/8 hover:bg-primary/12"
    } else {
        "hover:bg-secondary/40"
    };

    let muted_cls = if muted { "opacity-70" } else { "" };

    rsx! {
        tr {
            draggable: if draggable { Some("true") } else { None },
            "data-state": if selected { Some("selected") } else { None },
            class: "ui-transition {selected_cls} {muted_cls} {class}",
            onclick: move |evt| {
                if let Some(handler) = onclick {
                    handler.call(evt);
                }
            },
            ondragstart: move |evt| {
                if let Some(handler) = ondragstart {
                    handler.call(evt);
                }
            },
            ondragover: move |evt| {
                if let Some(handler) = ondragover {
                    handler.call(evt);
                }
            },
            ondrop: move |evt| {
                if let Some(handler) = ondrop {
                    handler.call(evt);
                }
            },
            ondragend: move |evt| {
                if let Some(handler) = ondragend {
                    handler.call(evt);
                }
            },
            {children}
        }
    }
}

#[component]
pub fn TableHead(
    #[props(default)] class: String,
    #[props(default)] aria_sort: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        th {
            scope: "col",
            aria_sort: aria_sort.as_deref(),
            class: "h-10 whitespace-nowrap px-4 text-left align-middle text-[11px] font-medium uppercase tracking-wider text-muted-foreground first:pl-4 last:pr-4 sm:first:pl-5 sm:last:pr-5 {class}",
            {children}
        }
    }
}

#[component]
pub fn DataTableSortHead(
    label: String,
    active: Option<SortDirection>,
    #[props(default)] align_right: bool,
    #[props(default)] class: String,
    onclick: EventHandler<()>,
) -> Element {
    let icon = match active {
        Some(SortDirection::Asc) => IconName::ArrowUp,
        Some(SortDirection::Desc) => IconName::ArrowDown,
        None => IconName::ArrowUpDown,
    };

    let justify = if align_right {
        "justify-end"
    } else {
        "justify-start"
    };
    let text_cls = if active.is_some() {
        "text-foreground"
    } else {
        "text-muted-foreground hover:text-foreground"
    };

    rsx! {
        TableHead {
            aria_sort: active.map(|dir| dir.aria_sort().to_owned()),
            class,
            button {
                r#type: "button",
                class: "ui-transition inline-flex w-full cursor-pointer items-center gap-1.5 uppercase tracking-wider {justify} {text_cls}",
                onclick: move |_| onclick.call(()),
                span { "{label}" }
                Icon {
                    name: icon,
                    size: IconSize::Xs,
                    class: if active.is_some() {
                        "text-primary".to_owned()
                    } else {
                        "opacity-55".to_owned()
                    },
                }
            }
        }
    }
}

#[component]
pub fn TableCell(
    #[props(default)] colspan: Option<u32>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        td {
            colspan: colspan.map(|n| n.to_string()),
            class: "px-4 py-3.5 align-middle first:pl-4 last:pr-4 sm:first:pl-5 sm:last:pr-5 {class}",
            {children}
        }
    }
}

/// Column visibility dropdown popover for DataTable toolbars.
#[component]
pub fn DataTableColumnToggle(
    columns: Vec<ColumnOption>,
    ontoggle: EventHandler<String>,
) -> Element {
    let mut open = use_signal(|| false);
    let is_open = *open.read();

    rsx! {
        Popover {
            open: is_open,
            onopenchange: move |next| open.set(next),
            align: PopoverAlign::End,
            content_class: "w-48 p-1.5".to_owned(),
            trigger: rsx! {
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    class: "h-9".to_owned(),
                    onclick: move |_| open.set(!is_open),
                    Icon { name: IconName::Columns, size: IconSize::Sm }
                    span { class: "hidden sm:inline", "Columns" }
                }
            },

            div { class: "space-y-0.5",
                div { class: "px-2 py-1 text-[11px] font-medium uppercase tracking-wider text-muted-foreground",
                    "Toggle columns"
                }

                for col in &columns {
                    {
                        let id_row = col.id.clone();
                        let id_cb = col.id.clone();

                        rsx! {
                            div {
                                key: "{col.id}",
                                class: "ui-transition flex cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-xs text-foreground hover:bg-accent",
                                onclick: move |_| ontoggle.call(id_row.clone()),
                                Checkbox {
                                    checked: col.visible,
                                    aria_label: format!("Show {} column", col.label),
                                    onchange: move |_| ontoggle.call(id_cb.clone()),
                                }
                                span { class: "truncate", "{col.label}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Footer pagination bar for DataTables with selection summary and page controls.
#[component]
pub fn DataTablePagination(
    total_items: usize,
    page: usize,
    page_size: usize,
    #[props(default)] selected_count: usize,
    onpagechange: EventHandler<usize>,
) -> Element {
    if total_items == 0 {
        return rsx! {};
    }

    let total_pages = total_items.div_ceil(page_size.max(1)).max(1);
    let current = page.min(total_pages.saturating_sub(1));
    let start = current * page_size + 1;
    let end = ((current + 1) * page_size).min(total_items);

    rsx! {
        div { class: "flex flex-wrap items-center justify-between gap-3 border-t border-border bg-secondary/25 px-4 py-2.5 text-xs text-muted-foreground sm:px-5",
            div { class: "flex items-center gap-2 tabular-nums",
                if selected_count > 0 {
                    span { class: "font-medium text-foreground",
                        "{selected_count} of {total_items} selected"
                    }
                } else {
                    span { "Showing {start}–{end} of {total_items}" }
                }
            }

            if total_pages > 1 {
                div { class: "flex items-center gap-2 tabular-nums",
                    span { "Page {current + 1} of {total_pages}" }
                    div { class: "flex items-center gap-1",
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Icon,
                            class: "h-7 w-7".to_owned(),
                            disabled: current == 0,
                            aria_label: Some("Previous page".to_owned()),
                            onclick: move |_| onpagechange.call(current.saturating_sub(1)),
                            Icon { name: IconName::ChevronLeft, size: IconSize::Sm }
                        }
                        Button {
                            variant: ButtonVariant::Outline,
                            size: ButtonSize::Icon,
                            class: "h-7 w-7".to_owned(),
                            disabled: current + 1 >= total_pages,
                            aria_label: Some("Next page".to_owned()),
                            onclick: move |_| onpagechange.call(current + 1),
                            Icon { name: IconName::ChevronRight, size: IconSize::Sm }
                        }
                    }
                }
            }
        }
    }
}
