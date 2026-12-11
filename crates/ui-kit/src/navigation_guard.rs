//! Shared unsaved-changes navigation guard for Dioxus 0.7 applications.
//!
//! Wraps the platform [`History`] provider so SPA links (`<Link>`), programmatic
//! navigation (`nav.push`, `nav.replace`, `nav.go_back`, `nav.go_forward`),
//! browser Back/Forward (`popstate`), external document links, and tab close
//! (`beforeunload`) all route through one centralized confirmation dialog.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dioxus::history::{History, history, provide_history_context};
use dioxus::prelude::*;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};

use crate::alert_dialog::{
    AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
use crate::browser::{EventGuard, location_assign, sleep_ms, subscribe_navigation_guard};
use crate::button::{Button, ButtonSize, ButtonVariant};

/// Copy shown inside the unsaved-changes confirmation dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationGuardMessages {
    pub title: String,
    pub description: String,
    pub stay_label: String,
    pub leave_label: String,
}

impl Default for NavigationGuardMessages {
    fn default() -> Self {
        Self {
            title: "Discard unsaved changes?".to_owned(),
            description: "You have unsaved changes. Leaving now will discard them.".to_owned(),
            stay_label: "Keep editing".to_owned(),
            leave_label: "Discard & leave".to_owned(),
        }
    }
}

impl NavigationGuardMessages {
    fn for_label(&self, label: Option<&str>) -> Self {
        let Some(label) = label.filter(|s| !s.trim().is_empty()) else {
            return self.clone();
        };

        Self {
            title: self.title.clone(),
            description: format!(
                "You have unsaved changes in {label}. Leaving now will discard them."
            ),
            stay_label: self.stay_label.clone(),
            leave_label: self.leave_label.clone(),
        }
    }
}

#[derive(Clone)]
struct DirtyEntry {
    is_dirty: bool,
    clean_override: bool,
    label: Option<String>,
    on_discard: Option<Callback<()>>,
}

impl DirtyEntry {
    fn is_effectively_dirty(&self) -> bool {
        self.is_dirty && !self.clean_override
    }
}

#[derive(Clone)]
enum PendingLeave {
    Push(String),
    Replace(String),
    GoBack,
    GoForward,
    PopState {
        target: String,
    },
    External(String),
    Document(String),
    Imperative {
        messages: Option<NavigationGuardMessages>,
        on_confirm: Callback<()>,
    },
}

struct GuardState {
    next_id: u64,
    entries: BTreeMap<u64, DirtyEntry>,
    pending: Option<PendingLeave>,
    committed_route: String,
    router_updater: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl GuardState {
    fn has_dirty(&self) -> bool {
        self.entries.values().any(DirtyEntry::is_effectively_dirty)
    }

    fn active_label(&self) -> Option<String> {
        self.entries
            .values()
            .find(|entry| entry.is_effectively_dirty())
            .and_then(|entry| entry.label.clone())
    }
}

#[derive(Clone, Copy)]
enum PopEvent {
    SyncCommitted,
    Intercept,
}

#[derive(Clone)]
struct GuardController {
    inner_history: Rc<dyn History>,
    state: Rc<RefCell<GuardState>>,
    dirty_atomic: Arc<AtomicBool>,
    popstate_tx: UnboundedSender<PopEvent>,
    on_dialog_change: Rc<dyn Fn()>,
    on_document_nav: Rc<dyn Fn(String)>,
    on_before_unload_sync: Rc<dyn Fn(bool)>,
    on_allow_unload: Rc<dyn Fn()>,
}

impl GuardController {
    fn new(
        inner_history: Rc<dyn History>,
        popstate_tx: UnboundedSender<PopEvent>,
        on_dialog_change: Rc<dyn Fn()>,
        on_document_nav: Rc<dyn Fn(String)>,
        on_before_unload_sync: Rc<dyn Fn(bool)>,
        on_allow_unload: Rc<dyn Fn()>,
    ) -> Self {
        let initial_route = inner_history.current_route();

        Self {
            inner_history,
            state: Rc::new(RefCell::new(GuardState {
                next_id: 1,
                entries: BTreeMap::new(),
                pending: None,
                committed_route: initial_route,
                router_updater: None,
            })),
            dirty_atomic: Arc::new(AtomicBool::new(false)),
            popstate_tx,
            on_dialog_change,
            on_document_nav,
            on_before_unload_sync,
            on_allow_unload,
        }
    }

    fn allocate_id(&self) -> u64 {
        let mut state = self.state.borrow_mut();
        let id = state.next_id;
        state.next_id = id.wrapping_add(1).max(1);
        id
    }

    fn has_dirty(&self) -> bool {
        self.state.borrow().has_dirty()
    }

    fn sync_entry(
        &self,
        id: u64,
        is_dirty: bool,
        label: Option<String>,
        on_discard: Option<Callback<()>>,
    ) -> bool {
        let mut state = self.state.borrow_mut();
        let clean_override = if !is_dirty {
            false
        } else {
            state
                .entries
                .get(&id)
                .is_some_and(|existing| existing.clean_override)
        };

        state.entries.insert(
            id,
            DirtyEntry {
                is_dirty,
                clean_override,
                label,
                on_discard,
            },
        );

        let now_dirty = state.has_dirty();
        self.dirty_atomic.store(now_dirty, Ordering::SeqCst);

        now_dirty
    }

    fn mark_clean(&self, id: u64) {
        let now_dirty = {
            let mut state = self.state.borrow_mut();

            if let Some(entry) = state.entries.get_mut(&id) {
                entry.clean_override = true;
            }

            let dirty = state.has_dirty();
            self.dirty_atomic.store(dirty, Ordering::SeqCst);
            dirty
        };

        (self.on_before_unload_sync)(now_dirty);
    }

    fn remove_entry(&self, id: u64) {
        let now_dirty = {
            let mut state = self.state.borrow_mut();
            state.entries.remove(&id);

            let dirty = state.has_dirty();
            self.dirty_atomic.store(dirty, Ordering::SeqCst);
            dirty
        };

        (self.on_before_unload_sync)(now_dirty);
    }

    fn set_committed_route(&self, route: String) {
        self.state.borrow_mut().committed_route = route;
    }

    fn set_router_updater(&self, updater: Arc<dyn Fn() + Send + Sync>) {
        self.state.borrow_mut().router_updater = Some(updater);
    }

    fn intercept(&self, pending: PendingLeave) {
        {
            let mut state = self.state.borrow_mut();
            state.pending = Some(pending);
        }

        (self.on_dialog_change)();
    }

    fn handle_popstate(&self) {
        let target = self.inner_history.current_route();
        let (is_dirty, committed, router_updater) = {
            let state = self.state.borrow();
            (
                state.has_dirty(),
                state.committed_route.clone(),
                state.router_updater.clone(),
            )
        };

        if !is_dirty || same_pathname(&committed, &target) {
            self.set_committed_route(target);

            if let Some(updater) = router_updater {
                updater();
            }

            return;
        }

        // Restore the visible route in the address bar without emitting another popstate.
        self.inner_history.push(committed);
        self.intercept(PendingLeave::PopState { target });
    }

    fn request_imperative(
        &self,
        messages: Option<NavigationGuardMessages>,
        on_confirm: Callback<()>,
    ) {
        if !self.has_dirty() {
            on_confirm.call(());
            return;
        }

        self.intercept(PendingLeave::Imperative {
            messages,
            on_confirm,
        });
    }

    fn request_document_leave(&self, target_url: String) {
        if !self.has_dirty() {
            (self.on_allow_unload)();
            (self.on_document_nav)(target_url);
            return;
        }

        self.intercept(PendingLeave::Document(target_url));
    }

    fn pending_messages(
        &self,
        defaults: &NavigationGuardMessages,
    ) -> Option<NavigationGuardMessages> {
        let state = self.state.borrow();
        let pending = state.pending.as_ref()?;

        match pending {
            PendingLeave::Imperative {
                messages: Some(custom),
                ..
            } => Some(custom.clone()),
            _ => Some(defaults.for_label(state.active_label().as_deref())),
        }
    }

    fn cancel_leave(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.pending = None;
        }

        (self.on_dialog_change)();
    }

    fn confirm_leave(&self) {
        let (pending, discard_cbs, router_updater) = {
            let mut state = self.state.borrow_mut();
            let pending = state.pending.take();
            let mut discard_cbs = Vec::new();

            for entry in state.entries.values_mut() {
                if entry.is_effectively_dirty() {
                    entry.clean_override = true;

                    if let Some(cb) = entry.on_discard {
                        discard_cbs.push(cb);
                    }
                }
            }

            self.dirty_atomic.store(false, Ordering::SeqCst);

            (pending, discard_cbs, state.router_updater.clone())
        };

        for cb in discard_cbs {
            cb.call(());
        }

        (self.on_before_unload_sync)(false);
        (self.on_dialog_change)();

        let Some(pending) = pending else {
            return;
        };

        match pending {
            PendingLeave::Push(path) => {
                self.inner_history.push(path);
                self.set_committed_route(self.inner_history.current_route());

                if let Some(updater) = router_updater {
                    updater();
                }
            }
            PendingLeave::Replace(path) => {
                self.inner_history.replace(path);
                self.set_committed_route(self.inner_history.current_route());

                if let Some(updater) = router_updater {
                    updater();
                }
            }
            PendingLeave::GoBack => {
                self.inner_history.go_back();
                self.set_committed_route(self.inner_history.current_route());

                if let Some(updater) = router_updater {
                    updater();
                }
            }
            PendingLeave::GoForward => {
                self.inner_history.go_forward();
                self.set_committed_route(self.inner_history.current_route());

                if let Some(updater) = router_updater {
                    updater();
                }
            }
            PendingLeave::PopState { target } => {
                self.inner_history.replace(target);
                self.set_committed_route(self.inner_history.current_route());

                if let Some(updater) = router_updater {
                    updater();
                }
            }
            PendingLeave::External(url) => {
                (self.on_allow_unload)();
                let _ = self.inner_history.external(url);
            }
            PendingLeave::Document(url) => {
                (self.on_allow_unload)();
                (self.on_document_nav)(url);
            }
            PendingLeave::Imperative { on_confirm, .. } => {
                on_confirm.call(());
            }
        }
    }
}

struct GuardedHistory {
    inner: Rc<dyn History>,
    controller: GuardController,
}

impl GuardedHistory {
    fn new(inner: Rc<dyn History>, controller: GuardController) -> Self {
        Self { inner, controller }
    }
}

impl History for GuardedHistory {
    fn current_route(&self) -> String {
        self.inner.current_route()
    }

    fn current_prefix(&self) -> Option<String> {
        self.inner.current_prefix()
    }

    fn can_go_back(&self) -> bool {
        self.inner.can_go_back()
    }

    fn go_back(&self) {
        if !self.controller.has_dirty() {
            self.inner.go_back();
            self.controller
                .set_committed_route(self.inner.current_route());
            return;
        }

        self.controller.intercept(PendingLeave::GoBack);
    }

    fn can_go_forward(&self) -> bool {
        self.inner.can_go_forward()
    }

    fn go_forward(&self) {
        if !self.controller.has_dirty() {
            self.inner.go_forward();
            self.controller
                .set_committed_route(self.inner.current_route());
            return;
        }

        self.controller.intercept(PendingLeave::GoForward);
    }

    fn push(&self, path: String) {
        let current = self.inner.current_route();

        if !self.controller.has_dirty() || same_pathname(&current, &path) {
            self.inner.push(path);
            self.controller
                .set_committed_route(self.inner.current_route());
            return;
        }

        self.controller.intercept(PendingLeave::Push(path));
    }

    fn replace(&self, path: String) {
        let current = self.inner.current_route();

        if !self.controller.has_dirty() || same_pathname(&current, &path) {
            self.inner.replace(path);
            self.controller
                .set_committed_route(self.inner.current_route());
            return;
        }

        self.controller.intercept(PendingLeave::Replace(path));
    }

    fn external(&self, url: String) -> bool {
        if !self.controller.has_dirty() {
            return self.inner.external(url);
        }

        self.controller.intercept(PendingLeave::External(url));
        true
    }

    fn updater(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        self.controller.set_router_updater(callback.clone());

        let dirty_atomic = Arc::clone(&self.controller.dirty_atomic);
        let popstate_tx = self.controller.popstate_tx.clone();

        self.inner.updater(Arc::new(move || {
            if !dirty_atomic.load(Ordering::SeqCst) {
                callback();
                let _ = popstate_tx.unbounded_send(PopEvent::SyncCommitted);
                return;
            }

            let _ = popstate_tx.unbounded_send(PopEvent::Intercept);
        }));
    }

    fn include_prevent_default(&self) -> bool {
        self.inner.include_prevent_default()
    }
}

/// Handle returned by [`use_unsaved_changes`] for synchronously marking a form clean
/// right before navigating after a successful save.
#[derive(Clone)]
pub struct UnsavedChangesHandle {
    id: u64,
    controller: Option<GuardController>,
}

impl UnsavedChangesHandle {
    /// Immediately marks this registration clean until `is_dirty` returns to `false`.
    pub fn mark_clean(&self) {
        if let Some(controller) = &self.controller {
            controller.mark_clean(self.id);
        }
    }
}

/// Handle returned by [`use_confirm_unsaved_changes`] for imperatively gating
/// non-navigation actions (such as signing out or closing a dirty sheet).
#[derive(Clone)]
pub struct ConfirmUnsavedHandle {
    controller: Option<GuardController>,
}

impl ConfirmUnsavedHandle {
    /// Runs `on_confirm` immediately when clean, or opens the shared unsaved-changes dialog
    /// when any form is dirty.
    pub fn confirm(&self, messages: Option<NavigationGuardMessages>, on_confirm: Callback<()>) {
        if let Some(controller) = &self.controller {
            controller.request_imperative(messages, on_confirm);
        } else {
            on_confirm.call(());
        }
    }
}

/// Registers a form's dirty state with the enclosing [`NavigationGuardProvider`].
pub fn use_unsaved_changes(
    is_dirty: bool,
    label: Option<String>,
    on_discard: Option<Callback<()>>,
) -> UnsavedChangesHandle {
    let controller = try_use_context::<GuardController>();
    let entry_id = use_hook(|| controller.as_ref().map_or(0, GuardController::allocate_id));

    let effective_dirty = controller
        .as_ref()
        .is_some_and(|ctrl| ctrl.sync_entry(entry_id, is_dirty, label, on_discard));

    let ctrl_for_effect = controller.clone();
    use_effect(use_reactive!(|(effective_dirty,)| {
        let _ = effective_dirty;
        if let Some(ctrl) = &ctrl_for_effect {
            (ctrl.on_before_unload_sync)(ctrl.has_dirty());
        }
    }));

    let ctrl_for_drop = controller.clone();
    use_drop(move || {
        if let Some(ctrl) = &ctrl_for_drop {
            ctrl.remove_entry(entry_id);
        }
    });

    UnsavedChangesHandle {
        id: entry_id,
        controller,
    }
}

/// Returns a handle for imperatively confirming unsaved changes before a custom action.
pub fn use_confirm_unsaved_changes() -> ConfirmUnsavedHandle {
    let controller = try_use_context::<GuardController>();

    ConfirmUnsavedHandle { controller }
}

/// Wraps `<Router />` to intercept SPA, browser-history, document, and unload navigations
/// while any descendant has registered unsaved changes via [`use_unsaved_changes`].
#[component]
pub fn NavigationGuardProvider(
    #[props(default)] messages: NavigationGuardMessages,
    children: Element,
) -> Element {
    let dialog_rev = use_signal(|| 0_u64);

    let (controller, popstate_rx, browser_dirty, bypass_unload, listener_guard) = use_hook(|| {
        let inner = history();
        let (tx, rx) = unbounded::<PopEvent>();
        let browser_dirty = Rc::new(Cell::new(false));
        let bypass_unload = Rc::new(Cell::new(false));
        let bypass_rev = Rc::new(Cell::new(0_u64));

        let on_dialog_change: Rc<dyn Fn()> = Rc::new(move || {
            let mut rev = dialog_rev;
            let next = rev.peek().wrapping_add(1);
            rev.set(next);
        });

        let on_document_nav: Rc<dyn Fn(String)> = Rc::new(move |url: String| {
            location_assign(&url);
        });

        let dirty_flag = Rc::clone(&browser_dirty);
        let on_before_unload_sync: Rc<dyn Fn(bool)> = Rc::new(move |dirty| {
            dirty_flag.set(dirty);
        });

        let bypass_flag = Rc::clone(&bypass_unload);
        let bypass_seq = Rc::clone(&bypass_rev);
        let on_allow_unload: Rc<dyn Fn()> = Rc::new(move || {
            let next_rev = bypass_seq.get().wrapping_add(1);
            bypass_seq.set(next_rev);
            bypass_flag.set(true);

            let flag = Rc::clone(&bypass_flag);
            let seq = Rc::clone(&bypass_seq);
            spawn(async move {
                sleep_ms(5_000).await;

                if seq.get() == next_rev {
                    flag.set(false);
                }
            });
        });

        let controller = GuardController::new(
            inner.clone(),
            tx,
            on_dialog_change,
            on_document_nav,
            on_before_unload_sync,
            on_allow_unload,
        );

        provide_context(controller.clone());
        provide_history_context(Rc::new(GuardedHistory::new(inner, controller.clone())));

        (
            controller,
            Rc::new(RefCell::new(Some(rx))),
            browser_dirty,
            bypass_unload,
            Rc::new(RefCell::new(Option::<EventGuard>::None)),
        )
    });

    // Bridge browser popstate interceptions back onto the main Dioxus task.
    let ctrl_for_popstate = controller.clone();
    let rx_slot = popstate_rx.clone();
    use_effect(move || {
        let Some(mut rx) = rx_slot.borrow_mut().take() else {
            return;
        };

        let ctrl = ctrl_for_popstate.clone();
        spawn(async move {
            while let Some(event) = rx.next().await {
                match event {
                    PopEvent::SyncCommitted => {
                        ctrl.set_committed_route(ctrl.inner_history.current_route());
                    }
                    PopEvent::Intercept => {
                        ctrl.handle_popstate();
                    }
                }
            }
        });
    });

    // Attach browser `beforeunload` and external same-tab `<a href>` click listeners.
    let ctrl_for_browser = controller.clone();
    let dirty_for_browser = Rc::clone(&browser_dirty);
    let bypass_for_browser = Rc::clone(&bypass_unload);
    let guard_for_effect = Rc::clone(&listener_guard);
    use_effect(move || {
        let ctrl = ctrl_for_browser.clone();
        let dirty = Rc::clone(&dirty_for_browser);
        let bypass = Rc::clone(&bypass_for_browser);

        let guard = subscribe_navigation_guard(
            move || dirty.get(),
            move || bypass.get(),
            move |target_url| ctrl.request_document_leave(target_url),
        );
        *guard_for_effect.borrow_mut() = guard;
    });

    use_drop(move || {
        let _ = listener_guard.borrow_mut().take();
    });

    // Subscribe to dialog revision changes so the AlertDialog opens and closes reactively.
    let _ = *dialog_rev.read();
    let active_messages = controller.pending_messages(&messages);

    let ctrl_cancel = controller.clone();
    let ctrl_stay = controller.clone();
    let ctrl_confirm = controller;

    rsx! {
        {children}

        if let Some(copy) = active_messages {
            AlertDialog {
                overlay_class: "z-[60]".to_owned(),
                oncancel: move |_| ctrl_cancel.cancel_leave(),
                AlertDialogHeader {
                    AlertDialogTitle { "{copy.title}" }
                    AlertDialogDescription { "{copy.description}" }
                }
                AlertDialogFooter {
                    Button {
                        variant: ButtonVariant::Outline,
                        size: ButtonSize::Sm,
                        onclick: move |_| ctrl_stay.cancel_leave(),
                        "{copy.stay_label}"
                    }
                    Button {
                        variant: ButtonVariant::Destructive,
                        size: ButtonSize::Sm,
                        onclick: move |_| ctrl_confirm.confirm_leave(),
                        "{copy.leave_label}"
                    }
                }
            }
        }
    }
}

fn route_pathname(route: &str) -> &str {
    let without_hash = route.split('#').next().unwrap_or(route);
    without_hash.split('?').next().unwrap_or(without_hash)
}

fn same_pathname(a: &str, b: &str) -> bool {
    route_pathname(a) == route_pathname(b)
}

#[cfg(test)]
mod test {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dioxus::history::{History, MemoryHistory};
    use futures::channel::mpsc::unbounded;

    use super::{
        GuardController, GuardedHistory, NavigationGuardMessages, PendingLeave, same_pathname,
    };

    fn test_harness(initial: &str) -> (GuardedHistory, GuardController, Rc<Cell<usize>>) {
        let mem = Rc::new(MemoryHistory::with_initial_path(initial.to_owned()));
        let (tx, _rx) = unbounded();
        let dialog_changes = Rc::new(Cell::new(0));
        let dc = Rc::clone(&dialog_changes);

        let controller = GuardController::new(
            mem.clone(),
            tx,
            Rc::new(move || dc.set(dc.get() + 1)),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
            Rc::new(|| {}),
        );

        (
            GuardedHistory::new(mem, controller.clone()),
            controller,
            dialog_changes,
        )
    }

    #[test]
    fn same_pathname_ignores_query_and_hash_changes() {
        assert!(same_pathname(
            "/console/devices/1?step=general",
            "/console/devices/1?step=nodes"
        ));
        assert!(same_pathname(
            "/console/bundles/default#top",
            "/console/bundles/default"
        ));
        assert!(!same_pathname("/console/devices/1", "/console/devices/2"));
    }

    #[test]
    fn dirty_push_blocks_until_confirmed_while_query_replace_passes_through() {
        let (hist, ctrl, _) = test_harness("/console/devices/1");
        let updates = Arc::new(AtomicUsize::new(0));
        let updates_cb = Arc::clone(&updates);
        hist.updater(Arc::new(move || {
            updates_cb.fetch_add(1, Ordering::SeqCst);
        }));

        let id = ctrl.allocate_id();
        assert!(ctrl.sync_entry(id, true, Some("this device".to_owned()), None));

        // Same-pathname query replacement must not be blocked.
        hist.replace("/console/devices/1?step=nodes".to_owned());
        assert_eq!(hist.current_route(), "/console/devices/1?step=nodes");
        assert!(
            ctrl.pending_messages(&NavigationGuardMessages::default())
                .is_none()
        );

        // Cross-pathname push is intercepted and keeps the current route intact.
        hist.push("/console/bundles".to_owned());
        assert_eq!(hist.current_route(), "/console/devices/1?step=nodes");
        let prompt = ctrl
            .pending_messages(&NavigationGuardMessages::default())
            .expect("expected confirmation dialog");
        assert!(prompt.description.contains("this device"));

        // Canceling keeps the route and dirty state intact.
        ctrl.cancel_leave();
        assert!(
            ctrl.pending_messages(&NavigationGuardMessages::default())
                .is_none()
        );
        assert!(ctrl.has_dirty());
        assert_eq!(hist.current_route(), "/console/devices/1?step=nodes");

        // Confirming clears dirty state, navigates, and notifies the router.
        hist.push("/console/bundles".to_owned());
        ctrl.confirm_leave();
        assert!(!ctrl.has_dirty());
        assert_eq!(hist.current_route(), "/console/bundles");
        assert_eq!(updates.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn mark_clean_allows_post_save_navigation_and_resets_when_dirty_clears() {
        let (hist, ctrl, _) = test_harness("/console/bundles/new");
        let id = ctrl.allocate_id();

        ctrl.sync_entry(id, true, None, None);
        ctrl.mark_clean(id);
        assert!(!ctrl.has_dirty());

        // Navigation immediately after mark_clean succeeds without prompting.
        hist.push("/console/bundles/saved".to_owned());
        assert_eq!(hist.current_route(), "/console/bundles/saved");

        // Once the form observes is_dirty == false, a later edit arms the guard again.
        ctrl.sync_entry(id, false, None, None);
        ctrl.sync_entry(id, true, None, None);
        assert!(ctrl.has_dirty());
    }

    #[test]
    fn popstate_restores_url_until_confirmed() {
        let (hist, ctrl, _) = test_harness("/console/devices");
        let updates = Arc::new(AtomicUsize::new(0));
        let updates_cb = Arc::clone(&updates);
        hist.updater(Arc::new(move || {
            updates_cb.fetch_add(1, Ordering::SeqCst);
        }));

        hist.push("/console/devices/1".to_owned());
        let id = ctrl.allocate_id();
        ctrl.sync_entry(id, true, None, None);

        // Simulate the browser moving back to `/console/devices` before popstate runs.
        ctrl.inner_history.go_back();
        assert_eq!(hist.current_route(), "/console/devices");

        ctrl.handle_popstate();
        assert_eq!(hist.current_route(), "/console/devices/1");
        assert!(matches!(
            ctrl.state.borrow().pending,
            Some(PendingLeave::PopState { ref target }) if target == "/console/devices"
        ));
        assert_eq!(updates.load(Ordering::SeqCst), 0);

        ctrl.confirm_leave();
        assert_eq!(hist.current_route(), "/console/devices");
        assert_eq!(updates.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn clean_popstate_updates_committed_route_for_subsequent_dirty_back() {
        let (hist, ctrl, _) = test_harness("/console");
        hist.push("/console/devices".to_owned());
        hist.push("/console/devices/1".to_owned());

        // Clean browser Back to `/console/devices` updates committed_route.
        ctrl.inner_history.go_back();
        ctrl.set_committed_route(ctrl.inner_history.current_route());
        assert_eq!(ctrl.state.borrow().committed_route, "/console/devices");

        // Now mark dirty on `/console/devices` and hit Back again to `/console`.
        let id = ctrl.allocate_id();
        ctrl.sync_entry(id, true, None, None);
        ctrl.inner_history.go_back();
        assert_eq!(hist.current_route(), "/console");

        ctrl.handle_popstate();
        assert_eq!(hist.current_route(), "/console/devices");
    }
}
