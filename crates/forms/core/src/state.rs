use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::rc::Rc;

use bon::Builder;
use derive_where::derive_where;
use dioxus::prelude::*;
use garde::Validate;

use crate::validation::errors_from_server_fn_error;
use crate::{FieldBinding, FieldPath, FormErrors, FormNormalize, validate_with_i18n};

/// Controls when validation errors become visible and when fields revalidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValidationMode {
    /// Hide validation errors until the first submit attempt (RHF default).
    #[default]
    OnSubmit,
    /// Show errors for a field once it loses focus.
    OnBlur,
    /// Show errors live on every change.
    OnChange,
    /// Validate on both blur and change.
    All,
}

/// Configuration for [`use_form_with`] and [`use_custom_form`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Builder)]
pub struct FormConfig {
    #[builder(default)]
    pub mode: ValidationMode,
    #[builder(default = ValidationMode::OnChange)]
    pub re_validate_mode: ValidationMode,
    #[builder(default = true)]
    pub focus_first_error: bool,
}

impl Default for FormConfig {
    fn default() -> Self {
        Self::builder().build()
    }
}

type ValidatorFn<T> = Rc<dyn Fn(&T) -> Result<(), FormErrors>>;

/// Non-generic reactive controller shared through Dioxus context and [`FieldBinding`] handles.
#[derive(Clone, Copy, PartialEq)]
pub struct FormController {
    config: FormConfig,
    parse_errors: Signal<BTreeMap<String, String>>,
    validation_errors: Signal<BTreeMap<String, Vec<String>>>,
    server_errors: Signal<BTreeMap<String, Vec<String>>>,
    root_error: Signal<Option<String>>,
    touched: Signal<BTreeSet<String>>,
    submitted: Signal<bool>,
    revision: Signal<u64>,
    dirty: Memo<bool>,
    validate_all: Callback<()>,
    reset_all: Callback<()>,
}

impl FormController {
    pub fn config(&self) -> FormConfig {
        self.config
    }

    pub fn is_dirty(&self) -> bool {
        *self.dirty.read()
    }

    pub fn is_submitted(&self) -> bool {
        *self.submitted.read()
    }

    pub fn revision(&self) -> u64 {
        *self.revision.read()
    }

    pub fn is_touched(&self, path: &str) -> bool {
        self.touched.read().contains(path)
    }

    pub fn root_error(&self) -> Option<String> {
        self.root_error.read().clone()
    }

    pub fn raw_error(&self, path: &str) -> Option<String> {
        if let Some(err) = self.parse_errors.read().get(path) {
            return Some(err.clone());
        }

        if let Some(err) = self
            .validation_errors
            .read()
            .get(path)
            .and_then(|list| list.first())
        {
            return Some(err.clone());
        }

        self.server_errors
            .read()
            .get(path)
            .and_then(|list| list.first())
            .cloned()
    }

    pub fn is_error_visible(&self, path: &str) -> bool {
        if self.server_errors.read().contains_key(path) {
            return true;
        }

        if *self.submitted.read() {
            return true;
        }

        match self.config.mode {
            ValidationMode::OnSubmit => {
                self.touched.read().contains(path)
                    && self.validation_errors.read().contains_key(path)
            }
            ValidationMode::OnBlur => self.touched.read().contains(path),
            ValidationMode::OnChange | ValidationMode::All => true,
        }
    }

    pub fn visible_error(&self, path: &str) -> Option<String> {
        self.is_error_visible(path)
            .then(|| self.raw_error(path))
            .flatten()
    }

    pub fn has_errors(&self) -> bool {
        !self.parse_errors.read().is_empty()
            || !self.validation_errors.read().is_empty()
            || !self.server_errors.read().is_empty()
            || self.root_error.read().is_some()
    }

    pub fn first_error_path(&self) -> Option<String> {
        if let Some(path) = self.parse_errors.read().keys().next() {
            return Some(path.clone());
        }

        if let Some((path, _)) = self
            .validation_errors
            .read()
            .iter()
            .find(|(_, messages)| !messages.is_empty())
        {
            return Some(path.clone());
        }

        self.server_errors
            .read()
            .iter()
            .find(|(_, messages)| !messages.is_empty())
            .map(|(path, _)| path.clone())
    }

    pub fn set_error(&self, path: impl Into<String>, message: impl Into<String>) {
        let key = path.into();
        let mut server = self.server_errors;
        server.write().insert(key, vec![message.into()]);
    }

    pub fn clear_error(&self, path: &str) {
        let mut server = self.server_errors;
        let mut validation = self.validation_errors;
        let mut parse = self.parse_errors;

        server.write().remove(path);
        validation.write().remove(path);
        parse.write().remove(path);
    }

    pub fn set_root_error(&self, message: Option<String>) {
        let mut root = self.root_error;
        root.set(message);
    }

    pub fn clear_errors(&self) {
        let mut parse = self.parse_errors;
        let mut validation = self.validation_errors;
        let mut server = self.server_errors;
        let mut root = self.root_error;

        parse.write().clear();
        validation.write().clear();
        server.write().clear();
        root.set(None);
    }

    pub fn set_parse_error(&self, path: impl Into<String>, message: Option<String>) {
        let key = path.into();
        let mut parse = self.parse_errors;

        match message {
            Some(msg) => {
                let changed = parse.peek().get(&key).is_none_or(|prev| prev != &msg);

                if changed {
                    parse.write().insert(key.clone(), msg);
                }
            }
            None => {
                if parse.peek().contains_key(&key) {
                    parse.write().remove(&key);
                }
            }
        }
    }

    pub fn apply_server_errors(&self, errors: FormErrors) {
        let mut server = self.server_errors;
        let mut root = self.root_error;
        let first_path = errors.first_field_path().map(str::to_owned);

        server.set(errors.fields);
        root.set(errors.root.into_iter().next());

        if self.config.focus_first_error
            && let Some(path) = first_path
        {
            self.focus(&path);
        }
    }

    pub fn apply_server_fn_error(&self, err: &ServerFnError) -> Option<String> {
        self.apply_server_fn_error_mapped(err, |field| field)
    }

    pub fn apply_server_fn_error_mapped(
        &self,
        err: &ServerFnError,
        map_field: impl Fn(&str) -> &str,
    ) -> Option<String> {
        if let Some(parsed) = errors_from_server_fn_error(err) {
            self.apply_server_errors(parsed.remap_fields(map_field));
            return None;
        }

        let message = server_fn_error_message(err);
        self.set_root_error(Some(message.clone()));

        Some(message)
    }

    pub fn notify_change(&self, path: &str) {
        let mut server = self.server_errors;
        let mut root = self.root_error;

        if server.peek().contains_key(path) {
            server.write().remove(path);
        }

        if root.peek().is_some() {
            root.set(None);
        }

        let submitted = *self.submitted.peek();
        let touched = self.touched.peek().contains(path);

        let should_revalidate = if submitted {
            matches!(
                self.config.re_validate_mode,
                ValidationMode::OnChange | ValidationMode::All
            )
        } else {
            matches!(
                self.config.mode,
                ValidationMode::OnChange | ValidationMode::All
            ) || (touched
                && matches!(
                    self.config.re_validate_mode,
                    ValidationMode::OnChange | ValidationMode::All
                ))
        };

        if should_revalidate {
            self.validate_all.call(());
        }
    }

    pub fn notify_blur(&self, path: &str) {
        let mut touched = self.touched;

        if !touched.peek().contains(path) {
            touched.write().insert(path.to_owned());
        }

        let submitted = *self.submitted.peek();
        let should_validate = if submitted {
            matches!(
                self.config.re_validate_mode,
                ValidationMode::OnBlur | ValidationMode::All
            )
        } else {
            matches!(
                self.config.mode,
                ValidationMode::OnBlur | ValidationMode::All
            )
        };

        if should_validate {
            self.validate_all.call(());
        }
    }

    pub fn reset(&self) {
        self.reset_all.call(());
    }

    pub fn focus_first_error(&self) {
        if let Some(path) = self.first_error_path() {
            self.focus(&path);
        }
    }

    pub fn focus(&self, path: &str) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            use web_sys::{HtmlElement, ScrollIntoViewOptions, ScrollLogicalPosition};

            let escaped = escape_attr_value(path);
            let selector = format!("[data-field-path=\"{escaped}\"]");

            if let Some(el) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector(&selector).ok().flatten())
                .and_then(|el| el.dyn_into::<HtmlElement>().ok())
            {
                let _ = el.focus();
                let opts = ScrollIntoViewOptions::new();
                opts.set_block(ScrollLogicalPosition::Nearest);
                el.scroll_into_view_with_scroll_into_view_options(&opts);
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = path;
        }
    }

    fn clear_tracking(&self) {
        clear_tracking_signals(
            self.parse_errors,
            self.validation_errors,
            self.server_errors,
            self.root_error,
            self.touched,
            self.submitted,
            self.revision,
        );
    }
}

fn clear_tracking_signals(
    mut parse: Signal<BTreeMap<String, String>>,
    mut validation: Signal<BTreeMap<String, Vec<String>>>,
    mut server: Signal<BTreeMap<String, Vec<String>>>,
    mut root: Signal<Option<String>>,
    mut touched: Signal<BTreeSet<String>>,
    mut submitted: Signal<bool>,
    mut rev: Signal<u64>,
) {
    parse.write().clear();
    validation.write().clear();
    server.write().clear();
    root.set(None);
    touched.write().clear();
    submitted.set(false);
    let next_rev = rev.peek().wrapping_add(1);
    rev.set(next_rev);
}

/// Typed handle to a form's reactive `Store<T>`, baseline snapshot, validation rules,
/// and submission lifecycle.
#[derive_where(Clone, Copy, PartialEq)]
pub struct FormHandle<T: 'static> {
    values: Store<T>,
    baseline: Signal<T>,
    controller: FormController,
    #[derive_where(skip)]
    validator: CopyValue<ValidatorFn<T>>,
    #[derive_where(skip)]
    normalize: CopyValue<fn(&mut T)>,
}

impl<T: 'static> Deref for FormHandle<T> {
    type Target = FormController;

    fn deref(&self) -> &Self::Target {
        &self.controller
    }
}

impl<T: 'static> FormHandle<T> {
    pub fn values(&self) -> Store<T> {
        self.values
    }

    pub fn controller(&self) -> FormController {
        self.controller
    }

    /// Compile-time helper invoked by `field!` to verify that a field path exists on `T`.
    #[doc(hidden)]
    pub fn assert_field(&self, _check: fn(&T)) {}

    pub fn bind<V: 'static>(&self, path: impl Into<FieldPath>, store: Store<V>) -> FieldBinding<V> {
        FieldBinding::new(path, store, self.controller)
    }
}

impl<T: Clone + PartialEq + 'static> FormHandle<T> {
    /// Restores values back to the current baseline and clears all errors and touched state.
    pub fn reset(&self) {
        let next = self.baseline.cloned();
        self.reset_to(next);
    }

    /// Replaces both values and baseline with `next` and clears all errors and touched state.
    pub fn reset_to(&self, next: T) {
        let mut values = self.values;
        let mut baseline = self.baseline;

        values.set(next.clone());
        baseline.set(next);
        self.controller.clear_tracking();
    }

    /// Normalizes a snapshot and runs validation across the entire form, marking the form
    /// submitted and focusing the first invalid field when configured.
    pub fn validate(&self) -> Result<T, FormErrors> {
        let mut submitted = self.controller.submitted;
        submitted.set(true);

        let mut snapshot = self.values.cloned();
        (self.normalize.cloned())(&mut snapshot);

        let validator = self.validator.cloned();
        let mut errors = match validator(&snapshot) {
            Ok(()) => FormErrors::new(),
            Err(errs) => errs,
        };

        for (path, msg) in self.controller.parse_errors.read().iter() {
            errors.insert(path.clone(), msg.clone());
        }

        let mut validation = self.controller.validation_errors;
        let mut root = self.controller.root_error;

        if !errors.is_empty() {
            validation.set(errors.fields.clone());
            root.set(errors.first_root().map(str::to_owned));

            if self.controller.config.focus_first_error {
                self.controller.focus_first_error();
            }

            return Err(errors);
        }

        validation.write().clear();
        root.set(None);

        Ok(snapshot)
    }

    /// Validates a subset of fields (for example a single wizard step), marking them touched
    /// so any errors on those fields immediately display.
    pub fn validate_fields(&self, paths: &[&str]) -> bool {
        let mut touched = self.controller.touched;

        for path in paths {
            touched.write().insert((*path).to_owned());
        }

        let mut snapshot = self.values.cloned();
        (self.normalize.cloned())(&mut snapshot);

        let validator = self.validator.cloned();
        let errors = match validator(&snapshot) {
            Ok(()) => FormErrors::new(),
            Err(errs) => errs,
        };

        let mut validation = self.controller.validation_errors;
        validation.set(errors.fields);

        let first_invalid = paths
            .iter()
            .copied()
            .find(|path| self.controller.raw_error(path).is_some());

        if let Some(bad_path) = first_invalid {
            if self.controller.config.focus_first_error {
                self.controller.focus(bad_path);
            }

            return false;
        }

        true
    }
}

/// Creates a `garde`-validated form handle with default [`FormConfig`] (`OnSubmit` → revalidate `OnChange`).
pub fn use_form<T>(initial: impl FnOnce() -> T) -> FormHandle<T>
where
    T: Clone + PartialEq + Validate<Context = ()> + FormNormalize + 'static,
{
    use_form_with(initial, FormConfig::default())
}

/// Creates a `garde`-validated form handle with explicit [`FormConfig`].
pub fn use_form_with<T>(initial: impl FnOnce() -> T, config: FormConfig) -> FormHandle<T>
where
    T: Clone + PartialEq + Validate<Context = ()> + FormNormalize + 'static,
{
    use_custom_form(initial, config, |value| {
        validate_with_i18n(value, &()).map_err(FormErrors::from)
    })
}

/// Creates a `garde`-validated form handle with an additional cross-field / semantic validator.
pub fn use_form_with_validator<T>(
    initial: impl FnOnce() -> T,
    config: FormConfig,
    extra: impl Fn(&T, &mut FormErrors) + 'static,
) -> FormHandle<T>
where
    T: Clone + PartialEq + Validate<Context = ()> + FormNormalize + 'static,
{
    use_custom_form(initial, config, move |value| {
        let mut errors = match validate_with_i18n(value, &()) {
            Ok(()) => FormErrors::new(),
            Err(report) => FormErrors::from(report),
        };

        extra(value, &mut errors);

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    })
}

/// Creates a form handle with a custom validation closure (for forms that do not derive `garde::Validate`
/// or require runtime validation context).
pub fn use_custom_form<T>(
    initial: impl FnOnce() -> T,
    config: FormConfig,
    validator: impl Fn(&T) -> Result<(), FormErrors> + 'static,
) -> FormHandle<T>
where
    T: Clone + PartialEq + FormNormalize + 'static,
{
    let initial_snapshot = use_hook(initial);
    let values = use_store(|| initial_snapshot.clone());
    let baseline = use_signal(|| initial_snapshot);
    let parse_errors = use_signal(BTreeMap::<String, String>::new);
    let validation_errors = use_signal(BTreeMap::<String, Vec<String>>::new);
    let server_errors = use_signal(BTreeMap::<String, Vec<String>>::new);
    let root_error = use_signal(|| Option::<String>::None);
    let touched = use_signal(BTreeSet::<String>::new);
    let submitted = use_signal(|| false);
    let revision = use_signal(|| 0_u64);

    let validator_fn: CopyValue<ValidatorFn<T>> =
        use_hook(|| CopyValue::new(Rc::new(validator) as ValidatorFn<T>));
    let normalize_fn: CopyValue<fn(&mut T)> =
        use_hook(|| CopyValue::new(T::normalize as fn(&mut T)));

    let dirty =
        use_memo(move || *values.read() != *baseline.read() || !parse_errors.read().is_empty());

    let validate_all = use_callback(move |()| {
        let mut snapshot = values.cloned();
        (normalize_fn.cloned())(&mut snapshot);

        let validate = validator_fn.cloned();
        let mut validation_sig = validation_errors;
        let mut root_sig = root_error;

        match validate(&snapshot) {
            Ok(()) => {
                if !validation_sig.peek().is_empty() {
                    validation_sig.write().clear();
                }

                if root_sig.peek().is_some() {
                    root_sig.set(None);
                }
            }
            Err(errs) => {
                validation_sig.set(errs.fields);
                root_sig.set(errs.root.into_iter().next());
            }
        }
    });

    let reset_all = use_callback(move |()| {
        let mut values_sig = values;
        values_sig.set(baseline.cloned());
        clear_tracking_signals(
            parse_errors,
            validation_errors,
            server_errors,
            root_error,
            touched,
            submitted,
            revision,
        );
    });

    let controller = FormController {
        config,
        parse_errors,
        validation_errors,
        server_errors,
        root_error,
        touched,
        submitted,
        revision,
        dirty,
        validate_all,
        reset_all,
    };

    FormHandle {
        values,
        baseline,
        controller,
        validator: validator_fn,
        normalize: normalize_fn,
    }
}

/// Reads the enclosing [`FormController`] provided by `<Form>`.
pub fn use_form_controller() -> Option<FormController> {
    try_use_context::<FormController>()
}

/// Reads the typed [`FieldBinding<V>`] provided by an enclosing `<FormField>`.
pub fn use_form_field<V: 'static>() -> Option<FieldBinding<V>> {
    try_use_context::<FieldBinding<V>>()
}

fn server_fn_error_message(err: &ServerFnError) -> String {
    match err {
        ServerFnError::ServerError { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(target_arch = "wasm32")]
fn escape_attr_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());

    for ch in raw.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }

    out
}

#[cfg(test)]
mod test {
    use std::cell::RefCell;
    use std::rc::Rc;

    use dioxus::prelude::*;
    use garde::Validate;

    use super::{FormConfig, FormHandle, ValidationMode, use_form_with};
    use crate::{FormNormalize, field, path};

    #[derive(Debug, Clone, PartialEq, Store, Validate)]
    struct NestedDraft {
        #[garde(range(min = 1))]
        port: u16,
        #[garde(length(min = 1))]
        sni: String,
    }

    #[derive(Debug, Clone, PartialEq, Store, Validate)]
    struct NodeDraft {
        #[garde(length(min = 1, max = 8))]
        id: String,
        #[garde(dive)]
        xray: NestedDraft,
    }

    impl FormNormalize for NodeDraft {
        fn normalize(&mut self) {
            self.id = self.id.trim().to_owned();
            self.xray.sni = self.xray.sni.trim().to_owned();
        }
    }

    fn run_in_vdom(test_body: impl FnOnce(FormHandle<NodeDraft>) + 'static) {
        type TestBody = Box<dyn FnOnce(FormHandle<NodeDraft>)>;
        let body = Rc::new(RefCell::new(Some(test_body)));

        #[derive(Clone)]
        struct Props {
            body: Rc<RefCell<Option<TestBody>>>,
        }

        impl PartialEq for Props {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.body, &other.body)
            }
        }

        fn harness(props: Props) -> Element {
            let form = use_form_with(
                || NodeDraft {
                    id: String::new(),
                    xray: NestedDraft {
                        port: 443,
                        sni: String::new(),
                    },
                },
                FormConfig::builder().focus_first_error(false).build(),
            );

            if let Some(f) = props.body.borrow_mut().take() {
                f(form);
            }

            rsx! {}
        }

        let boxed: Box<dyn FnOnce(FormHandle<NodeDraft>)> = Box::new(move |form| {
            if let Some(f) = body.borrow_mut().take() {
                f(form);
            }
        });

        let mut dom = VirtualDom::new_with_props(
            harness,
            Props {
                body: Rc::new(RefCell::new(Some(boxed))),
            },
        );
        dom.rebuild_in_place();
    }

    #[test]
    fn dirty_tracking_validation_parse_errors_and_reset_work_end_to_end() {
        run_in_vdom(|form| {
            assert!(!form.is_dirty());
            assert!(form.visible_error(path!(NodeDraft, id)).is_none());

            // Submitting empty values triggers garde errors with FormI18n messages.
            let errs = form.validate().unwrap_err();
            assert_eq!(errs.first_message("id"), Some("Required"));
            assert_eq!(errs.first_message("xray.sni"), Some("Required"));
            assert_eq!(form.visible_error("id").as_deref(), Some("Required"));
            assert_eq!(form.visible_error("xray.sni").as_deref(), Some("Required"));

            // Binding via `field!` writes into the Store and revalidates live after submit.
            let id_field = field!(form, id);
            let sni_field = field!(form, xray.sni);
            let port_field = field!(form, xray.port);

            id_field.set("  node-1  ".to_owned());
            sni_field.set("example.com".to_owned());
            assert!(form.is_dirty());
            assert!(id_field.visible_error().is_none());
            assert!(sni_field.visible_error().is_none());

            // Parse errors override valid stored numbers and block submission.
            port_field.set_parse_error(Some("Must be a valid number".to_owned()));
            assert_eq!(
                port_field.visible_error().as_deref(),
                Some("Must be a valid number")
            );
            assert!(form.validate().is_err());

            port_field.clear_parse_error();
            let validated = form.validate().expect("valid normalized snapshot");
            assert_eq!(validated.id, "node-1");
            assert_eq!(validated.xray.sni, "example.com");

            // Server errors attach immediately and clear when that field is edited.
            form.set_error(path!(NodeDraft, id), "Node ID already exists");
            assert_eq!(
                id_field.visible_error().as_deref(),
                Some("Node ID already exists")
            );
            id_field.set("node-2".to_owned());
            assert!(id_field.visible_error().is_none());

            // reset_to updates baseline so form becomes clean; reset restores baseline.
            let saved = form.validate().unwrap();
            form.reset_to(saved);
            assert!(!form.is_dirty());

            id_field.set("temp".to_owned());
            assert!(form.is_dirty());
            form.reset();
            assert!(!form.is_dirty());
            assert_eq!(id_field.value(), "node-2");
        });
    }

    #[test]
    fn validate_fields_reveals_only_checked_step_errors() {
        run_in_vdom(|form| {
            // Before submit in OnSubmit mode, neither field shows an error yet.
            assert_eq!(form.controller().config().mode, ValidationMode::OnSubmit);
            assert!(form.visible_error("id").is_none());
            assert!(form.visible_error("xray.sni").is_none());

            // Validating only `id` reveals `id`'s error while keeping `xray.sni` quiet.
            assert!(!form.validate_fields(&[path!(NodeDraft, id)]));
            assert_eq!(form.visible_error("id").as_deref(), Some("Required"));
            assert!(form.visible_error("xray.sni").is_none());
        });
    }
}
