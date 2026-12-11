use dioxus::prelude::*;

use crate::field::resolve_control_attrs;

#[component]
pub fn Switch(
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
    let track = if checked { "bg-primary" } else { "bg-input" };
    let thumb = if checked {
        "translate-x-4"
    } else {
        "translate-x-0"
    };

    rsx! {
        button {
            r#type: "button",
            role: "switch",
            id: attrs.id.as_deref(),
            aria_checked: "{checked}",
            aria_label: if aria_label.is_empty() { None } else { Some(aria_label.as_str()) },
            aria_describedby: attrs.aria_describedby.as_deref(),
            aria_invalid: if attrs.invalid { Some("true") } else { None },
            "data-invalid": if attrs.invalid { Some("") } else { None },
            "data-field-path": attrs.field_path.as_deref(),
            disabled: attrs.disabled,
            class: "peer inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 {track} {class}",
            onclick: move |_| onchange.call(!checked),
            onblur: move |evt| {
                if let Some(handler) = &onblur {
                    handler.call(evt.clone());
                }

                if let Some(field_blur) = &attrs.field_on_blur {
                    field_blur.call(evt);
                }
            },
            span {
                class: "pointer-events-none block h-4 w-4 rounded-full bg-background shadow-xs ring-0 transition-transform {thumb}",
            }
        }
    }
}
