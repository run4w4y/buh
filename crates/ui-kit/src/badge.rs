use dioxus::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BadgeVariant {
    #[default]
    Default,
    Secondary,
    Outline,
    Success,
    Warning,
    Destructive,
}

impl BadgeVariant {
    fn class(self) -> &'static str {
        match self {
            Self::Default => "border-transparent bg-primary/15 text-primary",
            Self::Secondary => "border-border bg-secondary text-secondary-foreground",
            Self::Outline => "border-border text-foreground",
            Self::Success => "border-success/30 bg-success/15 text-success",
            Self::Warning => "border-warning/30 bg-warning/15 text-warning",
            Self::Destructive => "border-destructive/30 bg-destructive/15 text-destructive",
        }
    }
}

#[component]
pub fn Badge(
    #[props(default)] variant: BadgeVariant,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let classes = format!(
        "inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-xs font-medium transition-colors {} {class}",
        variant.class()
    );

    rsx! {
        span { class: "{classes}", {children} }
    }
}
