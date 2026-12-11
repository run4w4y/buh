use dioxus::core::current_scope_id;
use dioxus::prelude::*;

use crate::input::Label;

/// Shared field metadata provided by [`Field`] and consumed by labels, descriptions, errors,
/// and form controls inside `ui-kit` and `forms-ui`.
#[derive(Clone, Copy)]
pub struct FieldContext {
    auto_id: Signal<String>,
    explicit_id: ReadSignal<Option<String>>,
    has_description: Signal<bool>,
    error: ReadSignal<Option<String>>,
    required: ReadSignal<bool>,
    disabled: ReadSignal<bool>,
    field_path: ReadSignal<Option<String>>,
    on_blur: Option<EventHandler<FocusEvent>>,
}

impl FieldContext {
    pub fn id(&self) -> String {
        if let Some(id) = self.explicit_id.read().as_ref()
            && !id.is_empty()
        {
            return id.clone();
        }

        self.auto_id.read().clone()
    }

    pub fn description_id(&self) -> String {
        format!("{}-description", self.id())
    }

    pub fn message_id(&self) -> String {
        format!("{}-message", self.id())
    }

    pub fn error(&self) -> Option<String> {
        self.error.read().clone()
    }

    pub fn is_invalid(&self) -> bool {
        self.error.read().is_some()
    }

    pub fn is_required(&self) -> bool {
        *self.required.read()
    }

    pub fn is_disabled(&self) -> bool {
        *self.disabled.read()
    }

    pub fn field_path(&self) -> Option<String> {
        self.field_path.read().clone()
    }

    pub fn on_blur(&self) -> Option<EventHandler<FocusEvent>> {
        self.on_blur
    }

    /// Merges caller-provided `aria-describedby` with the active description and error IDs.
    pub fn aria_describedby(&self, extra: Option<&str>) -> Option<String> {
        let mut ids = Vec::new();

        if let Some(extra) = extra.filter(|s| !s.trim().is_empty()) {
            ids.push(extra.to_owned());
        }

        if *self.has_description.read() {
            ids.push(self.description_id());
        }

        if self.is_invalid() {
            ids.push(self.message_id());
        }

        (!ids.is_empty()).then(|| ids.join(" "))
    }

    pub(crate) fn set_has_description(&mut self, active: bool) {
        if *self.has_description.peek() != active {
            self.has_description.set(active);
        }
    }
}

/// Returns the enclosing [`FieldContext`] when rendered inside a [`Field`].
pub fn use_field_context() -> Option<FieldContext> {
    try_use_context::<FieldContext>()
}

/// Resolved control accessibility attributes inherited from an optional [`FieldContext`]
/// combined with explicit component props.
pub(crate) struct ResolvedControlAttrs {
    pub id: Option<String>,
    pub invalid: bool,
    pub required: bool,
    pub disabled: bool,
    pub aria_describedby: Option<String>,
    pub field_path: Option<String>,
    pub field_on_blur: Option<EventHandler<FocusEvent>>,
}

pub(crate) fn resolve_control_attrs(
    explicit_id: Option<String>,
    explicit_invalid: Option<bool>,
    explicit_required: bool,
    explicit_disabled: bool,
    explicit_describedby: Option<String>,
) -> ResolvedControlAttrs {
    let ctx = use_field_context();

    let id = explicit_id.or_else(|| ctx.as_ref().map(FieldContext::id));
    let invalid =
        explicit_invalid.unwrap_or_else(|| ctx.as_ref().is_some_and(FieldContext::is_invalid));
    let required = explicit_required || ctx.as_ref().is_some_and(FieldContext::is_required);
    let disabled = explicit_disabled || ctx.as_ref().is_some_and(FieldContext::is_disabled);
    let aria_describedby = match &ctx {
        Some(field) => field.aria_describedby(explicit_describedby.as_deref()),
        None => explicit_describedby,
    };
    let field_path = ctx.as_ref().and_then(FieldContext::field_path);
    let field_on_blur = ctx.as_ref().and_then(FieldContext::on_blur);

    ResolvedControlAttrs {
        id,
        invalid,
        required,
        disabled,
        aria_describedby,
        field_path,
        field_on_blur,
    }
}

/// Form-library-agnostic field container providing [`FieldContext`] for labels, controls,
/// descriptions, and validation errors.
#[component]
pub fn Field(
    #[props(default)] id: ReadSignal<Option<String>>,
    #[props(default)] error: ReadSignal<Option<String>>,
    #[props(default)] required: ReadSignal<bool>,
    #[props(default)] disabled: ReadSignal<bool>,
    #[props(default)] field_path: ReadSignal<Option<String>>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let auto_id = use_signal(|| format!("buh-field-{}", current_scope_id().0));
    let has_description = use_signal(|| false);

    let ctx = FieldContext {
        auto_id,
        explicit_id: id,
        has_description,
        error,
        required,
        disabled,
        field_path,
        on_blur: onblur,
    };

    provide_context(ctx);

    let is_invalid = ctx.is_invalid();

    rsx! {
        div {
            "data-invalid": if is_invalid { Some("") } else { None },
            class: "space-y-1.5 {class}",
            {children}
        }
    }
}

#[component]
pub fn FieldLabel(
    #[props(into, default)] r#for: Option<String>,
    #[props(into, default)] required: Option<bool>,
    #[props(into, default)] class: String,
    children: Element,
) -> Element {
    let ctx = use_field_context();
    let html_for = r#for.or_else(|| ctx.as_ref().map(FieldContext::id));
    let is_required =
        required.unwrap_or_else(|| ctx.as_ref().is_some_and(FieldContext::is_required));
    let is_invalid = ctx.as_ref().is_some_and(FieldContext::is_invalid);

    rsx! {
        Label { r#for: html_for, invalid: is_invalid, class,
            {children}
            if is_required {
                span { aria_hidden: "true", class: "ml-0.5 text-destructive", "*" }
            }
        }
    }
}

#[component]
pub fn FieldDescription(#[props(into, default)] class: String, children: Element) -> Element {
    let ctx = use_field_context();
    let desc_id = ctx.as_ref().map(FieldContext::description_id);

    use_effect(move || {
        if let Some(mut field) = ctx {
            field.set_has_description(true);
        }
    });

    use_drop(move || {
        if let Some(mut field) = ctx {
            field.set_has_description(false);
        }
    });

    rsx! {
        p {
            id: desc_id.as_deref(),
            class: "text-xs leading-relaxed text-muted-foreground {class}",
            {children}
        }
    }
}

#[component]
pub fn FieldError(
    #[props(into, default)] class: String,
    #[props(default)] children: Option<Element>,
) -> Element {
    let ctx = use_field_context();
    let msg_id = ctx.as_ref().map(FieldContext::message_id);
    let ctx_error = ctx.as_ref().and_then(FieldContext::error);
    let custom = children.filter(|el| *el != VNode::empty());

    if custom.is_none() && ctx_error.is_none() {
        return rsx! {};
    }

    rsx! {
        p {
            id: msg_id.as_deref(),
            role: "alert",
            class: "text-xs font-medium text-destructive {class}",
            if let Some(body) = custom {
                {body}
            } else if let Some(message) = ctx_error {
                "{message}"
            }
        }
    }
}
