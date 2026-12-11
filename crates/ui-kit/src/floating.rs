use std::cell::Cell;

use bon::Builder;
use dioxus::prelude::*;
use serde::Serialize;

const FLOATING_BUNDLE: Asset = asset!(
    "/assets/floating.bundle.js",
    AssetOptions::js().with_minify(false)
);

thread_local! {
    static TOOLTIPS_BOOTED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FloatingPlacement {
    TopStart,
    TopEnd,
    #[default]
    BottomStart,
    BottomEnd,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "by", content = "value", rename_all = "snake_case")]
pub(crate) enum ReferenceTarget {
    Id(String),
    Selector(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub(crate) enum MatchWidth {
    Exact,
    Min { min_px: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct HeightConstraint {
    pub min_px: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_px: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Builder)]
pub(crate) struct FloatingOptions {
    pub reference: ReferenceTarget,
    #[builder(into)]
    pub floating_id: String,
    #[builder(default)]
    pub placement: FloatingPlacement,
    #[builder(default = 6)]
    pub offset: u32,
    #[builder(default = 8)]
    pub padding: u32,
    #[builder(into)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclusive_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_width: Option<MatchWidth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constrain_height: Option<HeightConstraint>,
    #[builder(default)]
    pub close_on_tab: bool,
    #[builder(default)]
    pub close_on_reference_hidden: bool,
    #[builder(default)]
    pub refocus_on_escape: bool,
    #[builder(default)]
    pub listbox_keyboard: bool,
}

/// Initializes the shared delegated tooltip listener once per browser session.
pub(crate) fn init_tooltips() {
    let already_booted = TOOLTIPS_BOOTED.with(|flag| flag.replace(true));

    if already_booted {
        return;
    }

    let Ok(bundle_url_json) = serde_json::to_string(&FLOATING_BUNDLE.to_string()) else {
        return;
    };

    let script = format!(
        r#"
        const mod = window.__buhFloating ?? await import({bundle_url_json});
        window.__buhFloating = mod;
        mod.initTooltips();
        "#
    );
    let _ = document::eval(&script);
}

/// Opens a top-layer popover synchronously and attaches Floating UI positioning and dismissal.
pub(crate) fn mount_floating(options: FloatingOptions, on_close: EventHandler<()>) {
    let Ok(options_json) = serde_json::to_string(&options) else {
        return;
    };
    let Ok(id_json) = serde_json::to_string(&options.floating_id) else {
        return;
    };
    let Ok(bundle_url_json) = serde_json::to_string(&FLOATING_BUNDLE.to_string()) else {
        return;
    };

    let script = format!(
        r#"
        const el = document.getElementById({id_json});
        if (!el) {{
            dioxus.send("closed");
            return;
        }}
        try {{
            if (!el.matches(":popover-open")) {{
                el.style.position = "fixed";
                el.style.margin = "0";
                el.style.inset = "auto";
                el.style.opacity = "0";
                el.showPopover();
            }}
        }} catch (_) {{}}
        const mod = window.__buhFloating ?? await import({bundle_url_json});
        window.__buhFloating = mod;
        if (!el.isConnected) {{
            dioxus.send("closed");
            return;
        }}
        let resolveDone;
        const done = new Promise((res) => {{ resolveDone = res; }});
        mod.mountFloating({options_json}, (notify) => {{
            if (notify) dioxus.send("closed");
            resolveDone();
        }});
        await done;
        "#
    );

    let mut eval = document::eval(&script);

    spawn(async move {
        if let Ok(msg) = eval.recv::<String>().await
            && msg == "closed"
        {
            on_close.call(());
        }
    });
}

/// Tears down an active Floating UI popover instance when its component unmounts.
pub(crate) fn unmount_floating(floating_id: &str) {
    let Ok(id_json) = serde_json::to_string(floating_id) else {
        return;
    };

    let script = format!("window.__buhFloating?.unmount({id_json});");
    let _ = document::eval(&script);
}
