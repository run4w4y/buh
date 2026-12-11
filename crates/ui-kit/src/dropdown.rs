use dioxus::core::current_scope_id;
use dioxus::prelude::*;

use crate::floating::{
    FloatingOptions, FloatingPlacement, ReferenceTarget, mount_floating, unmount_floating,
};
use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn DropdownMenu(
    aria_label: String,
    #[props(default)] align_left: bool,
    #[props(default)] trigger_class: String,
    #[props(default)] menu_class: String,
    children: Element,
) -> Element {
    let mut open = use_signal(|| false);
    let id = use_hook(|| current_scope_id().0);
    let trigger_id = format!("buh-dd-trigger-{id}");
    let menu_id = format!("buh-dd-menu-{id}");

    let trigger_active = if *open.read() {
        "border-primary/50 bg-primary/15 text-foreground"
    } else {
        "border-border bg-secondary/70 text-muted-foreground hover:border-border-strong hover:text-foreground"
    };

    rsx! {
        div { class: "relative inline-block",
            button {
                id: "{trigger_id}",
                r#type: "button",
                aria_label: "{aria_label}",
                aria_haspopup: "menu",
                aria_expanded: "{*open.read()}",
                class: "ui-transition inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg border {trigger_active} {trigger_class}",
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    let next = !*open.read();
                    open.set(next);
                },
                Icon { name: IconName::MoreHorizontal, size: IconSize::Md }
            }

            if *open.read() {
                DropdownPopover {
                    trigger_id: trigger_id.clone(),
                    menu_id,
                    align_left,
                    menu_class,
                    onclose: move |()| open.set(false),
                    {children}
                }
            }
        }
    }
}

#[component]
fn DropdownPopover(
    trigger_id: String,
    menu_id: String,
    align_left: bool,
    menu_class: String,
    onclose: EventHandler<()>,
    children: Element,
) -> Element {
    let cleanup_id = menu_id.clone();
    let mount_menu_id = menu_id.clone();
    let mount_trigger_id = trigger_id;

    let placement = if align_left {
        FloatingPlacement::BottomStart
    } else {
        FloatingPlacement::BottomEnd
    };

    use_drop(move || {
        unmount_floating(&cleanup_id);
    });

    rsx! {
        div {
            id: "{menu_id}",
            popover: "manual",
            role: "menu",
            class: "glass-popover animate-popover-in fixed inset-auto m-0 min-w-48 rounded-xl border border-border-strong p-1.5 text-card-foreground outline-none {menu_class}",
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();
                onclose.call(());
            },
            onmounted: move |_| {
                mount_floating(
                    FloatingOptions::builder()
                        .reference(ReferenceTarget::Id(mount_trigger_id.clone()))
                        .floating_id(mount_menu_id.clone())
                        .placement(placement)
                        .exclusive_group("dropdown")
                        .refocus_on_escape(true)
                        .build(),
                    onclose,
                );
            },
            {children}
        }
    }
}

#[component]
pub fn DropdownItem(
    #[props(default)] icon: Option<IconName>,
    #[props(default)] destructive: bool,
    #[props(default)] disabled: bool,
    #[props(default)] class: String,
    onclick: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    let tone = if destructive {
        "text-destructive hover:bg-destructive/15"
    } else {
        "text-foreground hover:bg-accent"
    };

    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            disabled,
            class: "ui-transition flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs font-medium disabled:pointer-events-none disabled:opacity-45 {tone} {class}",
            onclick: move |evt| onclick.call(evt),
            if let Some(name) = icon {
                Icon { name, size: IconSize::Sm }
            }
            span { class: "flex-1 truncate", {children} }
        }
    }
}

#[component]
pub fn DropdownSeparator() -> Element {
    rsx! {
        div { role: "separator", class: "my-1 h-px bg-border" }
    }
}
