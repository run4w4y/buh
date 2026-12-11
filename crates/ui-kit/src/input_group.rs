use dioxus::prelude::*;

use crate::field::{FieldContext, resolve_control_attrs, use_field_context};
use crate::hooks::use_clipboard;
use crate::icon::{Icon, IconName, IconSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddonAlign {
    #[default]
    Start,
    End,
}

#[component]
pub fn InputGroup(
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let ctx = use_field_context();
    let is_invalid = invalid.unwrap_or_else(|| ctx.as_ref().is_some_and(FieldContext::is_invalid));
    let border_tone = if is_invalid {
        "border-destructive focus-within:border-destructive focus-within:ring-destructive/30"
    } else {
        "border-input focus-within:border-primary/60 focus-within:ring-ring/35"
    };

    rsx! {
        div {
            "data-invalid": if is_invalid { Some("") } else { None },
            class: "ui-transition surface-input flex h-9 w-full items-center overflow-hidden rounded-lg border text-[13.5px] text-foreground focus-within:ring-2 {border_tone} {class}",
            {children}
        }
    }
}

#[component]
pub fn InputGroupAddon(
    #[props(default)] align: AddonAlign,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let pad = match align {
        AddonAlign::Start => "pl-2.5 pr-1",
        AddonAlign::End => "pl-1 pr-1.5",
    };

    rsx! {
        div { class: "flex shrink-0 items-center gap-1 text-muted-foreground {pad} {class}",
            {children}
        }
    }
}

#[component]
pub fn InputGroupInput(
    value: String,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default = "text".to_owned())] r#type: String,
    #[props(default)] placeholder: String,
    #[props(default)] autocomplete: Option<String>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    oninput: Option<EventHandler<FormEvent>>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let attrs = resolve_control_attrs(id, invalid, required, disabled, aria_describedby);

    rsx! {
        input {
            id: attrs.id.as_deref(),
            aria_label: aria_label.as_deref(),
            aria_describedby: attrs.aria_describedby.as_deref(),
            aria_invalid: if attrs.invalid { Some("true") } else { None },
            "data-invalid": if attrs.invalid { Some("") } else { None },
            "data-field-path": attrs.field_path.as_deref(),
            r#type: "{r#type}",
            value: "{value}",
            placeholder: "{placeholder}",
            autocomplete: autocomplete.as_deref(),
            required: attrs.required,
            disabled: attrs.disabled,
            readonly,
            class: "h-full min-w-0 flex-1 bg-transparent px-2.5 py-1.5 text-[13.5px] text-foreground placeholder:text-muted-foreground/75 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50 {class}",
            oninput: move |evt| {
                if let Some(handler) = &oninput {
                    handler.call(evt);
                }
            },
            onblur: move |evt| {
                if let Some(handler) = &onblur {
                    handler.call(evt.clone());
                }

                if let Some(field_blur) = &attrs.field_on_blur {
                    field_blur.call(evt);
                }
            },
        }
    }
}

#[component]
pub fn CopyInput(
    value: String,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default = "Copy".to_owned())] copy_label: String,
    #[props(default = "Copied".to_owned())] copied_label: String,
    #[props(default)] class: String,
    #[props(default)] oncopy: Option<EventHandler<()>>,
) -> Element {
    let mut clipboard = use_clipboard();
    let is_copied = clipboard.copied();
    let value_for_copy = value.clone();

    rsx! {
        InputGroup { class,
            InputGroupInput {
                id,
                aria_label,
                value,
                readonly: true,
                class: "font-mono text-xs".to_owned(),
            }
            InputGroupAddon { align: AddonAlign::End,
                button {
                    r#type: "button",
                    class: if is_copied {
                        "ui-transition inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-success/35 bg-success/12 px-2.5 text-xs font-medium text-success"
                    } else {
                        "ui-transition inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-border bg-secondary/80 px-2.5 text-xs font-medium text-foreground hover:border-border-strong hover:bg-secondary"
                    },
                    onclick: move |_| {
                        clipboard.copy(value_for_copy.clone());
                        if let Some(handler) = &oncopy {
                            handler.call(());
                        }
                    },
                    Icon {
                        name: if is_copied { IconName::CheckMd } else { IconName::Copy },
                        size: IconSize::Sm,
                    }
                    span {
                        if is_copied { "{copied_label}" } else { "{copy_label}" }
                    }
                }
            }
        }
    }
}

#[component]
pub fn PasswordInput(
    value: String,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default)] placeholder: String,
    #[props(default)] autocomplete: Option<String>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    oninput: Option<EventHandler<FormEvent>>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let mut visible = use_signal(|| false);
    let is_visible = *visible.read();
    let ctx = use_field_context();
    let is_disabled = disabled || ctx.as_ref().is_some_and(FieldContext::is_disabled);

    rsx! {
        InputGroup { invalid, class,
            InputGroupInput {
                id,
                aria_label,
                aria_describedby,
                r#type: if is_visible { "text".to_owned() } else { "password".to_owned() },
                value,
                placeholder,
                autocomplete,
                required,
                disabled: is_disabled,
                invalid,
                oninput,
                onblur,
            }
            InputGroupAddon { align: AddonAlign::End,
                button {
                    r#type: "button",
                    disabled: is_disabled,
                    aria_label: "Toggle visibility",
                    aria_pressed: "{is_visible}",
                    class: "ui-transition inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground disabled:pointer-events-none disabled:opacity-45",
                    onclick: move |_| visible.set(!is_visible),
                    Icon {
                        name: if is_visible { IconName::EyeOff } else { IconName::Eye },
                        size: IconSize::Sm,
                    }
                }
            }
        }
    }
}
