use dioxus::prelude::*;
use ui_kit::{
    CodeEditor, EditorDiagnostic, EditorDocKind, EditorIdeConfig, EditorLanguage, EditorReveal,
};

#[component]
pub(super) fn CodeModePanel(
    value: String,
    canonical_id: Option<String>,
    diagnostics: Vec<EditorDiagnostic>,
    aria_label: String,
    reveal: Option<EditorReveal>,
    oninput: EventHandler<String>,
    onundo: EventHandler<()>,
    onredo: EventHandler<()>,
) -> Element {
    let ide = EditorIdeConfig {
        kind: EditorDocKind::Bundle,
        canonical_id,
        target_capabilities: None,
    };

    rsx! {
        CodeEditor {
            language: EditorLanguage::Dsl,
            value,
            ide: Some(ide),
            diagnostics,
            reveal,
            placeholder: "network:udp && dst-port:443 => reject\n* => direct",
            height_class: "min-h-[320px] flex-1".to_owned(),
            aria_label,
            borderless: true,
            show_diagnostic_list: false,
            oninput: Some(oninput),
            onundo: Some(onundo),
            onredo: Some(onredo),
        }
    }
}
