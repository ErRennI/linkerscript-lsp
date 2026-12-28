//! Semantic tokens.

use std::path::PathBuf;

use crate::test_utils::{corpus, fixture};
use crate::{semantic_tokens, Analysis, TokenType};

use TokenType::{Comment, Function, Keyword, Number, Operator, Phdr, Region, Section, Symbol};

/// The text and type of each semantic token.
fn tokens(text: &str) -> Vec<(String, TokenType)> {
    let (an, file, _) = fixture(text);
    semantic_tokens(&an, file)
        .into_iter()
        .map(|(range, ty)| (an.file_text(file)[range].to_string(), ty))
        .collect()
}

fn owned(expected: &[(&str, TokenType)]) -> Vec<(String, TokenType)> {
    expected.iter().map(|&(s, t)| (s.to_string(), t)).collect()
}

#[test]
fn semantic_kinds() {
    let text = "MEMORY { RAM (rx) : ORIGIN = 0, LENGTH = 4K }\n\
                SECTIONS {\n\
                \x20 .text : ALIGN(4) {\n\
                \x20   *(.text*)\n\
                \x20   _etext = ALIGN(4);\n\
                \x20 } >RAM\n\
                }\n";
    assert_eq!(
        tokens(text),
        owned(&[
            ("MEMORY", Keyword),
            ("RAM", Region),
            ("rx", Keyword),
            ("ORIGIN", Keyword),
            ("=", Operator),
            ("0", Number),
            ("LENGTH", Keyword),
            ("=", Operator),
            ("4K", Number),
            ("SECTIONS", Keyword),
            (".text", Section),
            ("ALIGN", Keyword),
            ("4", Number),
            ("_etext", Symbol),
            ("=", Operator),
            ("ALIGN", Function),
            ("4", Number),
            (">", Operator),
            ("RAM", Region),
        ])
    );
}

#[test]
fn semantic_sections_phdrs_and_symbols() {
    let text = "PHDRS { text PT_LOAD; }\n\
                ENTRY(main)\n\
                SECTIONS {\n\
                \x20 .text : { KEEP(*(.init)) } :text :NONE\n\
                \x20 . = ADDR(.text) + SIZEOF_HEADERS;\n\
                \x20 x = CONSTANT(MAXPAGESIZE) ? -y : 1;\n\
                }\n";
    assert_eq!(
        tokens(text),
        owned(&[
            ("PHDRS", Keyword),
            ("text", Phdr),
            ("PT_LOAD", Keyword),
            ("ENTRY", Keyword),
            ("main", Symbol),
            ("SECTIONS", Keyword),
            (".text", Section),
            ("KEEP", Keyword),
            ("text", Phdr),
            ("NONE", Keyword),
            (".", Symbol),
            ("=", Operator),
            ("ADDR", Function),
            (".text", Section),
            ("+", Operator),
            ("SIZEOF_HEADERS", Keyword),
            ("x", Symbol),
            ("=", Operator),
            ("CONSTANT", Function),
            ("MAXPAGESIZE", Keyword),
            ("?", Operator),
            ("-", Operator),
            ("y", Symbol),
            (":", Operator),
            ("1", Number),
        ])
    );
}

#[test]
fn semantic_quoted_names_take_the_kind_of_the_name() {
    let text = "MEMORY { \"CC RAM\" : ORIGIN = 0, LENGTH = 1K }\n\
                REGION_ALIAS(\"TEXT\", \"CC RAM\");\n\
                SECTIONS { \".a b\" : { } > \"CC RAM\" }\n\
                x = ORIGIN(\"CC RAM\") + SIZEOF(\".a b\");\n\
                ASSERT(x, \"message\")\n\
                OUTPUT_FORMAT(\"elf32-littlearm\")\n";
    let tokens = tokens(text);
    let kinds_of = |name: &str| -> Vec<TokenType> {
        tokens
            .iter()
            .filter(|(s, _)| s == name)
            .map(|&(_, t)| t)
            .collect()
    };
    assert_eq!(kinds_of("\"CC RAM\""), [Region; 4]);
    assert_eq!(kinds_of("\"TEXT\""), [Region]);
    assert_eq!(kinds_of("\".a b\""), [Section; 2]);
    assert_eq!(kinds_of("\"message\""), [TokenType::String]);
    assert_eq!(kinds_of("\"elf32-littlearm\""), [TokenType::String]);
    assert_eq!(kinds_of("REGION_ALIAS"), [Keyword]);
    assert_eq!(kinds_of("ASSERT"), [Keyword]);
}

#[test]
fn semantic_patterns_have_no_tokens() {
    let text = "SECTIONS { .text : { *crt?.o(.text .text.*) EXCLUDE_FILE(*a.o) *(COMMON) } }\n\
                VERSION { V1 { global: foo*; local: *; }; }\n";
    assert_eq!(
        tokens(text),
        owned(&[
            ("SECTIONS", Keyword),
            (".text", Section),
            ("EXCLUDE_FILE", Keyword),
            ("VERSION", Keyword),
            ("global", Keyword),
            ("local", Keyword),
        ])
    );
}

#[test]
fn semantic_multi_line_tokens_are_split_per_line() {
    let text = "/* first\r\n   second */\nASSERT(1, \"a\nb\")\n";
    assert_eq!(
        tokens(text),
        owned(&[
            ("/* first", Comment),
            ("   second */", Comment),
            ("ASSERT", Keyword),
            ("1", Number),
            ("\"a", TokenType::String),
            ("b\"", TokenType::String),
        ])
    );
}

#[test]
fn semantic_tokens_on_unfinished_code() {
    let text = "SECTIONS {\n  .text : {\n    x = ALIGN(";
    assert_eq!(
        tokens(text),
        owned(&[
            ("SECTIONS", Keyword),
            (".text", Section),
            ("x", Symbol),
            ("=", Operator),
            ("ALIGN", Function),
        ])
    );
}

#[test]
fn semantic_tokens_are_sorted_single_line_and_disjoint() {
    for (name, text) in corpus() {
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from(format!("/corpus/{name}")), text.clone());
        let tokens = semantic_tokens(&an, file);
        assert!(tokens.len() > 20, "{name}: {} tokens", tokens.len());
        for pair in tokens.windows(2) {
            assert!(
                pair[0].0.end() <= pair[1].0.start(),
                "{name}: {pair:?} overlap or are out of order"
            );
        }
        for (range, ty) in tokens {
            let token = &text[range];
            assert!(!token.is_empty(), "{name}: empty {ty:?} token");
            assert!(
                !token.contains(['\n', '\r']),
                "{name}: {ty:?} token {token:?} spans lines"
            );
        }
    }
}

#[test]
fn semantic_quoted_segment_name_is_a_string() {
    // The first argument of SEGMENT_START names a segment, as in every
    // default GNU ld script; quoted, it is a string, not a keyword.
    let text = "SECTIONS { . = SEGMENT_START(\"text-segment\", 0x400000); }\n";
    let found = tokens(text);
    assert!(
        found.contains(&("\"text-segment\"".to_string(), TokenType::String)),
        "{found:?}"
    );
}

#[test]
fn semantic_splits_standalone_cr_lines() {
    let text = "/* first\rsecond */\rASSERT(1, \"a\rb\")\r";
    assert_eq!(
        tokens(text),
        owned(&[
            ("/* first", Comment),
            ("second */", Comment),
            ("ASSERT", Keyword),
            ("1", Number),
            ("\"a", TokenType::String),
            ("b\"", TokenType::String),
        ])
    );
}

#[test]
fn semantic_skips_unquoted_non_expression_literals() {
    let text = "ASSERT(1, /DISCARD/)\n\
                SECTIONS { .t : { ASCIZ 123 ASCIZ \"hi\" . = ASSERT(1, 42); } }\n";
    assert_eq!(
        tokens(text),
        owned(&[
            ("ASSERT", Keyword),
            ("1", Number),
            ("SECTIONS", Keyword),
            (".t", Section),
            ("ASCIZ", Keyword),
            ("ASCIZ", Keyword),
            ("\"hi\"", TokenType::String),
            (".", Symbol),
            ("=", Operator),
            ("ASSERT", Function),
            ("1", Number),
        ])
    );
}

#[test]
fn semantic_stray_memory_attr_letters_are_not_keywords() {
    // Stray single letters in error recovery should not be highlighted as keywords.
    assert_eq!(tokens("r w x a i l\n"), owned(&[]));
}
