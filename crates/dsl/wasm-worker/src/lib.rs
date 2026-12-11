//! Off-main-thread Web Worker IDE engine over `dsl-cst`, `dsl-ide`, `dsl-fmt`,
//! and `rules-opt`.
//!
//! Exposes a pure-Rust [`WorkerSession`] testable on native targets and a thin
//! `wasm-bindgen` entrypoint on `wasm32` consumed directly by the CodeMirror 6
//! browser bundle.

use std::collections::HashMap;

use domain::{BundleItem, RuleBundle, RuleCapabilities, RuleSetView};
use dsl_ide::{
    Analysis, CompletionItem, CompletionKind, DiagnosticSeverity, DocumentKind, HoverInfo,
    IdeContext, IncrementalCst, LineIndex, analyze_incremental, completions, format_cst, hover,
};
use rules_opt::{CanonicalId, WorkspaceResolver};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerContextPayload {
    #[serde(default)]
    pub bundles: Vec<RuleBundle>,
    #[serde(default)]
    pub rule_sets: Vec<RuleSetView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerOpenDoc {
    pub doc_id: u32,
    #[serde(default)]
    pub kind: DocumentKind,
    #[serde(default)]
    pub canonical_id: Option<String>,
    #[serde(default)]
    pub target_capabilities: Option<RuleCapabilities>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub rev: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerDocConfig {
    pub doc_id: u32,
    #[serde(default)]
    pub kind: DocumentKind,
    #[serde(default)]
    pub canonical_id: Option<String>,
    #[serde(default)]
    pub target_capabilities: Option<RuleCapabilities>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerTextChange {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerQuickFix {
    pub title: String,
    pub from: usize,
    pub to: usize,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerDiagnosticNote {
    pub line: usize,
    pub column: usize,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerDiagnostic {
    pub line: usize,
    pub column: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_column: Option<usize>,
    pub from: usize,
    pub to: usize,
    pub is_warning: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary: Option<WorkerDiagnosticNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<WorkerQuickFix>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerAnalysisResult {
    pub doc_id: u32,
    pub rev: u32,
    pub diagnostics: Vec<WorkerDiagnostic>,
    pub rule_count: usize,
    pub include_count: usize,
    pub matcher_count: usize,
    pub error_count: usize,
    pub warning_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerHover {
    pub from: usize,
    pub to: usize,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerTextEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerCompletion {
    pub label: String,
    pub kind: String,
    pub detail: String,
    pub insert_text: String,
    pub from: usize,
    pub to: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_edits: Vec<WorkerTextEdit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerFormatResult {
    pub changed: bool,
    pub text: String,
}

struct DocState {
    kind: DocumentKind,
    canonical_id: Option<CanonicalId>,
    target_capabilities: Option<RuleCapabilities>,
    cst: IncrementalCst,
    rev: u32,
}

/// Stateful multi-document IDE session running inside the Web Worker.
#[derive(Default)]
pub struct WorkerSession {
    resolver: WorkspaceResolver,
    docs: HashMap<u32, DocState>,
}

impl WorkerSession {
    pub fn set_context(&mut self, payload: WorkerContextPayload) -> Vec<WorkerAnalysisResult> {
        self.resolver = WorkspaceResolver::new(payload.bundles, payload.rule_sets);

        let doc_ids: Vec<u32> = self.docs.keys().copied().collect();
        let mut results = Vec::with_capacity(doc_ids.len());

        for doc_id in doc_ids {
            if let Some(res) = self.analyze_doc(doc_id) {
                results.push(res);
            }
        }

        results
    }

    pub fn open_doc(&mut self, open: WorkerOpenDoc) -> WorkerAnalysisResult {
        let doc_id = open.doc_id;
        let state = DocState {
            kind: open.kind,
            canonical_id: open
                .canonical_id
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(CanonicalId),
            target_capabilities: open.target_capabilities,
            cst: IncrementalCst::new(&open.text),
            rev: open.rev,
        };

        self.docs.insert(doc_id, state);
        self.analyze_doc(doc_id).expect("just inserted")
    }

    pub fn update_doc_config(&mut self, cfg: WorkerDocConfig) -> Option<WorkerAnalysisResult> {
        let doc = self.docs.get_mut(&cfg.doc_id)?;
        doc.kind = cfg.kind;
        doc.canonical_id = cfg
            .canonical_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(CanonicalId);
        doc.target_capabilities = cfg.target_capabilities;

        self.analyze_doc(cfg.doc_id)
    }

    pub fn apply_changes(
        &mut self,
        doc_id: u32,
        rev: u32,
        changes: &[WorkerTextChange],
    ) -> Option<WorkerAnalysisResult> {
        let doc = self.docs.get_mut(&doc_id)?;

        if !changes.is_empty() {
            let next_text = apply_utf16_changes(doc.cst.source(), changes);
            doc.cst.update(&next_text);
        }

        doc.rev = rev;
        self.analyze_doc(doc_id)
    }

    pub fn replace_doc(
        &mut self,
        doc_id: u32,
        rev: u32,
        text: &str,
    ) -> Option<WorkerAnalysisResult> {
        let doc = self.docs.get_mut(&doc_id)?;

        if doc.cst.source() != text {
            doc.cst.update(text);
        }

        doc.rev = rev;
        self.analyze_doc(doc_id)
    }

    pub fn close_doc(&mut self, doc_id: u32) {
        self.docs.remove(&doc_id);
    }

    pub fn hover(&self, doc_id: u32, utf16_offset: usize) -> Option<WorkerHover> {
        let doc = self.docs.get(&doc_id)?;
        let ctx = self.ide_ctx(doc);
        let source = doc.cst.source();
        let byte_offset = LineIndex::byte_offset_from_utf16_flat(source, utf16_offset);
        let info = hover(source, doc.cst.root(), byte_offset, &ctx)?;

        Some(map_hover(source, info))
    }

    pub fn complete(&self, doc_id: u32, utf16_offset: usize) -> Vec<WorkerCompletion> {
        let Some(doc) = self.docs.get(&doc_id) else {
            return Vec::new();
        };

        let ctx = self.ide_ctx(doc);
        let source = doc.cst.source();
        let byte_offset = LineIndex::byte_offset_from_utf16_flat(source, utf16_offset);

        map_completions(source, completions(source, byte_offset, &ctx))
    }

    pub fn format(&self, doc_id: u32) -> Option<WorkerFormatResult> {
        let doc = self.docs.get(&doc_id)?;
        let source = doc.cst.source();
        let formatted = format_cst(source, doc.cst.root());

        Some(WorkerFormatResult {
            changed: formatted.as_str() != source,
            text: formatted,
        })
    }

    fn ide_ctx<'a>(&'a self, doc: &'a DocState) -> IdeContext<'a> {
        IdeContext {
            kind: doc.kind,
            resolver: &self.resolver,
            from: doc.canonical_id.as_ref(),
            target_capabilities: doc.target_capabilities.as_ref(),
        }
    }

    fn analyze_doc(&self, doc_id: u32) -> Option<WorkerAnalysisResult> {
        let doc = self.docs.get(&doc_id)?;
        let ctx = self.ide_ctx(doc);
        let analysis = analyze_incremental(&doc.cst, &ctx);

        Some(map_analysis(doc_id, doc.rev, doc.cst.source(), &analysis))
    }
}

/// Applies CodeMirror 6 pre-change UTF-16 edits in a single forward pass.
fn apply_utf16_changes(source: &str, changes: &[WorkerTextChange]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut byte_cursor = 0usize;
    let mut utf16_cursor = 0usize;

    let advance_to_utf16 = |target: usize, byte_cursor: &mut usize, utf16_cursor: &mut usize| {
        if target <= *utf16_cursor {
            return *byte_cursor;
        }

        for (rel_byte, ch) in source[*byte_cursor..].char_indices() {
            let next_u16 = *utf16_cursor + ch.len_utf16();

            if next_u16 > target {
                *byte_cursor += rel_byte;
                return *byte_cursor;
            }

            *utf16_cursor = next_u16;

            if *utf16_cursor == target {
                *byte_cursor += rel_byte + ch.len_utf8();
                return *byte_cursor;
            }
        }

        *byte_cursor = source.len();
        *byte_cursor
    };

    let mut copy_from = 0usize;

    for change in changes {
        let from_byte = advance_to_utf16(change.from, &mut byte_cursor, &mut utf16_cursor);
        let to_byte = advance_to_utf16(
            change.to.max(change.from),
            &mut byte_cursor,
            &mut utf16_cursor,
        );

        if from_byte > copy_from {
            out.push_str(&source[copy_from..from_byte]);
        }

        out.push_str(&change.insert);
        copy_from = to_byte;
    }

    if copy_from < source.len() {
        out.push_str(&source[copy_from..]);
    }

    out
}

fn map_analysis(doc_id: u32, rev: u32, source: &str, analysis: &Analysis) -> WorkerAnalysisResult {
    let diagnostics = analysis
        .diagnostics
        .iter()
        .map(|d| {
            let from = LineIndex::utf16_offset(source, d.span.start as usize);
            let to = LineIndex::utf16_offset(source, d.span.end as usize);
            let fixes = d
                .fixes
                .iter()
                .filter_map(|fix| {
                    let edit = fix.edits.first()?;

                    Some(WorkerQuickFix {
                        title: fix.title.clone(),
                        from: LineIndex::utf16_offset(source, edit.span.start as usize),
                        to: LineIndex::utf16_offset(source, edit.span.end as usize),
                        replacement: edit.replacement.clone(),
                    })
                })
                .collect();

            WorkerDiagnostic {
                line: d.line,
                column: d.col_start,
                end_column: (d.col_end > d.col_start).then_some(d.col_end),
                from,
                to,
                is_warning: d.severity == DiagnosticSeverity::Warning,
                message: d.message.clone(),
                help: d.help.clone(),
                secondary: d.secondary.as_ref().map(|note| WorkerDiagnosticNote {
                    line: note.line,
                    column: note.col_start,
                    label: note.message.clone(),
                }),
                fixes,
            }
        })
        .collect();

    let include_count = analysis
        .items
        .iter()
        .filter(|item| matches!(item, BundleItem::Include { .. }))
        .count();

    WorkerAnalysisResult {
        doc_id,
        rev,
        diagnostics,
        rule_count: analysis.rule_count,
        include_count,
        matcher_count: analysis.rule_set_items.len(),
        error_count: analysis.error_count(),
        warning_count: analysis.warning_count(),
    }
}

fn map_hover(source: &str, info: HoverInfo) -> WorkerHover {
    WorkerHover {
        from: LineIndex::utf16_offset(source, info.span.start as usize),
        to: LineIndex::utf16_offset(source, info.span.end as usize),
        markdown: info.markdown,
    }
}

fn map_completions(source: &str, items: Vec<CompletionItem>) -> Vec<WorkerCompletion> {
    items
        .into_iter()
        .map(|item| {
            let kind = match item.kind {
                CompletionKind::Matcher => "keyword",
                CompletionKind::Option => "property",
                CompletionKind::Value => "constant",
                CompletionKind::RuleSet => "variable",
                CompletionKind::Action => "enum",
            };
            let additional_edits = item
                .additional_edits
                .into_iter()
                .map(|edit| WorkerTextEdit {
                    from: LineIndex::utf16_offset(source, edit.span.start as usize),
                    to: LineIndex::utf16_offset(source, edit.span.end as usize),
                    insert: edit.replacement,
                })
                .collect();

            WorkerCompletion {
                label: item.label,
                kind: kind.to_owned(),
                detail: item.detail,
                insert_text: item.insert_text,
                from: LineIndex::utf16_offset(source, item.replace_span.start as usize),
                to: LineIndex::utf16_offset(source, item.replace_span.end as usize),
                additional_edits,
            }
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use serde::Serialize;
    use wasm_bindgen::prelude::*;

    use super::{
        WorkerContextPayload, WorkerDocConfig, WorkerOpenDoc, WorkerSession, WorkerTextChange,
    };

    fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsError> {
        let serializer = serde_wasm_bindgen::Serializer::json_compatible();
        value
            .serialize(&serializer)
            .map_err(|err| JsError::new(&err.to_string()))
    }

    #[wasm_bindgen]
    pub struct DslWorker {
        session: WorkerSession,
    }

    #[wasm_bindgen]
    impl DslWorker {
        #[wasm_bindgen(constructor)]
        pub fn new() -> Self {
            Self {
                session: WorkerSession::default(),
            }
        }

        pub fn set_context_json(&mut self, json: &str) -> Result<JsValue, JsError> {
            let payload: WorkerContextPayload =
                serde_json::from_str(json).map_err(|err| JsError::new(&err.to_string()))?;
            let results = self.session.set_context(payload);

            to_js(&results)
        }

        pub fn open_doc_json(&mut self, json: &str) -> Result<JsValue, JsError> {
            let open: WorkerOpenDoc =
                serde_json::from_str(json).map_err(|err| JsError::new(&err.to_string()))?;
            let res = self.session.open_doc(open);

            to_js(&res)
        }

        pub fn update_doc_config_json(&mut self, json: &str) -> Result<JsValue, JsError> {
            let cfg: WorkerDocConfig =
                serde_json::from_str(json).map_err(|err| JsError::new(&err.to_string()))?;
            let res = self.session.update_doc_config(cfg);

            to_js(&res)
        }

        pub fn apply_changes(
            &mut self,
            doc_id: u32,
            rev: u32,
            changes_val: JsValue,
        ) -> Result<JsValue, JsError> {
            let changes: Vec<WorkerTextChange> = serde_wasm_bindgen::from_value(changes_val)
                .map_err(|err| JsError::new(&err.to_string()))?;
            let res = self.session.apply_changes(doc_id, rev, &changes);

            to_js(&res)
        }

        pub fn replace_doc(
            &mut self,
            doc_id: u32,
            rev: u32,
            text: &str,
        ) -> Result<JsValue, JsError> {
            let res = self.session.replace_doc(doc_id, rev, text);

            to_js(&res)
        }

        pub fn close_doc(&mut self, doc_id: u32) {
            self.session.close_doc(doc_id);
        }

        pub fn hover(&self, doc_id: u32, utf16_offset: usize) -> Result<JsValue, JsError> {
            to_js(&self.session.hover(doc_id, utf16_offset))
        }

        pub fn complete(&self, doc_id: u32, utf16_offset: usize) -> Result<JsValue, JsError> {
            to_js(&self.session.complete(doc_id, utf16_offset))
        }

        pub fn format(&self, doc_id: u32) -> Result<JsValue, JsError> {
            to_js(&self.session.format(doc_id))
        }
    }

    impl Default for DslWorker {
        fn default() -> Self {
            Self::new()
        }
    }
}

#[cfg(test)]
mod test {
    use domain::{RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView};

    use super::*;

    #[test]
    fn incremental_utf16_changes_handle_non_bmp_characters_and_reanalyze() {
        let mut session = WorkerSession::default();
        session.set_context(WorkerContextPayload {
            bundles: Vec::new(),
            rule_sets: vec![RuleSetView {
                spec: RuleSetSpec::builder()
                    .slug("ads")
                    .name("Ads")
                    .source(RuleSetSource::Authored { items: Vec::new() })
                    .build(),
                status: RuleSetStatus::default(),
            }],
        });

        let initial = "# 🔥 comment\nuse ads\n@ads => reject";
        let open = session.open_doc(WorkerOpenDoc {
            doc_id: 1,
            kind: DocumentKind::Bundle,
            canonical_id: Some("bundle:main".to_owned()),
            target_capabilities: None,
            text: initial.to_owned(),
            rev: 1,
        });
        assert_eq!(open.error_count, 0);
        assert_eq!(open.rule_count, 1);

        // `🔥` is 2 UTF-16 code units; `# 🔥 comment\nuse ads\n@ads => ` is 29 UTF-16 units.
        let reject_from = LineIndex::utf16_offset(initial, initial.find("reject").unwrap());
        let reject_to = reject_from + "reject".len();

        let updated = session
            .apply_changes(
                1,
                2,
                &[WorkerTextChange {
                    from: reject_from,
                    to: reject_to,
                    insert: "proxy".to_owned(),
                }],
            )
            .expect("updated");
        assert_eq!(updated.rev, 2);
        assert_eq!(updated.error_count, 0);

        let hover_offset = LineIndex::utf16_offset(initial, initial.find("@ads").unwrap() + 1);
        let hover = session.hover(1, hover_offset).expect("hover on @ads");
        assert!(hover.markdown.contains("Ads"));

        let fmt = session.format(1).expect("format");
        assert!(fmt.text.contains("@ads => proxy"));
    }

    #[test]
    fn rule_set_mode_rejects_actions_and_counts_matchers() {
        let mut session = WorkerSession::default();
        let res = session.open_doc(WorkerOpenDoc {
            doc_id: 2,
            kind: DocumentKind::RuleSet,
            canonical_id: Some("rule-set:custom".to_owned()),
            target_capabilities: None,
            text: "domain-suffix:example.com => proxy".to_owned(),
            rev: 1,
        });
        assert_eq!(res.error_count, 1);

        let fixed = session
            .replace_doc(2, 2, "domain-suffix:example.com\nip-cidr:10.0.0.0/8")
            .expect("fixed");
        assert_eq!(fixed.error_count, 0);
        assert_eq!(fixed.matcher_count, 2);
    }
}
