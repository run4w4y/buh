//! Thin stdio Language Server Protocol adapter over `dsl-ide`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use dsl_ide::{
    CompletionKind, Diagnostic, DiagnosticSeverity, IdeContext, IncrementalCst, LineIndex,
    QuickFix, SemanticRole, SemanticToken, Span, analyze_incremental, completions, format_cst,
    hover,
};
use rules_opt::CanonicalId;
use serde::Deserialize;
use tokio::sync::RwLock;

use crate::fs_resolver::FsResolver;
use tower_lsp_server::jsonrpc::Result;
use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, CompletionItem, CompletionItemKind,
    CompletionOptions, CompletionParams, CompletionResponse, Diagnostic as LspDiagnostic,
    DiagnosticRelatedInformation, DiagnosticSeverity as LspSeverity, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentFormattingParams, Hover,
    HoverContents, HoverParams, HoverProviderCapability, InitializeParams, InitializeResult,
    InitializedParams, Location, MarkupContent, MarkupKind, OneOf, Position, Range,
    SemanticToken as LspSemanticToken, SemanticTokenType, SemanticTokens,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions, SemanticTokensParams,
    SemanticTokensResult, SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit as LspTextEdit, Uri, WorkspaceEdit,
};
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

const TOKEN_TYPES: &[SemanticTokenType] = &[
    SemanticTokenType::COMMENT,
    SemanticTokenType::KEYWORD,
    SemanticTokenType::STRING,
    SemanticTokenType::REGEXP,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::OPERATOR,
    SemanticTokenType::ENUM_MEMBER,
];

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitOptions {
    #[serde(default)]
    available_rule_sets: Vec<String>,
}

struct Backend {
    client: Client,
    docs: RwLock<HashMap<Uri, IncrementalCst>>,
    rule_sets: RwLock<Vec<String>>,
}

impl Backend {
    fn new(client: Client, rule_sets: Vec<String>) -> Self {
        Self {
            client,
            docs: RwLock::new(HashMap::new()),
            rule_sets: RwLock::new(rule_sets),
        }
    }

    async fn publish_for(&self, uri: Uri, text: Option<&str>) {
        let rule_sets = self.rule_sets.read().await.clone();

        let lsp_diags = {
            let mut docs = self.docs.write().await;

            match text {
                Some(src) => {
                    docs.entry(uri.clone())
                        .and_modify(|existing| existing.update(src))
                        .or_insert_with(|| IncrementalCst::new(src));
                }
                None => {
                    if !docs.contains_key(&uri) {
                        return;
                    }
                }
            }

            let (resolver, from) = build_resolver(&docs, &rule_sets, &uri);
            let ctx = IdeContext {
                resolver: &resolver,
                from: from.as_ref(),
                ..IdeContext::default()
            };
            let Some(session) = docs.get(&uri) else {
                return;
            };

            let analysis = analyze_incremental(session, &ctx);
            let index = LineIndex::new(session.source());

            analysis
                .diagnostics
                .iter()
                .map(|diag| to_lsp_diagnostic(&uri, session.source(), &index, diag))
                .collect()
        };

        self.client.publish_diagnostics(uri, lsp_diags, None).await;
    }
}

fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    let raw = uri.as_str().strip_prefix("file://")?;
    Some(PathBuf::from(raw))
}

fn build_resolver(
    docs: &HashMap<Uri, IncrementalCst>,
    rule_sets: &[String],
    active_uri: &Uri,
) -> (FsResolver, Option<CanonicalId>) {
    let mut resolver = FsResolver::from_files(&[], rule_sets);
    let active_path = uri_to_path(active_uri);

    if let Some(ref path) = active_path {
        resolver.load_dir_siblings(path);
    }

    for (doc_uri, session) in docs {
        if let Some(path) = uri_to_path(doc_uri) {
            resolver.load_source(&path, session.source());
        }
    }

    let from = active_path.map(|path| {
        let canonical = fs::canonicalize(&path).unwrap_or(path);
        CanonicalId(canonical.to_string_lossy().into_owned())
    });

    (resolver, from)
}

impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        if let Some(opts) = params
            .initialization_options
            .and_then(|val| serde_json::from_value::<InitOptions>(val).ok())
            && !opts.available_rule_sets.is_empty()
        {
            *self.rule_sets.write().await = opts.available_rule_sets;
        }

        Ok(InitializeResult {
            server_info: Some(ServerInfo {
                name: "buh-dsl".to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![
                        "@".to_owned(),
                        ":".to_owned(),
                        ",".to_owned(),
                        ">".to_owned(),
                        " ".to_owned(),
                    ]),
                    ..CompletionOptions::default()
                }),
                document_formatting_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                        ..CodeActionOptions::default()
                    },
                )),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: SemanticTokensLegend {
                                token_types: TOKEN_TYPES.to_vec(),
                                token_modifiers: Vec::new(),
                            },
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            ..SemanticTokensOptions::default()
                        },
                    ),
                ),
                ..ServerCapabilities::default()
            },
            offset_encoding: None,
        })
    }

    async fn initialized(&self, _: InitializedParams) {}

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        self.publish_for(params.text_document.uri, Some(&params.text_document.text))
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let Some(change) = params.content_changes.into_iter().last() else {
            return;
        };

        self.publish_for(params.text_document.uri, Some(&change.text))
            .await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        self.docs.write().await.remove(&params.text_document.uri);
        self.client
            .publish_diagnostics(params.text_document.uri, Vec::new(), None)
            .await;
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let docs = self.docs.read().await;
        let Some(session) = docs.get(&params.text_document.uri) else {
            return Ok(None);
        };

        let tokens = dsl_ide::highlight_node(session.source(), session.root());
        let data = encode_semantic_tokens(session.source(), &tokens);

        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        })))
    }

    async fn formatting(
        &self,
        params: DocumentFormattingParams,
    ) -> Result<Option<Vec<LspTextEdit>>> {
        let docs = self.docs.read().await;
        let Some(session) = docs.get(&params.text_document.uri) else {
            return Ok(None);
        };

        let source = session.source();
        let mut formatted = format_cst(source, session.root());

        if !formatted.is_empty() && !formatted.ends_with('\n') {
            formatted.push('\n');
        }

        if formatted == *source {
            return Ok(None);
        }

        let index = LineIndex::new(source);
        let range = span_to_range(source, &index, Span::new(0, source.len() as u32));

        Ok(Some(vec![LspTextEdit {
            range,
            new_text: formatted,
        }]))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let pos = params.text_document_position_params.position;
        let uri = params.text_document_position_params.text_document.uri;

        let rule_sets = self.rule_sets.read().await.clone();
        let docs = self.docs.read().await;
        let Some(session) = docs.get(&uri) else {
            return Ok(None);
        };

        let (resolver, from) = build_resolver(&docs, &rule_sets, &uri);
        let ctx = IdeContext {
            resolver: &resolver,
            from: from.as_ref(),
            ..IdeContext::default()
        };

        let source = session.source();
        let index = LineIndex::new(source);
        let offset = index.byte_offset_from_utf16(source, pos.line, pos.character);
        let Some(info) = hover(source, session.root(), offset, &ctx) else {
            return Ok(None);
        };

        Ok(Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: info.markdown,
            }),
            range: Some(span_to_range(source, &index, info.span)),
        }))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let pos = params.text_document_position.position;
        let uri = params.text_document_position.text_document.uri;

        let rule_sets = self.rule_sets.read().await.clone();
        let docs = self.docs.read().await;
        let Some(session) = docs.get(&uri) else {
            return Ok(None);
        };

        let (resolver, from) = build_resolver(&docs, &rule_sets, &uri);
        let ctx = IdeContext {
            resolver: &resolver,
            from: from.as_ref(),
            ..IdeContext::default()
        };

        let source = session.source();
        let index = LineIndex::new(source);
        let offset = index.byte_offset_from_utf16(source, pos.line, pos.character);

        let items = completions(source, offset, &ctx)
            .into_iter()
            .map(|item| {
                let kind = match item.kind {
                    CompletionKind::Matcher => CompletionItemKind::KEYWORD,
                    CompletionKind::Option => CompletionItemKind::PROPERTY,
                    CompletionKind::Value => CompletionItemKind::VALUE,
                    CompletionKind::RuleSet => CompletionItemKind::REFERENCE,
                    CompletionKind::Action => CompletionItemKind::ENUM_MEMBER,
                };
                let range = span_to_range(source, &index, item.replace_span);
                let additional_text_edits = if item.additional_edits.is_empty() {
                    None
                } else {
                    Some(
                        item.additional_edits
                            .into_iter()
                            .map(|edit| LspTextEdit {
                                range: span_to_range(source, &index, edit.span),
                                new_text: edit.replacement,
                            })
                            .collect(),
                    )
                };

                CompletionItem {
                    label: item.label,
                    kind: Some(kind),
                    detail: Some(item.detail),
                    text_edit: Some(tower_lsp_server::ls_types::CompletionTextEdit::Edit(
                        LspTextEdit {
                            range,
                            new_text: item.insert_text,
                        },
                    )),
                    additional_text_edits,
                    ..CompletionItem::default()
                }
            })
            .collect();

        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let uri = params.text_document.uri;
        let rule_sets = self.rule_sets.read().await.clone();
        let docs = self.docs.read().await;
        let Some(session) = docs.get(&uri) else {
            return Ok(None);
        };

        let (resolver, from) = build_resolver(&docs, &rule_sets, &uri);
        let ctx = IdeContext {
            resolver: &resolver,
            from: from.as_ref(),
            ..IdeContext::default()
        };

        let source = session.source();
        let index = LineIndex::new(source);
        let req_start = index.byte_offset_from_utf16(
            source,
            params.range.start.line,
            params.range.start.character,
        ) as u32;
        let req_end =
            index.byte_offset_from_utf16(source, params.range.end.line, params.range.end.character)
                as u32;
        let req_span = Span::new(req_start, req_end.max(req_start));

        let analysis = analyze_incremental(session, &ctx);
        let mut actions = Vec::new();

        for diag in &analysis.diagnostics {
            if !spans_touch(diag.span, req_span) {
                continue;
            }

            let lsp_diag = to_lsp_diagnostic(&uri, source, &index, diag);

            for fix in &diag.fixes {
                actions.push(CodeActionOrCommand::CodeAction(to_code_action(
                    &uri, source, &index, fix, &lsp_diag,
                )));
            }
        }

        Ok(Some(actions))
    }
}

pub(crate) async fn serve(rule_sets: Vec<String>) {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(move |client| Backend::new(client, rule_sets.clone()));

    Server::new(stdin, stdout, socket).serve(service).await;
}

pub(crate) fn encode_semantic_tokens(
    source: &str,
    tokens: &[SemanticToken],
) -> Vec<LspSemanticToken> {
    let index = LineIndex::new(source);
    let mut out = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_start = 0u32;

    for tok in tokens {
        let Some(token_type) = role_to_index(tok.role) else {
            continue;
        };

        let text = &source[tok.span.range()];
        let mut cursor = tok.span.start as usize;

        // LSP semantic tokens must not span newlines.
        for segment in text.split('\n') {
            let utf16_len: u32 = segment.chars().map(char::len_utf16).sum::<usize>() as u32;

            if utf16_len > 0 {
                let (line, col) = index.utf16_line_col(source, cursor);
                let delta_line = line - prev_line;
                let delta_start = if delta_line == 0 {
                    col - prev_start
                } else {
                    col
                };

                out.push(LspSemanticToken {
                    delta_line,
                    delta_start,
                    length: utf16_len,
                    token_type,
                    token_modifiers_bitset: 0,
                });

                prev_line = line;
                prev_start = col;
            }

            cursor += segment.len() + 1;
        }
    }

    out
}

fn role_to_index(role: SemanticRole) -> Option<u32> {
    match role {
        SemanticRole::Comment => Some(0),
        SemanticRole::MatcherKind => Some(1),
        SemanticRole::Value => Some(2),
        SemanticRole::Escape => Some(3),
        SemanticRole::Option => Some(4),
        SemanticRole::Operator => Some(5),
        SemanticRole::ActionProxy | SemanticRole::ActionDirect | SemanticRole::ActionReject => {
            Some(6)
        }
        SemanticRole::Plain | SemanticRole::Punctuation | SemanticRole::Error => None,
    }
}

fn to_lsp_diagnostic(
    uri: &Uri,
    source: &str,
    index: &LineIndex,
    diag: &Diagnostic,
) -> LspDiagnostic {
    let message = match &diag.help {
        Some(help) => format!("{}\nhelp: {help}", diag.message),
        None => diag.message.clone(),
    };
    let severity = match diag.severity {
        DiagnosticSeverity::Error => LspSeverity::ERROR,
        DiagnosticSeverity::Warning => LspSeverity::WARNING,
    };
    let related_information = diag.secondary.as_ref().map(|note| {
        vec![DiagnosticRelatedInformation {
            location: Location {
                uri: uri.clone(),
                range: span_to_range(source, index, note.span),
            },
            message: note.message.clone(),
        }]
    });

    LspDiagnostic {
        range: span_to_range(source, index, diag.span),
        severity: Some(severity),
        source: Some("buh-dsl".to_owned()),
        message,
        related_information,
        ..LspDiagnostic::default()
    }
}

fn to_code_action(
    uri: &Uri,
    source: &str,
    index: &LineIndex,
    fix: &QuickFix,
    diag: &LspDiagnostic,
) -> CodeAction {
    let edits = fix
        .edits
        .iter()
        .map(|edit| LspTextEdit {
            range: span_to_range(source, index, edit.span),
            new_text: edit.replacement.clone(),
        })
        .collect();

    let mut changes = HashMap::new();
    changes.insert(uri.clone(), edits);

    CodeAction {
        title: fix.title.clone(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diag.clone()]),
        edit: Some(WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        }),
        ..CodeAction::default()
    }
}

fn span_to_range(source: &str, index: &LineIndex, span: Span) -> Range {
    let (start_line, start_col) = index.utf16_line_col(source, span.start as usize);
    let (end_line, end_col) = index.utf16_line_col(source, span.end as usize);

    Range {
        start: Position::new(start_line, start_col),
        end: Position::new(end_line, end_col),
    }
}

const fn spans_touch(a: Span, b: Span) -> bool {
    a.start <= b.end && b.start <= a.end
}
