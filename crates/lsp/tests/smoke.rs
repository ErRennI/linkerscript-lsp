//! End-to-end tests: the `linkerscript-lsp` binary driven over stdio with
//! JSON-RPC messages framed by `Content-Length` headers.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_linkerscript-lsp");

/// How long to wait for any message of the server.
const TIMEOUT: Duration = Duration::from_secs(20);

const URI: &str = "file:///project/main.ld";

/// A client talking to a running server.
struct Client {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    /// Notifications received while waiting for something else.
    pending: VecDeque<Value>,
    /// The requests the server sent; each was answered with `null`.
    server_requests: Vec<Value>,
    next_id: i64,
}

impl Client {
    /// A server started with the arguments `args`.
    fn spawn(args: &[&str]) -> Client {
        let mut command = Command::new(BIN);
        command.args(args);
        Client::spawn_command(command)
    }

    /// A server whose main thread has a 1 MiB stack, as on Windows: on
    /// Unix, a shell lowers the stack limit before it runs the server.
    /// `None`, after saying why, if no shell can be run; where the shell
    /// cannot lower the limit, a server started as usual, after a note.
    fn spawn_with_small_main_stack() -> Option<Client> {
        const LIMIT: &str = "ulimit -s 1024";
        if !cfg!(unix) {
            return Some(Client::spawn(&[]));
        }
        match Command::new("sh").args(["-c", LIMIT]).output() {
            Err(error) => {
                eprintln!("skipped: `sh` cannot be run to lower the stack limit: {error}");
                return None;
            }
            Ok(output) if !output.status.success() => {
                eprintln!(
                    "note: `{LIMIT}` failed ({}); the server runs with the main stack it gets",
                    String::from_utf8_lossy(&output.stderr).trim()
                );
                return Some(Client::spawn(&[]));
            }
            Ok(_) => {}
        }
        let mut command = Command::new("sh");
        command.args(["-c", &format!("{LIMIT} && exec \"$0\""), BIN]);
        Some(Client::spawn_command(command))
    }

    /// A server started with `command`.
    fn spawn_command(mut command: Command) -> Client {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the server starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, messages) = mpsc::channel();
        thread::spawn(move || read_messages(stdout, tx));
        Client {
            child,
            stdin,
            messages,
            pending: VecDeque::new(),
            server_requests: Vec::new(),
            next_id: 1,
        }
    }

    /// A server initialized with the client `capabilities`, and the result
    /// of `initialize`.
    fn start(capabilities: Value) -> (Client, Value) {
        Client::initialize(Client::spawn(&[]), capabilities)
    }

    /// `client` initialized with the client `capabilities`, and the result
    /// of `initialize`.
    fn initialize(client: Client, capabilities: Value) -> (Client, Value) {
        Client::initialize_with(
            client,
            json!({ "processId": null, "rootUri": null, "capabilities": capabilities }),
        )
    }

    /// `client` initialized with the parameters `params`, and the result of
    /// `initialize`.
    fn initialize_with(mut client: Client, params: Value) -> (Client, Value) {
        let result = client.request("initialize", params);
        client.notify("initialized", json!({}));
        (client, result)
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// The response to the request `method`.
    fn response(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.receive();
            if message.get("method").is_none() && message["id"] == id {
                return message;
            }
            self.pending.push_back(message);
        }
    }

    /// The result of the request `method`, which must succeed.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let response = self.response(method, params);
        assert!(
            response.get("error").is_none(),
            "`{method}` failed: {response}"
        );
        response["result"].clone()
    }

    /// The next message of the server. Requests to the client are recorded
    /// and answered with `null`.
    fn next_message(&mut self) -> Value {
        let message = match self.messages.recv_timeout(TIMEOUT) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => panic!("no message from the server in time"),
            Err(RecvTimeoutError::Disconnected) => panic!("the server closed its output"),
        };
        if is_request(&message) {
            let id = message["id"].clone();
            self.server_requests.push(message.clone());
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": null }));
        }
        message
    }

    /// The next message of the server that is no request to the client.
    fn receive(&mut self) -> Value {
        loop {
            let message = self.next_message();
            if !is_request(&message) {
                return message;
            }
        }
    }

    /// The parameters of the first notification `method` for which `matches`
    /// holds, among those received so far and then the next ones.
    fn notification(&mut self, method: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let is_it = |m: &Value| m["method"] == method && matches(&m["params"]);
        if let Some(i) = self.pending.iter().position(is_it) {
            return self.pending.remove(i).unwrap()["params"].clone();
        }
        loop {
            let message = self.receive();
            if is_it(&message) {
                return message["params"].clone();
            }
            self.pending.push_back(message);
        }
    }

    /// The first request `method` the server sent.
    fn server_request(&mut self, method: &str) -> Value {
        loop {
            if let Some(request) = self.server_requests.iter().find(|r| r["method"] == method) {
                return request.clone();
            }
            let message = self.next_message();
            if !is_request(&message) {
                self.pending.push_back(message);
            }
        }
    }

    /// The errors the server logged, among the notifications received so
    /// far.
    fn logged_errors(&self) -> Vec<Value> {
        self.pending
            .iter()
            .filter(|m| m["method"] == "window/logMessage" && m["params"]["type"] == 1)
            .cloned()
            .collect()
    }

    /// The diagnostics of the next `publishDiagnostics` for `uri`.
    fn diagnostics(&mut self, uri: &str) -> Vec<Value> {
        let params = self.notification("textDocument/publishDiagnostics", |p| p["uri"] == uri);
        params["diagnostics"].as_array().unwrap().clone()
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": { "uri": uri, "languageId": "linkerscript", "version": 1, "text": text }
            }),
        );
    }

    fn change(&mut self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }),
        );
    }

    /// Waits for the server to exit, without closing its input.
    fn wait_for_exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the server did not exit");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether `message` is a request (with an id), not a response or a
/// notification.
fn is_request(message: &Value) -> bool {
    message.get("method").is_some() && message.get("id").is_some()
}

fn read_messages(stdout: ChildStdout, tx: Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    while let Some(message) = read_message(&mut reader) {
        if tx.send(message).is_err() {
            break;
        }
    }
}

/// The next message, `None` at the end of the output.
fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).expect("a message is JSON"))
}

fn position(line: u32, character: u32) -> Value {
    json!({ "line": line, "character": character })
}

fn at(uri: &str, line: u32, character: u32) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": position(line, character) })
}

fn labels(completion: &Value) -> Vec<String> {
    let items = completion
        .get("items")
        .unwrap_or(completion)
        .as_array()
        .expect("completion items");
    items
        .iter()
        .map(|i| i["label"].as_str().unwrap().to_string())
        .collect()
}

/// A fresh directory for the files of `test`.
fn test_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn file_uri(path: &Path) -> String {
    tower_lsp_server::ls_types::Uri::from_file_path(path)
        .expect("absolute file path")
        .as_str()
        .to_string()
}

const UNDEFINED_REGION: &str = "\
MEMORY
{
    FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
    RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K
}
SECTIONS
{
    .text : { *(.text) } >FLSH
}
";

#[test]
fn version_flag() {
    for flag in ["--version", "-V"] {
        let output = Command::new(BIN).arg(flag).output().unwrap();
        assert!(output.status.success(), "{flag}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("linkerscript-lsp {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
    }
    for flag in ["--help", "-h"] {
        let help = Command::new(BIN).arg(flag).output().unwrap();
        assert!(help.status.success(), "{flag}");
        assert!(
            String::from_utf8(help.stdout)
                .unwrap()
                .contains("--version"),
            "{flag}"
        );
    }
    let unknown = Command::new(BIN).arg("--bogus").output().unwrap();
    assert_eq!(unknown.status.code(), Some(2));
}

#[test]
fn stdio_flag_is_accepted() {
    // Many clients append `--stdio`; it is what the server does anyway.
    let mut client = Client::spawn(&["--stdio"]);
    let result = client.request(
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    );
    assert_eq!(result["serverInfo"]["name"], "linkerscript-lsp");
    client.notify("initialized", json!({}));
    let response = client.response("shutdown", Value::Null);
    assert_eq!(response["result"], Value::Null);
    assert!(response.get("error").is_none(), "{response}");
    client.notify("exit", Value::Null);
    assert_eq!(client.wait_for_exit().code(), Some(0));
}

#[test]
fn initialize_and_diagnostics() {
    let (mut client, result) = Client::start(json!({}));
    let capabilities = &result["capabilities"];
    assert_eq!(capabilities["hoverProvider"], true);
    assert_eq!(capabilities["positionEncoding"], "utf-16");
    // Full text synchronization.
    assert_eq!(capabilities["textDocumentSync"]["change"], 1);
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"],
        json!([">", "(", ":", "."])
    );
    assert_eq!(
        capabilities["signatureHelpProvider"]["triggerCharacters"],
        json!(["(", ","])
    );
    for provider in [
        "definitionProvider",
        "referencesProvider",
        "renameProvider",
        "documentSymbolProvider",
        "workspaceSymbolProvider",
        "foldingRangeProvider",
        "documentFormattingProvider",
        "inlayHintProvider",
    ] {
        assert!(
            capabilities[provider] == true || capabilities[provider].is_object(),
            "{provider}: {capabilities}"
        );
    }
    assert_eq!(
        capabilities["semanticTokensProvider"]["full"], true,
        "{capabilities}"
    );
    assert_eq!(result["serverInfo"]["name"], "linkerscript-lsp");

    client.open(URI, UNDEFINED_REGION);
    let diagnostics = client.diagnostics(URI);
    let undefined = diagnostics
        .iter()
        .find(|d| d["code"] == "undefined-region")
        .unwrap_or_else(|| panic!("no undefined-region in {diagnostics:?}"));
    assert_eq!(undefined["source"], "linkerscript");
    // A warning (ruling R18): GNU ld warns and links.
    assert_eq!(undefined["severity"], 2);
    assert_eq!(
        undefined["range"],
        json!({ "start": position(7, 26), "end": position(7, 30) })
    );
}

#[test]
fn closing_a_document_clears_its_diagnostics() {
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, UNDEFINED_REGION);
    assert!(!client.diagnostics(URI).is_empty());
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": URI } }),
    );
    assert_eq!(client.diagnostics(URI), Vec::<Value>::new());
}

#[test]
fn diagnostics_follow_changes() {
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, UNDEFINED_REGION);
    assert!(client
        .diagnostics(URI)
        .iter()
        .any(|d| d["code"] == "undefined-region"));
    client.change(URI, 2, &UNDEFINED_REGION.replace("FLSH", "FLASH"));
    let params = client.notification("textDocument/publishDiagnostics", |p| p["uri"] == URI);
    assert_eq!(params["version"], 2);
    assert_eq!(params["diagnostics"], json!([]));
}

#[test]
fn a_change_publishes_only_the_diagnostics_it_can_change() {
    let other = "file:///project/other.ld";
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, UNDEFINED_REGION);
    client.diagnostics(URI);
    client.open(other, UNDEFINED_REGION);
    client.diagnostics(other);
    client.pending.clear();
    // The two documents do not include each other: a change of one
    // publishes the diagnostics of that one only.
    client.change(URI, 2, &UNDEFINED_REGION.replace("FLSH", "FLASH"));
    client.change(other, 2, UNDEFINED_REGION);
    client.notification("textDocument/publishDiagnostics", |p| {
        p["uri"] == other && p["version"] == 2
    });
    let published: Vec<(String, i64)> = client
        .pending
        .iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics")
        .map(|m| {
            let p = &m["params"];
            (
                p["uri"].as_str().unwrap().to_string(),
                p["version"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(published, [(URI.to_string(), 2)]);
}

#[test]
fn out_of_date_changes_are_ignored() {
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, "a = 1;\n");
    client.change(URI, 3, "b = 1;\n");
    // Older than version 3, and the same version again.
    client.change(URI, 2, "c = 1;\n");
    client.change(URI, 3, "d = 1;\n");
    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    let names: Vec<&str> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["b"]);
    let versions: Vec<i64> = client
        .pending
        .iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics")
        .map(|m| m["params"]["version"].as_i64().unwrap())
        .collect();
    assert!(versions.iter().all(|&v| v == 1 || v == 3), "{versions:?}");
}

#[test]
fn changes_to_an_open_included_file_update_its_includers() {
    let memory_uri = "file:///project/memory.ld";
    let (mut client, _) = Client::start(json!({}));
    client.open(
        memory_uri,
        "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n",
    );
    client.open(
        URI,
        "INCLUDE memory.ld\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    assert_eq!(client.diagnostics(URI), Vec::<Value>::new());
    client.change(
        memory_uri,
        2,
        "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n",
    );
    let diagnostics = client.diagnostics(URI);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "undefined-region");
}

#[test]
fn code_actions_follow_changes_to_an_included_file() {
    let memory_uri = "file:///project/memory.ld";
    let (mut client, _) = Client::start(json!({}));
    client.open(
        memory_uri,
        "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n",
    );
    client.open(
        URI,
        "INCLUDE memory.ld\nSECTIONS { .text : { *(.text) } > RAN }\n",
    );
    assert_eq!(client.diagnostics(URI).len(), 1);
    // The titles of the actions at `RAN`.
    let actions = |client: &mut Client| -> Vec<Value> {
        let cursor = json!({ "start": position(1, 35), "end": position(1, 35) });
        let found = client.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": URI },
                "range": cursor,
                "context": { "diagnostics": [] }
            }),
        );
        let found = found.as_array().unwrap();
        found.iter().map(|action| action["title"].clone()).collect()
    };
    assert_eq!(
        actions(&mut client),
        [json!("Change to `RAM`"), json!("Add `RAN` to MEMORY")]
    );
    // Defined in the included file, `RAN` needs no fix.
    client.change(
        memory_uri,
        2,
        "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K\n RAN : ORIGIN = 1K, LENGTH = 1K }\n",
    );
    assert_eq!(client.diagnostics(URI), Vec::<Value>::new());
    assert_eq!(actions(&mut client), Vec::<Value>::new());
    client.change(
        memory_uri,
        3,
        "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n",
    );
    assert_eq!(client.diagnostics(URI).len(), 1);
    assert_eq!(
        actions(&mut client),
        [json!("Change to `RAM`"), json!("Add `RAN` to MEMORY")]
    );
}

#[test]
fn code_actions_of_a_closed_included_file_follow_its_includer() {
    let dir = test_dir("code_actions_of_a_closed_included_file_follow_its_includer");
    let (main, memory) = (dir.join("main.ld"), dir.join("memory.ld"));
    let memory_text = "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\nREGION_ALIAS(\"X\", RAN)\n";
    fs::write(&main, "INCLUDE memory.ld\n").unwrap();
    fs::write(&memory, memory_text).unwrap();
    let (main_uri, memory_uri) = (file_uri(&main), file_uri(&memory));
    let (mut client, _) = Client::start(json!({}));
    client.open(&main_uri, "INCLUDE memory.ld\n");
    client.open(&memory_uri, memory_text);
    assert_eq!(client.diagnostics(&memory_uri).len(), 1);
    // The titles of the actions at `RAN`.
    let actions = |client: &mut Client| -> Vec<Value> {
        let cursor = json!({ "start": position(1, 19), "end": position(1, 19) });
        let found = client.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": memory_uri },
                "range": cursor,
                "context": { "diagnostics": [] }
            }),
        );
        let found = found.as_array().unwrap();
        found.iter().map(|action| action["title"].clone()).collect()
    };
    assert_eq!(
        actions(&mut client),
        [json!("Change to `RAM`"), json!("Add `RAN` to MEMORY")]
    );
    // Closed, it is read from disk again; then the file that includes it
    // defines `RAN`, which needs no fix any more.
    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": memory_uri } }),
    );
    assert_eq!(client.diagnostics(&memory_uri), Vec::<Value>::new());
    client.change(
        &main_uri,
        2,
        "MEMORY { RAN : ORIGIN = 1K, LENGTH = 1K }\nINCLUDE memory.ld\n",
    );
    assert_eq!(client.diagnostics(&main_uri), Vec::<Value>::new());
    assert_eq!(actions(&mut client), Vec::<Value>::new());
}

#[test]
fn position_encoding_is_negotiated() {
    // Comments with `ğ` (2 bytes, 1 UTF-16 unit) and `🙂` (4 bytes, 2 units)
    // before a region and a diagnostic on the same lines.
    let text = "\
MEMORY
{
    /* ğ🙂 */ FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
}
SECTIONS
{
    .text : { *(.text) } /* ğ🙂 */ >FLSH
}
";
    // The width of `/* ğ🙂 */ ` in each encoding.
    for (encodings, name, comment) in [
        (json!(null), "utf-16", 10),
        (json!(["utf-8", "utf-16"]), "utf-8", 13),
    ] {
        let (mut client, result) = Client::start(json!({
            "general": { "positionEncodings": encodings }
        }));
        assert_eq!(result["capabilities"]["positionEncoding"], name);
        client.open(URI, text);
        let diagnostics = client.diagnostics(URI);
        let flsh = 25 + comment + 1;
        assert_eq!(
            diagnostics[0]["range"],
            json!({ "start": position(6, flsh), "end": position(6, flsh + 4) }),
            "{name}"
        );
        let flash = 4 + comment;
        let hover = client.request("textDocument/hover", at(URI, 2, flash + 1));
        assert_eq!(
            hover["range"],
            json!({ "start": position(2, flash), "end": position(2, flash + 5) }),
            "{name}"
        );
    }
}

const REGIONS: &str = "\
MEMORY
{
    RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K
    \"CC RAM\" (rw) : ORIGIN = 0x10000000, LENGTH = 64K
}
SECTIONS
{
    .data : { *(.data) } >
}
";

#[test]
fn code_action_round_trip() {
    // A CRLF file with non-ASCII text before the misspelled name, on its
    // line.
    let text =
        "MEMORY { RAM : o = 0, l = 1 }\r\nSECTIONS\r\n{\r\n    /* ğ🙂 */ .t : {} >RAN\r\n}\r\n";
    // The width of `/* ğ🙂 */ ` in each encoding.
    for (encodings, comment) in [(json!(null), 10), (json!(["utf-8"]), 13)] {
        let (mut client, result) = Client::start(json!({
            "general": { "positionEncodings": encodings }
        }));
        assert_eq!(
            result["capabilities"]["codeActionProvider"],
            json!({ "codeActionKinds": ["quickfix"] })
        );
        client.open(URI, text);
        let diagnostics = client.diagnostics(URI);
        let start = 4 + comment + ".t : {} >".len() as u32;
        let range = json!({ "start": position(3, start), "end": position(3, start + 3) });
        let params = |only: Value| {
            json!({
                "textDocument": { "uri": URI },
                "range": { "start": position(3, start), "end": position(3, start) },
                "context": { "diagnostics": [], "only": only }
            })
        };
        let actions = client.request("textDocument/codeAction", params(json!(null)));
        // The space before the `}` of MEMORY.
        let before_brace = json!({ "start": position(0, 27), "end": position(0, 28) });
        assert_eq!(
            actions,
            json!([
                {
                    "title": "Change to `RAM`",
                    "kind": "quickfix",
                    "diagnostics": [diagnostics[0]],
                    "edit": { "changes": { URI: [{ "range": range, "newText": "RAM" }] } }
                },
                {
                    "title": "Add `RAN` to MEMORY",
                    "kind": "quickfix",
                    "diagnostics": [diagnostics[0]],
                    "edit": { "changes": { URI: [{
                        "range": before_brace,
                        "newText": "\r\n    RAN : ORIGIN = 0, LENGTH = 0\r\n"
                    }] } }
                }
            ])
        );
        // A client that asks for other kinds of action gets none.
        let actions = client.request("textDocument/codeAction", params(json!(["refactor"])));
        assert_eq!(actions, json!([]));
    }
}

#[test]
fn code_action_adds_a_region_to_the_memory_file_in_the_workspace() {
    let dir = test_dir("code_action_adds_a_region_to_the_memory_file_in_the_workspace");
    let project = dir.join("project");
    fs::create_dir_all(&project).unwrap();
    let main = project.join("main.ld");
    let memory = project.join("memory.ld");
    // A CRLF file, read from disk.
    fs::write(
        &memory,
        "MEMORY\r\n{\r\n    RAM : ORIGIN = 0, LENGTH = 1K\r\n}\r\n",
    )
    .unwrap();
    let (main_uri, memory_uri) = (file_uri(&main), file_uri(&memory));
    let text = "INCLUDE memory.ld\nSECTIONS\n{\n    .t : { *(.t) } >CCM\n}\n";
    let actions = |workspace: Value| {
        let mut params = json!({ "processId": null, "capabilities": {} });
        params
            .as_object_mut()
            .unwrap()
            .extend(workspace.as_object().unwrap().clone());
        let (mut client, _) = Client::initialize_with(Client::spawn(&[]), params);
        client.open(&main_uri, text);
        client.diagnostics(&main_uri);
        let cursor = json!({ "start": position(3, 20), "end": position(3, 20) });
        client.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": main_uri },
                "range": cursor,
                "context": { "diagnostics": [] }
            }),
        )
    };
    let folder = |path: &Path| json!([{ "uri": file_uri(path), "name": "project" }]);
    // The edit is keyed by the URI of the file it edits.
    let found = actions(json!({ "rootUri": null, "workspaceFolders": folder(&project) }));
    let [action] = found.as_array().unwrap().as_slice() else {
        panic!("one action expected: {found}");
    };
    assert_eq!(action["title"], "Add `CCM` to MEMORY");
    let at = json!({ "start": position(3, 0), "end": position(3, 0) });
    assert_eq!(
        action["edit"],
        json!({ "changes": {
            memory_uri: [{ "range": at, "newText": "    CCM : ORIGIN = 0, LENGTH = 0\r\n" }]
        } })
    );
    // A root given by a client without workspace folders counts too.
    let found = actions(json!({ "rootUri": file_uri(&project) }));
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    // The memory file is outside the workspace.
    let found = actions(json!({ "rootUri": file_uri(&dir.join("other")) }));
    assert_eq!(found, json!([]));
    let found = actions(json!({ "workspaceFolders": folder(&dir.join("other")) }));
    assert_eq!(found, json!([]));
}

#[test]
fn document_link_and_highlight() {
    let dir = test_dir("document_link_and_highlight");
    let memory = dir.join("memory map.ld");
    let text = "INCLUDE \"memory map.ld\"\r\nINCLUDE missing.ld\r\n\
        SECTIONS\r\n{\r\n    /* ğ */ .t : {} >RAM\r\n}\r\nx = ORIGIN(RAM);\r\n";
    fs::write(&memory, "MEMORY { RAM : o = 0, l = 1 }\r\n").unwrap();
    let uri = file_uri(&dir.join("main.ld"));
    let (mut client, result) = Client::start(json!({}));
    let capabilities = &result["capabilities"];
    assert_eq!(
        capabilities["documentLinkProvider"],
        json!({ "resolveProvider": false })
    );
    assert_eq!(capabilities["documentHighlightProvider"], json!(true));
    client.open(&uri, text);

    let span =
        |line, start, end| json!({ "start": position(line, start), "end": position(line, end) });
    let links = client.request(
        "textDocument/documentLink",
        json!({ "textDocument": { "uri": uri } }),
    );
    // The path inside the quotes, and no link for the file not found.
    // The server writes the space of the file name as `%20`.
    assert_eq!(
        links,
        json!([{
            "range": span(0, 9, 22),
            "target": file_uri(&memory).replace(' ', "%20")
        }])
    );

    // `/* ğ */ .t : {} >` is 17 UTF-16 units after the indentation.
    let highlights = client.request("textDocument/documentHighlight", at(&uri, 4, 22));
    assert_eq!(
        highlights,
        json!([
            { "range": span(4, 21, 24), "kind": 2 },
            { "range": span(6, 11, 14), "kind": 2 },
        ])
    );
    // In the file that defines the name, it is a write. The included file
    // is answered for without being opened.
    let highlights = client.request(
        "textDocument/documentHighlight",
        at(&file_uri(&memory).replace(' ', "%20"), 0, 10),
    );
    assert_eq!(highlights, json!([{ "range": span(0, 9, 12), "kind": 3 }]));
    // On a keyword there is nothing.
    let highlights = client.request("textDocument/documentHighlight", at(&uri, 2, 2));
    assert_eq!(highlights, json!([]));
}

#[test]
fn completion_roundtrip() {
    let (mut client, _) = Client::start(json!({
        "textDocument": { "completion": { "completionItem": { "snippetSupport": true } } }
    }));
    client.open(URI, REGIONS);
    let completion = client.request("textDocument/completion", at(URI, 7, 26));
    let found = labels(&completion);
    assert!(found.contains(&"RAM".to_string()), "{found:?}");
    assert!(found.contains(&"CC RAM".to_string()), "{found:?}");

    // A quoted name replaces the word typed so far.
    client.change(URI, 2, &REGIONS.replace("} >\n", "} >CC\n"));
    let completion = client.request("textDocument/completion", at(URI, 7, 28));
    let items = completion.get("items").unwrap_or(&completion);
    let quoted = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "CC RAM")
        .unwrap_or_else(|| panic!("no `CC RAM` in {completion}"));
    assert_eq!(
        quoted["textEdit"],
        json!({
            "range": { "start": position(7, 26), "end": position(7, 28) },
            "newText": "\"CC RAM\""
        })
    );
    assert_eq!(quoted["filterText"], "\"CC RAM\"");
    assert_eq!(quoted["kind"], 9, "a region is a module");

    // With the cursor inside a name, the whole name is replaced.
    client.change(URI, 3, &REGIONS.replace("} >\n", "} >CCX\n"));
    let completion = client.request("textDocument/completion", at(URI, 7, 28));
    let items = completion.get("items").unwrap_or(&completion);
    let quoted = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "CC RAM")
        .unwrap_or_else(|| panic!("no `CC RAM` in {completion}"));
    assert_eq!(
        quoted["textEdit"]["range"],
        json!({ "start": position(7, 26), "end": position(7, 29) })
    );
}

#[test]
fn completion_replaces_the_dot_typed_so_far() {
    // `.` is a trigger character: accepting `.text` must not give `..text`.
    let text = "SECTIONS { .text : { *(.text) } }\nx = SIZEOF(.\n";
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, text);
    let completion = client.request("textDocument/completion", at(URI, 1, 12));
    let items = completion.get("items").unwrap_or(&completion);
    let section = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == ".text")
        .unwrap_or_else(|| panic!("no `.text` in {completion}"));
    assert_eq!(
        section["textEdit"],
        json!({
            "range": { "start": position(1, 11), "end": position(1, 12) },
            "newText": ".text"
        })
    );
    // Every item says what it replaces.
    for item in items.as_array().unwrap() {
        assert!(item["textEdit"].is_object(), "{item}");
    }
}

#[test]
fn completion_replaces_the_name_as_ld_reads_it() {
    // `ğ` is one UTF-16 unit and `🙂` two, both before the cursor on its
    // line; the lines end in CRLF.
    let text = "MEMORY { RAM-2 : ORIGIN = 0, LENGTH = 1 }\r\n\
                SECTIONS {\r\n\
                /* ğ🙂 */ .t : { } >RAM-\r\n\
                .u : { build/ }\r\n\
                }\r\n";
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, text);
    for (line, typed, end, label) in [(2, 20, 24, "RAM-2"), (3, 7, 13, "KEEP")] {
        let completion = client.request("textDocument/completion", at(URI, line, end));
        let items = completion.get("items").unwrap_or(&completion);
        let items = items.as_array().unwrap();
        assert!(
            items.iter().any(|i| i["label"] == label),
            "no {label:?} in {completion}"
        );
        for item in items {
            assert_eq!(
                item["textEdit"]["range"],
                json!({ "start": position(line, typed), "end": position(line, end) }),
                "{item}"
            );
        }
    }
}

#[test]
fn hover_roundtrip() {
    let text = "SECTIONS\n{\n    .vectors : { KEEP(*(.vectors)) }\n}\n";
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, text);
    let hover = client.request("textDocument/hover", at(URI, 2, 21));
    assert_eq!(hover["contents"]["kind"], "markdown");
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.starts_with("```ld\nKEEP("), "{value}");
    assert_eq!(
        hover["range"],
        json!({ "start": position(2, 17), "end": position(2, 21) })
    );
    // Nothing to show on whitespace.
    let nothing = client.request("textDocument/hover", at(URI, 2, 1));
    assert_eq!(nothing, Value::Null);
}

#[test]
fn formatting_roundtrip() {
    let text = "SECTIONS{\n.text :{*(.text)}\n}\n";
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, text);
    let options = json!({ "tabSize": 4, "insertSpaces": true });
    let edits = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": URI }, "options": options }),
    );
    assert_eq!(
        edits,
        json!([{
            "range": { "start": position(0, 0), "end": position(3, 0) },
            "newText": "SECTIONS {\n    .text : {\n        *(.text)\n    }\n}\n"
        }])
    );
    // Formatted text needs no edits.
    let formatted = edits[0]["newText"].as_str().unwrap().to_string();
    client.change(URI, 2, &formatted);
    let edits = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": URI }, "options": options }),
    );
    assert_eq!(edits, json!([]));
}

const FEATURES: &str = "\
MEMORY
{
    FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
}
SECTIONS
{
    .text :
    {
        KEEP(*(.vectors))
        . = ALIGN(4);
    } > FLASH
}
";

#[test]
fn every_feature_answers() {
    let (mut client, _) = Client::start(json!({
        "textDocument": {
            "rename": { "prepareSupport": true },
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "signatureHelp": {
                "signatureInformation": {
                    "parameterInformation": { "labelOffsetSupport": true }
                }
            }
        }
    }));
    client.open(URI, FEATURES);
    let flash_def = json!({ "start": position(2, 4), "end": position(2, 9) });
    let flash_use = json!({ "start": position(10, 8), "end": position(10, 13) });

    let definition = client.request("textDocument/definition", at(URI, 10, 9));
    assert_eq!(definition, json!([{ "uri": URI, "range": flash_def }]));

    let mut params = at(URI, 10, 9);
    params["context"] = json!({ "includeDeclaration": true });
    let references = client.request("textDocument/references", params);
    assert_eq!(
        references,
        json!([{ "uri": URI, "range": flash_def }, { "uri": URI, "range": flash_use }])
    );

    let prepared = client.request("textDocument/prepareRename", at(URI, 10, 9));
    assert_eq!(prepared, flash_use);
    let mut params = at(URI, 10, 9);
    params["newName"] = json!("ROM");
    let rename = client.request("textDocument/rename", params);
    assert_eq!(
        rename,
        json!({ "changes": { URI: [
            { "range": flash_def, "newText": "ROM" },
            { "range": flash_use, "newText": "ROM" },
        ] } })
    );
    let mut params = at(URI, 10, 9);
    params["newName"] = json!("not a name");
    let refused = client.response("textDocument/rename", params);
    assert!(refused["error"]["message"].is_string(), "{refused}");

    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    let names: Vec<_> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].clone())
        .collect();
    assert_eq!(names, [json!("MEMORY"), json!("SECTIONS")]);
    assert_eq!(symbols[0]["children"][0]["name"], "FLASH");
    assert_eq!(symbols[0]["children"][0]["selectionRange"], flash_def);

    let found = client.request("workspace/symbol", json!({ "query": "fla" }));
    assert_eq!(
        found,
        json!([{ "name": "FLASH", "kind": 2, "location": { "uri": URI, "range": flash_def } }])
    );

    let folds = client.request(
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": URI } }),
    );
    let folds: Vec<_> = folds
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["startLine"].as_u64().unwrap(),
                f["endLine"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(folds, [(1, 3), (5, 11), (7, 9)]);

    let tokens = client.request(
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": URI } }),
    );
    let data = tokens["data"].as_array().unwrap();
    assert_eq!(data.len() % 5, 0);
    // `MEMORY`: a keyword (the first type of the legend) at the start.
    assert_eq!(
        data[..5],
        [json!(0), json!(0), json!(6), json!(0), json!(0)]
    );

    let hints = client.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": URI },
            "range": { "start": position(0, 0), "end": position(12, 0) }
        }),
    );
    assert_eq!(hints[0]["position"], position(2, 51));
    assert_eq!(hints[0]["label"], "→ end 0x8080000");
    assert_eq!(hints[0]["paddingLeft"], true);
    let none = client.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": URI },
            "range": { "start": position(4, 0), "end": position(12, 0) }
        }),
    );
    assert_eq!(none, json!([]));

    let help = client.request("textDocument/signatureHelp", at(URI, 9, 18));
    let label = help["signatures"][0]["label"].as_str().unwrap();
    assert!(label.starts_with("ALIGN("), "{help}");
    assert_eq!(help["activeParameter"], 0);
}

#[test]
fn long_operator_chain_on_the_server_thread() {
    // GNU ld 2.42 links scripts with chains of 100 000 terms. Every request
    // runs where the server runs the analysis, in this (debug) build.
    let (mut client, _) = Client::start(json!({}));
    let terms = 20_000;
    let text = format!(
        "x = 1{};\ny = x;\nSECTIONS {{\n    .text : {{\n        *(.text)\n    }}\n}}\n",
        " + 1".repeat(terms - 1)
    );
    client.open(URI, &text);
    assert_eq!(client.diagnostics(URI), Vec::<Value>::new());
    let document = json!({ "textDocument": { "uri": URI } });
    let middle = 4 * (terms as u32 / 2) + 2;
    let hover = client.request("textDocument/hover", at(URI, 0, middle));
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains(&format!("= {terms:#x}")), "{value}");
    let edits = client.request("textDocument/formatting", {
        let mut params = document.clone();
        params["options"] = json!({ "tabSize": 4, "insertSpaces": true });
        params
    });
    assert_eq!(edits, json!([]));
    let tokens = client.request("textDocument/semanticTokens/full", document.clone());
    // Every term and operator, five numbers each.
    assert!(tokens["data"].as_array().unwrap().len() > 5 * (2 * terms - 1));
    for method in ["textDocument/foldingRange", "textDocument/documentSymbol"] {
        client.request(method, document.clone());
    }
    client.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": URI },
            "range": { "start": position(0, 0), "end": position(8, 0) }
        }),
    );
    for (line, character) in [(0, middle), (0, middle + 2), (1, 4), (8, 0)] {
        for method in [
            "textDocument/completion",
            "textDocument/signatureHelp",
            "textDocument/definition",
            "textDocument/prepareRename",
        ] {
            client.request(method, at(URI, line, character));
        }
    }
    let mut params = at(URI, 1, 4);
    params["context"] = json!({ "includeDeclaration": true });
    let references = client.request("textDocument/references", params);
    assert_eq!(references.as_array().unwrap().len(), 2);
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
}

#[test]
fn deep_nesting_on_the_analysis_thread() {
    // 5 000 levels of parentheses, the deepest nesting the parser takes
    // (GNU ld 2.42 links it). The tree nests as deep, and the parser and
    // the features recurse through it on the thread the server runs them
    // on, whose stack must take that in this (debug) build, whatever the
    // stack of the main thread.
    let Some(client) = Client::spawn_with_small_main_stack() else {
        return;
    };
    let (mut client, _) = Client::initialize(client, json!({}));
    let depth = 5_000;
    let text = format!(
        "x = {}1{};\ny = x;\nSECTIONS {{\n    .text : {{\n        *(.text)\n    }}\n}}\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    client.open(URI, &text);
    assert_eq!(client.diagnostics(URI), Vec::<Value>::new());
    let document = json!({ "textDocument": { "uri": URI } });
    // The value of `x`, and the innermost number.
    let hover = client.request("textDocument/hover", at(URI, 1, 4));
    let value = hover["contents"]["value"].as_str().unwrap();
    assert!(value.contains("= 0x1"), "{value}");
    let innermost = 4 + depth as u32;
    let hover = client.request("textDocument/hover", at(URI, 0, innermost));
    assert_eq!(hover["contents"]["value"], "= 0x1", "{hover}");
    let tokens = client.request("textDocument/semanticTokens/full", document.clone());
    assert!(!tokens["data"].as_array().unwrap().is_empty());
    let edits = client.request("textDocument/formatting", {
        let mut params = document.clone();
        params["options"] = json!({ "tabSize": 4, "insertSpaces": true });
        params
    });
    assert_eq!(edits, json!([]));
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
    let response = client.response("shutdown", Value::Null);
    assert!(response.get("error").is_none(), "{response}");
    client.notify("exit", Value::Null);
    assert_eq!(client.wait_for_exit().code(), Some(0));
}

#[test]
fn stale_positions_do_not_crash() {
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, FEATURES);
    for (line, character) in [(1000, 1000), (0, 1000), (12, 7), (2, u32::MAX)] {
        let mut completion = at(URI, line, character);
        completion["context"] = json!({ "triggerKind": 1 });
        let mut references = at(URI, line, character);
        references["context"] = json!({ "includeDeclaration": true });
        let inlay_hints = json!({
            "textDocument": { "uri": URI },
            "range": { "start": position(line, character), "end": position(line + 5, 0) }
        });
        for (method, params) in [
            ("textDocument/hover", at(URI, line, character)),
            ("textDocument/completion", completion),
            ("textDocument/signatureHelp", at(URI, line, character)),
            ("textDocument/definition", at(URI, line, character)),
            ("textDocument/references", references),
            ("textDocument/prepareRename", at(URI, line, character)),
            ("textDocument/inlayHint", inlay_hints),
        ] {
            let response = client.response(method, params);
            assert!(
                response.get("error").is_none(),
                "{method} at {line}:{character}: {response}"
            );
        }
        // Nothing to rename there: refused as a failed request at most.
        let mut params = at(URI, line, character);
        params["newName"] = json!("X");
        let response = client.response("textDocument/rename", params);
        if let Some(error) = response.get("error") {
            assert_eq!(
                error["code"], -32803,
                "rename at {line}:{character}: {response}"
            );
        }
    }
    // A document the client never opened.
    let unknown = client.request("textDocument/hover", at("file:///project/missing.ld", 0, 0));
    assert_eq!(unknown, Value::Null);
    let unknown = client.request(
        "textDocument/formatting",
        json!({
            "textDocument": { "uri": "file:///project/missing.ld" },
            "options": { "tabSize": 4, "insertSpaces": true }
        }),
    );
    assert_eq!(unknown, Value::Null);
    // The server still answers.
    let hover = client.request("textDocument/hover", at(URI, 8, 9));
    assert!(hover["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("KEEP"));
    assert!(client.child.try_wait().unwrap().is_none());
    // No request ended in an internal error.
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
}

#[test]
fn shutdown_exit() {
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, FEATURES);
    let response = client.response("shutdown", Value::Null);
    assert_eq!(response["result"], Value::Null);
    assert!(response.get("error").is_none(), "{response}");
    client.notify("exit", Value::Null);
    // The server exits without waiting for its input to close.
    let status = client.wait_for_exit();
    assert_eq!(status.code(), Some(0));
}

#[test]
fn exit_without_shutdown_fails() {
    let (mut client, _) = Client::start(json!({}));
    client.notify("exit", Value::Null);
    assert_eq!(client.wait_for_exit().code(), Some(1));
}

#[test]
fn watched_included_files_are_read_again() {
    let dir = test_dir("watched_included_files_are_read_again");
    let main = dir.join("main.ld");
    let memory = dir.join("memory.ld");
    let extra = dir.join("extra.ld");
    fs::write(&memory, "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    let (main_uri, memory_uri, extra_uri) = (file_uri(&main), file_uri(&memory), file_uri(&extra));

    let (mut client, _) = Client::start(json!({
        "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } }
    }));
    client.open(
        &main_uri,
        "INCLUDE memory.ld\nINCLUDE extra.ld\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    let codes = |diagnostics: Vec<Value>| -> Vec<String> {
        diagnostics
            .iter()
            .map(|d| d["code"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(codes(client.diagnostics(&main_uri)), ["include-not-found"]);
    let registration = client.server_request("client/registerCapability");
    let registration = &registration["params"]["registrations"][0];
    assert_eq!(registration["method"], "workspace/didChangeWatchedFiles");
    assert_eq!(
        registration["registerOptions"]["watchers"][0]["globPattern"],
        "**/*.{ld,lds,x,inc,mem,cfg,xc,xbn,xs,xw}"
    );

    // An included file that changed on disk is read again.
    fs::write(&memory, "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": memory_uri, "type": 2 }] }),
    );
    assert_eq!(
        codes(client.diagnostics(&main_uri)),
        ["include-not-found", "undefined-region"]
    );

    // An included file that was missing is read once it is created.
    fs::write(
        &extra,
        "MEMORY { FLASH (rx) : ORIGIN = 0x1000, LENGTH = 1K }\n",
    )
    .unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": extra_uri, "type": 1 }] }),
    );
    assert_eq!(codes(client.diagnostics(&main_uri)), Vec::<String>::new());
}

#[test]
fn did_save_reloads_modified_disk_included_file() {
    let dir = test_dir("did_save_reloads_modified_disk_included_file");
    let main = dir.join("main.ld");
    let memory = dir.join("memory.mem");
    fs::write(&memory, "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    let main_uri = file_uri(&main);

    let (mut client, _) = Client::start(json!({}));
    client.open(
        &main_uri,
        "INCLUDE memory.mem\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    assert_eq!(client.diagnostics(&main_uri), Vec::<Value>::new());

    // Modify the included file on disk and notify `didSave` without file watchers.
    fs::write(&memory, "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    client.notify(
        "textDocument/didSave",
        json!({ "textDocument": { "uri": main_uri } }),
    );
    let diagnostics = client.diagnostics(&main_uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "undefined-region");
}

#[test]
fn watched_files_deletion_and_open_document_precedence() {
    let dir = test_dir("watched_files_deletion_and_open_document_precedence");
    let main = dir.join("main.ld");
    let memory = dir.join("memory.ld");
    fs::write(&memory, "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    let (main_uri, memory_uri) = (file_uri(&main), file_uri(&memory));

    let (mut client, _) = Client::start(json!({}));
    client.open(
        &main_uri,
        "INCLUDE memory.ld\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    assert_eq!(client.diagnostics(&main_uri), Vec::<Value>::new());

    // Deleting a disk-included file (type: 3) drops it and updates its includer.
    fs::remove_file(&memory).unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": memory_uri, "type": 3 }] }),
    );
    let codes: Vec<String> = client
        .diagnostics(&main_uri)
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(codes, ["include-not-found", "undefined-region"]);

    // An open buffer takes precedence over disk changes to the same path.
    fs::write(&memory, "MEMORY { RAM (rwx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    client.open(
        &memory_uri,
        "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n",
    );
    assert_eq!(client.diagnostics(&main_uri), Vec::<Value>::new());

    fs::write(
        &memory,
        "MEMORY { OTHER (rwx) : ORIGIN = 0, LENGTH = 1K }\n",
    )
    .unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": memory_uri, "type": 2 }] }),
    );
    // Definition still resolves to `FLASH` in the open in-memory buffer.
    let definition = client.request("textDocument/definition", at(&main_uri, 1, 35));
    assert_eq!(
        definition,
        json!([{
            "uri": memory_uri,
            "range": { "start": position(0, 9), "end": position(0, 14) }
        }])
    );
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
}

#[test]
fn workspace_folders_can_be_changed_dynamically() {
    let dir = test_dir("workspace_folders_can_be_changed_dynamically");
    let project_a = dir.join("project_a");
    let project_b = dir.join("project_b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    let main = project_a.join("main.ld");
    let memory = project_a.join("memory.ld");
    fs::write(&memory, "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 1K\n}\n").unwrap();
    let (main_uri, memory_uri) = (file_uri(&main), file_uri(&memory));
    let folder = |path: &Path, name: &str| json!({ "uri": file_uri(path), "name": name });

    let (mut client, result) = Client::initialize_with(
        Client::spawn(&[]),
        json!({
            "processId": null,
            "rootUri": null,
            "workspaceFolders": [folder(&project_b, "b")],
            "capabilities": {}
        }),
    );
    assert_eq!(
        result["capabilities"]["workspace"]["workspaceFolders"],
        json!({ "supported": true, "changeNotifications": true })
    );

    client.open(
        &main_uri,
        "INCLUDE memory.ld\nSECTIONS\n{\n    .t : { *(.t) } >CCM\n}\n",
    );
    client.diagnostics(&main_uri);

    let actions = |client: &mut Client| -> Value {
        let cursor = json!({ "start": position(3, 20), "end": position(3, 20) });
        client.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": main_uri },
                "range": cursor,
                "context": { "diagnostics": [] }
            }),
        )
    };
    // `project_a` is not in workspaceFolders yet: cross-file edit is withheld.
    assert_eq!(actions(&mut client), json!([]));

    // Add `project_a` and remove `project_b`.
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({
            "event": {
                "added": [folder(&project_a, "a")],
                "removed": [folder(&project_b, "b")]
            }
        }),
    );
    let found = actions(&mut client);
    let [action] = found.as_array().unwrap().as_slice() else {
        panic!("one action expected after adding folder: {found}");
    };
    assert_eq!(action["title"], "Add `CCM` to MEMORY");
    assert!(
        action["edit"]["changes"].get(&memory_uri).is_some(),
        "{action}"
    );

    // Move workspace back to `project_b`: cross-file edit is withheld again.
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({
            "event": {
                "added": [folder(&project_b, "b")],
                "removed": [folder(&project_a, "a")]
            }
        }),
    );
    assert_eq!(actions(&mut client), json!([]));
}

#[test]
fn cross_file_navigation_and_workspace_bounded_rename() {
    let dir = test_dir("cross_file_navigation_and_workspace_bounded_rename");
    let project = dir.join("project");
    let other = dir.join("other");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    let main = project.join("main.ld");
    let memory = project.join("memory.ld");
    fs::write(&memory, "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n").unwrap();
    let (main_uri, memory_uri) = (file_uri(&main), file_uri(&memory));
    let folder = |path: &Path, name: &str| json!({ "uri": file_uri(path), "name": name });

    let (mut client, _) = Client::initialize_with(
        Client::spawn(&[]),
        json!({
            "processId": null,
            "rootUri": null,
            "workspaceFolders": [folder(&project, "project")],
            "capabilities": {}
        }),
    );
    client.open(
        &main_uri,
        "INCLUDE memory.ld\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    assert_eq!(client.diagnostics(&main_uri), Vec::<Value>::new());

    let flash_def = json!({ "start": position(0, 9), "end": position(0, 14) });
    let flash_use = json!({ "start": position(1, 34), "end": position(1, 39) });

    let definition = client.request("textDocument/definition", at(&main_uri, 1, 35));
    assert_eq!(
        definition,
        json!([{ "uri": memory_uri, "range": flash_def }])
    );

    let mut ref_params = at(&main_uri, 1, 35);
    ref_params["context"] = json!({ "includeDeclaration": true });
    let references = client.request("textDocument/references", ref_params);
    let refs = references.as_array().unwrap();
    assert_eq!(refs.len(), 2, "{references}");
    assert!(refs.contains(&json!({ "uri": memory_uri, "range": flash_def })));
    assert!(refs.contains(&json!({ "uri": main_uri, "range": flash_use })));

    let mut rename_params = at(&main_uri, 1, 35);
    rename_params["newName"] = json!("ROM");
    let rename = client.request("textDocument/rename", rename_params.clone());
    assert_eq!(
        rename,
        json!({
            "changes": {
                memory_uri: [{ "range": flash_def, "newText": "ROM" }],
                main_uri: [{ "range": flash_use, "newText": "ROM" }],
            }
        })
    );

    // Move workspace outside `project`: rename affecting `memory.ld` must be refused.
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({
            "event": {
                "added": [folder(&other, "other")],
                "removed": [folder(&project, "project")]
            }
        }),
    );
    let refused = client.response("textDocument/rename", rename_params);
    assert_eq!(refused["error"]["code"], -32803, "{refused}");
}

#[test]
fn untitled_documents_do_not_read_server_cwd() {
    let dir = test_dir("untitled_documents_do_not_read_server_cwd");
    fs::write(
        dir.join("secret.ld"),
        "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K }\n",
    )
    .unwrap();
    let mut command = Command::new(BIN);
    command.current_dir(&dir);
    let (mut client, _) = Client::initialize(Client::spawn_command(command), json!({}));

    let uri = "untitled:Untitled-1";
    client.open(
        uri,
        "INCLUDE secret.ld\nSECTIONS { .text : { *(.text) } > FLASH }\n",
    );
    let codes: Vec<String> = client
        .diagnostics(uri)
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(codes, ["include-not-found", "undefined-region"]);

    let hover = client.request("textDocument/hover", at(uri, 1, 2));
    assert_eq!(hover["contents"]["kind"], "markdown");

    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": uri } }),
    );
    assert_eq!(client.diagnostics(uri), Vec::<Value>::new());
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
}

#[test]
fn flat_document_symbols_and_simple_signature_labels_when_unsupported() {
    // Client does not advertise hierarchicalDocumentSymbolSupport or labelOffsetSupport.
    let (mut client, _) = Client::start(json!({}));
    client.open(URI, FEATURES);

    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    let items = symbols.as_array().unwrap();
    for item in items {
        assert!(item["location"].is_object(), "expected flat symbol: {item}");
        assert!(
            item.get("children").is_none(),
            "unexpected children: {item}"
        );
        assert!(
            item.get("selectionRange").is_none(),
            "unexpected selectionRange: {item}"
        );
    }
    let summary: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap(),
                s.get("containerName").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("MEMORY", None),
            ("FLASH", Some("MEMORY")),
            ("SECTIONS", None),
            (".text", Some("SECTIONS")),
        ]
    );

    let help = client.request("textDocument/signatureHelp", at(URI, 9, 18));
    let label = &help["signatures"][0]["parameters"][0]["label"];
    assert_eq!(label, &json!("align"), "{help}");
}

#[test]
fn standalone_cr_and_utf16_surrogates_across_features() {
    let decode_tokens = |data: &[Value]| -> Vec<(u64, u64, u64, u64)> {
        let mut line = 0u64;
        let mut col = 0u64;
        let mut out = Vec::new();
        for chunk in data.as_chunks::<5>().0 {
            let dl = chunk[0].as_u64().unwrap();
            let ds = chunk[1].as_u64().unwrap();
            let len = chunk[2].as_u64().unwrap();
            let ty = chunk[3].as_u64().unwrap();
            line += dl;
            col = if dl == 0 { col + ds } else { ds };
            out.push((line, col, len, ty));
        }
        out
    };

    let (mut client, _) = Client::start(json!({
        "textDocument": {
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true }
        }
    }));

    // Standalone `\r` line endings in semanticTokens.
    let cr_text = "/* a\rb */\rMEMORY\r{\r    RAM : ORIGIN = 0, LENGTH = 4K\r}\r";
    client.open(URI, cr_text);
    let tokens = client.request(
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": URI } }),
    );
    let decoded = decode_tokens(tokens["data"].as_array().unwrap());
    assert!(decoded.contains(&(0, 0, 4, 7)), "{decoded:?}");
    assert!(decoded.contains(&(1, 0, 4, 7)), "{decoded:?}");
    assert!(decoded.contains(&(2, 0, 6, 0)), "{decoded:?}");
    assert!(decoded.contains(&(4, 4, 3, 2)), "{decoded:?}");

    // UTF-16 surrogate pairs (`🙂` = 2 code units) across semanticTokens,
    // documentSymbol, foldingRange, and inlayHint.
    let utf16_text =
        "MEMORY\n{\n    /* 🙂 */ RAM : ORIGIN = 0, LENGTH = 4K\n}\n/* 🙂\n   comment */\n";
    client.change(URI, 2, utf16_text);
    let tokens = client.request(
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": URI } }),
    );
    let decoded = decode_tokens(tokens["data"].as_array().unwrap());
    assert!(decoded.contains(&(2, 4, 8, 7)), "{decoded:?}");
    assert!(decoded.contains(&(2, 13, 3, 2)), "{decoded:?}");

    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    );
    let ram = &symbols[0]["children"][0];
    assert_eq!(ram["name"], "RAM");
    assert_eq!(
        ram["selectionRange"],
        json!({ "start": position(2, 13), "end": position(2, 16) })
    );
    assert_eq!(
        ram["range"],
        json!({ "start": position(2, 13), "end": position(2, 42) })
    );

    let folds = client.request(
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": URI } }),
    );
    let folds: Vec<_> = folds
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["startLine"].as_u64().unwrap(),
                f["endLine"].as_u64().unwrap(),
                f.get("kind").and_then(Value::as_str).map(str::to_string),
            )
        })
        .collect();
    assert_eq!(folds, [(1, 3, None), (4, 5, Some("comment".to_string()))]);

    let hints = client.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": URI },
            "range": { "start": position(0, 0), "end": position(6, 0) }
        }),
    );
    assert_eq!(hints[0]["position"], position(2, 42));
    assert_eq!(hints[0]["label"], "→ end 0x1000");
    assert_eq!(client.logged_errors(), Vec::<Value>::new());
}
