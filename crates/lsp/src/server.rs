//! The language server: the documents the client has open, kept in an
//! [`Analysis`], and the answers to requests, from its feature functions.
//!
//! A panic in the analysis is caught, logged to the client and answered
//! with an internal error (or no change), so that one bug does not stop
//! the server.

use std::any::Any;
use std::collections::HashMap;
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

    /// The diagnostics of every open document, with its version.
    fn diagnostics(
        &self,
        encoding: PositionEncoding,
    ) -> Vec<(lsp::Uri, Vec<lsp::Diagnostic>, i32)> {
        self.docs
            .iter()
            .map(|(uri, doc)| {
                let index = LineIndex::new(self.analysis.file_text(doc.file), encoding);
                let diagnostics = analysis::diagnostics(&self.analysis, doc.file)
                    .into_iter()
                    .map(|d| convert::diagnostic(&index, d))
                    .collect();
                (uri.clone(), diagnostics, doc.version)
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

    /// The range from the start of the name typed before `offset`, an
    /// identifier or a quoted name, to `offset`; empty without one. It
    /// does not reach back over a line break.
    fn word_before(&self, offset: TextSize) -> TextRange {
        let root = self.an.parse(self.file).syntax_node();
        let start = root
            .token_at_offset(offset)
            .left_biased()
            .filter(|t| matches!(t.kind(), SyntaxKind::IDENT | SyntaxKind::STRING))
            .map_or(offset, |t| t.text_range().start());
        let line_start = self.index.text()[..usize::from(offset)]
            .rfind(['\n', '\r'])
            .map_or(0, |i| i + 1);
        let line_start = TextSize::try_from(line_start).unwrap_or(offset);
        TextRange::new(start.max(line_start).min(offset), offset)
    }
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

    /// Changes the state with `f`, then publishes the diagnostics of every
    /// open document, as a change of one file can change those of the
    /// files that include it or that it includes. `f` returns documents
    /// whose diagnostics are to be cleared. A panic in `f` is logged.
    async fn update(&self, method: &str, f: impl FnOnce(&mut State) -> Vec<lsp::Uri>) {
        let mut state = self.state.write().await;
        let encoding = self.config().encoding;
        let result = catch(|| {
            let cleared = f(&mut state);
            (cleared, state.diagnostics(encoding))
        });
        // Published before a later change can publish newer diagnostics.
        let state = state.downgrade();
        match result {
            Ok((cleared, published)) => {
                for uri in cleared {
                    self.client.publish_diagnostics(uri, Vec::new(), None).await;
                }
                for (uri, diagnostics, version) in published {
                    self.client
                        .publish_diagnostics(uri, diagnostics, Some(version))
                        .await;
                }
            }
            Err(message) => self.log_panic(method, &message).await,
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
        definition_provider: Some(lsp::OneOf::Left(true)),
        references_provider: Some(lsp::OneOf::Left(true)),
        rename_provider: Some(rename),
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
        self.update("textDocument/didOpen", |state| {
            let file = state.analysis.set_file(uri_to_path(&doc.uri), doc.text);
            let version = doc.version;
            state.docs.insert(doc.uri, Doc { file, version });
            Vec::new()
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
        self.update("textDocument/didChange", |state| {
            if let Some(doc) = state.docs.get_mut(&uri) {
                doc.version = version;
                state.analysis.set_file(uri_to_path(&uri), change.text);
            }
            Vec::new()
        })
        .await;
    }

    async fn did_save(&self, _: lsp::DidSaveTextDocumentParams) {
        self.update("textDocument/didSave", |_| Vec::new()).await;
    }

    async fn did_close(&self, params: lsp::DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.update("textDocument/didClose", |state| {
            if let Some(doc) = state.docs.remove(&uri) {
                if !state.is_open(doc.file) {
                    // Read from disk again if another file includes it.
                    state.analysis.remove_file(doc.file);
                }
            }
            vec![uri]
        })
        .await;
    }

    async fn did_change_watched_files(&self, params: lsp::DidChangeWatchedFilesParams) {
        self.update("workspace/didChangeWatchedFiles", |state| {
            state.reload(params.changes);
            Vec::new()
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
            let word = q.index.range(q.word_before(offset));
            let items = analysis::completions(q.an, q.file, offset)
                .into_iter()
                .map(|item| convert::completion_item(item, word, q.config.snippets))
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
    use super::*;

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
    fn uris_of_other_schemes_stand_for_themselves() {
        let file: lsp::Uri = "file:///project/a%20b.ld".parse().unwrap();
        assert_eq!(uri_to_path(&file), PathBuf::from("/project/a b.ld"));
        let untitled: lsp::Uri = "untitled:Untitled-1".parse().unwrap();
        assert_eq!(uri_to_path(&untitled), PathBuf::from("untitled:Untitled-1"));
    }
}
