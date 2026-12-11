use dioxus::prelude::*;

use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn Breadcrumb(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        nav {
            aria_label: "Breadcrumb",
            class: "min-w-0 {class}",
            ol { class: "flex min-w-0 items-center gap-1.5 text-[13.5px]",
                {children}
            }
        }
    }
}

#[component]
pub fn BreadcrumbItem(
    #[props(default)] current: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let tone = if current {
        "font-semibold tracking-tight text-foreground"
    } else {
        "text-muted-foreground"
    };

    rsx! {
        li {
            aria_current: if current { Some("page") } else { None },
            class: "inline-flex min-w-0 items-center {tone} {class}",
            {children}
        }
    }
}

#[component]
pub fn BreadcrumbSeparator(#[props(default)] class: String) -> Element {
    rsx! {
        li {
            aria_hidden: "true",
            class: "inline-flex shrink-0 items-center text-muted-foreground/60 {class}",
            Icon { name: IconName::ChevronRight, size: IconSize::Xs }
        }
    }
}
