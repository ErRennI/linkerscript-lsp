//! Folding ranges.

use crate::folding_ranges;
use crate::test_utils::fixture;

/// The text of each folding range.
fn folds(text: &str) -> Vec<String> {
    let (an, file, _) = fixture(text);
    folding_ranges(&an, file)
        .into_iter()
        .map(|range| an.file_text(file)[range].to_string())
        .collect()
}

#[test]
fn folding_sections_block() {
    let text = "SECTIONS {\n\
                \x20   .text : {\n\
                \x20       *(.text)\n\
                \x20   } >RAM\n\
                \x20   .data : { *(.data) }\n\
                }\n";
    assert_eq!(
        folds(text),
        [
            "{\n    .text : {\n        *(.text)\n    } >RAM\n    .data : { *(.data) }\n}",
            "{\n        *(.text)\n    }",
        ]
    );
}

#[test]
fn folding_every_kind_of_block() {
    let text = "MEMORY {\n  RAM : ORIGIN = 0, LENGTH = 1K\n}\n\
                PHDRS {\n  text PT_LOAD;\n}\n\
                VERSION {\n  V1 {\n    global: foo;\n  };\n}\n\
                SECTIONS {\n  OVERLAY : {\n    .a {\n      *(.a)\n    }\n  }\n}\n";
    let folds = folds(text);
    assert_eq!(folds.len(), 7, "{folds:#?}");
    assert!(folds.iter().all(|f| f.starts_with('{') && f.ends_with('}')));
    assert_eq!(folds[3], "{\n    global: foo;\n  }");
    assert_eq!(folds[6], "{\n      *(.a)\n    }");
}

#[test]
fn folding_multi_line_comments() {
    let text = "/* one line */\n/* two\n   lines */\nENTRY(main) /* x */\n";
    assert_eq!(folds(text), ["/* two\n   lines */"]);
}

#[test]
fn folding_skips_single_line_blocks() {
    assert!(folds("SECTIONS { .text : { *(.text) } }\n").is_empty());
}

#[test]
fn folding_unclosed_block_ends_at_its_last_token() {
    let text = "SECTIONS {\n  .text : {\n    *(.text)\n\n";
    assert_eq!(
        folds(text),
        ["{\n  .text : {\n    *(.text)", "{\n    *(.text)"]
    );
}

#[test]
fn folding_handles_standalone_cr_line_endings() {
    let text = "SECTIONS {\r  .text : {\r    *(.text)\r  }\r}\r/* a\rb */\r";
    assert_eq!(
        folds(text),
        [
            "{\r  .text : {\r    *(.text)\r  }\r}",
            "{\r    *(.text)\r  }",
            "/* a\rb */",
        ]
    );
}
