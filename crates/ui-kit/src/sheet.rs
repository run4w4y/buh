use dioxus::prelude::*;

use crate::hooks::use_scroll_lock;
use crate::icon::{Icon, IconName, IconSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SheetSize {
    #[default]
    Md,
    Lg,
    Xl,
}

impl SheetSize {
    fn class(self) -> &'static str {
        match self {
            Self::Md => "max-w-lg",
            Self::Lg => "max-w-2xl",
            Self::Xl => "max-w-4xl",
        }
    }
}

#[component]
pub fn Sheet(
    #[props(default)] size: SheetSize,
    #[props(default)] class: String,
    onclose: EventHandler<()>,
    children: Element,
) -> Element {
    let width = size.class();
    use_scroll_lock(true);

    rsx! {
        div {
            class: "fixed inset-0 z-50 flex justify-end bg-black/55 backdrop-blur-xs",
            tabindex: "-1",
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    onclose.call(());
                }
            },
            onclick: move |_| onclose.call(()),
            div {
                role: "dialog",
                aria_modal: "true",
                class: "glass-sheet animate-sheet-in relative flex h-full w-full flex-col border-l border-border-strong text-card-foreground {width} {class}",
                onclick: move |evt| evt.stop_propagation(),
                {children}
            }
        }
    }
}

#[component]
pub fn SheetHeader(
    #[props(default)] class: String,
    onclose: Option<EventHandler<()>>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "flex shrink-0 items-start justify-between gap-4 border-b border-border px-6 py-4 {class}",
            div { class: "min-w-0 flex-1 space-y-1", {children} }
            if let Some(handler) = onclose {
                button {
                    r#type: "button",
                    aria_label: "Close",
                    class: "ui-transition inline-flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-transparent text-muted-foreground hover:border-border hover:bg-secondary hover:text-foreground",
                    onclick: move |_| handler.call(()),
                    Icon { name: IconName::Close, size: IconSize::Md }
                }
            }
        }
    }
}

#[component]
pub fn SheetTitle(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        h2 { class: "text-base font-semibold tracking-tight text-foreground {class}", {children} }
    }
}

#[component]
pub fn SheetDescription(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        p { class: "text-xs text-muted-foreground {class}", {children} }
    }
}

#[component]
pub fn SheetBody(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "min-h-0 flex-1 overflow-y-auto px-6 py-5 {class}", {children} }
    }
}

#[component]
pub fn SheetFooter(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-border px-6 py-3.5 {class}",
            {children}
        }
    }
}
