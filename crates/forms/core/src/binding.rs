use std::borrow::Cow;

use derive_where::derive_where;
use dioxus::prelude::*;
use dioxus::signals::ReadableRef;

use crate::FormController;

/// Canonical dot/bracket field path matching `garde::Path` (for example `"name"`,
/// `"xray.port"`, or `"items[0].name"`).
pub type FieldPath = Cow<'static, str>;

/// Type-erased-root reactive binding to a single field of type `V` inside a form.
///
/// Independent of the enclosing form struct `T`, so reusable UI controls and sub-forms
/// can accept `FieldBinding<String>`, `FieldBinding<u16>`, `FieldBinding<bool>`, etc.
#[derive_where(Clone, PartialEq)]
pub struct FieldBinding<V: 'static> {
    path: FieldPath,
    store: Store<V>,
    controller: FormController,
}

impl<V: 'static> FieldBinding<V> {
    pub fn new(path: impl Into<FieldPath>, store: Store<V>, controller: FormController) -> Self {
        Self {
            path: path.into(),
            store,
            controller,
        }
    }

    pub fn path(&self) -> &str {
        self.path.as_ref()
    }

    pub fn store(&self) -> Store<V> {
        self.store
    }

    pub fn controller(&self) -> FormController {
        self.controller
    }

    pub fn read(&self) -> ReadableRef<'_, Store<V>> {
        self.store.read()
    }

    pub fn value(&self) -> V
    where
        V: Clone,
    {
        self.store.cloned()
    }

    pub fn set(&self, next: V) {
        let mut store = self.store;
        store.set(next);
        self.controller.notify_change(self.path());
    }

    pub fn with_mut(&self, f: impl FnOnce(&mut V)) {
        let mut store = self.store;
        f(&mut store.write());
        self.controller.notify_change(self.path());
    }

    pub fn touch(&self) {
        self.controller.notify_blur(self.path());
    }

    pub fn is_touched(&self) -> bool {
        self.controller.is_touched(self.path())
    }

    pub fn error(&self) -> Option<String> {
        self.controller.raw_error(self.path())
    }

    pub fn visible_error(&self) -> Option<String> {
        self.controller.visible_error(self.path())
    }

    pub fn is_invalid(&self) -> bool {
        self.visible_error().is_some()
    }

    pub fn set_error(&self, message: impl Into<String>) {
        self.controller.set_error(self.path(), message);
    }

    pub fn clear_error(&self) {
        self.controller.clear_error(self.path());
    }

    pub fn set_parse_error(&self, message: Option<String>) {
        self.controller.set_parse_error(self.path(), message);
    }

    pub fn clear_parse_error(&self) {
        self.controller.set_parse_error(self.path(), None);
    }

    pub fn revision(&self) -> u64 {
        self.controller.revision()
    }
}
