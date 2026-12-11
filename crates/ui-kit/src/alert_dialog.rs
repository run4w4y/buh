use dioxus::prelude::*;

use crate::hooks::use_scroll_lock;

#[component]
pub fn AlertDialog(
    #[props(default)] class: String,
    #[props(default)] overlay_class: String,
    oncancel: EventHandler<()>,
    children: Element,
) -> Element {
    use_scroll_lock(true);

    let z_class = if overlay_class.is_empty() { "z-50" } else { "" };

    rsx! {
        div {
            class: "fixed inset-0 {z_class} flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs {overlay_class}",
            tabindex: "-1",
            onmounted: move |evt| {
                spawn(async move {
                    let _ = evt.set_focus(true).await;
                });
            },
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    oncancel.call(());
                }
            },
            div {
                role: "alertdialog",
                aria_modal: "true",
                class: "glass-popover animate-popover-in relative w-full max-w-md rounded-xl border border-border-strong p-6 text-card-foreground {class}",
                onclick: move |evt| evt.stop_propagation(),
                {children}
            }
        }
    }
}

#[component]
pub fn AlertDialogHeader(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "space-y-2 {class}", {children} }
    }
}

#[component]
pub fn AlertDialogTitle(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        h2 { class: "text-base font-semibold leading-snug tracking-tight text-card-foreground {class}",
            {children}
        }
    }
}

#[component]
pub fn AlertDialogDescription(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        p { class: "text-[13px] leading-relaxed text-muted-foreground {class}",
            {children}
        }
    }
}

#[component]
pub fn AlertDialogFooter(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        div { class: "mt-5 flex flex-wrap items-center justify-end gap-2 {class}",
            {children}
        }
    }
}
