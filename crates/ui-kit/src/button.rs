use dioxus::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    Default,
    Secondary,
    Outline,
    Ghost,
    Destructive,
    Success,
    Warning,
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonSize {
    #[default]
    Default,
    Sm,
    Lg,
    Icon,
    IconSm,
}

impl ButtonVariant {
    fn class(self) -> &'static str {
        match self {
            Self::Default => "btn-primary-obsidian text-primary-foreground",
            Self::Secondary => {
                "border border-border bg-secondary text-secondary-foreground hover:border-border-strong hover:bg-secondary/80"
            }
            Self::Outline => {
                "border border-border bg-secondary/45 text-foreground hover:border-border-strong hover:bg-secondary"
            }
            Self::Ghost => "text-muted-foreground hover:bg-secondary hover:text-foreground",
            Self::Destructive => {
                "bg-destructive text-destructive-foreground shadow-xs hover:bg-destructive/90"
            }
            Self::Success => "bg-success text-primary-foreground shadow-xs hover:bg-success/90",
            Self::Warning => "bg-warning text-primary-foreground shadow-xs hover:bg-warning/90",
            Self::Link => "text-primary underline-offset-4 hover:underline",
        }
    }
}

impl ButtonSize {
    fn class(self) -> &'static str {
        match self {
            Self::Default => "h-9 gap-2 rounded-lg px-3.5 text-[13px]",
            Self::Sm => "h-8 gap-1.5 rounded-lg px-3 text-xs",
            Self::Lg => "h-10 gap-2 rounded-lg px-5 text-sm",
            Self::Icon => "h-9 w-9 rounded-lg",
            Self::IconSm => "h-7 w-7 rounded-md text-xs",
        }
    }
}

#[component]
pub fn Button(
    #[props(default)] variant: ButtonVariant,
    #[props(default)] size: ButtonSize,
    #[props(default = "button".to_owned())] r#type: String,
    #[props(into, default)] form: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] title: Option<String>,
    #[props(default)] class: String,
    onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    let base = "ui-transition inline-flex shrink-0 cursor-pointer items-center justify-center whitespace-nowrap font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-45";
    let classes = format!("{base} {} {} {class}", variant.class(), size.class());

    rsx! {
        button {
            r#type: "{r#type}",
            form: form.as_deref(),
            disabled,
            aria_label: aria_label.as_deref(),
            title: title.as_deref(),
            class: "{classes}",
            onclick: move |evt| {
                if let Some(handler) = &onclick {
                    handler.call(evt);
                }
            },
            {children}
        }
    }
}
