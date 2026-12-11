//! Composable Dioxus form components bridging [`forms_core`] state with [`ui_kit`] primitives.

// Dioxus `rsx!` macro expansions emit qualified paths on event handler closures.
#![allow(unused_qualifications)]

mod controls;
mod form;
mod guard;

pub use controls::{
    FormEnumSelect, FormInput, FormNumberInput, FormPasswordInput, FormSelect, FormSwitch,
    FormTextarea,
};
pub use form::{Form, FormDescription, FormField, FormLabel, FormMessage, FormRootError};
pub use forms_core::{
    FieldBinding, FormConfig, FormErrors, FormHandle, FormNormalize, field, path, use_form,
    use_form_with_validator,
};
pub use guard::use_form_unsaved_changes_when;
