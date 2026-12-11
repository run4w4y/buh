use dioxus::prelude::*;

use crate::icon::{Icon, IconName, IconSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertVariant {
    #[default]
    Default,
    Destructive,
    Success,
}

impl AlertVariant {
    fn class(self) -> &'static str {
        match self {
            Self::Default => "glass-panel border-border text-foreground",
            Self::Destructive => {
                "border-destructive/35 bg-destructive/12 text-destructive backdrop-blur-md"
            }
            Self::Success => "border-success/35 bg-success/12 text-success backdrop-blur-md",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Default => IconName::Info,
            Self::Destructive => IconName::AlertCircle,
            Self::Success => IconName::CheckCircle,
        }
    }
}

#[component]
pub fn Alert(
    #[props(default)] variant: AlertVariant,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let classes = format!(
        "flex items-start gap-2.5 rounded-lg border px-4 py-2.5 text-sm {} {class}",
        variant.class()
    );

    rsx! {
        div {
            role: "alert",
            class: "{classes}",
            Icon { name: variant.icon(), size: IconSize::Md, class: "mt-0.5".to_owned() }
            div { class: "min-w-0 flex-1", {children} }
        }
    }
}
