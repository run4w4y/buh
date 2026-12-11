use dioxus::prelude::*;
use forms_core::{FormHandle, use_form_controller};
use ui_kit::{Alert, AlertVariant, Field};

pub use ui_kit::{
    FieldDescription as FormDescription, FieldError as FormMessage, FieldLabel as FormLabel,
};

use crate::FieldBinding;

/// Synchronous submission/disabled state provided by [`Form`] so SSR and hydrated renders
/// immediately disable controls without waiting for an effect tick.
#[derive(Clone, Copy)]
pub(crate) struct FormRenderState {
    submitting: ReadSignal<bool>,
    disabled: ReadSignal<bool>,
}

pub(crate) fn is_form_disabled() -> bool {
    try_use_context::<FormRenderState>()
        .is_some_and(|state| *state.submitting.read() || *state.disabled.read())
}

/// Root form container that renders `<form novalidate>`, wires submission validation,
/// prevents double submission, and provides [`forms_core::FormController`] to descendants.
#[component]
pub fn Form<T: Clone + PartialEq + 'static>(
    form: FormHandle<T>,
    #[props(into, default)] id: Option<String>,
    #[props(default)] submitting: ReadSignal<bool>,
    #[props(default)] disabled: ReadSignal<bool>,
    #[props(into, default)] class: String,
    #[props(default)] onsubmit: Option<EventHandler<T>>,
    children: Element,
) -> Element {
    let controller = form.controller();
    provide_context(controller);
    provide_context(FormRenderState {
        submitting,
        disabled,
    });

    rsx! {
        form {
            id: id.as_deref(),
            novalidate: true,
            class: "{class}",
            onsubmit: move |evt: FormEvent| {
                evt.prevent_default();

                if *submitting.read() || *disabled.read() {
                    return;
                }

                if let Ok(values) = form.validate()
                    && let Some(handler) = &onsubmit
                {
                    handler.call(values);
                }
            },
            {children}
        }
    }
}

/// Connects a typed [`FieldBinding<V>`] to [`ui_kit::Field`] and publishes the binding via
/// Dioxus context so descendant `FormInput` / `FormSelect` / etc. controls auto-bind.
#[component]
pub fn FormField<V: Clone + PartialEq + 'static>(
    field: FieldBinding<V>,
    #[props(into, default)] id: Option<String>,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
    #[props(into, default)] class: String,
    children: Element,
) -> Element {
    provide_context(field.clone());

    let error = field.visible_error();
    let is_disabled = disabled || is_form_disabled();
    let field_path = Some(field.path().to_owned());
    let blur_field = field;

    rsx! {
        Field {
            id,
            error,
            required,
            disabled: is_disabled,
            field_path,
            onblur: move |_| blur_field.touch(),
            class,
            {children}
        }
    }
}

/// Renders a destructive [`ui_kit::Alert`] when the enclosing [`Form`] has a form-level root error.
#[component]
pub fn FormRootError(#[props(into, default)] class: String) -> Element {
    let Some(controller) = use_form_controller() else {
        return rsx! {};
    };

    let Some(message) = controller.root_error() else {
        return rsx! {};
    };

    rsx! {
        Alert { variant: AlertVariant::Destructive, class, "{message}" }
    }
}

#[cfg(test)]
mod test {
    use dioxus::prelude::*;
    use forms_core::{FormConfig, FormNormalize, ValidationMode, field, path, use_form_with};
    use garde::Validate;

    use crate::{
        Form, FormDescription, FormField, FormInput, FormLabel, FormMessage, FormRootError,
    };

    #[derive(Debug, Clone, PartialEq, Store, Validate)]
    struct ContactDraft {
        #[garde(length(min = 1))]
        email: String,
    }

    impl FormNormalize for ContactDraft {}

    #[test]
    fn renders_linked_label_input_aria_attributes_and_inline_error() {
        #[component]
        fn Demo(with_error: bool) -> Element {
            let form = use_form_with(
                || ContactDraft {
                    email: String::new(),
                },
                FormConfig::builder()
                    .mode(ValidationMode::OnChange)
                    .focus_first_error(false)
                    .build(),
            );

            if with_error {
                let _ = form.validate();
                form.set_root_error(Some("Server unavailable".to_owned()));
            }

            rsx! {
                Form { form, class: "space-y-4",
                    FormRootError {}
                    FormField { field: field!(form, email), required: true,
                        FormLabel { "Email" }
                        FormInput { placeholder: "you@example.com" }
                        FormDescription { "Used for alerts." }
                        FormMessage {}
                    }
                }
            }
        }

        let mut clean_dom = VirtualDom::new_with_props(Demo, DemoProps { with_error: false });
        clean_dom.rebuild_in_place();
        let clean_html = dioxus::ssr::render(&clean_dom);

        assert!(clean_html.contains("novalidate"));
        assert!(clean_html.contains("data-field-path=\"email\""));
        assert!(!clean_html.contains("aria-invalid=\"true\""));
        assert!(!clean_html.contains("role=\"alert\""));
        assert!(!clean_html.contains("Server unavailable"));

        // Confirm label `for` matches input `id`
        let for_marker = "for=\"";
        let for_start = clean_html.find(for_marker).expect("label for") + for_marker.len();
        let for_end = clean_html[for_start..].find('"').unwrap() + for_start;
        let field_id = &clean_html[for_start..for_end];
        assert!(clean_html.contains(&format!("id=\"{field_id}\"")));

        let mut err_dom = VirtualDom::new_with_props(Demo, DemoProps { with_error: true });
        err_dom.rebuild_in_place();
        let err_html = dioxus::ssr::render(&err_dom);

        let err_for_start = err_html.find(for_marker).expect("err label for") + for_marker.len();
        let err_for_end = err_html[err_for_start..].find('"').unwrap() + err_for_start;
        let err_field_id = &err_html[err_for_start..err_for_end];

        assert!(err_html.contains("aria-invalid=\"true\""));
        assert!(err_html.contains("data-invalid"));
        assert!(err_html.contains("Required"));
        assert!(err_html.contains("Server unavailable"));
        assert!(err_html.contains(&format!("id=\"{err_field_id}-message\"")));
        assert!(
            err_html.contains(&format!("aria-describedby=\"{err_field_id}-message\""))
                || err_html.contains(&format!(
                    "{err_field_id}-description {err_field_id}-message"
                ))
        );
        let _ = path!(ContactDraft, email);
    }
}
