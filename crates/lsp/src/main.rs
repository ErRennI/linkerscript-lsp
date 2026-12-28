//! `linkerscript-lsp`: a language server for GNU ld linker scripts, spoken
//! over stdin and stdout.

mod convert;
mod line_index;
mod server;

use std::process::ExitCode;

const HELP: &str = "\
A language server for GNU ld linker scripts.

Usage: linkerscript-lsp [--stdio | -V | --version | -h | --help]

Without arguments, it speaks the Language Server Protocol over stdin and
stdout.

Options:
  --stdio        Speak LSP over stdin and stdout (the default; accepted
                 because many clients pass it)
  -V, --version  Print the version and exit
  -h, --help     Print this help and exit
";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, _) => {}
        (Some(arg), None) if arg == "--stdio" => {}
        (Some(arg), None) if arg == "--version" || arg == "-V" => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        (Some(arg), None) if arg == "--help" || arg == "-h" => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("linkerscript-lsp: unexpected arguments\n\n{HELP}");
            return ExitCode::from(2);
        }
    }
    serve()
}

/// Serves the client over stdin and stdout on a runtime that runs on the
/// calling thread, until the client exits. Analysis and synchronous disk
/// `INCLUDE` I/O run on a dedicated large-stack `"analysis"` worker thread so
/// this runtime only drives async stdio I/O.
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
