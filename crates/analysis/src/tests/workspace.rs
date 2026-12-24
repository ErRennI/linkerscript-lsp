//! The commands that the workspace reads files and directories from are
//! found as a walk over all the nodes finds them.

use std::fs;
use std::path::Path;

use syntax::{FragmentKind, SyntaxKind, SyntaxNode};

use crate::workspace::include_and_search_dir_commands;

/// Checks the commands found in `root` against those of a walk over its
/// nodes. Returns how many there are.
fn check(root: &SyntaxNode) -> usize {
    let walked: Vec<SyntaxNode> = root
        .descendants()
        .filter(|node| {
            node.kind() == SyntaxKind::INCLUDE_CMD
                || (node.kind() == SyntaxKind::COMMAND
                    && node.first_token().is_some_and(|t| t.text() == "SEARCH_DIR"))
        })
        .collect();
    assert_eq!(include_and_search_dir_commands(root), walked, "{root:#?}");
    walked.len()
}

/// Every tree that `text` parses into: as a script and as each fragment,
/// with their subtrees, which start after the start of the text. Returns
/// how many commands were found in all.
fn check_all(text: &str) -> usize {
    let mut found = 0;
    for kind in [
        FragmentKind::Script,
        FragmentKind::MemoryBody,
        FragmentKind::SectionsBody,
        FragmentKind::OutputSectionBody,
    ] {
        let root = syntax::parse_fragment(text, kind).syntax_node();
        for node in root.descendants() {
            found += check(&node);
        }
    }
    found
}

#[test]
fn commands_are_found_as_a_walk_finds_them_in_the_corpus() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/tests/corpus");
    for entry in fs::read_dir(&dir).expect("corpus directory") {
        let text = fs::read_to_string(entry.expect("corpus entry").path()).expect("corpus file");
        check_all(&text);
    }
}

#[test]
fn commands_are_found_as_a_walk_finds_them_in_edge_cases() {
    let texts = [
        "",
        "INCLUDE",
        "INCLUDE a.ld",
        "SEARCH_DIR(lib) INCLUDE a.ld SEARCH_DIR(\"b c\")",
        "\u{feff}SEARCH_DIR(lib)",
        "MEMORY { INCLUDE m.ld R : ORIGIN = 0, LENGTH = 1K }",
        "SECTIONS { INCLUDE s.ld .t : { INCLUDE b.ld *(.t) } }",
        "SECTIONS { .t : { SEARCH_DIR(x) } }",
        "x = INCLUDE + SEARCH_DIR;",
        "SEARCH_DIR",
        "SEARCH_DIR(",
        "OUTPUT(SEARCH_DIR) INCLUDE",
        "INCLUDE é.ld\r\nSEARCH_DIR(ü) /* c",
        "}}} INCLUDE a ;; SEARCH_DIR(b)",
    ];
    let found: usize = texts.into_iter().map(check_all).sum();
    assert!(found > 100, "{found} commands found");
}
