//! Headless, `garde`-backed form state and typed Dioxus 0.7 `Store` field bindings.
//!
//! This crate intentionally has zero dependency on styled UI kits or application domain types.

mod binding;
mod i18n;
mod macros;
mod state;
mod validation;

pub use binding::{FieldBinding, FieldPath};
pub use i18n::{FormI18n, validate_with_i18n};
pub use state::{
    FormConfig, FormController, FormHandle, ValidationMode, use_custom_form, use_form,
    use_form_controller, use_form_field, use_form_with, use_form_with_validator,
};
pub use validation::{FormErrors, FormNormalize};
