use bon::Builder;
use dioxus::core::current_scope_id;
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

const CM6_BUNDLE: Asset = asset!(
    "/assets/cm6.bundle.js",
    AssetOptions::js().with_minify(false)
);

const DSL_WORKER_DIR: Asset = asset!("/assets/dsl-worker");

fn dsl_worker_url() -> String {
    format!("{DSL_WORKER_DIR}/worker.js")
}

/// Pushes the latest workspace resolver context JSON to the shared off-main-thread
/// `dsl-wasm-worker` instance.
pub fn sync_dsl_worker_context(context_json: &str) {
    let Ok(bundle_url_json) = serde_json::to_string(&CM6_BUNDLE.to_string()) else {
        return;
    };
    let Ok(worker_url_json) = serde_json::to_string(&dsl_worker_url()) else {
        return;
    };
    let Ok(ctx_json) = serde_json::to_string(context_json) else {
        return;
    };

    let script = format!(
        r#"
        import({bundle_url_json}).then((mod) => {{
            mod.setWorkerContext({worker_url_json}, {ctx_json});
        }});
        "#
    );
    let _ = document::eval(&script);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorLanguage {
    #[default]
    Dsl,
    Json,
    Yaml,
    Plain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EditorDocKind {
    #[default]
    Bundle,
    RuleSet,
}

/// Configuration binding an editable `.buh` [`CodeEditor`] to the shared Web Worker.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EditorIdeConfig {
    pub kind: EditorDocKind,
    pub canonical_id: Option<String>,
    pub target_capabilities: Option<serde_json::Value>,
}

/// Single clickable quick-fix edit expressed in UTF-16 JS code-unit offsets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorQuickFix {
    pub title: String,
    pub from: usize,
    pub to: usize,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticNote {
    pub line: usize,
    pub column: usize,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Builder, Serialize, Deserialize)]
pub struct EditorDiagnostic {
    pub line: usize,
    pub column: usize,
    /// When present, the diagnostic extends through this line (inclusive).
    #[serde(default)]
    pub end_line: Option<usize>,
    #[serde(default)]
    pub end_column: Option<usize>,
    #[serde(default)]
    pub from: Option<usize>,
    #[serde(default)]
    pub to: Option<usize>,
    #[builder(default)]
    #[serde(default)]
    pub is_warning: bool,
    #[builder(into)]
    pub message: String,
    #[builder(into)]
    #[serde(default)]
    pub help: Option<String>,
    #[serde(default)]
    pub secondary: Option<DiagnosticNote>,
    #[builder(default)]
    #[serde(default)]
    pub fixes: Vec<EditorQuickFix>,
}

/// Analysis summary delivered asynchronously from the off-main-thread DSL Web Worker.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct EditorAnalysis {
    #[serde(default)]
    pub diagnostics: Vec<EditorDiagnostic>,
    #[serde(default)]
    pub rule_count: usize,
    #[serde(default)]
    pub include_count: usize,
    #[serde(default)]
    pub matcher_count: usize,
    #[serde(default)]
    pub error_count: usize,
    #[serde(default)]
    pub warning_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorReveal {
    pub seq: u64,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Serialize)]
struct JsMountConfig<'a> {
    language: EditorLanguage,
    value: &'a str,
    read_only: bool,
    placeholder: &'a str,
    aria_label: &'a str,
    external_history: bool,
    worker_url: Option<String>,
    ide: Option<&'a EditorIdeConfig>,
    diagnostics: &'a [EditorDiagnostic],
}

#[derive(Serialize)]
struct JsSyncMessage<'a> {
    r#type: &'static str,
    value: &'a str,
    ack_rev: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ide: Option<&'a EditorIdeConfig>,
    diagnostics: &'a [EditorDiagnostic],
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EditorEvent {
    Ready,
    Change { value: String, rev: u64 },
    Analysis(EditorAnalysis),
    Undo,
    Redo,
    Closed,
}

fn dispatch_js(dom_id: &str, payload_json: &str) {
    let id_json = serde_json::to_string(dom_id).unwrap_or_else(|_| "\"\"".to_owned());
    let script = format!("window.__buhEditors?.[{id_json}]?.handle({payload_json});");
    let _ = document::eval(&script);
}

#[component]
pub fn CodeEditor(
    #[props(default)] language: EditorLanguage,
    value: String,
    #[props(default)] read_only: bool,
    #[props(default)] ide: Option<EditorIdeConfig>,
    #[props(default)] diagnostics: Vec<EditorDiagnostic>,
    #[props(default = true)] show_diagnostic_list: bool,
    #[props(default)] reveal: Option<EditorReveal>,
    #[props(default)] format_seq: u64,
    #[props(default)] search_seq: u64,
    #[props(default)] placeholder: String,
    #[props(default = "h-56".to_owned())] height_class: String,
    #[props(default = "Code editor".to_owned())] aria_label: String,
    #[props(default)] borderless: bool,
    #[props(default)] class: String,
    oninput: Option<EventHandler<String>>,
    onanalysis: Option<EventHandler<EditorAnalysis>>,
    onundo: Option<EventHandler<()>>,
    onredo: Option<EventHandler<()>>,
) -> Element {
    let dom_id = use_hook(|| format!("buh-cm-{}", current_scope_id().0));
    let mut ready = use_signal(|| false);
    let mut worker_diags = use_signal(Vec::<EditorDiagnostic>::new);
    let mut last_seen_rev = use_hook(|| CopyValue::new(0u64));
    let mut last_seen_value = use_hook(|| CopyValue::new(value.clone()));
    let mut last_seen_ide = use_hook(|| CopyValue::new(ide.clone()));
    let mut last_reveal_seq = use_hook(|| CopyValue::new(0u64));
    let mut last_format_seq = use_hook(|| CopyValue::new(0u64));
    let mut last_search_seq = use_hook(|| CopyValue::new(0u64));
    let mut latest_oninput = use_hook(|| CopyValue::new(oninput));
    let mut latest_onanalysis = use_hook(|| CopyValue::new(onanalysis));
    let mut latest_onundo = use_hook(|| CopyValue::new(onundo));
    let mut latest_onredo = use_hook(|| CopyValue::new(onredo));

    latest_oninput.set(oninput);
    latest_onanalysis.set(onanalysis);
    latest_onundo.set(onundo);
    latest_onredo.set(onredo);

    let uses_worker = !read_only && language == EditorLanguage::Dsl && ide.is_some();

    let sync_id = dom_id.clone();
    let sync_value = value.clone();
    let sync_ide = ide.clone();
    let sync_diags = diagnostics.clone();

    use_effect(use_reactive!(|(sync_value, sync_ide, sync_diags)| {
        if !*ready.read() {
            return;
        }

        let is_echo = *last_seen_value.read() == sync_value;
        let ack_rev = if is_echo {
            Some(*last_seen_rev.read())
        } else {
            last_seen_value.set(sync_value.clone());
            None
        };

        let ide_changed = *last_seen_ide.read() != sync_ide;

        if ide_changed {
            last_seen_ide.set(sync_ide.clone());
        }

        let msg = JsSyncMessage {
            r#type: "sync",
            value: &sync_value,
            ack_rev,
            ide: ide_changed.then_some(sync_ide.as_ref()).flatten(),
            diagnostics: &sync_diags,
        };

        if let Ok(json) = serde_json::to_string(&msg) {
            dispatch_js(&sync_id, &json);
        }
    }));

    let reveal_id = dom_id.clone();

    use_effect(use_reactive!(|(reveal,)| {
        if !*ready.read() {
            return;
        }

        let Some(target) = reveal else {
            return;
        };

        if target.seq == 0 || *last_reveal_seq.read() == target.seq {
            return;
        }

        last_reveal_seq.set(target.seq);

        let msg = serde_json::json!({
            "type": "reveal_line",
            "start_line": target.start_line,
            "end_line": target.end_line,
        });
        dispatch_js(&reveal_id, &msg.to_string());
    }));

    let format_id = dom_id.clone();

    use_effect(use_reactive!(|(format_seq,)| {
        if !*ready.read() || format_seq == 0 || *last_format_seq.read() == format_seq {
            return;
        }

        last_format_seq.set(format_seq);
        dispatch_js(&format_id, r#"{"type":"format"}"#);
    }));

    let search_id = dom_id.clone();

    use_effect(use_reactive!(|(search_seq,)| {
        if !*ready.read() || search_seq == 0 || *last_search_seq.read() == search_seq {
            return;
        }

        last_search_seq.set(search_seq);
        dispatch_js(&search_id, r#"{"type":"open_search"}"#);
    }));

    let drop_id = dom_id.clone();
    use_drop(move || {
        if !*ready.peek() {
            return;
        }

        let id_json = serde_json::to_string(&drop_id).unwrap_or_else(|_| "\"\"".to_owned());
        let script = format!(
            "const ed = window.__buhEditors?.[{id_json}]; if (ed) {{ ed.destroy(); delete window.__buhEditors[{id_json}]; }}"
        );
        let _ = document::eval(&script);
    });

    let mount_id = dom_id.clone();
    let mount_value = value;
    let mount_ide = ide;
    let mount_diags = diagnostics.clone();
    let mount_placeholder = placeholder;
    let mount_aria_label = aria_label;

    let displayed_diagnostics = if uses_worker {
        worker_diags.read().clone()
    } else {
        diagnostics
    };

    let has_any_error = displayed_diagnostics.iter().any(|d| !d.is_warning);
    let wrapper_cls = if borderless {
        format!("flex min-h-0 flex-1 flex-col {class}")
    } else {
        format!("space-y-2 {class}")
    };
    let surface_cls = if borderless {
        format!("surface-code min-h-0 flex-1 overflow-hidden {height_class}")
    } else {
        format!(
            "surface-code overflow-hidden rounded-xl border border-border focus-within:border-primary/60 focus-within:ring-2 focus-within:ring-ring/35 {height_class}"
        )
    };
    let diag_cls = if borderless {
        if has_any_error {
            "space-y-1 border-t border-destructive/35 bg-destructive/8 px-4 py-2 text-xs"
        } else {
            "space-y-1 border-t border-warning/35 bg-warning/8 px-4 py-2 text-xs"
        }
    } else if has_any_error {
        "space-y-1 rounded-lg border border-destructive/35 bg-destructive/8 px-3 py-2 text-xs"
    } else {
        "space-y-1 rounded-lg border border-warning/35 bg-warning/8 px-3 py-2 text-xs"
    };

    rsx! {
        div { class: "{wrapper_cls}",
            div {
                id: "{dom_id}",
                class: "{surface_cls}",
                onmounted: move |_| {
                    let dom_id = mount_id.clone();
                    let config = JsMountConfig {
                        language,
                        value: &mount_value,
                        read_only,
                        placeholder: &mount_placeholder,
                        aria_label: &mount_aria_label,
                        external_history: onundo.is_some() || onredo.is_some(),
                        worker_url: uses_worker.then(dsl_worker_url),
                        ide: mount_ide.as_ref(),
                        diagnostics: &mount_diags,
                    };
                    let Ok(config_json) = serde_json::to_string(&config) else {
                        return;
                    };
                    let Ok(id_json) = serde_json::to_string(&dom_id) else {
                        return;
                    };
                    let Ok(bundle_url_json) = serde_json::to_string(&CM6_BUNDLE.to_string()) else {
                        return;
                    };

                    spawn(async move {
                        let script = format!(
                            r#"
                            const container = document.getElementById({id_json});
                            if (!container) {{
                                dioxus.send({{ type: "closed" }});
                                return;
                            }}
                            const mod = await import({bundle_url_json});
                            if (!container.isConnected) {{
                                dioxus.send({{ type: "closed" }});
                                return;
                            }}
                            window.__buhEditors = window.__buhEditors || {{}};
                            window.__buhEditors[{id_json}]?.destroy();
                            let resolveDone;
                            const done = new Promise((res) => {{ resolveDone = res; }});
                            const inner = mod.mountEditor(container, {config_json}, (evt) => dioxus.send(evt));
                            window.__buhEditors[{id_json}] = {{
                                handle(msg) {{ inner.handle(msg); }},
                                destroy() {{
                                    inner.destroy();
                                    dioxus.send({{ type: "closed" }});
                                    resolveDone();
                                }},
                            }};
                            dioxus.send({{ type: "ready" }});
                            await done;
                            "#
                        );

                        let mut eval = document::eval(&script);

                        while let Ok(event) = eval.recv::<EditorEvent>().await {
                            match event {
                                EditorEvent::Ready => ready.set(true),
                                EditorEvent::Change { value, rev } => {
                                    last_seen_rev.set(rev);
                                    last_seen_value.set(value.clone());

                                    if let Some(cb) = latest_oninput.read().as_ref() {
                                        cb.call(value);
                                    }
                                }
                                EditorEvent::Analysis(analysis) => {
                                    worker_diags.set(analysis.diagnostics.clone());

                                    if let Some(cb) = latest_onanalysis.read().as_ref() {
                                        cb.call(analysis);
                                    }
                                }
                                EditorEvent::Undo => {
                                    if let Some(cb) = latest_onundo.read().as_ref() {
                                        cb.call(());
                                    }
                                }
                                EditorEvent::Redo => {
                                    if let Some(cb) = latest_onredo.read().as_ref() {
                                        cb.call(());
                                    }
                                }
                                EditorEvent::Closed => break,
                            }
                        }
                    });
                },
            }

            if show_diagnostic_list && !read_only && !displayed_diagnostics.is_empty() {
                div {
                    role: "status",
                    class: "{diag_cls}",
                    for (idx, diag) in displayed_diagnostics.iter().enumerate() {
                        div { key: "{idx}", class: "flex flex-wrap items-center gap-x-2 gap-y-1",
                            span { class: "font-mono text-[11px] text-muted-foreground tabular-nums",
                                "L{diag.line}:{diag.column}"
                            }
                            span {
                                class: if diag.is_warning {
                                    "text-warning"
                                } else {
                                    "text-destructive"
                                },
                                "{diag.message}"
                            }
                            if let Some(help) = &diag.help {
                                span { class: "text-muted-foreground", "({help})" }
                            }
                            if let Some(note) = &diag.secondary {
                                span { class: "font-mono text-[11px] text-muted-foreground",
                                    "[L{note.line}:{note.column}: {note.label}]"
                                }
                            }
                            for (fix_idx, fix) in diag.fixes.iter().enumerate() {
                                {
                                    let fix_dom_id = dom_id.clone();
                                    let fix_from = fix.from;
                                    let fix_to = fix.to;
                                    let fix_replacement = fix.replacement.clone();
                                    let fix_title = fix.title.clone();

                                    rsx! {
                                        button {
                                            key: "{fix_idx}",
                                            r#type: "button",
                                            class: "ui-transition cursor-pointer rounded border border-border bg-secondary/70 px-1.5 py-0.5 text-[11px] text-foreground hover:border-primary/50 hover:bg-primary/15",
                                            onclick: move |_| {
                                                let msg = serde_json::json!({
                                                    "type": "apply_fix",
                                                    "from": fix_from,
                                                    "to": fix_to,
                                                    "replacement": fix_replacement,
                                                });
                                                dispatch_js(&fix_dom_id, &msg.to_string());
                                            },
                                            "{fix_title}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
