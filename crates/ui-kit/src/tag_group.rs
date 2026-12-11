use dioxus::prelude::*;

use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn TagGroup(aria_label: String, #[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div {
            role: "list",
            aria_label: "{aria_label}",
            class: "flex flex-wrap items-center gap-1.5 {class}",
            {children}
        }
    }
}

#[component]
pub fn Tag(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div {
            role: "listitem",
            class: "ui-transition inline-flex h-7 max-w-full items-center gap-1.5 rounded-lg border border-border bg-card/75 pl-2.5 pr-1 text-xs text-foreground {class}",
            {children}
        }
    }
}

#[component]
pub fn TagRemoveButton(
    aria_label: String,
    #[props(default)] class: String,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_label: "{aria_label}",
            class: "ui-transition inline-flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring {class}",
            onclick: move |evt| onclick.call(evt),
            Icon { name: IconName::Close, size: IconSize::Xs }
        }
    }
}
