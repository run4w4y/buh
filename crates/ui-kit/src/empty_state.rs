use dioxus::prelude::*;

use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn EmptyState(
    icon: IconName,
    title: String,
    #[props(default)] description: Option<String>,
    #[props(default)] class: String,
    #[props(default)] action: Option<Element>,
) -> Element {
    rsx! {
        div {
            class: "glass-panel flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-border-strong px-6 py-12 text-center {class}",
            div { class: "flex h-12 w-12 items-center justify-center rounded-xl border border-border bg-secondary/60 text-muted-foreground",
                Icon { name: icon, size: IconSize::Xl }
            }
            div { class: "max-w-md space-y-1",
                p { class: "text-sm font-semibold tracking-tight text-foreground", "{title}" }
                if let Some(desc) = description {
                    p { class: "text-xs leading-relaxed text-muted-foreground", "{desc}" }
                }
            }
            if let Some(act) = action {
                div { class: "pt-1", {act} }
            }
        }
    }
}
