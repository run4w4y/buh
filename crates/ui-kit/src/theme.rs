use dioxus::prelude::*;
use strum::{AsRefStr, EnumMessage, EnumString, IntoStaticStr, VariantArray};

use crate::browser::{apply_theme_dom, storage_get_raw, storage_set_raw};
use crate::icon::{Icon, IconName, IconSize};

const THEME_STORAGE_KEY: &str = "buh-theme";

/// Inline `<head>` script preventing a flash of wrong theme before WASM hydrates.
pub const THEME_INIT_SCRIPT: &str = r#"
(function() {
  try {
    var key = 'buh-theme';
    var pref = localStorage.getItem(key) || 'system';
    var mq = window.matchMedia('(prefers-color-scheme: dark)');
    function apply(mode) {
      var dark = mode === 'dark' || (mode === 'system' && mq.matches);
      document.documentElement.classList.toggle('dark', dark);
      document.documentElement.dataset.theme = mode;
    }
    apply(pref);
    if (!window.__buhThemeListener) {
      window.__buhThemeListener = true;
      mq.addEventListener('change', function() {
        var current = localStorage.getItem(key) || 'system';
        if (current === 'system') apply('system');
      });
    }
  } catch (_) {}
})();
"#;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    AsRefStr,
    EnumMessage,
    EnumString,
    IntoStaticStr,
    VariantArray,
)]
#[strum(serialize_all = "kebab-case")]
pub enum ThemePreference {
    #[strum(message = "Light")]
    Light,
    #[strum(message = "Dark")]
    Dark,
    #[default]
    #[strum(message = "System")]
    System,
}

impl ThemePreference {
    pub fn label(self) -> &'static str {
        self.get_message().unwrap_or_else(|| self.into())
    }
}

/// Shared reactive theme handle synchronized with `localStorage` and `document.documentElement`.
#[derive(Clone, Copy, PartialEq)]
pub struct ThemeHandle {
    preference: Signal<ThemePreference>,
    hydrated: Signal<bool>,
}

impl ThemeHandle {
    pub fn current(&self) -> ThemePreference {
        *self.preference.read()
    }

    pub fn is_hydrated(&self) -> bool {
        *self.hydrated.read()
    }

    pub fn set(&mut self, next: ThemePreference) {
        self.preference.set(next);

        let mode = next.as_ref();
        storage_set_raw(THEME_STORAGE_KEY, mode);
        apply_theme_dom(mode);
    }
}

/// Provides a single shared [`ThemeHandle`] across the app, hydrating from `localStorage`
/// after mount so SSR HTML matches initial client render.
pub fn use_theme_provider() -> ThemeHandle {
    let mut preference = use_signal(ThemePreference::default);
    let mut hydrated = use_signal(|| false);

    use_effect(move || {
        if let Some(raw) = storage_get_raw(THEME_STORAGE_KEY)
            && let Ok(parsed) = raw.parse::<ThemePreference>()
        {
            preference.set(parsed);
        }

        hydrated.set(true);
    });

    let handle = ThemeHandle {
        preference,
        hydrated,
    };

    use_context_provider(move || handle);
    handle
}

pub fn use_theme() -> ThemeHandle {
    use_context::<ThemeHandle>()
}

#[component]
pub fn ThemeToggle(#[props(default)] class: String) -> Element {
    let mut theme = use_theme();
    let current = theme.current();
    let disabled = !theme.is_hydrated();

    rsx! {
        div {
            role: "radiogroup",
            aria_label: "Theme preference",
            class: "inline-flex items-center rounded-lg border border-border bg-secondary/60 p-0.5 {class}",
            for &opt in ThemePreference::VARIANTS {
                {
                    let active = current == opt;
                    let btn_class = if active {
                        "bg-card text-foreground shadow-xs ring-1 ring-inset ring-border-strong"
                    } else {
                        "text-muted-foreground hover:text-foreground"
                    };

                    rsx! {
                        button {
                            key: "{opt.as_ref()}",
                            r#type: "button",
                            role: "radio",
                            aria_checked: "{active}",
                            aria_label: "{opt.label()} theme",
                            title: "{opt.label()}",
                            disabled,
                            class: "ui-transition inline-flex h-7 flex-1 cursor-pointer items-center justify-center gap-1 rounded-md px-1.5 text-[11.5px] font-medium {btn_class}",
                            onclick: move |_| theme.set(opt),
                            ThemeIcon { pref: opt }
                            span { "{opt.label()}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ThemeIcon(pref: ThemePreference) -> Element {
    let name = match pref {
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
        ThemePreference::System => IconName::Monitor,
    };

    rsx! {
        Icon { name, size: IconSize::Sm }
    }
}
