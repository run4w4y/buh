use dioxus::prelude::*;

#[component]
pub fn SegmentedTabs(
    aria_label: String,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        div {
            role: "tablist",
            aria_label: "{aria_label}",
            class: "inline-flex items-center rounded-lg border border-border bg-secondary/60 p-0.5 {class}",
            {children}
        }
    }
}

#[component]
pub fn SegmentedTab(
    active: bool,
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
            role: "tab",
            aria_selected: "{active}",
            class: "ui-transition inline-flex cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium {state} {class}",
            onclick: move |evt| onclick.call(evt),
            {children}
        }
    }
}
