//! Every feature on long and deeply nested expressions, on a thread with a
//! small stack: no input may overflow it.

use std::path::PathBuf;
use std::thread;

use crate::{
    completions, diagnostics, document_symbols, eval, folding_ranges, format, goto_definition,
    hover, inlay_hints, prepare_rename, references, rename, semantic_tokens, signature_help,
    workspace_symbols, Analysis, FileId, TextSize,
};

/// The stack of the threads the features run on here: less than the main
/// thread of any platform has (1 MiB on Windows).
const STACK: usize = 1024 * 1024;

/// Runs every feature on `text`, on a thread with a [`STACK`]-byte stack,
/// asking at `samples` offsets spread over it, and returns the analysis.
fn every_feature(text: String, samples: usize) -> (Analysis, FileId) {
    thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let mut an = Analysis::default();
            let file = an.set_file(PathBuf::from("/deep/main.ld"), text);
            let len = an.file_text(file).len();
            let _ = diagnostics(&an, file);
            let _ = format(&an, file);
            let _ = semantic_tokens(&an, file);
            let _ = folding_ranges(&an, file);
            let _ = document_symbols(&an, file);
            let _ = workspace_symbols(&an, "x");
            let _ = inlay_hints(&an, file);
            for i in 0..=samples {
                let offset = TextSize::try_from(len * i / samples).unwrap();
                let _ = completions(&an, file, offset);
                let _ = hover(&an, file, offset);
                let _ = signature_help(&an, file, offset);
                let _ = goto_definition(&an, file, offset);
                let _ = references(&an, file, offset, true);
                let _ = prepare_rename(&an, file, offset);
                let _ = rename(&an, file, offset, "renamed");
            }
            (an, file)
        })
        .unwrap()
        .join()
        .expect("a feature overflowed the stack")
}

#[test]
fn long_operator_chain() {
    // GNU ld 2.42 links scripts with such chains of 100 000 terms.
    let text = format!(
        "x = 1{};\ny = x;\nSECTIONS {{\n    .text : {{\n        *(.text)\n    }}\n}}\n",
        " + 1".repeat(20_000)
    );
    let (an, file) = every_feature(text.clone(), 8);
    assert_eq!(diagnostics(&an, file), []);
    assert_eq!(format(&an, file).as_deref(), Some(text.as_str()));
    let root = an.parse(file).syntax_node();
    let value = root.descendants().find_map(assignment_value).unwrap();
    assert_eq!(eval(&an, file, &value), Some(20_001));
}

#[test]
fn long_operator_chains_of_every_kind() {
    let text = format!(
        "x = 1{};\nSECTIONS {{ .text : {{ *(.text) }} }}\n",
        " + a - 2 * 3 / b << 1 == 1 && c || d | e & f ^ 1 < 1".repeat(1_000)
    );
    every_feature(text, 4);
}

#[test]
fn deepest_nesting_the_parser_takes() {
    // Below the nesting limit of the parser, which reports nothing.
    for text in [
        format!("x = {}1{};", "(".repeat(250), ")".repeat(250)),
        format!("x = {}1{};", "(1 + ".repeat(120), ")".repeat(120)),
        format!("x = {}1{};", "ALIGN(".repeat(250), ", 4)".repeat(250)),
        format!("x = {}1;", "-".repeat(250)),
        format!("x = {}c;", "b ? c : ".repeat(250)),
    ] {
        let (an, file) = every_feature(text.clone(), 8);
        assert!(an.parse(file).errors().is_empty(), "{text}");
    }
}

#[test]
fn nesting_beyond_the_limit() {
    for text in [
        format!("x = {}1{};", "(".repeat(5_000), ")".repeat(5_000)),
        format!("x = {}1;", "-".repeat(5_000)),
        format!("x = {}c;", "b ? c : ".repeat(5_000)),
        format!("SECTIONS {{ .t : {{ *({}", "SORT(".repeat(5_000)),
    ] {
        every_feature(text, 4);
    }
}

fn assignment_value(node: syntax::SyntaxNode) -> Option<syntax::ast::Expr> {
    use syntax::ast::AstNode;
    syntax::ast::Assignment::cast(node)?.value()
}
