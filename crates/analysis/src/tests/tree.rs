//! The token lookups find what rowan's `token_at_offset` finds.

use std::fs;
use std::path::Path;

use syntax::{FragmentKind, SyntaxNode, TextSize};

use crate::tree::{left_token_at, right_token_at};

/// Checks both lookups against `token_at_offset` at every byte offset of
/// `node`, those inside a multi-byte character included.
fn check(node: &SyntaxNode) {
    let range = node.text_range();
    for offset in u32::from(range.start())..=u32::from(range.end()) {
        let offset = TextSize::from(offset);
        let found = node.token_at_offset(offset);
        assert_eq!(
            left_token_at(node, offset),
            found.clone().left_biased(),
            "left at {offset:?}"
        );
        assert_eq!(
            right_token_at(node, offset),
            found.right_biased(),
            "right at {offset:?}"
        );
    }
}

/// Every tree that `text` parses into: as a script and as each fragment.
fn trees(text: &str) -> Vec<SyntaxNode> {
    [
        FragmentKind::Script,
        FragmentKind::MemoryBody,
        FragmentKind::SectionsBody,
        FragmentKind::OutputSectionBody,
    ]
    .into_iter()
    .map(|kind| syntax::parse_fragment(text, kind).syntax_node())
    .collect()
}

#[test]
fn token_lookups_match_rowan_on_the_corpus() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/tests/corpus");
    for entry in fs::read_dir(&dir).expect("corpus directory") {
        let text = fs::read_to_string(entry.expect("corpus entry").path()).expect("corpus file");
        for root in trees(&text) {
            check(&root);
        }
    }
}

#[test]
fn token_lookups_match_rowan_on_edge_cases() {
    let texts = [
        "",
        " ",
        "x",
        "x = 1;",
        "\u{feff}x = 1;",
        "é = \"ç\"; /* ü",
        "SECTIONS { .text : { *(.te",
        "MEMORY { R (rwx) : ORIGIN = 0, LENGTH = 1K }\r\n# c\r\n",
        "INPUT(a.o b.o",
        "x = ((((1",
        "}}}",
        "@@@ ;;",
    ];
    for text in texts {
        for root in trees(text) {
            check(&root);
            // Subtrees too, which start after the start of the text.
            for node in root.descendants() {
                check(&node);
            }
        }
    }
}
