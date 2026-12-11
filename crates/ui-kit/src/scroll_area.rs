use dioxus::prelude::*;

#[component]
pub fn ScrollArea(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "ui-scrollbar overflow-auto {class}", {children} }
    }
}
