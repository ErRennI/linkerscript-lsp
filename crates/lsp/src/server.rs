//! The language server: the documents the client has open, kept in an
//! [`Analysis`], and the answers to requests, from its feature functions.
//!
//! A panic in the analysis is caught, logged to the client and answered
//! with an internal error (or no change), so that one bug does not stop
//! the server.

use std::any::Any;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;

use analysis::{Analysis, FileId, FileRange, TextRange, TextSize};
use tokio::sync::{mpsc as tokio_mpsc, oneshot, watch};
use tower_lsp_server::jsonrpc::{self, ErrorCode};
use tower_lsp_server::ls_types as lsp;
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

use crate::convert;
use crate::line_index::{LineIndex, LineIndexData, PositionEncoding};

/// The linker scripts watched for changes on disk.
const WATCHED_FILES: &str = "**/*.{ld,lds,x,inc,mem,cfg,xc,xbn,xs,xw}";

/// Maximum document size accepted from the client (well below `u32::MAX` so
/// `TextSize` offsets can never overflow).
const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;

/// The LSP error code of a request that is valid but cannot be done.
const REQUEST_FAILED: i64 = -32803;

/// The stack size of the analysis thread where one of
/// [`analysis::ANALYSIS_STACK_SIZE`] cannot be had, as with strict
/// overcommit or little address space. In a debug build it still covers
/// the parser's limit of 5 000 levels of nesting (about 4 MiB) and `?:`
/// chains far longer than the 2 497 links GNU ld 2.42 takes (the analysis
/// needs about 800 bytes per link, so about 80 000 links fit).
const FALLBACK_STACK_SIZE: usize = 64 * 1024 * 1024;

/// Serves the client over stdin and stdout until it exits. Returns whether
/// the client asked the server to shut down before.
pub async fn run() -> bool {
    let shut_down = Arc::new(AtomicBool::new(false));
    let (publish_tx, publish_rx) = tokio_mpsc::unbounded_channel();
    let (publisher_done_tx, publisher_done_rx) = watch::channel(false);
    let mut publisher_client = None;
    let (service, socket) = LspService::new(|client| {
        publisher_client = Some(client.clone());
        Backend {
            client,
            worker: AnalysisWorker::spawn(publish_tx),
            publisher_done: publisher_done_rx,
            config: OnceLock::new(),
            shut_down: Arc::clone(&shut_down),
        }
    });
    let publisher = tokio::spawn(run_publisher(
        publisher_client.expect("LspService initializes backend"),
        publish_rx,
        publisher_done_tx,
    ));
    Server::new(tokio::io::stdin(), tokio::io::stdout(), socket)
        .serve(service)
        .await;
    // `service` (and `Backend`) has been dropped by `Server::serve`, which
    // closes the worker channel, joins the `"analysis"` thread, and drops
    // `publish_tx`, ending `publisher`.
    let _ = publisher.await;
    shut_down.load(Ordering::SeqCst)
}

pub struct Backend {
    client: Client,
    worker: AnalysisWorker,
    /// Signaled once the ordered diagnostic publisher task finishes draining.
    publisher_done: watch::Receiver<bool>,
    /// Set by `initialize`.
    config: OnceLock<Config>,
    shut_down: Arc<AtomicBool>,
}

/// A batch of diagnostics and panic logs produced by one state-mutating job on
/// the `"analysis"` worker thread, published strictly in FIFO order on the
/// Tokio runtime.
struct PublishBatch {
    method: &'static str,
    panic_error: Option<String>,
    cleared: Option<lsp::Uri>,
    extra_cleared: Option<lsp::Uri>,
    published: Vec<Published>,
    ack: oneshot::Sender<()>,
}

type Job = Box<dyn FnOnce(&mut State, &tokio_mpsc::UnboundedSender<PublishBatch>) + Send + 'static>;

/// Signals `true` on a [`watch::Sender`] when dropped, even while unwinding.
struct SignalDone(watch::Sender<bool>);

impl Drop for SignalDone {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

/// Dedicated OS worker thread named `"analysis"` that exclusively owns
/// [`State`], running CPU-heavy analysis and synchronous disk `INCLUDE` I/O
/// off the Tokio runtime on a large stack.
struct AnalysisWorker {
    tx: Mutex<Option<mpsc::Sender<Job>>>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
    done_rx: watch::Receiver<bool>,
}

impl AnalysisWorker {
    fn spawn(publish_tx: tokio_mpsc::UnboundedSender<PublishBatch>) -> AnalysisWorker {
        let spawn = |stack_size: Option<usize>| -> std::io::Result<AnalysisWorker> {
            let (tx, rx) = mpsc::channel::<Job>();
            let (done_tx, done_rx) = watch::channel(false);
            let mut builder = thread::Builder::new().name("analysis".to_string());
            if let Some(size) = stack_size {
                builder = builder.stack_size(size);
            }
            let worker_publish_tx = publish_tx.clone();
            let handle = builder.spawn(move || run_worker(rx, worker_publish_tx, done_tx))?;
            Ok(AnalysisWorker {
                tx: Mutex::new(Some(tx)),
                handle: Mutex::new(Some(handle)),
                done_rx,
            })
        };

        spawn(Some(analysis::ANALYSIS_STACK_SIZE))
            .or_else(|_| spawn(Some(FALLBACK_STACK_SIZE)))
            .unwrap_or_else(|error| {
                eprintln!(
                    "linkerscript-lsp: cannot start a larger-stack analysis thread ({error}); \
                     running on the default stack"
                );
                spawn(None).expect("cannot start analysis thread")
            })
    }

    fn send(&self, job: Job) {
        let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(job);
        }
    }

    /// Enqueues a read-only query. If its receiver is dropped (e.g. via
    /// `$/cancelRequest`) before the worker starts running the job, the job is
    /// skipped.
    fn query<T: Send + 'static>(
        &self,
        f: impl FnOnce(&State) -> T + Send + 'static,
    ) -> oneshot::Receiver<Result<T, String>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send(Box::new(move |state, _| {
            if reply_tx.is_closed() {
                return;
            }
            let result = catch(|| f(state));
            let _ = reply_tx.send(result);
        }));
        reply_rx
    }

    /// Enqueues a state mutation that always runs (never skipped on
    /// cancellation) so [`State`] stays consistent.
    fn mutate<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> oneshot::Receiver<Result<T, String>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send(Box::new(move |state, _| {
            let result = catch(|| f(state));
            let _ = reply_tx.send(result);
        }));
        reply_rx
    }

    /// Enqueues a state mutation that computes updated diagnostics and sends
    /// them to the ordered publisher channel before returning.
    fn update<R: Send + 'static>(
        &self,
        method: &'static str,
        encoding: PositionEncoding,
        cleared: Option<lsp::Uri>,
        f: impl FnOnce(&mut State) -> (Option<lsp::Uri>, R) + Send + 'static,
    ) -> (oneshot::Receiver<Option<R>>, oneshot::Receiver<()>) {
        let (res_tx, res_rx) = oneshot::channel();
        let (ack_tx, ack_rx) = oneshot::channel();
        self.send(Box::new(move |state, publish_tx| {
            let changed = catch(|| f(state));
            let files = state.analysis.take_changed();
            // The diagnostics and line indices of the other files stay as they
            // were; after a panic in `f`, none is known to.
            match &changed {
                Ok(_) => {
                    state.published.retain(|file, _| !files.contains(file));
                    state.invalidate_line_indices(Some(&files));
                }
                Err(_) => {
                    state.published.clear();
                    state.invalidate_line_indices(None);
                }
            }
            let published = state.diagnostics(encoding, changed.is_ok().then_some(&files));
            let (extra_cleared, value, panic_error) = match changed {
                Ok((extra, value)) => (extra, Some(value), None),
                Err(message) => (None, None, Some(message)),
            };
            let _ = publish_tx.send(PublishBatch {
                method,
                panic_error,
                cleared,
                extra_cleared,
                published,
                ack: ack_tx,
            });
            let _ = res_tx.send(value);
        }));
        (res_rx, ack_rx)
    }

    /// Closes the job channel so the worker thread drains remaining jobs and
    /// exits.
    fn close(&self) {
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// Closes the job channel and waits asynchronously until the worker thread
    /// has finished draining queued jobs, dropped [`State`], and dropped the
    /// publisher sender.
    async fn shutdown(&self) {
        self.close();
        let mut done = self.done_rx.clone();
        let _ = done.wait_for(|&exited| exited).await;
    }
}

impl Drop for AnalysisWorker {
    fn drop(&mut self) {
        self.close();
        if let Some(handle) = self
            .handle
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

fn run_worker(
    rx: mpsc::Receiver<Job>,
    publish_tx: tokio_mpsc::UnboundedSender<PublishBatch>,
    done_tx: watch::Sender<bool>,
) {
    let _done = SignalDone(done_tx);
    let mut state = State::default();
    while let Ok(job) = rx.recv() {
        // Belt-and-suspenders: never let a panic kill the analysis thread.
        let _ = catch(|| job(&mut state, &publish_tx));
    }
    // Drop `state` (whose syntax trees may be deeply nested) on this thread's
    // large stack, and drop `publish_tx` to close the publisher channel, before
    // `_done` signals completion.
    drop(state);
    drop(publish_tx);
}

async fn log_panic(client: &Client, method: &str, message: &str) {
    client
        .log_message(
            lsp::MessageType::ERROR,
            format!("internal error in `{method}`: {message}"),
        )
        .await;
}

fn internal_error(message: impl Display) -> jsonrpc::Error {
    jsonrpc::Error {
        code: ErrorCode::InternalError,
        message: format!("internal error: {message}").into(),
        data: None,
    }
}

async fn run_publisher(
    client: Client,
    mut rx: tokio_mpsc::UnboundedReceiver<PublishBatch>,
    done_tx: watch::Sender<bool>,
) {
    let _done = SignalDone(done_tx);
    while let Some(batch) = rx.recv().await {
        if let Some(message) = batch.panic_error {
            log_panic(&client, batch.method, &message).await;
        }
        if let Some(uri) = batch.cleared {
            client.publish_diagnostics(uri, Vec::new(), None).await;
        }
        if let Some(uri) = batch.extra_cleared {
            client.publish_diagnostics(uri, Vec::new(), None).await;
        }
        for published in batch.published {
            match published.diagnostics {
                Ok(diagnostics) => {
                    client
                        .publish_diagnostics(published.uri, diagnostics, Some(published.version))
                        .await;
                }
                Err(message) => {
                    let log = format!("diagnostics of `{}`: {message}", published.uri.as_str());
                    client
                        .publish_diagnostics(published.uri, Vec::new(), Some(published.version))
                        .await;
                    log_panic(&client, batch.method, &log).await;
                }
            }
        }
        let _ = batch.ack.send(());
    }
}

/// What the client supports, as it said at initialization.
#[derive(Copy, Clone, Debug, Default)]
struct Config {
    encoding: PositionEncoding,
    snippets: bool,
    prepare_rename: bool,
    /// Whether the client can watch files for the server.
    watch_files: bool,
    hierarchical_document_symbol_support: bool,
    signature_parameter_label_offset_support: bool,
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
        let hierarchical_document_symbol_support = text_document
            .and_then(|t| t.document_symbol.as_ref())
            .and_then(|d| d.hierarchical_document_symbol_support)
            .unwrap_or(false);
        let signature_parameter_label_offset_support = text_document
            .and_then(|t| t.signature_help.as_ref())
            .and_then(|s| s.signature_information.as_ref())
            .and_then(|i| i.parameter_information.as_ref())
            .and_then(|p| p.label_offset_support)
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
            hierarchical_document_symbol_support,
            signature_parameter_label_offset_support,
        }
    }
}

#[derive(Default)]
struct State {
    analysis: Analysis,
    /// The documents the client has open, keyed by canonical [`FileId`] so
    /// URIs normalizing to the same path cannot alias.
    docs: HashMap<FileId, Doc>,
    /// Reverse lookup from open document URI to its [`FileId`].
    uri_to_file: HashMap<lsp::Uri, FileId>,
    /// Cached line indices per file, invalidated whenever a file changes.
    line_indices: Mutex<HashMap<FileId, Arc<LineIndexData>>>,
    /// The diagnostics last published for open documents, as the analysis
    /// found them, until a change may have changed them (see
    /// [`Analysis::take_changed`]). Code actions, which editors ask for at
    /// each move of the cursor, take them from here.
    published: HashMap<FileId, Vec<analysis::Diagnostic>>,
    /// The current root directories of the workspace.
    workspace_roots: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
struct Doc {
    uri: lsp::Uri,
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
        self.uri_to_file
            .get(uri)
            .copied()
            .or_else(|| self.analysis.file_for_path(&uri_to_path(uri)))
    }

    fn is_open(&self, file: FileId) -> bool {
        self.docs.contains_key(&file)
    }

    /// The URI of `file`: that of the document the client opened, else
    /// that of its path.
    fn uri(&self, file: FileId) -> Option<lsp::Uri> {
        match self.docs.get(&file) {
            Some(doc) => Some(doc.uri.clone()),
            None => lsp::Uri::from_file_path(self.analysis.file_path(file)),
        }
    }

    /// The cached [`LineIndex`] of `file` for `encoding`, built on demand.
    fn line_index(&self, file: FileId, encoding: PositionEncoding) -> LineIndex<'_> {
        let text = self.analysis.file_text(file);
        let cached = {
            let cache = self.line_indices.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .get(&file)
                .filter(|data| data.encoding() == encoding && data.text_len() == text.len())
                .cloned()
        };
        let data = match cached {
            Some(data) => data,
            None => {
                let data = Arc::new(LineIndexData::new(text, encoding));
                let mut cache = self.line_indices.lock().unwrap_or_else(|e| e.into_inner());
                cache.insert(file, Arc::clone(&data));
                data
            }
        };
        LineIndex::from_data(text, data)
    }

    fn invalidate_line_indices(&mut self, files: Option<&HashSet<FileId>>) {
        let cache = self
            .line_indices
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        match files {
            Some(files) => cache.retain(|file, _| !files.contains(file)),
            None => cache.clear(),
        }
    }

    /// Opens or replaces a document, returning any previous alias URI that
    /// mapped to the same canonical [`FileId`] so its diagnostics can be
    /// cleared.
    fn open_doc(&mut self, uri: lsp::Uri, version: i32, text: String) -> Option<lsp::Uri> {
        let file = self.analysis.set_file(uri_to_path(&uri), text);
        self.line_indices
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
        let replaced = self
            .docs
            .insert(
                file,
                Doc {
                    uri: uri.clone(),
                    version,
                },
            )
            .filter(|prev| prev.uri != uri)
            .map(|prev| {
                self.uri_to_file.remove(&prev.uri);
                prev.uri
            });
        self.uri_to_file.insert(uri, file);
        replaced
    }

    /// Applies `changes` to the open document at `uri` if `version` is newer
    /// than its current version. Returns `true` if the update was rejected
    /// because the resulting document would exceed [`MAX_DOCUMENT_BYTES`].
    fn change_doc(
        &mut self,
        uri: &lsp::Uri,
        version: i32,
        changes: Vec<lsp::TextDocumentContentChangeEvent>,
        encoding: PositionEncoding,
    ) -> bool {
        let Some(file) = self.file(uri) else {
            return false;
        };
        let Some(doc) = self.docs.get(&file) else {
            return false;
        };
        // A change older than the text we have is out of date.
        if version <= doc.version {
            return false;
        }
        let path = self.analysis.file_path(file).to_path_buf();
        let last_full = changes.iter().rposition(|c| c.range.is_none());
        let new_text = match last_full {
            Some(idx) if idx + 1 == changes.len() => {
                let text = changes.into_iter().nth(idx).unwrap().text;
                if text.len() > MAX_DOCUMENT_BYTES {
                    return true;
                }
                text
            }
            Some(idx) => {
                let mut iter = changes.into_iter().skip(idx);
                let mut text = iter.next().unwrap().text;
                if text.len() > MAX_DOCUMENT_BYTES {
                    return true;
                }
                for change in iter {
                    let Some(range) = change.range else {
                        unreachable!("no full change after last_full");
                    };
                    let (start, end) = range_bytes(&LineIndex::new(&text, encoding), range);
                    if !apply_byte_edit(&mut text, start, end, &change.text) {
                        return true;
                    }
                }
                text
            }
            None => {
                let mut iter = changes.into_iter();
                let Some(first) = iter.next() else {
                    return false;
                };
                let Some(range) = first.range else {
                    unreachable!("last_full is None");
                };
                let (mut text, start, end) = {
                    let index = self.line_index(file, encoding);
                    let (start, end) = range_bytes(&index, range);
                    (index.text().to_string(), start, end)
                };
                if !apply_byte_edit(&mut text, start, end, &first.text) {
                    return true;
                }
                for change in iter {
                    let Some(range) = change.range else {
                        unreachable!("last_full is None");
                    };
                    let (start, end) = range_bytes(&LineIndex::new(&text, encoding), range);
                    if !apply_byte_edit(&mut text, start, end, &change.text) {
                        return true;
                    }
                }
                text
            }
        };
        if let Some(doc) = self.docs.get_mut(&file) {
            doc.version = version;
        }
        self.analysis.set_file(path, new_text);
        self.line_indices
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
        false
    }

    fn close_doc(&mut self, uri: &lsp::Uri) {
        if let Some(file) = self.uri_to_file.remove(uri) {
            self.docs.remove(&file);
            // Read from disk again if another file includes it.
            self.analysis.remove_file(file);
            self.line_indices
                .get_mut()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&file);
        }
    }

    fn set_workspace_roots(&mut self, roots: Vec<PathBuf>) {
        self.workspace_roots = roots.clone();
        self.analysis.set_workspace_roots(roots);
        // The roots may change what the analysis finds: nothing found
        // before is kept.
        self.published.clear();
    }

    fn update_workspace_folders(&mut self, event: lsp::WorkspaceFoldersChangeEvent) {
        let removed: HashSet<PathBuf> = event
            .removed
            .iter()
            .map(|folder| uri_to_path(&folder.uri))
            .collect();
        self.workspace_roots.retain(|root| !removed.contains(root));
        for folder in event.added {
            let root = uri_to_path(&folder.uri);
            if !self.workspace_roots.contains(&root) {
                self.workspace_roots.push(root);
            }
        }
        self.analysis
            .set_workspace_roots(self.workspace_roots.clone());
        self.published.clear();
    }

    /// The diagnostics of the open documents of `files`, or of every open
    /// document with `None`, with their versions.
    fn diagnostics(
        &mut self,
        encoding: PositionEncoding,
        files: Option<&HashSet<FileId>>,
    ) -> Vec<Published> {
        self.diagnostics_with(encoding, files, analysis::diagnostics)
    }

    /// The diagnostics of the open documents of `files` (all with `None`)
    /// as `compute` finds them, with their versions, kept in
    /// [`State::published`]. Each document's are computed apart, so that a
    /// panic for one of them is the error of that document only.
    fn diagnostics_with(
        &mut self,
        encoding: PositionEncoding,
        files: Option<&HashSet<FileId>>,
        compute: impl Fn(&Analysis, FileId) -> Vec<analysis::Diagnostic>,
    ) -> Vec<Published> {
        let targets: Vec<(FileId, lsp::Uri, i32)> = self
            .docs
            .iter()
            .filter(|(&file, _)| files.is_none_or(|files| files.contains(&file)))
            .map(|(&file, doc)| (file, doc.uri.clone(), doc.version))
            .collect();
        targets
            .into_iter()
            .map(|(file, uri, version)| {
                let result = catch(|| {
                    let index = self.line_index(file, encoding);
                    let found = compute(&self.analysis, file);
                    let converted = found
                        .iter()
                        .map(|d| convert::diagnostic(&index, d.clone()))
                        .collect();
                    (found, converted)
                });
                let diagnostics = match result {
                    Ok((found, converted)) => {
                        self.published.insert(file, found);
                        Ok(converted)
                    }
                    Err(message) => {
                        // Record empty diagnostics so subsequent cursor moves
                        // (`codeAction` -> `file_diagnostics`) do not
                        // re-trigger the panic until the next edit invalidates
                        // this file.
                        self.published.insert(file, Vec::new());
                        Err(message)
                    }
                };
                Published {
                    uri,
                    version,
                    diagnostics,
                }
            })
            .collect()
    }

    /// The diagnostics of `file`: those last published, if a change may
    /// not have changed them since, else computed now.
    fn file_diagnostics(&self, file: FileId) -> Cow<'_, [analysis::Diagnostic]> {
        match self.published.get(&file) {
            Some(found) => Cow::Borrowed(found),
            None => Cow::Owned(analysis::diagnostics(&self.analysis, file)),
        }
    }

    /// Reads again the files that changed on disk, unless the client has
    /// them open.
    fn reload(&mut self, changes: Vec<lsp::FileEvent>) {
        let paths: Vec<PathBuf> = changes
            .into_iter()
            .map(|change| uri_to_path(&change.uri))
            .filter(|path| {
                self.analysis
                    .file_for_path(path)
                    .is_none_or(|file| !self.is_open(file))
            })
            .collect();
        if !paths.is_empty() {
            self.analysis.reload_disk_files(&paths);
        }
    }
}

fn range_bytes(index: &LineIndex, range: lsp::Range) -> (usize, usize) {
    let start = usize::from(index.offset(range.start));
    let end = usize::from(index.offset(range.end)).max(start);
    (start, end)
}

fn apply_byte_edit(text: &mut String, start: usize, end: usize, replacement: &str) -> bool {
    let new_len = text
        .len()
        .saturating_sub(end - start)
        .checked_add(replacement.len());
    if new_len.is_none_or(|n| n > MAX_DOCUMENT_BYTES) {
        return false;
    }
    text.replace_range(start..end, replacement);
    true
}

/// The path of the file at `uri`. A URI of another scheme than `file` (or a
/// `file` URI that does not designate a local path, such as one with a remote
/// host on Unix) stands for itself as a non-absolute virtual path.
fn uri_to_path(uri: &lsp::Uri) -> PathBuf {
    file_uri_to_path(uri, cfg!(windows)).unwrap_or_else(|| PathBuf::from(uri.as_str()))
}

fn file_uri_to_path(uri: &lsp::Uri, windows: bool) -> Option<PathBuf> {
    if !uri.scheme().as_str().eq_ignore_ascii_case("file") {
        return None;
    }
    let decoded = uri.path().decode().to_string_lossy();
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let authority = uri.authority().map(|auth| auth.as_str()).unwrap_or("");
    let is_local = authority.is_empty() || authority.eq_ignore_ascii_case("localhost");
    if windows {
        if is_local {
            // `file:////server/share/...`: empty authority with a UNC path.
            if decoded.starts_with("//") && decoded.len() > 2 {
                return Some(PathBuf::from(decoded.replace('/', "\\")));
            }
            // `file:///C:/...` and `file://localhost/C:/...`.
            let rest = decoded.strip_prefix('/')?;
            let bytes = rest.as_bytes();
            if bytes.len() >= 2
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && (bytes.len() == 2 || bytes[2] == b'/')
            {
                return Some(PathBuf::from(rest.replace('/', "\\")));
            }
            return None;
        }
        // UNC `file://server/share/...` (without userinfo or port).
        let auth = uri.authority()?;
        let host = auth.host();
        if auth.userinfo().is_none()
            && auth.as_str() == host
            && !host.is_empty()
            && decoded.starts_with('/')
            && decoded.len() > 1
        {
            return Some(PathBuf::from(format!(
                "\\\\{host}{}",
                decoded.replace('/', "\\")
            )));
        }
        None
    } else {
        if !is_local || !decoded.starts_with('/') {
            return None;
        }
        Some(PathBuf::from(decoded.as_ref()))
    }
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
/// `range`. An action is skipped if any of its edits targets a file without a
/// URI or if it has no edits.
fn code_actions(q: &FileQuery, range: lsp::Range) -> Vec<lsp::CodeActionOrCommand> {
    let range = TextRange::new(
        q.offset(range.start),
        q.offset(range.end).max(q.offset(range.start)),
    );
    let diagnostics = q.state.file_diagnostics(q.file);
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
                let location = locator.location(range)?;
                changes
                    .entry(location.uri)
                    .or_default()
                    .push(lsp::TextEdit::new(location.range, edit.new_text.clone()));
            }
            (!changes.is_empty()).then(|| {
                lsp::CodeActionOrCommand::CodeAction(convert::code_action(
                    action, diagnostic, changes,
                ))
            })
        })
        .collect()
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
                Some((uri, state.line_index(range.file, encoding)))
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

    /// Answers the request `method` with `f`. A panic in `f` is logged and
    /// answered with an internal error.
    async fn query<T: Send + 'static>(
        &self,
        method: &str,
        f: impl FnOnce(&State, Config) -> T + Send + 'static,
    ) -> jsonrpc::Result<T> {
        let config = self.config();
        let rx = self.worker.query(move |state| f(state, config));
        match rx.await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(message)) => {
                log_panic(&self.client, method, &message).await;
                Err(internal_error(&message))
            }
            Err(_) => Err(internal_error("analysis worker stopped")),
        }
    }

    /// Answers the request `method` on the document `uri` with `f`; with
    /// `None` if the document is not loaded.
    async fn query_file<T: Send + 'static>(
        &self,
        method: &str,
        uri: lsp::Uri,
        f: impl FnOnce(&FileQuery) -> Option<T> + Send + 'static,
    ) -> jsonrpc::Result<Option<T>> {
        self.query(method, move |state, config| {
            let file = state.file(&uri)?;
            let an = &state.analysis;
            let index = state.line_index(file, config.encoding);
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
    /// includes), and clears those of the document `cleared` (and any alias
    /// URI returned by `f`). A panic in `f`, or in the diagnostics of one
    /// document, is logged; after a panic in `f` the diagnostics of every open
    /// document are published, and after one in the diagnostics of a document,
    /// its stale diagnostics are cleared and those of the others are published.
    async fn update<R: Send + 'static>(
        &self,
        method: &'static str,
        cleared: Option<lsp::Uri>,
        f: impl FnOnce(&mut State) -> (Option<lsp::Uri>, R) + Send + 'static,
    ) -> Option<R> {
        let encoding = self.config().encoding;
        let (res_rx, ack_rx) = self.worker.update(method, encoding, cleared, f);
        let value = res_rx.await.ok().flatten();
        let _ = ack_rx.await;
        value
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
        workspace: Some(lsp::WorkspaceServerCapabilities {
            workspace_folders: Some(lsp::WorkspaceFoldersServerCapabilities {
                supported: Some(true),
                change_notifications: Some(lsp::OneOf::Left(true)),
            }),
            file_operations: None,
        }),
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
        match self
            .worker
            .mutate(move |state| state.set_workspace_roots(roots))
            .await
        {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                log_panic(&self.client, "initialize", &message).await;
                return Err(internal_error(&message));
            }
            Err(_) => {
                return Err(internal_error("analysis worker stopped"));
            }
        }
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
        self.worker.shutdown().await;
        let mut publisher_done = self.publisher_done.clone();
        let _ = publisher_done.wait_for(|&done| done).await;
        Ok(())
    }

    async fn did_open(&self, params: lsp::DidOpenTextDocumentParams) {
        let doc = params.text_document;
        if doc.text.len() > MAX_DOCUMENT_BYTES {
            self.client
                .log_message(
                    lsp::MessageType::WARNING,
                    format!(
                        "ignoring `{}`: document size ({} bytes) exceeds limit ({MAX_DOCUMENT_BYTES} bytes)",
                        doc.uri.as_str(),
                        doc.text.len(),
                    ),
                )
                .await;
            return;
        }
        self.update("textDocument/didOpen", None, move |state| {
            (state.open_doc(doc.uri, doc.version, doc.text), ())
        })
        .await;
    }

    async fn did_change(&self, params: lsp::DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        let changes = params.content_changes;
        if changes.is_empty() {
            return;
        }
        let encoding = self.config().encoding;
        let log_uri = uri.clone();
        let oversized = self
            .update("textDocument/didChange", None, move |state| {
                let oversized = state.change_doc(&uri, version, changes, encoding);
                (None, oversized)
            })
            .await
            .unwrap_or(false);
        if oversized {
            self.client
                .log_message(
                    lsp::MessageType::WARNING,
                    format!(
                        "ignoring change to `{}`: resulting document size exceeds limit ({MAX_DOCUMENT_BYTES} bytes)",
                        log_uri.as_str(),
                    ),
                )
                .await;
        }
    }

    async fn did_save(&self, _: lsp::DidSaveTextDocumentParams) {
        self.update("textDocument/didSave", None, |state| {
            state.analysis.reload_disk_files(&[]);
            (None, ())
        })
        .await;
    }

    async fn did_close(&self, params: lsp::DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.update("textDocument/didClose", Some(uri.clone()), move |state| {
            state.close_doc(&uri);
            (None, ())
        })
        .await;
    }

    async fn did_change_watched_files(&self, params: lsp::DidChangeWatchedFilesParams) {
        self.update("workspace/didChangeWatchedFiles", None, move |state| {
            state.reload(params.changes);
            (None, ())
        })
        .await;
    }

    async fn did_change_workspace_folders(&self, params: lsp::DidChangeWorkspaceFoldersParams) {
        self.update("workspace/didChangeWorkspaceFolders", None, move |state| {
            state.update_workspace_folders(params.event);
            (None, ())
        })
        .await;
    }

    async fn completion(
        &self,
        params: lsp::CompletionParams,
    ) -> jsonrpc::Result<Option<lsp::CompletionResponse>> {
        let at = params.text_document_position;
        let position = at.position;
        self.query_file("textDocument/completion", at.text_document.uri, move |q| {
            let offset = q.offset(position);
            // Every item replaces the name being typed.
            let word = q
                .index
                .range(analysis::completion_word(q.an, q.file, offset));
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
        let position = at.position;
        self.query_file("textDocument/hover", at.text_document.uri, move |q| {
            let hover = analysis::hover(q.an, q.file, q.offset(position))?;
            Some(convert::hover(&q.index, hover))
        })
        .await
    }

    async fn signature_help(
        &self,
        params: lsp::SignatureHelpParams,
    ) -> jsonrpc::Result<Option<lsp::SignatureHelp>> {
        let at = params.text_document_position_params;
        let position = at.position;
        self.query_file(
            "textDocument/signatureHelp",
            at.text_document.uri,
            move |q| {
                analysis::signature_help(q.an, q.file, q.offset(position)).map(|help| {
                    convert::signature_help(help, q.config.signature_parameter_label_offset_support)
                })
            },
        )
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
        let range = params.range;
        self.query_file(
            "textDocument/codeAction",
            params.text_document.uri,
            move |q| {
                Some(if wanted {
                    code_actions(q, range)
                } else {
                    Vec::new()
                })
            },
        )
        .await
    }

    async fn goto_definition(
        &self,
        params: lsp::GotoDefinitionParams,
    ) -> jsonrpc::Result<Option<lsp::GotoDefinitionResponse>> {
        let at = params.text_document_position_params;
        let position = at.position;
        self.query_file("textDocument/definition", at.text_document.uri, move |q| {
            let targets = analysis::goto_definition(q.an, q.file, q.offset(position));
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
        let position = at.position;
        let include_declaration = params.context.include_declaration;
        self.query_file("textDocument/references", at.text_document.uri, move |q| {
            let offset = q.offset(position);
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
        let position = at.position;
        self.query_file(
            "textDocument/documentHighlight",
            at.text_document.uri,
            move |q| {
                let found = analysis::document_highlights(q.an, q.file, q.offset(position));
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
        self.query_file("textDocument/documentLink", params.text_document.uri, |q| {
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
        })
        .await
    }

    async fn prepare_rename(
        &self,
        params: lsp::TextDocumentPositionParams,
    ) -> jsonrpc::Result<Option<lsp::PrepareRenameResponse>> {
        let position = params.position;
        self.query_file(
            "textDocument/prepareRename",
            params.text_document.uri,
            move |q| {
                let range = analysis::prepare_rename(q.an, q.file, q.offset(position))?;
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
        let position = at.position;
        let new_name = params.new_name;
        let edit = self
            .query_file("textDocument/rename", at.text_document.uri, move |q| {
                let offset = q.offset(position);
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
        let uri = params.text_document.uri;
        let fallback_uri = uri.clone();
        self.query_file("textDocument/documentSymbol", uri, move |q| {
            let symbols = analysis::document_symbols(q.an, q.file);
            if q.config.hierarchical_document_symbol_support {
                let nested = symbols
                    .into_iter()
                    .map(|s| convert::document_symbol(&q.index, s))
                    .collect();
                Some(lsp::DocumentSymbolResponse::Nested(nested))
            } else {
                let sym_uri = q.state.uri(q.file).unwrap_or(fallback_uri);
                Some(lsp::DocumentSymbolResponse::Flat(
                    convert::document_symbols_flat(&q.index, &sym_uri, symbols),
                ))
            }
        })
        .await
    }

    async fn symbol(
        &self,
        params: lsp::WorkspaceSymbolParams,
    ) -> jsonrpc::Result<Option<lsp::WorkspaceSymbolResponse>> {
        let query = params.query;
        self.query("workspace/symbol", move |state, config| {
            let mut locator = Locator::new(state, config.encoding);
            let symbols = analysis::workspace_symbols(&state.analysis, &query)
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
        self.query_file("textDocument/foldingRange", params.text_document.uri, |q| {
            let ranges = analysis::folding_ranges(q.an, q.file);
            Some(convert::folding_ranges(&q.index, ranges))
        })
        .await
    }

    async fn semantic_tokens_full(
        &self,
        params: lsp::SemanticTokensParams,
    ) -> jsonrpc::Result<Option<lsp::SemanticTokensResult>> {
        self.query_file(
            "textDocument/semanticTokens/full",
            params.text_document.uri,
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
        self.query_file("textDocument/formatting", params.text_document.uri, |q| {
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
        let range = params.range;
        self.query_file(
            "textDocument/inlayHint",
            params.text_document.uri,
            move |q| {
                let start = q.offset(range.start);
                let end = q.offset(range.end);
                let hints = analysis::inlay_hints(q.an, q.file)
                    .into_iter()
                    .filter(|hint| start <= hint.offset && hint.offset <= end)
                    .map(|hint| convert::inlay_hint(&q.index, hint))
                    .collect();
                Some(hints)
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn a_panic_in_the_diagnostics_of_one_document_spares_the_others() {
        let mut state = State::default();
        for name in ["a.ld", "b.ld"] {
            let uri: lsp::Uri = format!("file:///project/{name}").parse().unwrap();
            let text = "SECTIONS { .text : { } > FLSH }\n".to_string();
            state.open_doc(uri, 3, text);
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
        // The panicking file records empty diagnostics so cursor moves
        // (`file_diagnostics`) do not re-trigger the panic until the next edit.
        assert_eq!(state.published.get(&broken).map(Vec::len), Some(0));
        assert!(state.file_diagnostics(broken).is_empty());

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
        assert!(!uri_to_path(&untitled).is_absolute());
    }

    #[test]
    fn file_uri_to_path_handles_local_remote_and_windows_uris() {
        let parse = |s: &str| s.parse::<lsp::Uri>().unwrap();
        // Unix: empty authority and localhost (any case) map to local paths.
        assert_eq!(
            file_uri_to_path(&parse("file:///etc/passwd"), false),
            Some(PathBuf::from("/etc/passwd"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file://localhost/etc/passwd"), false),
            Some(PathBuf::from("/etc/passwd"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file://LOCALHOST/project/a%20b.ld"), false),
            Some(PathBuf::from("/project/a b.ld"))
        );
        // Unix: remote authorities and userinfo/ports are rejected (never mapped to /etc/passwd).
        assert_eq!(
            file_uri_to_path(&parse("file://remotehost/etc/passwd"), false),
            None
        );
        assert_eq!(
            file_uri_to_path(&parse("file://user@localhost/etc/passwd"), false),
            None
        );
        assert_eq!(
            file_uri_to_path(&parse("file://localhost:8080/etc/passwd"), false),
            None
        );

        // Windows: drive letters with empty or localhost authority, and UNC paths.
        assert_eq!(
            file_uri_to_path(&parse("file:///C:/proj/main.ld"), true),
            Some(PathBuf::from(r"C:\proj\main.ld"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file:///c%3A/proj/a%20b.ld"), true),
            Some(PathBuf::from(r"c:\proj\a b.ld"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file://localhost/C:/proj/main.ld"), true),
            Some(PathBuf::from(r"C:\proj\main.ld"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file://LOCALHOST/D:/a/b.ld"), true),
            Some(PathBuf::from(r"D:\a\b.ld"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file://server/share/dir/a%20b.ld"), true),
            Some(PathBuf::from(r"\\server\share\dir\a b.ld"))
        );
        assert_eq!(
            file_uri_to_path(&parse("file:////server/share/a.ld"), true),
            Some(PathBuf::from(r"\\server\share\a.ld"))
        );
    }

    #[test]
    fn alias_uris_do_not_duplicate_open_documents() {
        let mut state = State::default();
        let alias: lsp::Uri = "file:///project/./a.ld".parse().unwrap();
        let canonical: lsp::Uri = "file:///project/a.ld".parse().unwrap();
        assert_eq!(
            state.open_doc(alias.clone(), 1, "x = 1;\n".to_string()),
            None
        );
        let file = state.file(&alias).unwrap();
        assert_eq!(state.file(&canonical), Some(file));
        assert_eq!(state.uri(file), Some(alias.clone()));

        // Opening the canonical URI replaces the alias and returns it to clear.
        let replaced = state.open_doc(canonical.clone(), 1, "x = 2;\n".to_string());
        assert_eq!(replaced, Some(alias.clone()));
        assert_eq!(state.docs.len(), 1);
        assert_eq!(state.uri(file), Some(canonical.clone()));

        // Closing the stale alias does not close the canonical document.
        state.close_doc(&alias);
        assert!(state.is_open(file));
        state.close_doc(&canonical);
        assert!(!state.is_open(file));
    }

    #[test]
    fn did_change_applies_incremental_range_edits_defensively() {
        let mut state = State::default();
        let uri: lsp::Uri = "file:///project/main.ld".parse().unwrap();
        state.open_doc(uri.clone(), 1, "x = 1;\ny = 2;\n".to_string());
        let file = state.file(&uri).unwrap();
        // Prime the cached line index before editing.
        assert_eq!(
            state
                .line_index(file, PositionEncoding::Utf16)
                .position(TextSize::from(7)),
            lsp::Position::new(1, 0)
        );
        let changes = vec![
            lsp::TextDocumentContentChangeEvent {
                range: Some(lsp::Range::new(
                    lsp::Position::new(0, 4),
                    lsp::Position::new(0, 5),
                )),
                range_length: None,
                text: "42".to_string(),
            },
            lsp::TextDocumentContentChangeEvent {
                range: Some(lsp::Range::new(
                    lsp::Position::new(1, 4),
                    lsp::Position::new(1, 5),
                )),
                range_length: None,
                text: "99".to_string(),
            },
        ];
        assert!(!state.change_doc(&uri, 2, changes, PositionEncoding::Utf16));
        assert_eq!(state.analysis.file_text(file), "x = 42;\ny = 99;\n");
    }

    #[test]
    fn line_index_cache_is_reused_and_invalidated() {
        let mut state = State::default();
        let uri: lsp::Uri = "file:///project/main.ld".parse().unwrap();
        state.open_doc(uri.clone(), 1, "a = 1;\nb = 2;\n".to_string());
        let file = state.file(&uri).unwrap();
        assert_eq!(
            state
                .line_index(file, PositionEncoding::Utf16)
                .position(TextSize::from(7)),
            lsp::Position::new(1, 0)
        );
        assert!(state.line_indices.lock().unwrap().contains_key(&file));
        let files: HashSet<FileId> = [file].into_iter().collect();
        state.invalidate_line_indices(Some(&files));
        assert!(!state.line_indices.lock().unwrap().contains_key(&file));
    }

    #[test]
    fn worker_skips_canceled_queries_runs_updates_in_order_and_recovers_from_panics() {
        let (publish_tx, mut publish_rx) = tokio_mpsc::unbounded_channel();
        let worker = AnalysisWorker::spawn(publish_tx);

        // Block the worker on an initial job so we can deterministically queue
        // a canceled read query and state-mutating updates behind it.
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let blocker = worker.mutate(move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        started_rx.recv().unwrap();

        // Queue a read query and immediately cancel it by dropping its receiver.
        let canceled_ran = Arc::new(AtomicBool::new(false));
        let canceled_flag = Arc::clone(&canceled_ran);
        let canceled_rx = worker.query(move |_| {
            canceled_flag.store(true, Ordering::SeqCst);
            123
        });
        drop(canceled_rx);

        // Queue two state-mutating updates; drop the first update's receivers
        // to verify mutations still execute even if nobody awaits them.
        let uri: lsp::Uri = "file:///project/main.ld".parse().unwrap();
        let uri_open = uri.clone();
        let (open_res, open_ack) = worker.update(
            "textDocument/didOpen",
            PositionEncoding::Utf16,
            None,
            move |state| (state.open_doc(uri_open, 1, "x = 1;\n".to_string()), ()),
        );
        drop(open_res);
        drop(open_ack);

        let uri_change = uri.clone();
        let (change_res, _change_ack) = worker.update(
            "textDocument/didChange",
            PositionEncoding::Utf16,
            None,
            move |state| {
                let change = lsp::TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: "y = 2;\n".to_string(),
                };
                let oversized =
                    state.change_doc(&uri_change, 2, vec![change], PositionEncoding::Utf16);
                (None, oversized)
            },
        );

        // Queue an uncanceled read query behind the updates to observe the final state.
        let uri_read = uri.clone();
        let read_rx = worker.query(move |state| {
            let file = state.file(&uri_read)?;
            Some(state.analysis.file_text(file).to_string())
        });

        // Release the worker and check results.
        release_tx.send(()).unwrap();
        assert_eq!(blocker.blocking_recv().unwrap(), Ok(()));
        assert_eq!(change_res.blocking_recv().unwrap(), Some(false));
        assert_eq!(
            read_rx.blocking_recv().unwrap(),
            Ok(Some("y = 2;\n".to_string()))
        );
        assert!(
            !canceled_ran.load(Ordering::SeqCst),
            "canceled read query should have been skipped"
        );

        // Both updates emitted ordered publish batches (didOpen then didChange).
        let first_batch = publish_rx.try_recv().expect("didOpen publish batch");
        let second_batch = publish_rx.try_recv().expect("didChange publish batch");
        assert_eq!(first_batch.method, "textDocument/didOpen");
        assert_eq!(first_batch.published.len(), 1);
        assert_eq!(first_batch.published[0].version, 1);
        assert_eq!(second_batch.method, "textDocument/didChange");
        assert_eq!(second_batch.published.len(), 1);
        assert_eq!(second_batch.published[0].version, 2);

        // A panic in a read query is caught and does not kill the worker.
        let panic_query: oneshot::Receiver<Result<(), String>> =
            worker.query(|_| panic!("query exploded"));
        assert_eq!(
            panic_query.blocking_recv().unwrap(),
            Err("query exploded".to_string())
        );

        // A panic in a state update is caught, reported in its publish batch,
        // and leaves the worker alive for subsequent requests.
        let (panic_res, _panic_ack): (oneshot::Receiver<Option<()>>, _) = worker.update(
            "textDocument/didChange",
            PositionEncoding::Utf16,
            None,
            |_| panic!("update exploded"),
        );
        assert_eq!(panic_res.blocking_recv().unwrap(), None);
        let panic_batch = publish_rx.try_recv().expect("panic publish batch");
        assert_eq!(panic_batch.panic_error.as_deref(), Some("update exploded"));
        assert_eq!(panic_batch.published.len(), 1);

        // The worker still serves queries after both panics.
        let after_rx = worker.query(move |state| {
            let file = state.file(&uri)?;
            Some(state.analysis.file_text(file).to_string())
        });
        assert_eq!(
            after_rx.blocking_recv().unwrap(),
            Ok(Some("y = 2;\n".to_string()))
        );

        // Async shutdown drains and closes the worker thread and `publish_rx`.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(worker.shutdown());
        assert!(matches!(
            publish_rx.try_recv(),
            Err(tokio_mpsc::error::TryRecvError::Disconnected)
        ));
    }
}
