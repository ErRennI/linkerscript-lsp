//! Every feature on long and deeply nested expressions, in the build the
//! tests run in (also a debug one), on a thread with the stack the server
//! runs the analysis on, [`ANALYSIS_STACK_SIZE`]. None of these overflows
//! it: nesting up to the parser's limit of 5 000 levels, or past it (the
//! parser stops there); and chains of operators of one precedence of any
//! length, which nest no deeper (some run on a small stack here). Each link
//! of a `?:` chain nests one level deeper, and counts as one level: past
//! 5 000 links, twice as many as GNU ld 2.42 takes, the parser skips the
//! rest of the chain, so that no pass recurses deeper on a longer one.

use std::panic;
use std::path::PathBuf;
use std::thread;

use crate::{
    completions, diagnostics, document_symbols, eval, folding_ranges, format, goto_definition,
    hover, inlay_hints, prepare_rename, references, rename, semantic_tokens, signature_help,
    workspace_symbols, Analysis, FileId, Severity, TextRange, TextSize, ANALYSIS_STACK_SIZE,
};

/// A stack smaller than the main thread of any platform has (1 MiB on
/// Windows), which a chain of operators of one precedence, one node of
/// the tree however long, must not overflow either.
const SMALL_STACK: usize = 1024 * 1024;

/// Runs every feature on `text`, asking at `samples` offsets spread over
/// it and evaluating the value of every assignment, then `check` on the
/// analysis. All of it runs on a thread with an [`ANALYSIS_STACK_SIZE`]
/// stack, where the analysis is dropped too: dropping a syntax tree
/// recurses as deep as it nests. A panic of the thread is passed on.
fn every_feature(
    text: String,
    samples: usize,
    check: impl FnOnce(&Analysis, FileId) + Send + 'static,
) {
    every_feature_on(ANALYSIS_STACK_SIZE, text, samples, check);
}

/// Like [`every_feature`], on a thread with a `stack`-byte stack.
fn every_feature_on(
    stack: usize,
    text: String,
    samples: usize,
    check: impl FnOnce(&Analysis, FileId) + Send + 'static,
) {
    let result = thread::Builder::new()
        .stack_size(stack)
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
            let root = an.parse(file).syntax_node();
            for value in root.descendants().filter_map(assignment_value) {
                let _ = eval(&an, file, &value);
            }
            check(&an, file);
        })
        .unwrap()
        .join();
    if let Err(payload) = result {
        panic::resume_unwind(payload);
    }
}

/// A script with `assignments` first, then `y = x;` and an output section.
fn script(assignments: &str) -> String {
    format!("{assignments}\ny = x;\nSECTIONS {{\n    .text : {{\n        *(.text)\n    }}\n}}\n")
}

#[test]
fn long_operator_chain() {
    // GNU ld 2.42 links scripts with such chains of 100 000 terms.
    let text = script(&format!("x = 1{};", " + 1".repeat(20_000)));
    every_feature_on(SMALL_STACK, text.clone(), 8, move |an, file| {
        assert_eq!(diagnostics(an, file), []);
        assert_eq!(format(an, file).as_deref(), Some(text.as_str()));
        assert_eq!(value_of(an, file, "x"), Some(20_001));
    });
}

#[test]
fn long_operator_chains_of_every_kind() {
    let text = format!(
        "x = 1{};\nSECTIONS {{ .text : {{ *(.text) }} }}\n",
        " + a - 2 * 3 / b << 1 == 1 && c || d | e & f ^ 1 < 1".repeat(1_000)
    );
    every_feature_on(SMALL_STACK, text, 4, |_, _| {});
}

#[test]
fn long_sum_of_names() {
    // GNU ld 2.42 links it, with x = 10 000 (checked with nm).
    let terms = 10_000;
    let text = script(&format!("a = 1;\nx = a{};", " + a".repeat(terms - 1)));
    every_feature(text.clone(), 8, move |an, file| {
        assert_eq!(diagnostics(an, file), []);
        assert_eq!(format(an, file).as_deref(), Some(text.as_str()));
        assert_eq!(value_of(an, file, "x"), Some(terms as u64));
        // The definition of `a` and its uses.
        let a = TextSize::from(0);
        assert_eq!(references(an, file, a, true).len(), terms + 1);
    });
}

/// The offset of link `k` (from 1) of a `?:` chain of `c ? 1 : ` links
/// in `text`.
fn link(text: &str, k: usize) -> TextSize {
    let start = text.find("c ? 1 : ").unwrap() + (k - 1) * "c ? 1 : ".len();
    TextSize::try_from(start).unwrap()
}

#[test]
fn long_ternary_chain() {
    // The longest chain the parser takes: each link nests one level deeper
    // in the tree. GNU ld 2.42 links chains of up to 2 497 links, with x = 0
    // (checked with nm), and stops with "memory exhausted" on longer ones,
    // at the condition of link 2 499 here.
    let text = script(&format!("c = 0;\nx = {}0;", "c ? 1 : ".repeat(5_000)));
    every_feature(text.clone(), 8, move |an, file| {
        let d = diagnostics(an, file);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "parser-stack");
        assert_eq!(d[0].range.start(), link(&text, 2_499));
        assert_eq!(format(an, file).as_deref(), Some(text.as_str()));
        assert_eq!(value_of(an, file, "x"), Some(0));
    });
    let text = script(&format!("c = 0;\nx = {}0;", "c ? 1 : ".repeat(2_497)));
    every_feature(text, 4, |an, file| {
        assert_eq!(diagnostics(an, file), []);
    });
}

#[test]
fn long_ternary_chains_of_undefined_names() {
    // Every use of `c` gets its warning, each found without a walk up the
    // chain, as no `DEFINED(c)` can guard it; the chain is too long for
    // GNU ld's parser.
    let links = 5_000;
    let text = script(&format!("x = {}0;", "c ? 1 : ".repeat(links)));
    every_feature(text, 4, move |an, file| {
        let (warnings, errors): (Vec<_>, Vec<_>) = diagnostics(an, file)
            .into_iter()
            .partition(|d| d.severity == Severity::Warning);
        assert_eq!(warnings.len(), links);
        assert!(warnings.iter().all(|d| d.code == "undefined-symbol"));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, "parser-stack");
    });
    // Those guarded by `DEFINED(c)` get none.
    let text = script(&format!("x = {}0;", "DEFINED(c) ? c : ".repeat(1_000)));
    every_feature(text, 4, |an, file| {
        assert_eq!(diagnostics(an, file), []);
    });
}

/// Runs every feature on a `?:` chain of `links` links, with a hover on
/// the use of its value, then checks that the Errors are GNU ld's, where
/// its parser runs out of stack, and the nesting limit's.
fn ternary_chain_past_the_cap(links: usize) {
    let text = script(&format!("c = 0;\nx = {}0;", "c ? 1 : ".repeat(links)));
    let use_of_x = TextSize::try_from(text.find("y = x").unwrap() + 4).unwrap();
    every_feature(text.clone(), 4, move |an, file| {
        let _ = hover(an, file, use_of_x);
        let errors: Vec<_> = diagnostics(an, file)
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(errors[0].code, "parser-stack");
        assert_eq!(errors[0].range.start(), link(&text, 2_499));
        assert_eq!(errors[1].message, "nesting is too deep");
    });
}

#[test]
fn ternary_chain_past_the_cap_is_one_error() {
    // GNU ld 2.42 stops with "memory exhausted" past 2 497 links.
    for links in [5_001, 50_000] {
        ternary_chain_past_the_cap(links);
    }
}

/// A chain as long as the one that made the server overflow its stack in
/// hover and formatting, before every link counted as a level of nesting.
/// It takes long in a debug build, so it runs in release builds only.
#[cfg(not(debug_assertions))]
#[test]
fn two_million_ternary_links_are_one_error() {
    ternary_chain_past_the_cap(2_000_000);
}

#[test]
fn five_thousand_parens() {
    // The deepest nesting of parentheses the parser takes. GNU ld 2.42
    // links it, with x = 1 (checked with nm), and takes up to 9 990 levels.
    let text = script(&format!("x = {}1{};", "(".repeat(5_000), ")".repeat(5_000)));
    every_feature(text.clone(), 8, move |an, file| {
        assert_eq!(diagnostics(an, file), []);
        assert_eq!(format(an, file).as_deref(), Some(text.as_str()));
        assert_eq!(value_of(an, file, "x"), Some(1));
    });
}

#[test]
fn past_the_cap_is_one_error() {
    // GNU ld 2.42 links this too; this is the one Error it does not give.
    let text = script(&format!("x = {}1{};", "(".repeat(5_001), ")".repeat(5_001)));
    every_feature(text, 8, |an, file| {
        let errors: Vec<_> = diagnostics(an, file)
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].message, "nesting is too deep");
    });
}

#[test]
fn deepest_nesting_the_parser_takes() {
    // Up to the nesting limit of the parser, which reports nothing. An
    // operand of an operator nests one level, as in the tree.
    for text in [
        format!("x = {}1{};", "(1 + ".repeat(2_500), ")".repeat(2_500)),
        format!("x = {}1{};", "ALIGN(".repeat(5_000), ", 4)".repeat(5_000)),
        format!("x = {}1;", "-".repeat(5_000)),
        format!("x = {}c{};", "b ? ".repeat(5_000), " : c".repeat(5_000)),
    ] {
        every_feature(text.clone(), 4, move |an, file| {
            assert_eq!(an.parse(file).errors(), [], "{}", &text[..40]);
        });
    }
    // GNU ld nests two sorts at most: one error, at the third.
    let text = format!(
        "SECTIONS {{ .t : {{ *({}.a{}) }} }}",
        "SORT(".repeat(5_000),
        ")".repeat(5_000)
    );
    every_feature(text, 4, |an, file| {
        let errors = an.parse(file).errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].range, TextRange::new(30.into(), 34.into()));
    });
}

#[test]
fn nesting_beyond_the_limit() {
    for text in [
        format!("x = {}1{};", "(".repeat(100_000), ")".repeat(100_000)),
        format!("x = {}1;", "(".repeat(100_000)),
        format!("x = {}1;", "-".repeat(100_000)),
        format!("x = {}c;", "b ? ".repeat(100_000)),
        format!("SECTIONS {{ .t : {{ *({}", "SORT(".repeat(100_000)),
    ] {
        every_feature(text, 4, |an, file| {
            let too_deep = diagnostics(an, file)
                .into_iter()
                .filter(|d| d.message == "nesting is too deep")
                .count();
            assert_eq!(too_deep, 1);
        });
    }
}

/// The value of the assignment to `name`.
fn value_of(an: &Analysis, file: FileId, name: &str) -> Option<u64> {
    use syntax::ast::AstNode;
    let root = an.parse(file).syntax_node();
    let value = root
        .descendants()
        .filter_map(syntax::ast::Assignment::cast)
        .find(|a| a.target().is_some_and(|t| t.text() == name))?
        .value()?;
    eval(an, file, &value)
}

fn assignment_value(node: syntax::SyntaxNode) -> Option<syntax::ast::Expr> {
    use syntax::ast::AstNode;
    syntax::ast::Assignment::cast(node)?.value()
}
