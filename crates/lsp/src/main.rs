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
