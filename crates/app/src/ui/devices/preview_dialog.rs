use dioxus::prelude::*;
use domain::{ClientFormatInfo, DevicePreview, DiagnosticSeverity};
use ui_kit::{
    Alert, AlertVariant, Badge, BadgeVariant, Button, ButtonVariant, CodeEditor, EditorLanguage,
    Icon, IconName, IconSize, Select, SelectContent, SelectGroup, SelectOption, SelectTrigger,
    SelectValue, Sheet, SheetBody, SheetDescription, SheetFooter, SheetHeader, SheetSize,
    SheetTitle, Spinner, SpinnerSize, use_clipboard, use_toaster,
};

use super::server::preview_device_config;

#[component]
pub fn DevicePreviewSheet(
    device_id: String,
    name: String,
    initial_preview: DevicePreview,
    formats: Vec<ClientFormatInfo>,
    onclose: EventHandler<()>,
) -> Element {
    let mut clipboard = use_clipboard();
    let mut toaster = use_toaster();
    let mut current = use_signal(move || initial_preview);
    let mut error_msg = use_signal(|| Option::<String>::None);

    let mut switch_format = use_action(move |format_id: String| {
        let device_id = device_id.clone();
        async move {
            error_msg.set(None);
            match preview_device_config(device_id, Some(format_id)).await {
                Ok(preview) => {
                    current.set(preview);
                    Ok::<(), ServerFnError>(())
                }
                Err(err) => {
                    error_msg.set(Some(err.to_string()));
                    Err(err)
                }
            }
        }
    });

    let preview = current();
    let is_copied = clipboard.copied();
    let body_for_copy = preview.body.clone();
    let format_label = preview.format_label.clone();
    let format_label_for_toast = format_label.clone();

    rsx! {
        Sheet {
            size: SheetSize::Xl,
            onclose: move |_| onclose.call(()),

            SheetHeader { onclose: move |_| onclose.call(()),
                SheetTitle { "Config preview: {name}" }
                SheetDescription { "Rendered {format_label} client payload including compiled rules and active nodes." }
            }

            SheetBody { class: "space-y-4".to_owned(),
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    div { class: "flex flex-wrap items-center gap-2",
                        if !formats.is_empty() {
                            Select {
                                value: preview.format_id.clone(),
                                onchange: move |next_fmt: String| switch_format.call(next_fmt),
                                SelectTrigger { class: "w-56".to_owned(), SelectValue {} }
                                SelectContent {
                                    SelectGroup {
                                        for fmt in &formats {
                                            SelectOption {
                                                key: "{fmt.id}",
                                                value: fmt.id.clone(),
                                                "{fmt.display_name}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if switch_format.pending() {
                            Spinner { size: SpinnerSize::Sm }
                        }
                    }

                    div { class: "flex flex-wrap items-center gap-1.5",
                        Badge { variant: BadgeVariant::Outline, "{preview.content_type}" }
                        if let Some(filename) = &preview.filename {
                            Badge { variant: BadgeVariant::Secondary, "{filename}" }
                        }
                    }
                }

                if let Some(err) = error_msg() {
                    Alert { variant: AlertVariant::Destructive, "{err}" }
                }

                if !preview.diagnostics.is_empty() {
                    div { class: "space-y-2",
                        for (idx, diag) in preview.diagnostics.iter().enumerate() {
                            {
                                let variant = match diag.severity {
                                    DiagnosticSeverity::Error => AlertVariant::Destructive,
                                    DiagnosticSeverity::Warning | DiagnosticSeverity::Info => {
                                        AlertVariant::Default
                                    }
                                };
                                rsx! {
                                    Alert { key: "{idx}", variant,
                                        span { class: "font-mono text-xs mr-1.5", "[{diag.code}]" }
                                        "{diag.message}"
                                    }
                                }
                            }
                        }
                    }
                }

                if !preview.headers.is_empty() {
                    div { class: "rounded-xl border border-border bg-card/50 p-3 space-y-1.5",
                        div { class: "text-xs font-medium text-muted-foreground", "HTTP response headers" }
                        div { class: "space-y-1 font-mono text-xs",
                            for header in &preview.headers {
                                div { class: "flex gap-2 break-all",
                                    span { class: "shrink-0 text-primary", "{header.name}:" }
                                    span { class: "text-foreground", "{header.value}" }
                                }
                            }
                        }
                    }
                }

                {
                    let body_editor = rsx! {
                        CodeEditor {
                            key: "preview-body-{preview.format_id}",
                            language: language_for_content_type(&preview.content_type, &preview.format_label),
                            value: preview.body.clone(),
                            read_only: true,
                            height_class: "h-[52vh]".to_owned(),
                            aria_label: format!("{name} {format_label} config preview"),
                        }
                    };
                    rsx! { {body_editor} }
                }

                for (idx, section) in preview.preview_sections.iter().enumerate() {
                    div { key: "{idx}", class: "space-y-1.5",
                        div { class: "flex items-center gap-2",
                            span { class: "text-xs font-medium text-foreground", "{section.title}" }
                            Badge { variant: BadgeVariant::Outline, "{section.language}" }
                        }
                        {
                            let section_editor = rsx! {
                                CodeEditor {
                                    key: "preview-section-{preview.format_id}-{idx}",
                                    language: language_for_label(&section.language),
                                    value: section.content.clone(),
                                    read_only: true,
                                    height_class: "h-72".to_owned(),
                                    aria_label: section.title.clone(),
                                }
                            };
                            rsx! { {section_editor} }
                        }
                    }
                }
            }

            SheetFooter {
                Button {
                    variant: ButtonVariant::Outline,
                    onclick: move |_| {
                        clipboard.copy(body_for_copy.clone());
                        toaster.info(format!("Copied {format_label_for_toast} payload to clipboard."));
                    },
                    Icon {
                        name: if is_copied { IconName::CheckMd } else { IconName::Copy },
                        size: IconSize::Sm,
                    }
                    if is_copied { "Copied" } else { "Copy {format_label}" }
                }
                Button {
                    variant: ButtonVariant::Outline,
                    onclick: move |_| onclose.call(()),
                    "Close"
                }
            }
        }
    }
}

fn language_for_content_type(content_type: &str, format_label: &str) -> EditorLanguage {
    let ct = content_type.to_ascii_lowercase();

    if ct.contains("json") {
        EditorLanguage::Json
    } else if ct.contains("yaml") || ct.contains("yml") {
        EditorLanguage::Yaml
    } else {
        language_for_label(format_label)
    }
}

fn language_for_label(label: &str) -> EditorLanguage {
    match label.trim().to_ascii_lowercase().as_str() {
        "json" => EditorLanguage::Json,
        "yaml" | "yml" => EditorLanguage::Yaml,
        "buh" | "dsl" => EditorLanguage::Dsl,
        _ => EditorLanguage::Plain,
    }
}
