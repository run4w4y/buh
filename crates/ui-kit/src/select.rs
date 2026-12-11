use dioxus::core::current_scope_id;
use dioxus::prelude::*;
use strum::IntoStaticStr;

use crate::browser::focus_selector;
use crate::field::{FieldContext, resolve_control_attrs, use_field_context};
use crate::floating::{
    FloatingOptions, FloatingPlacement, HeightConstraint, MatchWidth, ReferenceTarget,
    mount_floating, unmount_floating,
};
use crate::icon::{Icon, IconName, IconSize};

#[derive(Clone, Copy)]
struct SelectContext {
    target_id: Signal<String>,
    value: ReadSignal<String>,
    disabled: bool,
    open: Signal<bool>,
    onchange: Option<EventHandler<String>>,
}

impl SelectContext {
    fn select(mut self, next: String) {
        self.open.set(false);

        if let Some(handler) = self.onchange {
            handler.call(next);
        }
    }
}

/// Preferred popover placement relative to [`SelectTrigger`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntoStaticStr)]
pub enum SelectPosition {
    #[default]
    Below,
    Above,
}

impl SelectPosition {
    fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Root controlled select container providing shared state to trigger, value, and options.
#[component]
pub fn Select(
    value: ReadSignal<String>,
    #[props(default)] disabled: bool,
    #[props(default)] class: String,
    onchange: Option<EventHandler<String>>,
    children: Element,
) -> Element {
    let target_id = use_signal(|| format!("buh-select-{}", current_scope_id().0));
    let open = use_signal(|| false);
    let field_ctx = use_field_context();
    let is_disabled = disabled || field_ctx.as_ref().is_some_and(FieldContext::is_disabled);

    provide_context(SelectContext {
        target_id,
        value,
        disabled: is_disabled,
        open,
        onchange,
    });

    rsx! {
        div {
            "data-name": "Select",
            class: "relative w-full {class}",
            {children}
        }
    }
}

/// Trigger size presets matching [`crate::ButtonSize`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectSize {
    #[default]
    Default,
    Sm,
}

impl SelectSize {
    fn class(self) -> &'static str {
        match self {
            Self::Default => "h-9 px-3 py-1.5 text-[13.5px]",
            Self::Sm => "h-8 px-2.5 py-1 text-xs",
        }
    }
}

/// Interactive combobox trigger button styled to match Obsidian Glass inputs.
#[component]
pub fn SelectTrigger(
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default)] size: SelectSize,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
    children: Element,
) -> Element {
    let mut ctx = use_context::<SelectContext>();
    let attrs = resolve_control_attrs(id, invalid, false, ctx.disabled, aria_describedby);
    let is_open = *ctx.open.read();
    let target_id = ctx.target_id.read().clone();
    let state = if is_open { "open" } else { "closed" };
    let size_class = size.class();

    let border_state = if attrs.invalid {
        if is_open {
            "border-destructive ring-2 ring-destructive/30"
        } else {
            "border-destructive hover:border-destructive"
        }
    } else if is_open {
        "border-primary/60 ring-2 ring-ring/35"
    } else {
        "border-input hover:border-border-strong"
    };

    let chevron_class = if is_open {
        "rotate-180 text-foreground"
    } else {
        "text-muted-foreground"
    };

    rsx! {
        button {
            r#type: "button",
            role: "combobox",
            id: attrs.id.as_deref(),
            aria_label: aria_label.as_deref(),
            aria_describedby: attrs.aria_describedby.as_deref(),
            aria_haspopup: "listbox",
            aria_expanded: "{is_open}",
            aria_controls: "{target_id}",
            aria_invalid: if attrs.invalid { Some("true") } else { None },
            disabled: attrs.disabled,
            "data-name": "SelectTrigger",
            "data-state": "{state}",
            "data-invalid": if attrs.invalid { Some("") } else { None },
            "data-field-path": attrs.field_path.as_deref(),
            "data-select-trigger": "{target_id}",
            class: "ui-transition surface-input inline-flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border text-left text-foreground focus-visible:border-primary/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/35 disabled:cursor-not-allowed disabled:opacity-50 {size_class} {border_state} {class}",
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();

                if attrs.disabled {
                    return;
                }

                let next = !*ctx.open.read();
                ctx.open.set(next);
            },
            onkeydown: move |evt: KeyboardEvent| {
                if attrs.disabled {
                    return;
                }

                if matches!(evt.key(), Key::ArrowDown | Key::ArrowUp) && !*ctx.open.read() {
                    evt.prevent_default();
                    evt.stop_propagation();
                    ctx.open.set(true);
                }
            },
            onblur: move |evt| {
                if let Some(handler) = &onblur {
                    handler.call(evt.clone());
                }

                if let Some(field_blur) = &attrs.field_on_blur {
                    field_blur.call(evt);
                }
            },
            {children}
            Icon {
                name: IconName::ChevronDown,
                size: IconSize::Sm,
                class: format!("ui-transition {chevron_class}"),
            }
        }
    }
}

/// Displays the selected label (or raw value when no explicit label is given) or placeholder text.
#[component]
pub fn SelectValue(
    #[props(into, default)] label: Option<String>,
    #[props(into, default)] placeholder: Option<String>,
    #[props(default)] class: String,
) -> Element {
    let ctx = use_context::<SelectContext>();
    let current_value = ctx.value.read();

    let (display_text, is_placeholder) = match label.as_deref() {
        Some(text) if !text.is_empty() => (text.to_owned(), false),
        _ if !current_value.is_empty() => (current_value.clone(), false),
        _ => (placeholder.unwrap_or_default(), true),
    };

    let tone = if is_placeholder {
        "text-muted-foreground/75"
    } else {
        "text-foreground"
    };

    rsx! {
        span {
            "data-name": "SelectValue",
            class: "min-w-0 flex-1 truncate {tone} {class}",
            "{display_text}"
        }
    }
}

/// Top-layer popover surface containing [`SelectGroup`] / [`SelectOption`] items.
#[component]
pub fn SelectContent(
    #[props(default)] class: String,
    #[props(default)] position: SelectPosition,
    children: Element,
) -> Element {
    let ctx = use_context::<SelectContext>();

    if !*ctx.open.read() {
        return rsx! {};
    }

    rsx! {
        SelectPopover {
            class,
            position,
            {children}
        }
    }
}

#[component]
fn SelectPopover(class: String, position: SelectPosition, children: Element) -> Element {
    let mut ctx = use_context::<SelectContext>();
    let target_id = ctx.target_id.read().clone();
    let cleanup_id = target_id.clone();
    let mount_id = target_id.clone();

    let placement = match position {
        SelectPosition::Below => FloatingPlacement::BottomStart,
        SelectPosition::Above => FloatingPlacement::TopStart,
    };

    use_drop(move || {
        unmount_floating(&cleanup_id);
    });

    rsx! {
        div {
            id: "{target_id}",
            popover: "manual",
            "data-name": "SelectContent",
            "data-state": "open",
            "data-position": position.as_str(),
            class: "glass-popover animate-popover-in fixed inset-auto m-0 overflow-y-auto rounded-xl border border-border-strong p-1.5 text-card-foreground outline-none [scrollbar-width:none] [&::-webkit-scrollbar]:hidden {class}",
            onclick: move |evt: MouseEvent| evt.stop_propagation(),
            onmounted: move |_| {
                mount_floating(
                    FloatingOptions::builder()
                        .reference(ReferenceTarget::Selector(format!(
                            "[data-select-trigger=\"{mount_id}\"]"
                        )))
                        .floating_id(mount_id.clone())
                        .placement(placement)
                        .exclusive_group("select")
                        .match_width(MatchWidth::Min { min_px: 140 })
                        .constrain_height(HeightConstraint {
                            min_px: 120,
                            max_px: Some(300),
                        })
                        .close_on_tab(true)
                        .close_on_reference_hidden(true)
                        .refocus_on_escape(true)
                        .listbox_keyboard(true)
                        .build(),
                    EventHandler::new(move |()| ctx.open.set(false)),
                );
            },
            div {
                "data-select-scroll-up": "true",
                class: "sticky -top-1.5 z-10 hidden items-center justify-center bg-card/85 py-0.5 backdrop-blur-xs",
                Icon {
                    name: IconName::ChevronDown,
                    size: IconSize::Xs,
                    class: "rotate-180 text-muted-foreground".to_owned(),
                }
            }
            {children}
            div {
                "data-select-scroll-down": "true",
                class: "sticky -bottom-1.5 z-10 hidden items-center justify-center bg-card/85 py-0.5 backdrop-blur-xs",
                Icon {
                    name: IconName::ChevronDown,
                    size: IconSize::Xs,
                    class: "text-muted-foreground".to_owned(),
                }
            }
        }
    }
}

/// Listbox grouping one or more [`SelectOption`] elements.
#[component]
pub fn SelectGroup(
    #[props(into, default)] aria_label: Option<String>,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    rsx! {
        ul {
            "data-name": "SelectGroup",
            role: "listbox",
            aria_label: aria_label.as_deref().unwrap_or("Select options"),
            class: "space-y-0.5 {class}",
            {children}
        }
    }
}

/// Selectable listbox option with active highlight and check indicator.
#[component]
pub fn SelectOption(
    #[props(into)] value: String,
    #[props(default)] disabled: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let ctx = use_context::<SelectContext>();
    let selected = *ctx.value.read() == value;
    let target_id = ctx.target_id.read().clone();
    let click_value = value.clone();
    let key_value = value;

    let item_tone = if selected {
        "bg-accent font-semibold text-accent-foreground"
    } else {
        "text-foreground hover:bg-accent hover:text-accent-foreground focus-visible:bg-accent focus-visible:text-accent-foreground"
    };

    let check_visibility = if selected { "opacity-100" } else { "opacity-0" };

    rsx! {
        li {
            role: "option",
            tabindex: if disabled { "-1" } else { "0" },
            aria_selected: "{selected}",
            aria_disabled: if disabled { Some("true") } else { None },
            "data-name": "SelectOption",
            "data-select-option": "true",
            class: "ui-transition group flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium outline-none aria-disabled:pointer-events-none aria-disabled:opacity-45 {item_tone} {class}",
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();

                if disabled {
                    return;
                }

                ctx.select(click_value.clone());
            },
            onkeydown: move |evt: KeyboardEvent| {
                if disabled {
                    return;
                }

                let activate = matches!(evt.key(), Key::Enter)
                    || matches!(evt.key(), Key::Character(ref s) if s == " ");

                if !activate {
                    return;
                }

                evt.prevent_default();
                evt.stop_propagation();
                ctx.select(key_value.clone());
                focus_selector(&format!("[data-select-trigger=\"{target_id}\"]"));
            },
            span { class: "min-w-0 flex-1 truncate", {children} }
            Icon {
                name: IconName::Check,
                size: IconSize::Xs,
                class: format!("text-primary {check_visibility}"),
            }
        }
    }
}
