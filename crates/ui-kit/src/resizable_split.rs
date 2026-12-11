use dioxus::core::current_scope_id;
use dioxus::prelude::*;

use crate::browser::{storage_get_raw, storage_set_raw};

fn clamp_width(width: f64, min_px: f64, max_px: f64) -> f64 {
    width.clamp(min_px, max_px.max(min_px))
}

#[component]
pub fn ResizableSplit(
    left: Element,
    right: Element,
    #[props(default = 480.0)] default_right_px: f64,
    #[props(default = 320.0)] min_right_px: f64,
    #[props(default = 760.0)] max_right_px: f64,
    #[props(default)] collapsed: bool,
    #[props(default)] storage_key: Option<&'static str>,
    #[props(default)] class: String,
    #[props(default)] left_class: String,
    #[props(default)] right_class: String,
) -> Element {
    let container_id = use_hook(|| format!("buh-split-{}", current_scope_id().0));
    let mut right_px = use_signal(|| clamp_width(default_right_px, min_right_px, max_right_px));
    let mut dragging = use_signal(|| false);
    let mut drag_start_x = use_signal(|| 0.0_f64);
    let mut drag_start_width = use_signal(|| default_right_px);

    use_effect(move || {
        let Some(key) = storage_key else {
            return;
        };

        if let Some(raw) = storage_get_raw(key)
            && let Ok(stored) = raw.parse::<f64>()
            && stored.is_finite()
        {
            right_px.set(clamp_width(stored, min_right_px, max_right_px));
        }
    });

    let persist_width = move |width: f64| {
        let Some(key) = storage_key else {
            return;
        };

        let rounded = width.round() as i64;
        storage_set_raw(key, &rounded.to_string());
    };

    let current_width = *right_px.read();
    let is_dragging = *dragging.read();

    let handle_cls = if is_dragging {
        "bg-primary/60"
    } else {
        "bg-border group-hover/split:bg-primary/50"
    };

    rsx! {
        div {
            id: "{container_id}",
            class: "relative flex min-h-0 flex-1 flex-col xl:flex-row {class}",
            onmousemove: move |evt: MouseEvent| {
                if !*dragging.peek() {
                    return;
                }

                let delta = *drag_start_x.peek() - evt.client_coordinates().x;
                let next = clamp_width(*drag_start_width.peek() + delta, min_right_px, max_right_px);
                right_px.set(next);
            },
            onmouseup: move |_| {
                if *dragging.peek() {
                    dragging.set(false);
                    persist_width(*right_px.peek());
                }
            },
            onmouseleave: move |_| {
                if *dragging.peek() {
                    dragging.set(false);
                    persist_width(*right_px.peek());
                }
            },

            div { class: "flex min-h-0 min-w-0 flex-1 flex-col {left_class}",
                {left}
            }

            if !collapsed {
                div {
                    role: "separator",
                    tabindex: 0,
                    aria_orientation: "vertical",
                    aria_label: "Resize split pane",
                    aria_valuemin: "{min_right_px as i64}",
                    aria_valuemax: "{max_right_px as i64}",
                    aria_valuenow: "{current_width as i64}",
                    class: "group/split relative hidden w-px shrink-0 cursor-col-resize select-none xl:block {handle_cls}",
                    onmousedown: move |evt: MouseEvent| {
                        evt.prevent_default();
                        drag_start_x.set(evt.client_coordinates().x);
                        drag_start_width.set(*right_px.peek());
                        dragging.set(true);
                    },
                    onkeydown: move |evt: KeyboardEvent| {
                        let step = match evt.key() {
                            Key::ArrowLeft => 24.0,
                            Key::ArrowRight => -24.0,
                            _ => return,
                        };

                        evt.prevent_default();
                        let next = clamp_width(*right_px.peek() + step, min_right_px, max_right_px);
                        right_px.set(next);
                        persist_width(next);
                    },
                    div {
                        aria_hidden: "true",
                        class: "absolute inset-y-0 -left-1.5 -right-1.5 z-10",
                    }
                    div {
                        aria_hidden: "true",
                        class: "ui-transition pointer-events-none absolute left-1/2 top-1/2 z-20 h-9 w-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full border border-border-strong bg-card/90 group-hover/split:border-primary/60 group-hover/split:bg-primary/25",
                    }
                }

                div {
                    class: "flex min-h-0 shrink-0 flex-col border-t border-border xl:w-(--buh-split-right) xl:border-t-0 {right_class}",
                    style: "--buh-split-right: {current_width:.0}px;",
                    {right}
                }
            }
        }
    }
}
