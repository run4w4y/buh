use dioxus::prelude::*;

#[component]
pub fn Item(
    #[props(default)] active: bool,
    #[props(default)] class: String,
    #[props(default)] onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    let state = if active {
        "border-primary/40 bg-primary/12 text-foreground"
    } else {
        "border-border bg-secondary/45 text-foreground hover:border-border-strong hover:bg-secondary/75"
    };

    let cursor = if onclick.is_some() {
        "cursor-pointer"
    } else {
        ""
    };

    rsx! {
        div {
            class: "ui-transition flex items-center gap-3 rounded-xl border px-3 py-2.5 {state} {cursor} {class}",
            onclick: move |evt| {
                if let Some(handler) = &onclick {
                    handler.call(evt);
                }
            },
            {children}
        }
    }
}

#[component]
pub fn ItemMedia(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "flex shrink-0 items-center justify-center {class}", {children} }
    }
}

#[component]
pub fn ItemContent(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "min-w-0 flex-1 space-y-0.5 {class}", {children} }
    }
}

#[component]
pub fn ItemTitle(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "flex items-center gap-2 truncate text-[13px] font-medium text-foreground {class}",
            {children}
        }
    }
}

#[component]
pub fn ItemActions(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "flex shrink-0 items-center gap-1.5 {class}", {children} }
    }
}
