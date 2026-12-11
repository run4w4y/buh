use std::any::type_name;
use std::fmt::Display;
use std::str::FromStr;

use dioxus::prelude::*;
use forms_core::{FieldBinding, use_form_field};
use strum::{EnumMessage, VariantArray};
use ui_kit::{
    Input, PasswordInput, Select, SelectContent, SelectGroup, SelectOption, SelectPosition,
    SelectSize, SelectTrigger, SelectValue, Switch, Textarea,
};

use crate::form::is_form_disabled;

fn resolve_field<V: 'static>(explicit: Option<FieldBinding<V>>, widget: &str) -> FieldBinding<V> {
    explicit.or_else(use_form_field::<V>).unwrap_or_else(|| {
        panic!(
            "{widget} requires either an explicit `field` prop or an enclosing `FormField` with value type `{}`",
            type_name::<V>()
        )
    })
}

fn control_disabled(explicit: bool) -> bool {
    explicit || is_form_disabled()
}

/// Bound text input supporting dual-mode binding (enclosing `FormField` context or explicit `field`).
#[component]
pub fn FormInput(
    #[props(default)] field: Option<FieldBinding<String>>,
    #[props(into, default)] id: Option<String>,
    #[props(into, default)] aria_label: Option<String>,
    #[props(into, default = "text".to_owned())] r#type: String,
    #[props(into, default)] placeholder: String,
    #[props(into, default)] autocomplete: Option<String>,
    #[props(into, default)] inputmode: Option<String>,
    #[props(default)] trim_on_blur: bool,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] class: String,
    #[props(default)] onchange: Option<EventHandler<String>>,
) -> Element {
    let binding = resolve_field(field, "FormInput");
    let invalid = binding.is_invalid();
    let is_disabled = control_disabled(disabled);
    let input_binding = binding.clone();
    let blur_binding = binding.clone();

    rsx! {
        Input {
            id,
            aria_label,
            r#type,
            value: binding.value(),
            placeholder,
            autocomplete,
            inputmode,
            required,
            disabled: is_disabled,
            readonly,
            invalid,
            class,
            oninput: move |evt: FormEvent| {
                let next = evt.value();
                input_binding.set(next.clone());

                if let Some(handler) = &onchange {
                    handler.call(next);
                }
            },
            onblur: move |_| {
                if trim_on_blur {
                    let current = blur_binding.value();
                    let trimmed = current.trim();

                    if trimmed != current {
                        blur_binding.set(trimmed.to_owned());
                    }
                }
            },
        }
    }
}

/// Bound textarea supporting dual-mode binding.
#[component]
pub fn FormTextarea(
    #[props(default)] field: Option<FieldBinding<String>>,
    #[props(into, default)] id: Option<String>,
    #[props(into, default)] aria_label: Option<String>,
    #[props(into, default)] placeholder: String,
    #[props(default)] rows: Option<u32>,
    #[props(default)] trim_on_blur: bool,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] class: String,
    #[props(default)] onchange: Option<EventHandler<String>>,
) -> Element {
    let binding = resolve_field(field, "FormTextarea");
    let invalid = binding.is_invalid();
    let is_disabled = control_disabled(disabled);
    let input_binding = binding.clone();
    let blur_binding = binding.clone();

    rsx! {
        Textarea {
            id,
            aria_label,
            value: binding.value(),
            placeholder,
            rows,
            required,
            disabled: is_disabled,
            readonly,
            invalid,
            class,
            oninput: move |evt: FormEvent| {
                let next = evt.value();
                input_binding.set(next.clone());

                if let Some(handler) = &onchange {
                    handler.call(next);
                }
            },
            onblur: move |_| {
                if trim_on_blur {
                    let current = blur_binding.value();
                    let trimmed = current.trim();

                    if trimmed != current {
                        blur_binding.set(trimmed.to_owned());
                    }
                }
            },
        }
    }
}

/// Bound password input with visibility toggle.
#[component]
pub fn FormPasswordInput(
    #[props(default)] field: Option<FieldBinding<String>>,
    #[props(into, default)] id: Option<String>,
    #[props(into, default)] aria_label: Option<String>,
    #[props(into, default)] placeholder: String,
    #[props(into, default)] autocomplete: Option<String>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(into, default)] class: String,
) -> Element {
    let binding = resolve_field(field, "FormPasswordInput");
    let invalid = binding.is_invalid();
    let is_disabled = control_disabled(disabled);
    let input_binding = binding.clone();

    rsx! {
        PasswordInput {
            id,
            aria_label,
            value: binding.value(),
            placeholder,
            autocomplete,
            required,
            disabled: is_disabled,
            invalid,
            class,
            oninput: move |evt: FormEvent| input_binding.set(evt.value()),
        }
    }
}

/// Bound numeric input for typed integer/float fields (`u16`, `u64`, `i32`, etc.).
///
/// Retains the user's raw text while invalid, registers a field parse error that blocks
/// submission, and automatically re-syncs when the form resets or saves.
#[component]
pub fn FormNumberInput<N: FromStr + Display + Copy + PartialEq + 'static>(
    #[props(default)] field: Option<FieldBinding<N>>,
    #[props(into, default)] id: Option<String>,
    #[props(into, default)] aria_label: Option<String>,
    #[props(into, default)] placeholder: String,
    #[props(into, default)] min: Option<String>,
    #[props(into, default)] max: Option<String>,
    #[props(into, default)] step: Option<String>,
    #[props(into, default = "Enter a valid number".to_owned())] invalid_message: String,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(default)] readonly: bool,
    #[props(into, default)] class: String,
) -> Element {
    let binding = resolve_field(field, "FormNumberInput");
    let mut raw = use_signal(|| binding.value().to_string());
    let mut synced_rev = use_signal(|| binding.revision());

    let rev = binding.revision();
    let sync_binding = binding.clone();
    use_effect(use_reactive!(|rev| {
        if *synced_rev.peek() != rev {
            synced_rev.set(rev);
            raw.set(sync_binding.value().to_string());
            sync_binding.clear_parse_error();
        }
    }));

    let drop_binding = binding.clone();
    use_drop(move || {
        drop_binding.clear_parse_error();
    });

    let invalid = binding.is_invalid();
    let is_disabled = control_disabled(disabled);
    let input_binding = binding.clone();

    rsx! {
        Input {
            id,
            aria_label,
            r#type: "number".to_owned(),
            inputmode: Some("numeric".to_owned()),
            value: raw.read().clone(),
            placeholder,
            min,
            max,
            step,
            required,
            disabled: is_disabled,
            readonly,
            invalid,
            class,
            oninput: move |evt: FormEvent| {
                let text = evt.value();
                raw.set(text.clone());

                match text.trim().parse::<N>() {
                    Ok(parsed) => {
                        input_binding.clear_parse_error();
                        input_binding.set(parsed);
                    }
                    Err(_) => {
                        input_binding.set_parse_error(Some(invalid_message.clone()));
                    }
                }
            },
        }
    }
}

/// Bound string [`ui_kit::Select`] container. Render [`ui_kit::SelectTrigger`] and
/// [`ui_kit::SelectContent`] as children.
#[component]
pub fn FormSelect(
    #[props(default)] field: Option<FieldBinding<String>>,
    #[props(default)] disabled: bool,
    #[props(into, default)] class: String,
    #[props(default)] onchange: Option<EventHandler<String>>,
    children: Element,
) -> Element {
    let binding = resolve_field(field, "FormSelect");
    let is_disabled = control_disabled(disabled);
    let change_binding = binding.clone();

    rsx! {
        Select {
            value: binding.value(),
            disabled: is_disabled,
            class,
            onchange: move |next: String| {
                change_binding.set(next.clone());

                if let Some(handler) = &onchange {
                    handler.call(next);
                }
            },
            {children}
        }
    }
}

/// Bound select dropdown for `strum`-derived enums (`VariantArray + EnumMessage + AsRef<str> + FromStr`).
#[component]
pub fn FormEnumSelect<
    E: VariantArray + EnumMessage + AsRef<str> + FromStr + Copy + PartialEq + 'static,
>(
    #[props(default)] field: Option<FieldBinding<E>>,
    #[props(into, default)] id: Option<String>,
    #[props(into, default)] aria_label: Option<String>,
    #[props(into, default)] placeholder: Option<String>,
    #[props(default)] size: SelectSize,
    #[props(default)] position: SelectPosition,
    #[props(default)] disabled: bool,
    #[props(into, default)] class: String,
    #[props(into, default)] trigger_class: String,
    #[props(default)] onchange: Option<EventHandler<E>>,
) -> Element {
    let binding = resolve_field(field, "FormEnumSelect");
    let current = binding.value();
    let current_label = current
        .get_message()
        .unwrap_or_else(|| current.as_ref())
        .to_owned();
    let is_disabled = control_disabled(disabled);
    let change_binding = binding.clone();

    rsx! {
        Select {
            value: current.as_ref().to_owned(),
            disabled: is_disabled,
            class,
            onchange: move |raw: String| {
                if let Ok(parsed) = raw.parse::<E>() {
                    change_binding.set(parsed);

                    if let Some(handler) = &onchange {
                        handler.call(parsed);
                    }
                }
            },
            SelectTrigger {
                id,
                aria_label: aria_label.clone(),
                size,
                class: trigger_class,
                SelectValue { label: current_label, placeholder }
            }
            SelectContent { position,
                SelectGroup { aria_label,
                    for variant in E::VARIANTS {
                        SelectOption {
                            key: "{variant.as_ref()}",
                            value: variant.as_ref().to_owned(),
                            {variant.get_message().unwrap_or_else(|| variant.as_ref())}
                        }
                    }
                }
            }
        }
    }
}

/// Bound toggle switch for `bool` fields.
#[component]
pub fn FormSwitch(
    #[props(default)] field: Option<FieldBinding<bool>>,
    #[props(into, default)] id: Option<String>,
    #[props(default)] disabled: bool,
    #[props(into, default)] aria_label: String,
    #[props(into, default)] class: String,
    #[props(default)] onchange: Option<EventHandler<bool>>,
) -> Element {
    let binding = resolve_field(field, "FormSwitch");
    let is_disabled = control_disabled(disabled);
    let change_binding = binding.clone();

    rsx! {
        Switch {
            id,
            checked: binding.value(),
            disabled: is_disabled,
            aria_label,
            class,
            onchange: move |next: bool| {
                change_binding.set(next);

                if let Some(handler) = &onchange {
                    handler.call(next);
                }
            },
        }
    }
}
