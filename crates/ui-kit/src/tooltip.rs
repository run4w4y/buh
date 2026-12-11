use dioxus::core::current_scope_id;
use dioxus::prelude::*;
use strum::IntoStaticStr;

use crate::floating::init_tooltips;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum TooltipSide {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

#[component]
pub fn Tooltip(
    content: String,
    #[props(default)] side: TooltipSide,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let tooltip_id = use_hook(|| format!("buh-tip-{}", current_scope_id().0));
    let side_str: &'static str = side.into();

    use_effect(init_tooltips);

    rsx! {
        span {
            "data-buh-tooltip-trigger": "{tooltip_id}",
            "data-buh-tooltip-side": "{side_str}",
            class: "relative inline-flex max-w-full items-center {class}",
            {children}
            span {
                id: "{tooltip_id}",
                popover: "manual",
                role: "tooltip",
                "data-buh-tooltip": "true",
                class: "glass-popover animate-popover-in pointer-events-none fixed inset-auto m-0 w-max max-w-72 rounded-lg border border-border-strong px-2.5 py-1.5 text-[11.5px] font-normal leading-snug text-card-foreground",
                "{content}"
            }
        }
    }
}
