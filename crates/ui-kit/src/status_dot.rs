use dioxus::prelude::*;

use crate::tooltip::{Tooltip, TooltipSide};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusTone {
    #[default]
    Neutral,
    Primary,
    Success,
    Warning,
    Destructive,
}

impl StatusTone {
    fn class(self) -> &'static str {
        match self {
            Self::Neutral => "bg-muted-foreground/45",
            Self::Primary => {
                "bg-primary shadow-[0_0_8px_color-mix(in_srgb,var(--primary)_55%,transparent)]"
            }
            Self::Success => {
                "bg-success shadow-[0_0_8px_color-mix(in_srgb,var(--success)_55%,transparent)]"
            }
            Self::Warning => {
                "bg-warning shadow-[0_0_8px_color-mix(in_srgb,var(--warning)_55%,transparent)]"
            }
            Self::Destructive => {
                "bg-destructive shadow-[0_0_8px_color-mix(in_srgb,var(--destructive)_55%,transparent)]"
            }
        }
    }
}

#[component]
pub fn StatusDot(
    #[props(default)] tone: StatusTone,
    #[props(default)] tooltip: Option<String>,
    #[props(default)] tooltip_side: TooltipSide,
    #[props(default)] class: String,
) -> Element {
    let dot = tone.class();

    if let Some(tip) = tooltip {
        return rsx! {
            Tooltip { content: tip.clone(), side: tooltip_side,
                span {
                    tabindex: 0,
                    role: "img",
                    aria_label: "{tip}",
                    class: "inline-flex shrink-0 cursor-default items-center justify-center -m-1 rounded-full p-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    span {
                        aria_hidden: "true",
                        class: "inline-block h-2 w-2 shrink-0 rounded-full {dot} {class}",
                    }
                }
            }
        };
    }

    rsx! {
        span {
            aria_hidden: "true",
            class: "inline-block h-2 w-2 shrink-0 rounded-full {dot} {class}",
        }
    }
}
