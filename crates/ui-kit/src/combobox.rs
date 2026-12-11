use dioxus::core::current_scope_id;
use dioxus::prelude::*;

use crate::field::resolve_control_attrs;
use crate::floating::{
    FloatingOptions, FloatingPlacement, HeightConstraint, MatchWidth, ReferenceTarget,
    mount_floating, unmount_floating,
};
use crate::icon::{Icon, IconName, IconSize};
use crate::input_group::{AddonAlign, InputGroup, InputGroupAddon, InputGroupInput};

/// Searchable autocomplete combobox that allows both picking a suggestion and typing a custom value.
#[component]
pub fn Combobox(
    value: String,
    options: Vec<String>,
    #[props(default)] id: Option<String>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] aria_describedby: Option<String>,
    #[props(default)] placeholder: String,
    #[props(default)] disabled: bool,
    #[props(default)] borderless: bool,
    #[props(into, default)] invalid: Option<bool>,
    #[props(default)] class: String,
    onchange: EventHandler<String>,
    #[props(default)] onblur: Option<EventHandler<FocusEvent>>,
) -> Element {
    let attrs = resolve_control_attrs(id, invalid, false, disabled, aria_describedby);
    let scope_id = use_hook(|| current_scope_id().0);
    let trigger_id = format!("buh-cb-trigger-{scope_id}");
    let listbox_id = format!("buh-cb-list-{scope_id}");
    let mut open = use_signal(|| false);
    let is_open = *open.read();
    let needle = value.trim().to_ascii_lowercase();

    let matches: Vec<String> = options
        .iter()
        .filter(|opt| needle.is_empty() || opt.to_ascii_lowercase().contains(&needle))
        .take(12)
        .cloned()
        .collect();

    rsx! {
        div {
            id: "{trigger_id}",
            class: "relative {class}",
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    open.set(false);
                }
            },
            if borderless {
                div {
                    class: if attrs.invalid {
                        "ui-transition surface-input flex h-7 w-full items-center overflow-hidden rounded-lg border border-destructive/60 text-xs text-foreground focus-within:border-destructive focus-within:bg-background/80 focus-within:ring-2 focus-within:ring-destructive/30"
                    } else {
                        "ui-transition surface-input flex h-7 w-full items-center overflow-hidden rounded-lg border border-transparent text-xs text-foreground focus-within:border-border focus-within:bg-background/80 focus-within:ring-2 focus-within:ring-ring/35"
                    },
                    input {
                        id: attrs.id.as_deref(),
                        aria_label: aria_label.as_deref(),
                        aria_describedby: attrs.aria_describedby.as_deref(),
                        aria_invalid: if attrs.invalid { Some("true") } else { None },
                        "data-invalid": if attrs.invalid { Some("") } else { None },
                        "data-field-path": attrs.field_path.as_deref(),
                        r#type: "text",
                        value: "{value}",
                        placeholder: "{placeholder}",
                        disabled: attrs.disabled,
                        class: "h-full min-w-0 flex-1 bg-transparent px-2 font-mono text-xs text-foreground placeholder:text-muted-foreground/75 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50",
                        oninput: move |evt: FormEvent| {
                            onchange.call(evt.value());
                            open.set(true);
                        },
                        onblur: move |evt| {
                            if let Some(handler) = &onblur {
                                handler.call(evt.clone());
                            }

                            if let Some(field_blur) = &attrs.field_on_blur {
                                field_blur.call(evt);
                            }
                        },
                    }
                    if !options.is_empty() {
                        div { class: "flex shrink-0 items-center pr-1",
                            button {
                                r#type: "button",
                                disabled: attrs.disabled,
                                aria_label: "Toggle suggestions",
                                aria_expanded: "{is_open}",
                                class: "ui-transition inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-secondary hover:text-foreground disabled:pointer-events-none disabled:opacity-45",
                                onclick: move |_| open.set(!is_open),
                                Icon { name: IconName::ChevronDown, size: IconSize::Xs }
                            }
                        }
                    }
                }
            } else {
                InputGroup { invalid: attrs.invalid,
                    InputGroupInput {
                        id: attrs.id,
                        aria_label,
                        aria_describedby: attrs.aria_describedby,
                        value: value.clone(),
                        placeholder,
                        disabled: attrs.disabled,
                        invalid: attrs.invalid,
                        class: "font-mono text-xs".to_owned(),
                        oninput: move |evt: FormEvent| {
                            onchange.call(evt.value());
                            open.set(true);
                        },
                        onblur,
                    }
                    if !options.is_empty() {
                        InputGroupAddon { align: AddonAlign::End,
                            button {
                                r#type: "button",
                                disabled: attrs.disabled,
                                aria_label: "Toggle suggestions",
                                aria_expanded: "{is_open}",
                                class: "ui-transition inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-secondary hover:text-foreground disabled:pointer-events-none disabled:opacity-45",
                                onclick: move |_| open.set(!is_open),
                                Icon { name: IconName::ChevronDown, size: IconSize::Xs }
                            }
                        }
                    }
                }
            }

            if is_open && !matches.is_empty() {
                ComboboxPopover {
                    trigger_id: trigger_id.clone(),
                    listbox_id,
                    value,
                    matches,
                    onselect: move |next: String| {
                        onchange.call(next);
                        open.set(false);
                    },
                    onclose: move |()| open.set(false),
                }
            }
        }
    }
}

#[component]
fn ComboboxPopover(
    trigger_id: String,
    listbox_id: String,
    value: String,
    matches: Vec<String>,
    onselect: EventHandler<String>,
    onclose: EventHandler<()>,
) -> Element {
    let cleanup_id = listbox_id.clone();
    let mount_trigger_id = trigger_id;
    let mount_listbox_id = listbox_id.clone();

    use_drop(move || {
        unmount_floating(&cleanup_id);
    });

    rsx! {
        div {
            id: "{listbox_id}",
            popover: "manual",
            role: "listbox",
            class: "glass-popover animate-popover-in ui-scrollbar fixed inset-auto m-0 overflow-y-auto rounded-xl border border-border-strong p-1 text-card-foreground outline-none",
            onclick: move |evt: MouseEvent| evt.stop_propagation(),
            onmounted: move |_| {
                mount_floating(
                    FloatingOptions::builder()
                        .reference(ReferenceTarget::Id(mount_trigger_id.clone()))
                        .floating_id(mount_listbox_id.clone())
                        .placement(FloatingPlacement::BottomStart)
                        .offset(4)
                        .match_width(MatchWidth::Exact)
                        .constrain_height(HeightConstraint {
                            min_px: 120,
                            max_px: Some(208),
                        })
                        .build(),
                    onclose,
                );
            },
            for opt in matches {
                {
                    let is_selected = opt == value;
                    let opt_click = opt.clone();

                    rsx! {
                        button {
                            key: "{opt}",
                            r#type: "button",
                            role: "option",
                            aria_selected: "{is_selected}",
                            class: "ui-transition flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left font-mono text-xs text-foreground hover:bg-accent",
                            onclick: move |_| onselect.call(opt_click.clone()),
                            span { class: "truncate", "{opt}" }
                            if is_selected {
                                Icon { name: IconName::Check, size: IconSize::Xs, class: "text-primary".to_owned() }
                            }
                        }
                    }
                }
            }
        }
    }
}
