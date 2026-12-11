use dioxus::prelude::*;

use crate::field::resolve_control_attrs;
use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn Checkbox(
    checked: bool,
    #[props(default)] id: Option<String>,
    #[props(default)] disabled: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] aria_label: String,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default)] class: String,
    onchange: EventHandler<bool>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let attrs = resolve_control_attrs(id, invalid, false, disabled, aria_describedby);
    let state = if checked { "checked" } else { "unchecked" };
    let visual = if attrs.invalid {
        if checked {
            "border-destructive bg-destructive text-destructive-foreground"
        } else {
            "border-destructive bg-background text-transparent"
        }
    } else if checked {
        "border-primary bg-primary text-primary-foreground"
    } else {
        "border-input bg-background text-transparent hover:border-ring/70"
    };

    rsx! {
        button {
            r#type: "button",
            role: "checkbox",
            id: attrs.id.as_deref(),
            aria_checked: "{checked}",
            aria_label: if aria_label.is_empty() { None } else { Some(aria_label.as_str()) },
            aria_describedby: attrs.aria_describedby.as_deref(),
            aria_invalid: if attrs.invalid { Some("true") } else { None },
            "data-state": "{state}",
            "data-invalid": if attrs.invalid { Some("") } else { None },
            "data-field-path": attrs.field_path.as_deref(),
            disabled: attrs.disabled,
            class: "inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-[4px] border shadow-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50 {visual} {class}",
            onclick: move |evt| {
                evt.stop_propagation();
                onchange.call(!checked);
            },
            onblur: move |evt| {
                if let Some(handler) = &onblur {
                    handler.call(evt.clone());
                }

                if let Some(field_blur) = &attrs.field_on_blur {
                    field_blur.call(evt);
                }
            },
            if checked {
                Icon { name: IconName::Check, size: IconSize::Xs }
            }
        }
    }
}
