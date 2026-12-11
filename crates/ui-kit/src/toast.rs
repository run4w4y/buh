use dioxus::prelude::*;

use crate::browser::sleep_ms;
use crate::icon::{Icon, IconName, IconSize};

const MAX_TOASTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastVariant {
    #[default]
    Default,
    Success,
    Warning,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub variant: ToastVariant,
    pub message: String,
    pub description: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct ToasterHandle {
    items: Signal<Vec<ToastItem>>,
    next_id: Signal<u64>,
}

impl ToasterHandle {
    pub fn push(
        &mut self,
        variant: ToastVariant,
        message: impl Into<String>,
        description: Option<String>,
    ) -> u64 {
        let id = {
            let current = *self.next_id.peek();
            let next = current.wrapping_add(1).max(1);
            self.next_id.set(next);
            next
        };

        let item = ToastItem {
            id,
            variant,
            message: message.into(),
            description,
        };

        self.items.with_mut(|list| {
            list.push(item);

            if list.len() > MAX_TOASTS {
                let excess = list.len() - MAX_TOASTS;
                list.drain(0..excess);
            }
        });

        id
    }

    pub fn success(&mut self, message: impl Into<String>) -> u64 {
        self.push(ToastVariant::Success, message, None)
    }

    pub fn error(&mut self, message: impl Into<String>) -> u64 {
        self.push(ToastVariant::Destructive, message, None)
    }

    pub fn info(&mut self, message: impl Into<String>) -> u64 {
        self.push(ToastVariant::Default, message, None)
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items
            .with_mut(|list| list.retain(|toast| toast.id != id));
    }

    pub fn clear(&mut self) {
        self.items.with_mut(Vec::clear);
    }
}

pub fn use_toaster_provider() -> ToasterHandle {
    let items = use_signal(Vec::new);
    let next_id = use_signal(|| 0_u64);
    let handle = ToasterHandle { items, next_id };

    use_context_provider(move || handle);
    handle
}

pub fn use_toaster() -> ToasterHandle {
    use_context::<ToasterHandle>()
}

#[component]
pub fn Toaster() -> Element {
    let toaster = use_toaster();
    let list = toaster.items.read().clone();

    if list.is_empty() {
        return rsx! {};
    }

    let last_idx = list.len().saturating_sub(1);

    rsx! {
        div {
            aria_label: "Notifications",
            class: "pointer-events-none fixed right-4 bottom-4 z-50 flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-2 sm:right-5 sm:bottom-5",
            for (idx, toast) in list.into_iter().enumerate() {
                ToastRow {
                    key: "{toast.id}",
                    toast,
                    is_latest: idx == last_idx,
                    toaster,
                }
            }
        }
    }
}

#[component]
fn ToastRow(toast: ToastItem, is_latest: bool, mut toaster: ToasterHandle) -> Element {
    let toast_id = toast.id;
    let duration_ms = match toast.variant {
        ToastVariant::Destructive => 8_000_u32,
        ToastVariant::Warning => 6_500_u32,
        ToastVariant::Default | ToastVariant::Success => 4_500_u32,
    };

    // Run auto-dismiss inside the persistent Toaster host scope so closing a
    // modal or sheet that pushed the toast never cancels its timer.
    use_effect(move || {
        spawn(async move {
            sleep_ms(duration_ms).await;
            toaster.dismiss(toast_id);
        });
    });

    let (icon, tone_cls, icon_cls) = match toast.variant {
        ToastVariant::Default => (
            IconName::Info,
            "border-border-strong text-card-foreground",
            "text-primary",
        ),
        ToastVariant::Success => (
            IconName::CheckCircle,
            "border-success/35 text-card-foreground",
            "text-success",
        ),
        ToastVariant::Warning => (
            IconName::AlertTriangle,
            "border-warning/35 text-card-foreground",
            "text-warning",
        ),
        ToastVariant::Destructive => (
            IconName::AlertCircle,
            "border-destructive/45 text-card-foreground",
            "text-destructive",
        ),
    };

    let role = if is_latest { "alert" } else { "status" };

    rsx! {
        div {
            role: "{role}",
            class: "glass-popover animate-toast-in pointer-events-auto flex items-start gap-2.5 rounded-xl border px-3.5 py-3 text-[13px] {tone_cls}",
            span { class: "mt-0.5 shrink-0 {icon_cls}",
                Icon { name: icon, size: IconSize::Md }
            }
            div { class: "min-w-0 flex-1 space-y-0.5",
                p { class: "font-medium leading-snug text-foreground", "{toast.message}" }
                if let Some(desc) = &toast.description {
                    p { class: "text-xs leading-relaxed text-muted-foreground", "{desc}" }
                }
            }
            button {
                r#type: "button",
                aria_label: "Dismiss notification",
                class: "ui-transition -mr-1 -mt-0.5 inline-flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground",
                onclick: move |_| toaster.dismiss(toast_id),
                Icon { name: IconName::Close, size: IconSize::Sm }
            }
        }
    }
}
