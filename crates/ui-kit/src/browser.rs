//! Typed, zero-`eval` browser platform interop backed by `web-sys`, `js-sys`,
//! `gloo-storage`, `gloo-timers`, and `gloo-events` on `wasm32`, with clean
//! no-op fallbacks on SSR/native targets.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// RAII handle keeping one or more DOM event listeners alive until dropped.
#[cfg(target_arch = "wasm32")]
pub struct EventGuard {
    _listeners: Vec<gloo_events::EventListener>,
}

/// No-op event listener guard on non-WASM targets.
#[cfg(not(target_arch = "wasm32"))]
pub struct EventGuard;

/// Formatted local timestamp components computed via cached `Intl.DateTimeFormat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTimestamp {
    pub now_secs: i64,
    pub short: String,
    pub full: String,
}

/// Reads a raw string value from `window.localStorage`.
pub fn storage_get_raw(key: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        use gloo_storage::{LocalStorage, Storage};
        LocalStorage::raw().get_item(key).ok().flatten()
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = key;
        None
    }
}

/// Writes a raw string value to `window.localStorage`, ignoring quota/privacy errors.
pub fn storage_set_raw(key: &str, value: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use gloo_storage::{LocalStorage, Storage};
        let _ = LocalStorage::raw().set_item(key, value);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (key, value);
    }
}

/// Reads and deserializes a JSON value from `window.localStorage`.
pub fn storage_get<T: DeserializeOwned>(key: &str) -> Option<T> {
    #[cfg(target_arch = "wasm32")]
    {
        use gloo_storage::{LocalStorage, Storage};
        LocalStorage::get(key).ok()
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = key;
        None
    }
}

/// Serializes and writes a JSON value to `window.localStorage`.
pub fn storage_set<T: Serialize>(key: &str, value: &T) {
    #[cfg(target_arch = "wasm32")]
    {
        use gloo_storage::{LocalStorage, Storage};
        let _ = LocalStorage::set(key, value);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (key, value);
    }
}

/// Sleeps for `ms` milliseconds using `gloo-timers` on WASM.
pub async fn sleep_ms(ms: u32) {
    #[cfg(target_arch = "wasm32")]
    {
        gloo_timers::future::TimeoutFuture::new(ms).await;
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ms;
    }
}

/// Copies `text` to the browser clipboard via `navigator.clipboard.writeText`,
/// falling back to a temporary off-screen `<textarea>` selection if unavailable.
pub async fn copy_to_clipboard(text: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        use wasm_bindgen_futures::JsFuture;

        let Some(window) = web_sys::window() else {
            return;
        };

        let clipboard = window.navigator().clipboard();

        if JsFuture::from(clipboard.write_text(text)).await.is_ok() {
            return;
        }

        let Some(document) = window.document() else {
            return;
        };
        let Some(body) = document.body() else {
            return;
        };
        let Ok(el) = document.create_element("textarea") else {
            return;
        };
        let Ok(textarea) = el.dyn_into::<web_sys::HtmlTextAreaElement>() else {
            return;
        };

        textarea.set_value(text);
        let _ = textarea.style().set_property("position", "fixed");
        let _ = textarea.style().set_property("opacity", "0");

        if body.append_child(&textarea).is_ok() {
            textarea.select();
            let _ = js_sys::Reflect::get(&document, &"execCommand".into())
                .ok()
                .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
                .and_then(|f| f.call1(&document, &"copy".into()).ok());
            let _ = body.remove_child(&textarea);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = text;
    }
}

/// Increments the reference-counted scroll lock on `document.body`.
pub fn acquire_body_scroll_lock() {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(body) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.body())
        else {
            return;
        };

        let dataset = body.dataset();
        let current = dataset
            .get("scrollLockCount")
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or(0);
        let next = current.saturating_add(1);

        let _ = dataset.set("scrollLockCount", &next.to_string());
        let _ = body.style().set_property("overflow", "hidden");
    }
}

/// Decrements the reference-counted scroll lock on `document.body`, restoring scroll at 0.
pub fn release_body_scroll_lock() {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(body) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.body())
        else {
            return;
        };

        let dataset = body.dataset();
        let current = dataset
            .get("scrollLockCount")
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or(0);
        let next = current.saturating_sub(1);

        let _ = dataset.set("scrollLockCount", &next.to_string());

        if next == 0 {
            let _ = body.style().set_property("overflow", "");
        }
    }
}

/// Evaluates `query` via `window.matchMedia` and subscribes to `change` events.
/// Dropping the returned [`EventGuard`] removes the listener automatically.
pub fn subscribe_media_query(
    query: &str,
    mut on_change: impl FnMut(bool) + 'static,
) -> Option<(bool, EventGuard)> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        let window = web_sys::window()?;
        let mql = window.match_media(query).ok().flatten()?;
        let initial = mql.matches();

        let listener = gloo_events::EventListener::new(&mql, "change", move |event| {
            if let Some(mql_evt) = event.dyn_ref::<web_sys::MediaQueryListEvent>() {
                on_change(mql_evt.matches());
            }
        });

        Some((
            initial,
            EventGuard {
                _listeners: vec![listener],
            },
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (query, &mut on_change);
        None
    }
}

/// Applies the selected theme (`"light"`, `"dark"`, or `"system"`) to `document.documentElement`.
pub fn apply_theme_dom(mode: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(root) = window.document().and_then(|d| d.document_element()) else {
            return;
        };

        let prefers_dark = window
            .match_media("(prefers-color-scheme: dark)")
            .ok()
            .flatten()
            .is_some_and(|mql| mql.matches());
        let dark = mode == "dark" || (mode == "system" && prefers_dark);

        let _ = root.class_list().toggle_with_force("dark", dark);
        let _ = root.set_attribute("data-theme", mode);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = mode;
    }
}

/// Formats a Unix timestamp in milliseconds using cached browser `Intl.DateTimeFormat` instances.
pub fn format_local_timestamp(target_ms: f64) -> Option<LocalTimestamp> {
    #[cfg(target_arch = "wasm32")]
    {
        use std::cell::RefCell;

        use js_sys::{Array, Date, Intl, Object, Reflect};
        use wasm_bindgen::JsValue;

        struct Formatters {
            short: Intl::DateTimeFormat,
            full: Intl::DateTimeFormat,
        }

        thread_local! {
            static FORMATTERS: RefCell<Option<Formatters>> = const { RefCell::new(None) };
        }

        FORMATTERS.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let fmts = borrow.get_or_insert_with(|| {
                let locales = Array::new();

                let short_opts = Object::new();
                let _ = Reflect::set(&short_opts, &"month".into(), &"short".into());
                let _ = Reflect::set(&short_opts, &"day".into(), &"numeric".into());
                let _ = Reflect::set(&short_opts, &"hour".into(), &"2-digit".into());
                let _ = Reflect::set(&short_opts, &"minute".into(), &"2-digit".into());

                let full_opts = Object::new();
                let _ = Reflect::set(&full_opts, &"dateStyle".into(), &"medium".into());
                let _ = Reflect::set(&full_opts, &"timeStyle".into(), &"medium".into());

                Formatters {
                    short: Intl::DateTimeFormat::new(&locales, &short_opts),
                    full: Intl::DateTimeFormat::new(&locales, &full_opts),
                }
            });

            let date = Date::new(&JsValue::from_f64(target_ms));
            let short = fmts
                .short
                .format()
                .call1(&JsValue::UNDEFINED, &date)
                .ok()
                .and_then(|v| v.as_string())?;
            let full = fmts
                .full
                .format()
                .call1(&JsValue::UNDEFINED, &date)
                .ok()
                .and_then(|v| v.as_string())?;
            let now_secs = (Date::now() / 1000.0) as i64;

            Some(LocalTimestamp {
                now_secs,
                short,
                full,
            })
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = target_ms;
        None
    }
}

/// Triggers a client-side file download via `Blob` + `URL.createObjectURL`.
pub fn download_text(filename: &str, content_type: &str, content: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use js_sys::Array;
        use wasm_bindgen::JsCast;
        use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};

        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        let Some(body) = document.body() else {
            return;
        };

        let parts = Array::of1(&content.into());
        let opts = BlobPropertyBag::new();
        opts.set_type(content_type);

        let Ok(blob) = Blob::new_with_str_sequence_and_options(&parts, &opts) else {
            return;
        };
        let Ok(url) = Url::create_object_url_with_blob(&blob) else {
            return;
        };
        let Ok(el) = document.create_element("a") else {
            let _ = Url::revoke_object_url(&url);
            return;
        };
        let Ok(anchor) = el.dyn_into::<HtmlAnchorElement>() else {
            let _ = Url::revoke_object_url(&url);
            return;
        };

        anchor.set_href(&url);
        anchor.set_download(filename);

        if body.append_child(&anchor).is_ok() {
            anchor.click();
            anchor.remove();
        }

        gloo_timers::callback::Timeout::new(1_000, move || {
            let _ = Url::revoke_object_url(&url);
        })
        .forget();
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (filename, content_type, content);
    }
}

/// Focuses the first element matching a CSS selector.
pub fn focus_selector(selector: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        if let Some(el) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.query_selector(selector).ok().flatten())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = el.focus();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = selector;
    }
}

/// Scrolls the element with `id` into view (`block: "nearest"`).
pub fn scroll_element_into_view(id: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        use web_sys::{ScrollIntoViewOptions, ScrollLogicalPosition};

        if let Some(el) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(id))
        {
            let opts = ScrollIntoViewOptions::new();
            opts.set_block(ScrollLogicalPosition::Nearest);
            el.scroll_into_view_with_scroll_into_view_options(&opts);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = id;
    }
}

/// Navigates the browser document to `url` via `window.location.assign`.
pub fn location_assign(url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(window) = web_sys::window() {
            let _ = window.location().assign(url);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = url;
    }
}

/// Attaches a global `Cmd+K` / `Ctrl+K` shortcut listener to `window`.
pub fn subscribe_cmd_k(mut on_trigger: impl FnMut() + 'static) -> Option<EventGuard> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        let window = web_sys::window()?;
        let listener = gloo_events::EventListener::new(&window, "keydown", move |event| {
            let Some(key_evt) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
                return;
            };

            if (key_evt.meta_key() || key_evt.ctrl_key())
                && matches!(key_evt.key().as_str(), "k" | "K")
            {
                key_evt.prevent_default();
                on_trigger();
            }
        });

        Some(EventGuard {
            _listeners: vec![listener],
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = &mut on_trigger;
        None
    }
}

/// Attaches capturing `beforeunload` and external `<a href>` click listeners for
/// [`crate::NavigationGuardProvider`], removed cleanly when the returned guard drops.
pub fn subscribe_navigation_guard(
    is_dirty: impl Fn() -> bool + 'static,
    is_unload_bypassed: impl Fn() -> bool + 'static,
    mut on_document_leave: impl FnMut(String) + 'static,
) -> Option<EventGuard> {
    #[cfg(target_arch = "wasm32")]
    {
        use std::rc::Rc;

        use gloo_events::{EventListener, EventListenerOptions};
        use wasm_bindgen::JsCast;

        let window = web_sys::window()?;
        let is_dirty = Rc::new(is_dirty);

        let dirty_for_unload = Rc::clone(&is_dirty);
        let before_unload = EventListener::new_with_options(
            &window,
            "beforeunload",
            EventListenerOptions::enable_prevent_default(),
            move |event| {
                if !dirty_for_unload() || is_unload_bypassed() {
                    return;
                }

                event.prevent_default();

                if let Some(unload) = event.dyn_ref::<web_sys::BeforeUnloadEvent>() {
                    unload.set_return_value("");
                }
            },
        );

        let dirty_for_click = Rc::clone(&is_dirty);
        let click_opts = EventListenerOptions {
            phase: gloo_events::EventListenerPhase::Capture,
            passive: false,
        };
        let click = EventListener::new_with_options(&window, "click", click_opts, move |event| {
            if !dirty_for_click() || event.default_prevented() {
                return;
            }

            let Some(mouse) = event.dyn_ref::<web_sys::MouseEvent>() else {
                return;
            };

            if mouse.button() != 0
                || mouse.meta_key()
                || mouse.ctrl_key()
                || mouse.shift_key()
                || mouse.alt_key()
            {
                return;
            }

            let Some(target) = event
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            let Some(anchor) = target
                .closest("a[href]")
                .ok()
                .flatten()
                .and_then(|el| el.dyn_into::<web_sys::HtmlAnchorElement>().ok())
            else {
                return;
            };

            if anchor.has_attribute("download") {
                return;
            }

            if let Some(target_attr) = anchor.get_attribute("target")
                && !target_attr.is_empty()
                && target_attr != "_self"
            {
                return;
            }

            let Some(loc) = web_sys::window().map(|w| w.location()) else {
                return;
            };
            let Ok(base_href) = loc.href() else {
                return;
            };
            let Ok(origin) = loc.origin() else {
                return;
            };
            let Ok(url) = web_sys::Url::new_with_base(&anchor.href(), &base_href) else {
                return;
            };

            let proto = url.protocol();

            if proto != "http:" && proto != "https:" {
                return;
            }

            let is_cross_origin = url.origin() != origin;
            let is_explicit_doc_nav =
                anchor.dataset().get("documentNav").as_deref() == Some("true");

            if !is_cross_origin && !is_explicit_doc_nav {
                return;
            }

            event.prevent_default();
            event.stop_propagation();
            on_document_leave(url.href());
        });

        Some(EventGuard {
            _listeners: vec![before_unload, click],
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (&is_dirty, &is_unload_bypassed, &mut on_document_leave);
        None
    }
}
