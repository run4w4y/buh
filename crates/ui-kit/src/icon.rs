use dioxus::prelude::*;

include!(concat!(env!("OUT_DIR"), "/icons_generated.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconSize {
    /// 12px (`h-3 w-3`) — checkbox tick and compact inline badges.
    Xs,
    /// 14px (`h-3.5 w-3.5`) — buttons, tabs, and theme toggle controls.
    Sm,
    /// 16px (`h-4 w-4`) — sidebar navigation, alerts, and section anchors.
    #[default]
    Md,
    /// 28px (`h-7 w-7`) — sidebar brand mark.
    Brand,
    /// 32px (`h-8 w-8`) — empty-state illustrations.
    Xl,
    /// 40px (`h-10 w-10`) — login card brand mark.
    Hero,
}

impl IconSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs => "h-3 w-3",
            Self::Sm => "h-3.5 w-3.5",
            Self::Md => "h-4 w-4",
            Self::Brand => "h-7 w-7",
            Self::Xl => "h-8 w-8",
            Self::Hero => "h-10 w-10",
        }
    }
}

#[component]
pub fn Icon(
    name: IconName,
    #[props(default)] size: IconSize,
    #[props(default)] class: String,
    #[props(default)] label: Option<String>,
) -> Element {
    let classes = format!("shrink-0 {} {class}", size.class());
    let shapes = render_shapes(name);

    if let Some(aria_label) = label {
        return rsx! {
            svg {
                class: "{classes}",
                view_box: name.view_box(),
                fill: "none",
                role: "img",
                "aria-label": "{aria_label}",
                "focusable": "false",
                {shapes}
            }
        };
    }

    rsx! {
        svg {
            class: "{classes}",
            view_box: name.view_box(),
            fill: "none",
            "aria-hidden": "true",
            "focusable": "false",
            {shapes}
        }
    }
}
