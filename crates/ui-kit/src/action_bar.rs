use dioxus::prelude::*;

#[component]
pub fn ActionBar(message: String, #[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "pointer-events-none fixed inset-x-0 bottom-5 z-40 flex justify-center px-4 lg:left-60",
            div {
                class: "glass-dock animate-dock-in pointer-events-auto flex max-w-full flex-wrap items-center gap-3 rounded-xl border border-border-strong py-2 pl-4 pr-2.5 {class}",
                div { class: "flex items-center gap-2 text-xs font-medium text-foreground",
                    span { "{message}" }
                }
                div { class: "flex items-center gap-2", {children} }
            }
        }
    }
}
