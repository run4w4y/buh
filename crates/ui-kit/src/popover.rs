use dioxus::core::current_scope_id;
use dioxus::prelude::*;

use crate::floating::{
    FloatingOptions, FloatingPlacement, ReferenceTarget, mount_floating, unmount_floating,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopoverAlign {
    #[default]
    Start,
    End,
}

#[component]
pub fn Popover(
    open: bool,
    onopenchange: EventHandler<bool>,
    #[props(default)] align: PopoverAlign,
    #[props(default)] above: bool,
    #[props(default)] class: String,
    #[props(default)] content_class: String,
    trigger: Element,
    children: Element,
) -> Element {
    let id = use_hook(|| current_scope_id().0);
    let trigger_id = format!("buh-pop-trigger-{id}");
    let panel_id = format!("buh-pop-panel-{id}");

    let placement = match (above, align) {
        (false, PopoverAlign::Start) => FloatingPlacement::BottomStart,
        (false, PopoverAlign::End) => FloatingPlacement::BottomEnd,
        (true, PopoverAlign::Start) => FloatingPlacement::TopStart,
        (true, PopoverAlign::End) => FloatingPlacement::TopEnd,
    };

    rsx! {
        div {
            id: "{trigger_id}",
            class: "relative inline-block {class}",
            {trigger}

            if open {
                PopoverSurface {
                    trigger_id: trigger_id.clone(),
                    panel_id,
                    placement,
                    content_class,
                    onclose: move |()| onopenchange.call(false),
                    {children}
                }
            }
        }
    }
}

#[component]
fn PopoverSurface(
    trigger_id: String,
    panel_id: String,
    placement: FloatingPlacement,
    content_class: String,
    onclose: EventHandler<()>,
    children: Element,
) -> Element {
    let cleanup_id = panel_id.clone();
    let mount_trigger_id = trigger_id;
    let mount_panel_id = panel_id.clone();

    use_drop(move || {
        unmount_floating(&cleanup_id);
    });

    rsx! {
        div {
            id: "{panel_id}",
            popover: "manual",
            class: "glass-popover animate-popover-in fixed inset-auto m-0 min-w-56 rounded-xl border border-border-strong p-2 text-card-foreground outline-none {content_class}",
            onclick: move |evt: MouseEvent| evt.stop_propagation(),
            onmounted: move |_| {
                mount_floating(
                    FloatingOptions::builder()
                        .reference(ReferenceTarget::Id(mount_trigger_id.clone()))
                        .floating_id(mount_panel_id.clone())
                        .placement(placement)
                        .build(),
                    onclose,
                );
            },
            {children}
        }
    }
}
