use dioxus::prelude::*;

#[component]
pub fn ToggleGroup(
    aria_label: String,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        div {
            role: "group",
            aria_label: "{aria_label}",
            class: "inline-flex items-center rounded-lg border border-border bg-secondary/60 p-0.5 {class}",
            {children}
        }
    }
}

#[component]
pub fn ToggleGroupItem(
    active: bool,
    #[props(default)] disabled: bool,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] class: String,
    onclick: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    let state = if active {
        "bg-card text-foreground shadow-xs ring-1 ring-inset ring-border-strong"
    } else {
        "text-muted-foreground hover:text-foreground"
    };

    rsx! {
        button {
            r#type: "button",
            aria_pressed: "{active}",
            aria_label: aria_label.as_deref(),
            disabled,
            class: "ui-transition inline-flex cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium disabled:pointer-events-none disabled:opacity-45 {state} {class}",
            onclick: move |evt| onclick.call(evt),
            {children}
        }
    }
}

#[component]
pub fn ButtonGroup(
    #[props(default)] aria_label: Option<String>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        div {
            role: "group",
            aria_label: aria_label.as_deref(),
            class: "inline-flex items-stretch [&>*:not(:first-child)]:-ml-px [&>*:not(:first-child)]:rounded-l-none [&>*:not(:last-child)]:rounded-r-none [&>*]:focus-within:z-10 [&>*]:focus-visible:z-10 {class}",
            {children}
        }
    }
}

#[component]
pub(crate) fn ButtonGroupText(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        span {
            class: "inline-flex h-8 items-center gap-1.5 rounded-lg border border-border bg-secondary/55 px-2.5 text-xs font-medium text-foreground whitespace-nowrap {class}",
            {children}
        }
    }
}
