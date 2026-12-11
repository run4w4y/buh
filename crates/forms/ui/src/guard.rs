use dioxus::prelude::*;
use forms_core::FormHandle;
use ui_kit::{UnsavedChangesHandle, use_unsaved_changes};

/// Registers `form.is_dirty()` with [`ui_kit::NavigationGuardProvider`] when `active` is true,
/// resetting the form when the user confirms discarding changes.
pub fn use_form_unsaved_changes_when<T: Clone + PartialEq + 'static>(
    form: FormHandle<T>,
    active: bool,
    label: impl Into<String>,
) -> UnsavedChangesHandle {
    let on_discard = use_callback(move |()| form.reset());

    use_unsaved_changes(
        active && form.is_dirty(),
        Some(label.into()),
        Some(on_discard),
    )
}
