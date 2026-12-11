use dioxus::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpinnerSize {
    Xs,
    #[default]
    Sm,
    Md,
    Lg,
}

impl SpinnerSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs => "h-3 w-3",
            Self::Sm => "h-3.5 w-3.5",
            Self::Md => "h-4 w-4",
            Self::Lg => "h-6 w-6",
        }
    }
}

#[component]
pub fn Spinner(
    #[props(default)] size: SpinnerSize,
    #[props(default)] class: String,
    #[props(default)] label: Option<String>,
) -> Element {
    let dim = size.class();
    let aria_label = label.unwrap_or_else(|| "Loading".to_owned());

    rsx! {
        svg {
            class: "shrink-0 animate-spin {dim} {class}",
            view_box: "0 0 16 16",
            fill: "none",
            role: "status",
            "aria-label": "{aria_label}",
            circle {
                cx: "8",
                cy: "8",
                r: "6",
                stroke: "currentColor",
                stroke_width: "1.75",
                stroke_opacity: "0.22",
            }
            path {
                d: "M14 8A6 6 0 0 0 8 2",
                stroke: "currentColor",
                stroke_width: "1.75",
                stroke_linecap: "round",
            }
        }
    }
}
