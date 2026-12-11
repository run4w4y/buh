use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use derive_where::derive_where;
use dioxus::prelude::*;
use undo::{Edit, Merged, Record};
use web_time::Instant;

use crate::browser::{
    EventGuard, acquire_body_scroll_lock, copy_to_clipboard, release_body_scroll_lock, sleep_ms,
    subscribe_media_query,
};

const MAX_HISTORY_DEPTH: usize = 128;
const COALESCE_WINDOW: Duration = Duration::from_millis(600);
const CLIPBOARD_RESET_MS: u32 = 1_800;

#[derive(Clone, Copy)]
pub struct ClipboardHandle {
    copied: Signal<bool>,
    copy_rev: Signal<u64>,
}

impl ClipboardHandle {
    pub fn copied(&self) -> bool {
        *self.copied.read()
    }

    pub fn copy(&mut self, text: impl Into<String>) {
        let value = text.into();
        let next_rev = self.copy_rev.read().wrapping_add(1);

        self.copy_rev.set(next_rev);
        self.copied.set(true);

        let mut copied = self.copied;
        let copy_rev = self.copy_rev;

        spawn(async move {
            copy_to_clipboard(&value).await;
            sleep_ms(CLIPBOARD_RESET_MS).await;

            if *copy_rev.read() == next_rev {
                copied.set(false);
            }
        });
    }

    pub fn reset(&mut self) {
        self.copied.set(false);
    }
}

pub fn use_clipboard() -> ClipboardHandle {
    let copied = use_signal(|| false);
    let copy_rev = use_signal(|| 0_u64);

    ClipboardHandle { copied, copy_rev }
}

/// Reference-counted body scroll lock safe across nested dialogs, sheets, and drawers.
pub(crate) fn use_scroll_lock(active: bool) {
    let mut locked = use_signal(|| false);

    use_effect(use_reactive!(|active| {
        let currently_locked = *locked.peek();

        if active && !currently_locked {
            locked.set(true);
            acquire_body_scroll_lock();
        } else if !active && currently_locked {
            locked.set(false);
            release_body_scroll_lock();
        }
    }));

    use_drop(move || {
        if *locked.peek() {
            release_body_scroll_lock();
        }
    });
}

/// Reactively tracks a CSS media query, cleaning up its DOM listener automatically on unmount.
pub fn use_media_query(query: &'static str) -> Signal<bool> {
    let mut matches = use_signal(|| false);
    let guard_slot: Rc<RefCell<Option<EventGuard>>> = use_hook(|| Rc::new(RefCell::new(None)));

    let slot_for_effect = Rc::clone(&guard_slot);
    use_effect(move || {
        if let Some((initial, guard)) = subscribe_media_query(query, move |next| matches.set(next))
        {
            matches.set(initial);
            *slot_for_effect.borrow_mut() = Some(guard);
        }
    });

    use_drop(move || {
        let _ = guard_slot.borrow_mut().take();
    });

    matches
}

#[derive(Debug, Clone)]
struct SwapEdit<T, K> {
    before: T,
    after: T,
    group: Option<K>,
    at: Instant,
}

impl<T: Clone + PartialEq, K: PartialEq> Edit for SwapEdit<T, K> {
    type Target = T;
    type Output = ();

    fn edit(&mut self, target: &mut Self::Target) {
        *target = self.after.clone();
    }

    fn undo(&mut self, target: &mut Self::Target) {
        *target = self.before.clone();
    }

    fn merge(&mut self, other: Self) -> Merged<Self> {
        let same_group = self.group.is_some() && self.group == other.group;
        let within_window = other.at.saturating_duration_since(self.at) <= COALESCE_WINDOW;

        if !same_group || !within_window {
            return Merged::No(other);
        }

        self.after = other.after;
        self.at = other.at;

        if self.before == self.after {
            Merged::Annul
        } else {
            Merged::Yes
        }
    }
}

#[derive(Debug)]
pub struct HistoryStack<T, K = ()> {
    present: T,
    saved: T,
    record: Record<SwapEdit<T, K>>,
}

impl<T: Clone + PartialEq, K: PartialEq> HistoryStack<T, K> {
    pub fn new(initial: T) -> Self {
        let mut record = Record::builder().limit(MAX_HISTORY_DEPTH).build();
        record.set_saved();

        Self {
            saved: initial.clone(),
            present: initial,
            record,
        }
    }

    pub fn present(&self) -> &T {
        &self.present
    }

    pub fn can_undo(&self) -> bool {
        self.record.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.record.can_redo()
    }

    pub fn is_dirty(&self) -> bool {
        self.present != self.saved
    }

    pub fn push(&mut self, next: T) {
        self.push_grouped(next, None);
    }

    pub fn push_grouped(&mut self, next: T, group: Option<K>) {
        self.push_at(next, group, Instant::now());
    }

    fn push_at(&mut self, next: T, group: Option<K>, at: Instant) {
        if next == self.present {
            return;
        }

        let edit = SwapEdit {
            before: self.present.clone(),
            after: next,
            group,
            at,
        };

        self.record.edit(&mut self.present, edit);
    }

    pub fn undo(&mut self) -> Option<T> {
        self.record.undo(&mut self.present)?;
        Some(self.present.clone())
    }

    pub fn redo(&mut self) -> Option<T> {
        self.record.redo(&mut self.present)?;
        Some(self.present.clone())
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.present.clone();
        self.record.set_saved();
    }

    pub fn reset(&mut self, value: T) {
        self.record.clear();
        self.present = value.clone();
        self.saved = value;
        self.record.set_saved();
    }
}

#[derive_where(Clone, Copy)]
pub struct HistoryHandle<T: 'static, K: 'static = ()> {
    inner: Signal<HistoryStack<T, K>>,
}

impl<T: Clone + PartialEq + 'static, K: PartialEq + 'static> HistoryHandle<T, K> {
    pub fn can_undo(&self) -> bool {
        self.inner.read().can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.inner.read().can_redo()
    }

    pub fn is_dirty(&self) -> bool {
        self.inner.read().is_dirty()
    }

    pub fn push(&mut self, next: T) {
        self.inner.write().push(next);
    }

    pub fn push_grouped(&mut self, next: T, group: Option<K>) {
        self.inner.write().push_grouped(next, group);
    }

    pub fn undo(&mut self) -> Option<T> {
        self.inner.write().undo()
    }

    pub fn redo(&mut self) -> Option<T> {
        self.inner.write().redo()
    }

    pub fn mark_saved(&mut self) {
        self.inner.write().mark_saved();
    }

    pub fn reset(&mut self, value: T) {
        self.inner.write().reset(value);
    }
}

pub fn use_grouped_history<T: Clone + PartialEq + 'static, K: PartialEq + 'static>(
    initial: impl FnOnce() -> T,
) -> HistoryHandle<T, K> {
    let inner = use_signal(move || HistoryStack::new(initial()));

    HistoryHandle { inner }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use web_time::Instant;

    use super::{COALESCE_WINDOW, HistoryStack};

    #[test]
    fn history_pushes_undoes_redoes_and_clears_future_on_branch() {
        let mut history: HistoryStack<u32> = HistoryStack::new(1);

        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert!(!history.is_dirty());

        history.push(1);
        assert!(!history.can_undo());
        assert!(!history.is_dirty());

        history.push(2);
        history.push(3);
        assert_eq!(*history.present(), 3);
        assert!(history.can_undo());
        assert!(history.is_dirty());

        assert_eq!(history.undo(), Some(2));
        assert!(history.can_redo());

        assert_eq!(history.redo(), Some(3));
        assert!(!history.can_redo());

        assert_eq!(history.undo(), Some(2));
        assert_eq!(history.undo(), Some(1));
        assert!(!history.is_dirty());

        history.push(4);
        assert_eq!(*history.present(), 4);
        assert!(!history.can_redo());
        assert!(history.is_dirty());

        history.mark_saved();
        assert!(!history.is_dirty());

        history.reset(10);
        assert_eq!(*history.present(), 10);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert!(!history.is_dirty());
    }

    #[test]
    fn grouped_edits_coalesce_within_window_and_annul_no_ops() {
        let mut history: HistoryStack<String, u8> = HistoryStack::new("a".to_owned());
        let t0 = Instant::now();

        history.push_at("ab".to_owned(), Some(1), t0);
        history.push_at("abc".to_owned(), Some(1), t0 + Duration::from_millis(100));
        assert_eq!(history.undo(), Some("a".to_owned()));
        assert!(!history.can_undo());

        // Typing then deleting back to the starting value within the window annuls the edit.
        let t1 = t0 + COALESCE_WINDOW + Duration::from_millis(50);
        history.push_at("ax".to_owned(), Some(1), t1);
        history.push_at("a".to_owned(), Some(1), t1 + Duration::from_millis(50));
        assert!(!history.can_undo());
        assert!(!history.is_dirty());

        // Edits beyond the window or with a different group stay distinct.
        let t2 = t1 + COALESCE_WINDOW + Duration::from_millis(50);
        history.push_at("ax".to_owned(), Some(1), t2);
        history.push_at(
            "axy".to_owned(),
            Some(1),
            t2 + COALESCE_WINDOW + Duration::from_millis(10),
        );
        assert_eq!(history.undo(), Some("ax".to_owned()));
        assert_eq!(history.undo(), Some("a".to_owned()));
    }
}
