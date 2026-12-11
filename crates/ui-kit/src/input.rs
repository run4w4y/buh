use dioxus::prelude::*;

use crate::field::resolve_control_attrs;

#[component]
pub fn Label(
    #[props(default)] r#for: Option<String>,
    #[props(default)] invalid: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let tone = if invalid {
        "text-destructive"
    } else {
        "text-muted-foreground"
    };

    rsx! {
        label {
            r#for: r#for.as_deref(),
            class: "block text-xs font-medium {tone} {class}",
            {children}
        }
    }
}

#[component]
pub fn Input(
    value: String,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default = "text".to_owned())] r#type: String,
    #[props(default)] placeholder: String,
    #[props(default)] autocomplete: Option<String>,
    #[props(default)] inputmode: Option<String>,
    #[props(default)] min: Option<String>,
    #[props(default)] max: Option<String>,
    #[props(default)] step: Option<String>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    oninput: Option<EventHandler<FormEvent>>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let attrs = resolve_control_attrs(id, invalid, required, disabled, aria_describedby);
    let border_tone = if attrs.invalid {
        "border-destructive focus-visible:border-destructive focus-visible:ring-destructive/30"
    } else {
        "border-input focus-visible:border-primary/60 focus-visible:ring-ring/35"
    };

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
            inputmode: inputmode.as_deref(),
            min: min.as_deref(),
            max: max.as_deref(),
            step: step.as_deref(),
            required: attrs.required,
            disabled: attrs.disabled,
            readonly,
            class: "ui-transition surface-input flex h-9 w-full rounded-lg border px-3 py-1.5 text-[13.5px] text-foreground placeholder:text-muted-foreground/75 focus-visible:outline-none focus-visible:ring-2 disabled:cursor-not-allowed disabled:opacity-50 {border_tone} {class}",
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
pub fn Textarea(
    value: String,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default)] placeholder: String,
    #[props(default)] rows: Option<u32>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    oninput: Option<EventHandler<FormEvent>>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let attrs = resolve_control_attrs(id, invalid, required, disabled, aria_describedby);
    let border_tone = if attrs.invalid {
        "border-destructive focus-visible:border-destructive focus-visible:ring-destructive/30"
    } else {
        "border-input focus-visible:border-primary/60 focus-visible:ring-ring/35"
    };

    rsx! {
        textarea {
            id: attrs.id.as_deref(),
            aria_label: aria_label.as_deref(),
            aria_describedby: attrs.aria_describedby.as_deref(),
            aria_invalid: if attrs.invalid { Some("true") } else { None },
            "data-invalid": if attrs.invalid { Some("") } else { None },
            "data-field-path": attrs.field_path.as_deref(),
            value: "{value}",
            placeholder: "{placeholder}",
            rows: rows.map(|r| r.to_string()),
            required: attrs.required,
            disabled: attrs.disabled,
            readonly,
            class: "ui-transition surface-input flex min-h-24 w-full rounded-lg border px-3 py-2 text-xs text-foreground placeholder:text-muted-foreground/75 focus-visible:outline-none focus-visible:ring-2 disabled:cursor-not-allowed disabled:opacity-50 {border_tone} {class}",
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
