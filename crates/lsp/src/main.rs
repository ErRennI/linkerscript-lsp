//! `linkerscript-lsp`: a language server for GNU ld linker scripts, spoken
//! over stdin and stdout.

mod convert;
mod line_index;
mod server;

use std::process::ExitCode;

const HELP: &str = "\
A language server for GNU ld linker scripts.

Usage: linkerscript-lsp [--stdio | --version | --help]

Without arguments, it speaks the Language Server Protocol over stdin and
stdout.

Options:
  --stdio    Speak LSP over stdin and stdout (the default; accepted
             because many clients pass it)
  --version  Print the version and exit
  --help     Print this help and exit
";

/// The stack size of the server thread where one of
/// [`analysis::ANALYSIS_STACK_SIZE`] cannot be had, as with strict
/// overcommit or little address space. In a debug build it still covers
/// the parser's limit of 5 000 levels of nesting (about 4 MiB) and `?:`
/// chains far longer than the 2 497 links GNU ld 2.42 takes (the analysis
/// needs about 800 bytes per link, so about 80 000 links fit).
const FALLBACK_STACK_SIZE: usize = 64 * 1024 * 1024;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, _) | (Some("--stdio"), None) => {}
        (Some("--version"), None) => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        (Some("--help"), None) => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("linkerscript-lsp: unexpected arguments\n\n{HELP}");
            return ExitCode::from(2);
        }
    }
    // The server answers requests, and so runs the analysis, on the thread
    // of its runtime. Deeply nested scripts need a larger stack there than
    // a main thread has (1 MiB on Windows).
    let spawn = |stack_size| {
        std::thread::Builder::new()
            .name("server".to_string())
            .stack_size(stack_size)
            .spawn(serve)
    };
    let server = spawn(analysis::ANALYSIS_STACK_SIZE).or_else(|_| spawn(FALLBACK_STACK_SIZE));
    let server = match server {
        Ok(server) => server,
        Err(error) => {
            eprintln!("linkerscript-lsp: cannot start the server thread: {error}");
            return ExitCode::FAILURE;
        }
    };
    // A panic there has been printed already.
    server.join().unwrap_or(ExitCode::FAILURE)
}

/// Serves the client over stdin and stdout on a runtime that runs on the
/// calling thread, until the client exits.
fn serve() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("linkerscript-lsp: cannot start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let shut_down = runtime.block_on(server::run());
    // Reading stdin blocks a thread that cannot be stopped: the server
    // exits without waiting for the client to close its input.
    runtime.shutdown_background();
    // As LSP asks: success only if the client asked for a shutdown first.
    if shut_down {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
