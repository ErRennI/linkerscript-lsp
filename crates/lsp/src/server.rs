//! The language server: the documents the client has open, kept in an
//! [`Analysis`], and the answers to requests, from its feature functions.
//!
//! A panic in the analysis is caught, logged to the client and answered
//! with an internal error (or no change), so that one bug does not stop
//! the server.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use analysis::{Analysis, FileId, FileRange, TextRange, TextSize};
use syntax::SyntaxKind;
use tokio::sync::RwLock;
use tower_lsp_server::jsonrpc::{self, ErrorCode};
use tower_lsp_server::ls_types as lsp;
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

use crate::convert;
use crate::line_index::{LineIndex, PositionEncoding};

/// The linker scripts watched for changes on disk.
const WATCHED_FILES: &str = "**/*.{ld,lds,x}";

/// The LSP error code of a request that is valid but cannot be done.
const REQUEST_FAILED: i64 = -32803;

/// Serves the client over stdin and stdout until it exits. Returns whether
/// the client asked the server to shut down before.
pub async fn run() -> bool {
    let shut_down = Arc::new(AtomicBool::new(false));
    let (service, socket) = LspService::new(|client| Backend {
        client,
        state: RwLock::default(),
        config: OnceLock::new(),
        shut_down: Arc::clone(&shut_down),
    });
    Server::new(tokio::io::stdin(), tokio::io::stdout(), socket)
        .serve(service)
        .await;
    shut_down.load(Ordering::SeqCst)
}

pub struct Backend {
    client: Client,
    state: RwLock<State>,
    /// Set by `initialize`.
    config: OnceLock<Config>,
    shut_down: Arc<AtomicBool>,
}

/// What the client supports, as it said at initialization.
#[derive(Copy, Clone, Debug, Default)]
struct Config {
    encoding: PositionEncoding,
    snippets: bool,
    prepare_rename: bool,
    /// Whether the client can watch files for the server.
    watch_files: bool,
}

impl Config {
    fn new(capabilities: &lsp::ClientCapabilities) -> Config {
        let utf8 = capabilities
            .general
            .as_ref()
            .and_then(|g| g.position_encodings.as_ref())
            .is_some_and(|e| e.contains(&lsp::PositionEncodingKind::UTF8));
        let text_document = capabilities.text_document.as_ref();
        let snippets = text_document
            .and_then(|t| t.completion.as_ref())
            .and_then(|c| c.completion_item.as_ref())
            .and_then(|i| i.snippet_support)
            .unwrap_or(false);
        let prepare_rename = text_document
            .and_then(|t| t.rename.as_ref())
            .and_then(|r| r.prepare_support)
            .unwrap_or(false);
        let watch_files = capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.did_change_watched_files.as_ref())
            .and_then(|d| d.dynamic_registration)
            .unwrap_or(false);
        Config {
            encoding: if utf8 {
                PositionEncoding::Utf8
            } else {
                PositionEncoding::Utf16
            },
            snippets,
            prepare_rename,
            watch_files,
        }
    }
}

#[derive(Default)]
struct State {
    analysis: Analysis,
    /// The documents the client has open.
    docs: HashMap<lsp::Uri, Doc>,
}

#[derive(Copy, Clone, Debug)]
struct Doc {
    file: FileId,
    version: i32,
}

/// The diagnostics of an open document, or the message of the panic that
/// computing them ended in.
#[derive(Debug)]
struct Published {
    uri: lsp::Uri,
    version: i32,
    diagnostics: Result<Vec<lsp::Diagnostic>, String>,
}

impl State {
    /// The file of the document `uri`: an open one, or one read from disk
    /// for an `INCLUDE`.
    fn file(&self, uri: &lsp::Uri) -> Option<FileId> {
        match self.docs.get(uri) {
            Some(doc) => Some(doc.file),
            None => self.analysis.file_for_path(&uri_to_path(uri)),
        }
    }

    fn is_open(&self, file: FileId) -> bool {
        self.docs.values().any(|doc| doc.file == file)
    }

    /// The URI of `file`: that of the document the client opened, else
    /// that of its path.
    fn uri(&self, file: FileId) -> Option<lsp::Uri> {
        match self.docs.iter().find(|(_, doc)| doc.file == file) {
            Some((uri, _)) => Some(uri.clone()),
            None => lsp::Uri::from_file_path(self.analysis.file_path(file)),
        }
    }

    /// The diagnostics of the open documents of `files`, or of every open
    /// document with `None`, with their versions.
    fn diagnostics(
        &self,
        encoding: PositionEncoding,
        files: Option<&HashSet<FileId>>,
    ) -> Vec<Published> {
        self.diagnostics_with(encoding, files, analysis::diagnostics)
    }

    /// The diagnostics of the open documents of `files` (all with `None`)
    /// as `compute` finds them, with their versions. Each document's are
    /// computed apart, so that a panic for one of them is the error of
    /// that document only.
    fn diagnostics_with(
        &self,
        encoding: PositionEncoding,
        files: Option<&HashSet<FileId>>,
        compute: impl Fn(&Analysis, FileId) -> Vec<analysis::Diagnostic>,
    ) -> Vec<Published> {
        self.docs
            .iter()
            .filter(|(_, doc)| files.is_none_or(|files| files.contains(&doc.file)))
            .map(|(uri, doc)| Published {
                uri: uri.clone(),
                version: doc.version,
                diagnostics: catch(|| {
                    let index = LineIndex::new(self.analysis.file_text(doc.file), encoding);
                    compute(&self.analysis, doc.file)
                        .into_iter()
                        .map(|d| convert::diagnostic(&index, d))
                        .collect()
                }),
            })
            .collect()
    }

    /// Reads again the files that changed on disk, unless the client has
    /// them open.
    fn reload(&mut self, changes: Vec<lsp::FileEvent>) {
        let mut unloaded = false;
        for change in changes {
            match self.analysis.file_for_path(&uri_to_path(&change.uri)) {
                Some(file) if self.is_open(file) => {}
                // Read again if an `INCLUDE` still names it, dropped if not.
                Some(file) => self.analysis.remove_file(file),
                None => unloaded = true,
            }
        }
        if unloaded {
            // It may be a file an `INCLUDE` did not find so far: setting a
            // document again looks for the included files anew.
            if let Some(doc) = self.docs.values().next() {
                let path = self.analysis.file_path(doc.file).to_path_buf();
                let text = self.analysis.file_text(doc.file).to_string();
                self.analysis.set_file(path, text);
            }
        }
    }
}

/// The path of the file at `uri`. A URI of another scheme than `file`, as
/// that of a document not saved yet, stands for itself.
fn uri_to_path(uri: &lsp::Uri) -> PathBuf {
    if uri.scheme().as_str().eq_ignore_ascii_case("file") {
        if let Some(path) = uri.to_file_path() {
            return path.into_owned();
        }
    }
    PathBuf::from(uri.as_str())
}

/// The directories of the workspace folders that the client opened, or else
/// of its root.
fn workspace_roots(params: &lsp::InitializeParams) -> Vec<PathBuf> {
    let uris: Vec<&lsp::Uri> = match &params.workspace_folders {
        Some(folders) if !folders.is_empty() => folders.iter().map(|f| &f.uri).collect(),
        // Clients without workspace folders send the root.
        #[allow(deprecated)]
        _ => params.root_uri.iter().collect(),
    };
    uris.into_iter().map(uri_to_path).collect()
}

/// What a request on one file is answered from.
struct FileQuery<'a> {
    state: &'a State,
    an: &'a Analysis,
    file: FileId,
    index: LineIndex<'a>,
    config: Config,
}

impl FileQuery<'_> {
    fn offset(&self, position: lsp::Position) -> TextSize {
        self.index.offset(position)
    }

    fn locator(&self) -> Locator<'_> {
        Locator::new(self.state, self.config.encoding)
    }

    /// `ranges` as locations, in their order; those of a file without a
    /// URI are left out.
    fn locations(&self, ranges: Vec<FileRange>) -> Vec<lsp::Location> {
        let mut locator = self.locator();
        ranges
            .into_iter()
            .filter_map(|range| locator.location(range))
            .collect()
    }
}

/// The LSP quick fixes of the diagnostics of the document of `q` in
/// `range`. An edit of a file without a URI is left out, and an action with
/// no edit left.
fn code_actions(q: &FileQuery, range: lsp::Range) -> Vec<lsp::CodeActionOrCommand> {
    let range = TextRange::new(
        q.offset(range.start),
        q.offset(range.end).max(q.offset(range.start)),
    );
    let diagnostics = analysis::diagnostics(q.an, q.file);
    let actions = analysis::code_actions_for(q.an, q.file, range, &diagnostics);
    let mut locator = q.locator();
    actions
        .into_iter()
        .filter_map(|action| {
            let diagnostic = diagnostics
                .iter()
                .find(|d| d.code == action.diagnostic_code && d.range == action.diagnostic_range)?;
            let diagnostic = convert::diagnostic(&q.index, diagnostic.clone());
            let mut changes: HashMap<lsp::Uri, Vec<lsp::TextEdit>> = HashMap::new();
            for edit in &action.edits {
                let range = FileRange {
                    file: edit.file,
                    range: edit.range,
                };
                if let Some(location) = locator.location(range) {
                    changes
                        .entry(location.uri)
                        .or_default()
                        .push(lsp::TextEdit::new(location.range, edit.new_text.clone()));
                }
            }
            (!changes.is_empty()).then(|| {
                lsp::CodeActionOrCommand::CodeAction(convert::code_action(
                    action, diagnostic, changes,
                ))
            })
        })
        .collect()
}

/// The range a name completed at `offset` replaces: all of the
/// identifier or quoted name that holds the character before `offset`, so
/// that no part of it or of its quotes is left over, within the line of
/// `offset` (as LSP asks of a completion edit); empty at `offset` without
/// one. See also [`item_range`].
fn word_range(an: &Analysis, file: FileId, offset: TextSize) -> TextRange {
    let root = an.parse(file).syntax_node();
    let Some(word) = root
        .token_at_offset(offset)
        .left_biased()
        .filter(|t| matches!(t.kind(), SyntaxKind::IDENT | SyntaxKind::STRING))
        .map(|t| t.text_range())
        .filter(|range| range.start() < offset)
    else {
        return TextRange::empty(offset);
    };
    let text = an.file_text(file);
    let at = usize::from(offset);
    let line_start = text[..at].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let line_end = text[at..].find(['\n', '\r']).map_or(text.len(), |i| at + i);
    // Offsets of the text fit in `u32`, as those of the token do.
    let (line_start, line_end) = (
        TextSize::from(line_start as u32),
        TextSize::from(line_end as u32),
    );
    TextRange::new(
        word.start().max(line_start),
        word.end().min(line_end).max(offset),
    )
}

/// The range that `item`, completed at `offset`, replaces: the `word` of
/// [`word_range`], and for an unquoted item also the characters written
/// right before it that start its label, such as the `/` of `/DISCARD/`
/// or the `RAM-` of `RAM-2`, which are no part of an identifier.
fn item_range(
    text: &str,
    word: TextRange,
    offset: TextSize,
    item: &analysis::CompletionItem,
) -> TextRange {
    if item
        .insert_snippet
        .as_deref()
        .is_some_and(|s| s.starts_with('"'))
    {
        return word;
    }
    let end = usize::from(offset);
    let mut start = usize::from(word.start());
    let mut at = start;
    // The longest run of such characters, at most as long as the label.
    while let Some(c) = text[..at].chars().next_back() {
        at -= c.len_utf8();
        if c.is_whitespace() || end - at > item.label.len() {
            break;
        }
        if item.label.starts_with(&text[at..end]) {
            start = at;
        }
    }
    // Offsets of the text fit in `u32`, as those of `word` do.
    TextRange::new(TextSize::from(start as u32), word.end())
}

/// Turns ranges in any file into LSP locations, with one line index for
/// each file.
struct Locator<'a> {
    state: &'a State,
    encoding: PositionEncoding,
    files: HashMap<FileId, Option<(lsp::Uri, LineIndex<'a>)>>,
}

impl<'a> Locator<'a> {
    fn new(state: &'a State, encoding: PositionEncoding) -> Locator<'a> {
        Locator {
            state,
            encoding,
            files: HashMap::new(),
        }
    }

    /// The location of `range`; `None` if its file has no URI.
    fn location(&mut self, range: FileRange) -> Option<lsp::Location> {
        let (state, encoding) = (self.state, self.encoding);
        let (uri, index) = self
            .files
            .entry(range.file)
            .or_insert_with(|| {
                let uri = state.uri(range.file)?;
                let text = state.analysis.file_text(range.file);
                Some((uri, LineIndex::new(text, encoding)))
            })
            .as_ref()?;
        Some(lsp::Location::new(uri.clone(), index.range(range.range)))
    }
}

/// Runs `f`, catching a panic: its message is the error.
fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| panic_message(&*payload))
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message.to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "panic without a message".to_string()
    }
}

impl Backend {
    fn config(&self) -> Config {
        self.config.get().copied().unwrap_or_default()
    }

    async fn log_panic(&self, method: &str, message: &str) {
        self.client
            .log_message(
                lsp::MessageType::ERROR,
                format!("internal error in `{method}`: {message}"),
            )
            .await;
    }

    /// Answers the request `method` with `f`. A panic in `f` is logged and
    /// answered with an internal error.
    async fn query<T>(
        &self,
        method: &str,
        f: impl FnOnce(&State, Config) -> T,
    ) -> jsonrpc::Result<T> {
        let state = self.state.read().await;
        let config = self.config();
        let result = catch(|| f(&state, config));
        drop(state);
        match result {
            Ok(value) => Ok(value),
            Err(message) => {
                self.log_panic(method, &message).await;
                Err(jsonrpc::Error {
                    code: ErrorCode::InternalError,
                    message: format!("internal error: {message}").into(),
                    data: None,
                })
            }
        }
    }

    /// Answers the request `method` on the document `uri` with `f`; with
    /// `None` if the document is not loaded.
    async fn query_file<T>(
        &self,
        method: &str,
        uri: &lsp::Uri,
        f: impl FnOnce(&FileQuery) -> Option<T>,
    ) -> jsonrpc::Result<Option<T>> {
        self.query(method, |state, config| {
            let file = state.file(uri)?;
            let an = &state.analysis;
            let index = LineIndex::new(an.file_text(file), config.encoding);
            f(&FileQuery {
                state,
                an,
                file,
                index,
                config,
            })
        })
        .await
    }

    /// Changes the state with `f`, then publishes the diagnostics of the
    /// open documents whose diagnostics may have changed (a change of one
    /// file can change those of the files that include it or that it
    /// includes), and clears those of the document `cleared`. A panic in
    /// `f`, or in the diagnostics of one document, is logged; after a panic
    /// in `f` the diagnostics of every open document are published, and
    /// after one in the diagnostics of a document, those of the others.
    async fn update(&self, method: &str, cleared: Option<lsp::Uri>, f: impl FnOnce(&mut State)) {
        let mut state = self.state.write().await;
        let encoding = self.config().encoding;
        let changed = catch(|| f(&mut state));
        let files = state.analysis.take_changed();
        let published = state.diagnostics(encoding, changed.is_ok().then_some(&files));
        // Published before a later change can publish newer diagnostics.
        let state = state.downgrade();
        if let Err(message) = changed {
            self.log_panic(method, &message).await;
        }
        if let Some(uri) = cleared {
            self.client.publish_diagnostics(uri, Vec::new(), None).await;
        }
        for published in published {
            match published.diagnostics {
                Ok(diagnostics) => {
                    self.client
                        .publish_diagnostics(published.uri, diagnostics, Some(published.version))
                        .await
                }
                Err(message) => {
                    let uri = published.uri.as_str();
                    let message = format!("diagnostics of `{uri}`: {message}");
                    self.log_panic(method, &message).await;
                }
            }
        }
        drop(state);
    }
}

fn capabilities(config: Config) -> lsp::ServerCapabilities {
    let strings = |s: &[&str]| s.iter().map(|s| s.to_string()).collect();
    let rename = if config.prepare_rename {
        lsp::OneOf::Right(lsp::RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })
    } else {
        lsp::OneOf::Left(true)
    };
    lsp::ServerCapabilities {
        position_encoding: Some(match config.encoding {
            PositionEncoding::Utf8 => lsp::PositionEncodingKind::UTF8,
            PositionEncoding::Utf16 => lsp::PositionEncodingKind::UTF16,
        }),
        text_document_sync: Some(lsp::TextDocumentSyncCapability::Options(
            lsp::TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(lsp::TextDocumentSyncKind::FULL),
                save: Some(lsp::TextDocumentSyncSaveOptions::Supported(true)),
                ..Default::default()
            },
        )),
        completion_provider: Some(lsp::CompletionOptions {
            trigger_characters: Some(strings(&[">", "(", ":", "."])),
            ..Default::default()
        }),
        hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
        signature_help_provider: Some(lsp::SignatureHelpOptions {
            trigger_characters: Some(strings(&["(", ","])),
            retrigger_characters: None,
            work_done_progress_options: Default::default(),
        }),
        code_action_provider: Some(lsp::CodeActionProviderCapability::Options(
            lsp::CodeActionOptions {
                code_action_kinds: Some(vec![lsp::CodeActionKind::QUICKFIX]),
                ..Default::default()
            },
        )),
        definition_provider: Some(lsp::OneOf::Left(true)),
        references_provider: Some(lsp::OneOf::Left(true)),
        rename_provider: Some(rename),
        document_link_provider: Some(lsp::DocumentLinkOptions {
            resolve_provider: Some(false),
            work_done_progress_options: Default::default(),
        }),
        document_highlight_provider: Some(lsp::OneOf::Left(true)),
        document_symbol_provider: Some(lsp::OneOf::Left(true)),
        workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
        folding_range_provider: Some(lsp::FoldingRangeProviderCapability::Simple(true)),
        semantic_tokens_provider: Some(
            lsp::SemanticTokensServerCapabilities::SemanticTokensOptions(
                lsp::SemanticTokensOptions {
                    legend: convert::semantic_tokens_legend(),
                    range: None,
                    full: Some(lsp::SemanticTokensFullOptions::Bool(true)),
                    work_done_progress_options: Default::default(),
                },
            ),
        ),
        document_formatting_provider: Some(lsp::OneOf::Left(true)),
        inlay_hint_provider: Some(lsp::OneOf::Left(true)),
        ..lsp::ServerCapabilities::default()
    }
}

impl LanguageServer for Backend {
    async fn initialize(
        &self,
        params: lsp::InitializeParams,
    ) -> jsonrpc::Result<lsp::InitializeResult> {
        let config = Config::new(&params.capabilities);
        // The service answers a second `initialize` itself, with an error.
        let _ = self.config.set(config);
        let roots = workspace_roots(&params);
        self.state.write().await.analysis.set_workspace_roots(roots);
        Ok(lsp::InitializeResult {
            capabilities: capabilities(config),
            server_info: Some(lsp::ServerInfo {
                name: env!("CARGO_PKG_NAME").to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            offset_encoding: None,
        })
    }

    async fn initialized(&self, _: lsp::InitializedParams) {
        if !self.config().watch_files {
            return;
        }
        let options = lsp::DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![lsp::FileSystemWatcher {
                glob_pattern: lsp::GlobPattern::String(WATCHED_FILES.to_string()),
                kind: None,
            }],
        };
        let registration = lsp::Registration {
            id: "watched-files".to_string(),
            method: "workspace/didChangeWatchedFiles".to_string(),
            register_options: serde_json::to_value(options).ok(),
        };
        if let Err(error) = self.client.register_capability(vec![registration]).await {
            self.client
                .log_message(
                    lsp::MessageType::WARNING,
                    format!("cannot watch linker scripts for changes: {error}"),
                )
                .await;
        }
    }

    async fn shutdown(&self) -> jsonrpc::Result<()> {
        self.shut_down.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn did_open(&self, params: lsp::DidOpenTextDocumentParams) {
        let doc = params.text_document;
        self.update("textDocument/didOpen", None, |state| {
            let file = state.analysis.set_file(uri_to_path(&doc.uri), doc.text);
            let version = doc.version;
            state.docs.insert(doc.uri, Doc { file, version });
        })
        .await;
    }

    async fn did_change(&self, params: lsp::DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        // With full synchronization, the last change holds the whole text.
        let Some(change) = params.content_changes.into_iter().last() else {
            return;
        };
        self.update("textDocument/didChange", None, |state| {
            // A change older than the text we have is out of date.
            if let Some(doc) = state.docs.get_mut(&uri).filter(|d| version > d.version) {
                doc.version = version;
                state.analysis.set_file(uri_to_path(&uri), change.text);
            }
        })
        .await;
    }

    async fn did_save(&self, _: lsp::DidSaveTextDocumentParams) {
        self.update("textDocument/didSave", None, |_| {}).await;
    }

    async fn did_close(&self, params: lsp::DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.update("textDocument/didClose", Some(uri.clone()), |state| {
            if let Some(doc) = state.docs.remove(&uri) {
                if !state.is_open(doc.file) {
                    // Read from disk again if another file includes it.
                    state.analysis.remove_file(doc.file);
                }
            }
        })
        .await;
    }

    async fn did_change_watched_files(&self, params: lsp::DidChangeWatchedFilesParams) {
        self.update("workspace/didChangeWatchedFiles", None, |state| {
            state.reload(params.changes)
        })
        .await;
    }

    async fn completion(
        &self,
        params: lsp::CompletionParams,
    ) -> jsonrpc::Result<Option<lsp::CompletionResponse>> {
        let at = params.text_document_position;
        self.query_file("textDocument/completion", &at.text_document.uri, |q| {
            let offset = q.offset(at.position);
            let word = word_range(q.an, q.file, offset);
            let text = q.an.file_text(q.file);
            let items = analysis::completions(q.an, q.file, offset)
                .into_iter()
                .map(|item| {
                    let range = q.index.range(item_range(text, word, offset, &item));
                    convert::completion_item(item, range, q.config.snippets)
                })
                .collect();
            Some(lsp::CompletionResponse::Array(items))
        })
        .await
    }

    async fn hover(&self, params: lsp::HoverParams) -> jsonrpc::Result<Option<lsp::Hover>> {
        let at = params.text_document_position_params;
        self.query_file("textDocument/hover", &at.text_document.uri, |q| {
            let hover = analysis::hover(q.an, q.file, q.offset(at.position))?;
            Some(convert::hover(&q.index, hover))
        })
        .await
    }

    async fn signature_help(
        &self,
        params: lsp::SignatureHelpParams,
    ) -> jsonrpc::Result<Option<lsp::SignatureHelp>> {
        let at = params.text_document_position_params;
        self.query_file("textDocument/signatureHelp", &at.text_document.uri, |q| {
            analysis::signature_help(q.an, q.file, q.offset(at.position))
                .map(convert::signature_help)
        })
        .await
    }

    async fn code_action(
        &self,
        params: lsp::CodeActionParams,
    ) -> jsonrpc::Result<Option<lsp::CodeActionResponse>> {
        // A kind asked for includes its sub-kinds; the empty one is all.
        let quickfix = lsp::CodeActionKind::QUICKFIX;
        let wanted = params.context.only.as_ref().is_none_or(|only| {
            only.iter()
                .any(|kind| kind.as_str().is_empty() || *kind == quickfix)
        });
        self.query_file("textDocument/codeAction", &params.text_document.uri, |q| {
            Some(if wanted {
                code_actions(q, params.range)
            } else {
                Vec::new()
            })
        })
        .await
    }

    async fn goto_definition(
        &self,
        params: lsp::GotoDefinitionParams,
    ) -> jsonrpc::Result<Option<lsp::GotoDefinitionResponse>> {
        let at = params.text_document_position_params;
        self.query_file("textDocument/definition", &at.text_document.uri, |q| {
            let targets = analysis::goto_definition(q.an, q.file, q.offset(at.position));
            let locations = q.locations(targets);
            (!locations.is_empty()).then_some(lsp::GotoDefinitionResponse::Array(locations))
        })
        .await
    }

    async fn references(
        &self,
        params: lsp::ReferenceParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::Location>>> {
        let at = params.text_document_position;
        let include_declaration = params.context.include_declaration;
        self.query_file("textDocument/references", &at.text_document.uri, |q| {
            let offset = q.offset(at.position);
            let found = analysis::references(q.an, q.file, offset, include_declaration);
            Some(q.locations(found))
        })
        .await
    }

    async fn document_highlight(
        &self,
        params: lsp::DocumentHighlightParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::DocumentHighlight>>> {
        let at = params.text_document_position_params;
        self.query_file(
            "textDocument/documentHighlight",
            &at.text_document.uri,
            |q| {
                let found = analysis::document_highlights(q.an, q.file, q.offset(at.position));
                Some(
                    found
                        .into_iter()
                        .map(|(range, write)| convert::document_highlight(&q.index, range, write))
                        .collect(),
                )
            },
        )
        .await
    }

    async fn document_link(
        &self,
        params: lsp::DocumentLinkParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::DocumentLink>>> {
        self.query_file(
            "textDocument/documentLink",
            &params.text_document.uri,
            |q| {
                Some(
                    analysis::document_links(q.an, q.file)
                        .into_iter()
                        // A file without a URI cannot be linked to.
                        .filter_map(|(range, target)| {
                            let target = q.state.uri(target)?;
                            Some(convert::document_link(&q.index, range, target))
                        })
                        .collect(),
                )
            },
        )
        .await
    }

    async fn prepare_rename(
        &self,
        params: lsp::TextDocumentPositionParams,
    ) -> jsonrpc::Result<Option<lsp::PrepareRenameResponse>> {
        self.query_file(
            "textDocument/prepareRename",
            &params.text_document.uri,
            |q| {
                let range = analysis::prepare_rename(q.an, q.file, q.offset(params.position))?;
                Some(lsp::PrepareRenameResponse::Range(q.index.range(range)))
            },
        )
        .await
    }

    async fn rename(
        &self,
        params: lsp::RenameParams,
    ) -> jsonrpc::Result<Option<lsp::WorkspaceEdit>> {
        let at = params.text_document_position;
        let new_name = params.new_name;
        let edit = self
            .query_file("textDocument/rename", &at.text_document.uri, |q| {
                let offset = q.offset(at.position);
                let edits = match analysis::rename(q.an, q.file, offset, &new_name) {
                    Ok(edits) => edits,
                    Err(message) => return Some(Err(message)),
                };
                let mut locator = q.locator();
                let mut changes: HashMap<lsp::Uri, Vec<lsp::TextEdit>> = HashMap::new();
                for (file, range, text) in edits {
                    let Some(location) = locator.location(FileRange { file, range }) else {
                        let path = q.an.file_path(file).display();
                        return Some(Err(format!("`{path}` has no URI")));
                    };
                    changes
                        .entry(location.uri)
                        .or_default()
                        .push(lsp::TextEdit::new(location.range, text));
                }
                Some(Ok(lsp::WorkspaceEdit::new(changes)))
            })
            .await?;
        match edit {
            None => Ok(None),
            Some(Ok(edit)) => Ok(Some(edit)),
            Some(Err(message)) => Err(jsonrpc::Error {
                code: ErrorCode::ServerError(REQUEST_FAILED),
                message: message.into(),
                data: None,
            }),
        }
    }

    async fn document_symbol(
        &self,
        params: lsp::DocumentSymbolParams,
    ) -> jsonrpc::Result<Option<lsp::DocumentSymbolResponse>> {
        self.query_file(
            "textDocument/documentSymbol",
            &params.text_document.uri,
            |q| {
                let symbols = analysis::document_symbols(q.an, q.file)
                    .into_iter()
                    .map(|s| convert::document_symbol(&q.index, s))
                    .collect();
                Some(lsp::DocumentSymbolResponse::Nested(symbols))
            },
        )
        .await
    }

    async fn symbol(
        &self,
        params: lsp::WorkspaceSymbolParams,
    ) -> jsonrpc::Result<Option<lsp::WorkspaceSymbolResponse>> {
        self.query("workspace/symbol", |state, config| {
            let mut locator = Locator::new(state, config.encoding);
            let symbols = analysis::workspace_symbols(&state.analysis, &params.query)
                .into_iter()
                .filter_map(|(name, kind, at)| {
                    #[allow(deprecated)] // `SymbolInformation::deprecated` must be given.
                    Some(lsp::SymbolInformation {
                        name,
                        kind: convert::symbol_kind(kind),
                        tags: None,
                        deprecated: None,
                        location: locator.location(at)?,
                        container_name: None,
                    })
                })
                .collect();
            Some(lsp::WorkspaceSymbolResponse::Flat(symbols))
        })
        .await
    }

    async fn folding_range(
        &self,
        params: lsp::FoldingRangeParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::FoldingRange>>> {
        self.query_file(
            "textDocument/foldingRange",
            &params.text_document.uri,
            |q| {
                let ranges = analysis::folding_ranges(q.an, q.file);
                Some(convert::folding_ranges(&q.index, ranges))
            },
        )
        .await
    }

    async fn semantic_tokens_full(
        &self,
        params: lsp::SemanticTokensParams,
    ) -> jsonrpc::Result<Option<lsp::SemanticTokensResult>> {
        self.query_file(
            "textDocument/semanticTokens/full",
            &params.text_document.uri,
            |q| {
                let tokens = analysis::semantic_tokens(q.an, q.file);
                Some(lsp::SemanticTokensResult::Tokens(lsp::SemanticTokens {
                    result_id: None,
                    data: convert::semantic_tokens(&q.index, tokens),
                }))
            },
        )
        .await
    }

    async fn formatting(
        &self,
        params: lsp::DocumentFormattingParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::TextEdit>>> {
        self.query_file("textDocument/formatting", &params.text_document.uri, |q| {
            Some(convert::formatting(
                &q.index,
                analysis::format(q.an, q.file),
            ))
        })
        .await
    }

    async fn inlay_hint(
        &self,
        params: lsp::InlayHintParams,
    ) -> jsonrpc::Result<Option<Vec<lsp::InlayHint>>> {
        self.query_file("textDocument/inlayHint", &params.text_document.uri, |q| {
            let start = q.offset(params.range.start);
            let end = q.offset(params.range.end);
            let hints = analysis::inlay_hints(q.an, q.file)
                .into_iter()
                .filter(|hint| start <= hint.offset && hint.offset <= end)
                .map(|hint| convert::inlay_hint(&q.index, hint))
                .collect();
            Some(hints)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The text of the word range at `$0` in `text`.
    fn word_at(text: &str) -> String {
        let offset = TextSize::try_from(text.find("$0").unwrap()).unwrap();
        let text = text.replace("$0", "");
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from("/project/main.ld"), text.clone());
        let range = word_range(&an, file, offset);
        assert!(
            range.contains_inclusive(offset),
            "{range:?} misses {offset:?}"
        );
        text[range].to_string()
    }

    #[test]
    fn word_range_is_the_whole_name_at_the_cursor() {
        assert_eq!(word_at("SECTIONS { .data : { } >CC$0X }"), "CCX");
        assert_eq!(word_at("SECTIONS { .data : { } >CC$0 }"), "CC");
        assert_eq!(word_at("SECTIONS { .data : { } >CC$0) }"), "CC");
        assert_eq!(
            word_at("SECTIONS { .data : { } >\"CC RAM\"$0 }"),
            "\"CC RAM\""
        );
        assert_eq!(word_at("SECTIONS { .data : { } > $0 }"), "");
        assert_eq!(word_at("$0"), "");
        // The cursor before a name is not in it.
        assert_eq!(word_at("$0CC"), "");
    }

    /// The text that an item labeled `label` replaces when completed at
    /// `$0` in `text`.
    fn replaced(text: &str, label: &str) -> String {
        let offset = TextSize::try_from(text.find("$0").unwrap()).unwrap();
        let text = text.replace("$0", "");
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from("/project/main.ld"), text.clone());
        let item = analysis::CompletionItem {
            label: label.to_string(),
            kind: analysis::CompletionKind::Section,
            detail: None,
            insert_snippet: None,
        };
        let range = item_range(&text, word_range(&an, file, offset), offset, &item);
        text[range].to_string()
    }

    #[test]
    fn an_item_replaces_the_start_of_its_label_typed_so_far() {
        assert_eq!(replaced("x = SIZEOF(.$0", ".text"), ".");
        assert_eq!(replaced("x = SIZEOF(.te$0)", ".text"), ".te");
        assert_eq!(replaced("x = SIZEOF($0)", ".text"), "");
        assert_eq!(replaced("SECTIONS { /$0 }", "/DISCARD/"), "/");
        assert_eq!(replaced("SECTIONS { /DIS$0 }", "/DISCARD/"), "/DIS");
        assert_eq!(replaced("SECTIONS { .t : { } >RAM-$0 }", "RAM-2"), "RAM-");
        // Only what the label starts with, and not across spaces.
        assert_eq!(replaced("SECTIONS { .t : { } >RAM-$0 }", "ROM"), "");
        assert_eq!(replaced("x = a - $0", "- b"), "");
        // The rest of the word at the cursor too.
        assert_eq!(replaced("x = SIZEOF(.te$0xt)", ".text"), ".text");
    }

    #[test]
    fn word_range_stays_on_the_line_of_the_cursor() {
        assert_eq!(word_at("x = \"ab\ncd\"$0;"), "cd\"");
        assert_eq!(word_at("x = \"ab\r\ncd\"$0;"), "cd\"");
        assert_eq!(word_at("x = \"a$0b\ncd\";"), "\"ab");
        assert_eq!(word_at("x = \"a$0b\r\ncd\";"), "\"ab");
    }

    #[test]
    fn a_panic_in_the_diagnostics_of_one_document_spares_the_others() {
        let mut state = State::default();
        for name in ["a.ld", "b.ld"] {
            let uri: lsp::Uri = format!("file:///project/{name}").parse().unwrap();
            let text = "SECTIONS { .text : { } > FLSH }\n".to_string();
            let file = state.analysis.set_file(uri_to_path(&uri), text);
            state.docs.insert(uri, Doc { file, version: 3 });
        }
        let broken = state
            .analysis
            .file_for_path(Path::new("/project/a.ld"))
            .unwrap();
        let mut published = state.diagnostics_with(PositionEncoding::Utf16, None, |an, file| {
            assert_ne!(file, broken, "injected panic");
            analysis::diagnostics(an, file)
        });
        published.sort_by(|a, b| a.uri.cmp(&b.uri));
        let [a, b] = &published[..] else {
            panic!("two documents expected: {published:?}");
        };
        assert_eq!(a.uri.as_str(), "file:///project/a.ld");
        let message = a.diagnostics.as_ref().unwrap_err();
        assert!(message.contains("injected panic"), "{message}");
        assert_eq!(b.uri.as_str(), "file:///project/b.ld");
        assert_eq!(b.version, 3);
        let diagnostics = b.diagnostics.as_ref().expect("b is not broken");
        assert_eq!(
            diagnostics[0].code,
            Some(lsp::NumberOrString::String("undefined-region".to_string()))
        );
    }

    #[test]
    fn panics_are_caught_with_their_message() {
        assert_eq!(catch(|| 42), Ok(42));
        assert_eq!(
            catch(|| panic!("broken")),
            Err::<(), _>("broken".to_string())
        );
        let index = 3;
        assert_eq!(
            catch(|| panic!("index {index} out of range")),
            Err::<(), _>("index 3 out of range".to_string())
        );
    }

    #[test]
    fn workspace_roots_are_the_folders_else_the_root() {
        let params = |value: serde_json::Value| -> lsp::InitializeParams {
            serde_json::from_value(value).unwrap()
        };
        let folder = |uri: &str| serde_json::json!({ "uri": uri, "name": "f" });
        let roots = workspace_roots(&params(serde_json::json!({
            "capabilities": {},
            "rootUri": "file:///root",
            "workspaceFolders": [folder("file:///a"), folder("file:///b%20c")],
        })));
        assert_eq!(roots, [PathBuf::from("/a"), PathBuf::from("/b c")]);
        for folders in [serde_json::json!(null), serde_json::json!([])] {
            let roots = workspace_roots(&params(serde_json::json!({
                "capabilities": {},
                "rootUri": "file:///root",
                "workspaceFolders": folders,
            })));
            assert_eq!(roots, [PathBuf::from("/root")]);
        }
        let roots = workspace_roots(&params(serde_json::json!({
            "capabilities": {},
            "rootUri": null,
        })));
        assert_eq!(roots, Vec::<PathBuf>::new());
    }

    #[test]
    fn uris_of_other_schemes_stand_for_themselves() {
        let file: lsp::Uri = "file:///project/a%20b.ld".parse().unwrap();
        assert_eq!(uri_to_path(&file), PathBuf::from("/project/a b.ld"));
        let untitled: lsp::Uri = "untitled:Untitled-1".parse().unwrap();
        assert_eq!(uri_to_path(&untitled), PathBuf::from("untitled:Untitled-1"));
    }
}
