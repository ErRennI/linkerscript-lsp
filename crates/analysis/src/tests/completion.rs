//! Completion: the context at the cursor and the candidates offered there.

use crate::test_utils::{fixture, multi_fixture_with_cursor};
use crate::{completion_word, completions, CompletionItem, CompletionKind};

fn complete(text: &str) -> Vec<CompletionItem> {
    let (an, file, offset) = fixture(text);
    completions(&an, file, offset)
}

fn complete_multi(text: &str) -> Vec<CompletionItem> {
    let (an, file, offset) = multi_fixture_with_cursor(text);
    completions(&an, file, offset)
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|i| i.label.as_str()).collect()
}

/// Asserts that the labels offered at `$0` in `text` are exactly
/// `expected`, in this order.
#[track_caller]
fn assert_labels(text: &str, expected: &[&str]) {
    let items = complete(text);
    assert_eq!(labels(&items), expected, "{text:?}");
}

/// Asserts that an item labeled `label` is offered at `$0` in `text`.
#[track_caller]
fn assert_contains(text: &str, label: &str) {
    let items = complete(text);
    assert!(
        items.iter().any(|i| i.label == label),
        "{text:?}: no {label:?} in {:?}",
        labels(&items)
    );
}

/// Asserts that no item labeled `label` is offered at `$0` in `text`.
#[track_caller]
fn assert_lacks(text: &str, label: &str) {
    let items = complete(text);
    assert!(
        items.iter().all(|i| i.label != label),
        "{text:?}: {label:?} offered in {:?}",
        labels(&items)
    );
}

/// The only item labeled `label` offered at `$0` in `text`.
#[track_caller]
fn item(text: &str, label: &str) -> CompletionItem {
    let items = complete(text);
    let mut found = items.iter().filter(|i| i.label == label);
    let first = found.next().cloned();
    assert!(found.next().is_none(), "{text:?}: {label:?} offered twice");
    first.unwrap_or_else(|| panic!("{text:?}: no {label:?} in {:?}", labels(&items)))
}

// Memory regions.

#[test]
fn regions_after_gt() {
    assert_labels(
        "MEMORY{RAM:o=0,l=1 FLASH:o=0,l=1} SECTIONS{.d:{} >$0}",
        &["FLASH", "RAM"],
    );
}

#[test]
fn regions_after_at_gt_incomplete() {
    assert_labels("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} AT>$0", &["RAM"]);
}

#[test]
fn regions_while_typing_a_name() {
    assert_labels(
        "MEMORY{RAM:o=0,l=1 ROM:o=0,l=1} SECTIONS{.d:{} >RA$0 }",
        &["RAM", "ROM"],
    );
    assert_labels(
        "MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} >RAM AT> R$0 }",
        &["RAM"],
    );
}

#[test]
fn regions_include_aliases() {
    assert_labels(
        "MEMORY{RAM:o=0,l=1} REGION_ALIAS(\"REGION_TEXT\", RAM) SECTIONS{.d:{} >$0}",
        &["RAM", "REGION_TEXT"],
    );
}

#[test]
fn regions_are_deduplicated() {
    assert_labels(
        "MEMORY{RAM:o=0,l=1} MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} >$0}",
        &["RAM"],
    );
}

#[test]
fn quoted_region_name_is_inserted_with_quotes() {
    let item = item("MEMORY{\"CC RAM\":o=0,l=1} SECTIONS{.d:{} >$0}", "CC RAM");
    assert_eq!(
        item,
        CompletionItem {
            label: "CC RAM".to_string(),
            kind: CompletionKind::Region,
            detail: None,
            insert_snippet: Some("\"CC RAM\"".to_string()),
        }
    );
    let plain = complete("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} >$0}");
    assert_eq!(plain[0].insert_snippet, None);
    assert_eq!(plain[0].kind, CompletionKind::Region);
}

#[test]
fn regions_in_origin_and_length() {
    assert_labels(
        "MEMORY{RAM:o=0,l=1} SECTIONS{.t:{}} x = ORIGIN($0",
        &["RAM"],
    );
    assert_labels(
        "MEMORY{RAM:o=0,l=1} SECTIONS{.t:{}} x = LENGTH(R$0);",
        &["RAM"],
    );
}

#[test]
fn regions_from_included_file() {
    let items = complete_multi(
        "//- /main.ld\nINCLUDE mem.ld\nSECTIONS { .t : {} > $0 }\n\
         //- /mem.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\n",
    );
    assert_eq!(labels(&items), ["FLASH"]);
}

// Names with ld's characters.

/// The name being typed at `$0` in `text`, which an accepted item replaces.
#[track_caller]
fn assert_word(text: &str, expected: &str) {
    let (an, file, offset) = fixture(text);
    let word = completion_word(&an, file, offset);
    assert_eq!(&an.file_text(file)[word], expected, "{text:?}");
    assert!(word.contains_inclusive(offset), "{text:?}: {word:?}");
}

const MINUS_REGIONS: &str = "MEMORY{RAM:o=0,l=1 RAM-2:o=1,l=1}";

#[test]
fn completes_region_with_minus() {
    for rest in [
        " SECTIONS{.d:{} >RAM-$0",
        " SECTIONS{.d:{} >RAM-$0 }",
        " SECTIONS{.d:{} >RAM AT>RAM-$0 }",
        // ld reads the argument as a name in commands: `-` is part of it.
        " x = ORIGIN(RAM-$0);",
        " x = LENGTH(RAM-$0",
    ] {
        let text = format!("{MINUS_REGIONS}{rest}");
        assert_contains(&text, "RAM-2");
        assert_word(&text, "RAM-");
    }
}

#[test]
fn completes_after_slash_in_pattern() {
    for (text, word) in [
        ("SECTIONS { .t : { build/$0 } }", "build/"),
        ("SECTIONS { .t : { *(.a) build/*$0 } }", "build/*"),
        ("SECTIONS { .t : { /$0 } }", "/"),
        ("SECTIONS { .t : { lib-$0", "lib-"),
    ] {
        assert_contains(text, "KEEP");
        assert_word(text, word);
    }
}

#[test]
fn a_glued_slash_in_an_expression_is_part_of_the_name() {
    // ld reads `y/` as one name: only what completes it is offered, not the
    // operands of a division.
    assert_labels("y = 1; x = y/$0", &[]);
    assert_labels("y = 1; x = y/$0;", &[]);
    assert_labels("y = 1; y/z = 2; x = y/$0;", &["y/z"]);
    assert_labels("y = 1; a~b = 2; x = a~$0", &["a~b"]);
    assert_word("y/z = 2; x = y/$0;", "y/");
    // With a space, `/` divides.
    assert_contains("y = 1; x = y / $0", "y");
    assert_word("y = 1; x = y / $0", "");
    // In a quoted name, `/` and `~` are no part of a name ld reads on.
    for text in [
        "\"y/z\" = 1; abc = 2;\nx = \"y/z\"$0;",
        "\"a~b\" = 1; abc = 2;\nx = \"a~b\"$0",
    ] {
        assert_contains(text, "abc");
    }
}

#[test]
fn completion_word_follows_the_lexer_mode() {
    // `-` is an operator in expressions, a name character in commands.
    assert_word("x = RAM-$0", "");
    assert_contains("RAM = 1; x = RAM-$0", "RAM");
    assert_word("x = RAM-$0;", "");
    assert_word("SECTIONS { .t : { } >$0 }", "");
    assert_word("SECTIONS { .t : { } > $0", "");
    assert_word("PROVIDE(_e$0", "_e");
    assert_word("x = SIZEOF(.te$0xt)", ".text");
    assert_word("SECTIONS { .t : { } >RA$0M-2 }", "RAM-2");
    assert_word("SECTIONS { .t : { } >RAM-2$0 }", "RAM-2");
    assert_word("SECTIONS {\r\n .t : { } >RAM-$0\r\n}\r\n", "RAM-");
    assert_word("SECTIONS { .t : { } >\"my reg$0", "\"my reg");
}

/// Asserts what accepting `label` at `$0` in `text` inserts: the label
/// itself for `None`.
#[track_caller]
fn assert_inserts(text: &str, label: &str, quoted: Option<&str>) {
    assert_eq!(
        item(text, label).insert_snippet.as_deref(),
        quoted,
        "{text:?}"
    );
}

#[test]
fn a_name_is_inserted_bare_where_ld_reads_it_bare() {
    for rest in [
        " SECTIONS{.d:{} >RAM-$0",
        " SECTIONS{.d:{} AT>RAM-$0",
        " x = ORIGIN(RAM-$0);",
        " x = LENGTH($0",
    ] {
        assert_inserts(&format!("{MINUS_REGIONS}{rest}"), "RAM-2", None);
    }
    assert_inserts("PHDRS{a-b PT_LOAD;} SECTIONS{.d:{} :$0", "a-b", None);
    // Names ld reads as numbers keep their quotes.
    for name in ["BBB", "FD-CAN", "$AB"] {
        let text = format!("MEMORY{{RAM:o=0,l=1 \"{name}\":o=1,l=1}} SECTIONS{{.d:{{}} >$0");
        let quoted = item(&text, name).insert_snippet;
        assert!(
            quoted.is_some_and(|q| q.starts_with('"')),
            "{name} is not quoted"
        );
    }
    // `-` is an operator in an expression.
    assert_inserts("\"a-b\" = 1; x = $0", "a-b", Some("\"a-b\""));
}

#[test]
fn completion_word_is_the_whole_name_at_the_cursor() {
    assert_word("SECTIONS { .data : { } >CC$0X }", "CCX");
    assert_word("SECTIONS { .data : { } >CC$0 }", "CC");
    assert_word("SECTIONS { .data : { } >CC$0) }", "CC");
    assert_word("SECTIONS { .data : { } >\"CC RAM\"$0 }", "\"CC RAM\"");
    assert_word("$0", "");
    // The cursor before a name is not in it.
    assert_word("$0CC", "");
}

#[test]
fn completion_word_stays_on_the_line_of_the_cursor() {
    assert_word("x = \"ab\ncd\"$0;", "cd\"");
    assert_word("x = \"ab\r\ncd\"$0;", "cd\"");
    assert_word("x = \"a$0b\ncd\";", "\"ab");
    assert_word("x = \"a$0b\r\ncd\";", "\"ab");
}

// Output sections.

#[test]
fn sections_in_sizeof() {
    assert_contains("SECTIONS{.text:{} x = SIZEOF($0", ".text");
}

#[test]
fn sections_in_section_functions() {
    let text = "SECTIONS{.text:{} .data:{} /DISCARD/:{*(.x)}} x = FUNC($0);";
    for func in ["ADDR", "SIZEOF", "LOADADDR", "ALIGNOF"] {
        assert_labels(&text.replace("FUNC", func), &[".data", ".text"]);
    }
    assert_labels(
        "SECTIONS{.text:{} .data:{} x = ADDR(.te$0) }",
        &[".data", ".text"],
    );
}

#[test]
fn section_name_needing_quotes() {
    let item = item(
        "SECTIONS{.note.gnu.build-id:{} x = SIZEOF($0",
        ".note.gnu.build-id",
    );
    assert_eq!(item.kind, CompletionKind::Section);
    // ld reads the argument of a section function as a name in commands.
    assert_eq!(item.insert_snippet, None);
    assert_inserts("SECTIONS{\"a b\":{} x = SIZEOF($0", "a b", Some("\"a b\""));
}

#[test]
fn section_types_after_paren() {
    let types = [
        "COPY", "DSECT", "INFO", "NOLOAD", "OVERLAY", "READONLY", "TYPE",
    ];
    assert_labels("SECTIONS{ .d ($0 }", &types);
    assert_labels("SECTIONS{ .d (NO$0) : {} }", &types);
    assert_labels("SECTIONS{ .d ( $0", &types);
}

// Segments.

#[test]
fn phdrs_after_section_colon() {
    let phdrs = "PHDRS{text PT_LOAD; data PT_LOAD;}";
    assert_labels(
        &format!("{phdrs} SECTIONS{{.t:{{}} :$0}}"),
        &["data", "text"],
    );
    assert_labels(
        &format!("{phdrs} MEMORY{{RAM:o=0,l=1}} SECTIONS{{.t:{{}} >RAM :te$0"),
        &["data", "text"],
    );
    assert_labels(
        &format!("{phdrs} SECTIONS{{.t:{{}} :text :$0 }}"),
        &["data", "text"],
    );
}

#[test]
fn no_phdrs_after_the_colon_before_the_body() {
    assert_lacks("PHDRS{text PT_LOAD;} SECTIONS{.t :$0", "text");
    assert_lacks("PHDRS{text PT_LOAD;} SECTIONS{.t : $0 {} }", "text");
}

// Expressions.

#[test]
fn symbols_in_expr() {
    assert_contains("_estack = 1; SECTIONS{ x = $0 }", "_estack");
}

#[test]
fn expr_offers_functions_symbols_and_dot() {
    let text = "a = 1; SECTIONS{ .t : { b = 2; } x = $0 }";
    for label in ["ALIGN", "SIZEOF", "ORIGIN", "DEFINED", ".", "a", "b", "x"] {
        assert_contains(text, label);
    }
    for label in ["KEEP", "SECTIONS", "ENTRY", ".t"] {
        assert_lacks(text, label);
    }
    assert_eq!(item(text, "ALIGN").kind, CompletionKind::Function);
    assert_eq!(
        item(text, "ALIGN").detail.as_deref(),
        Some("ALIGN(align)\nALIGN(exp, align)")
    );
    assert_eq!(item(text, "a").kind, CompletionKind::Symbol);
    assert_eq!(item(text, "a").insert_snippet, None);
}

#[test]
fn expr_positions() {
    for text in [
        "a = 1; x = 1 + $0",
        "a = 1; x = -$0",
        "a = 1; x = c ? $0",
        "a = 1; x = c ? 1 : $0",
        "a = 1; x = ($0",
        "a = 1; x = MAX(1, $0",
        "a = 1; x += $0",
        "a = 1; SECTIONS { .t : AT($0) {} }",
        "a = 1; SECTIONS { .t : ALIGN($0) {} }",
        "a = 1; SECTIONS { .t : { LONG($0) } }",
        "a = 1; SECTIONS { .t : { FILL($0) } }",
        "a = 1; SECTIONS { .t : {} = $0 }",
        "a = 1; ASSERT($0",
        "a = 1; MEMORY { RAM : ORIGIN = $0 }",
        "a = 1; SECTIONS { PROVIDE(b = $0); }",
        "a = 1; x = a$0",
    ] {
        assert_contains(text, "a");
        assert_contains(text, "ALIGN");
    }
}

#[test]
fn symbols_are_deduplicated() {
    let items = complete("a = 1; a = 2; x = $0");
    assert_eq!(items.iter().filter(|i| i.label == "a").count(), 1);
}

#[test]
fn half_typed_symbol_is_not_offered() {
    assert_lacks("SECTIONS{ x = _es$0 }", "_es");
}

#[test]
fn symbols_from_included_file() {
    let items = complete_multi(
        "//- /main.ld\nINCLUDE syms.ld\nx = $0;\n\
         //- /syms.ld\n_estack = 1;\n",
    );
    assert!(labels(&items).contains(&"_estack"), "{:?}", labels(&items));
}

#[test]
fn constant_names() {
    assert_labels("x = CONSTANT($0", &["COMMONPAGESIZE", "MAXPAGESIZE"]);
}

#[test]
fn nothing_in_the_assert_message() {
    assert_labels("a = 1; ASSERT(a, $0", &[]);
}

#[test]
fn items_are_sorted_by_label() {
    let items = complete("zz = 1; aa = 1; x = $0");
    let labels = labels(&items);
    let mut sorted = labels.clone();
    sorted.sort();
    assert_eq!(labels, sorted);
}

// Top level.

#[test]
fn top_level_keywords() {
    assert_contains("$0", "SECTIONS");
    assert_contains("$0", "ENTRY");
}

#[test]
fn top_level_items() {
    for label in [
        "ENTRY",
        "INCLUDE",
        "INPUT",
        "GROUP",
        "OUTPUT_FORMAT",
        "OUTPUT_ARCH",
        "SEARCH_DIR",
        "REGION_ALIAS",
        "EXTERN",
        "INSERT",
        "PHDRS",
        "VERSION",
        "PROVIDE",
        "ASSERT",
        "MEMORY",
        "SECTIONS",
    ] {
        assert_contains("$0", label);
    }
    for label in ["KEEP", "ALIGN", "AS_NEEDED", "OVERLAY", "."] {
        assert_lacks("$0", label);
    }
    let entry = item("$0", "ENTRY");
    assert_eq!(entry.kind, CompletionKind::Keyword);
    assert_eq!(entry.detail.as_deref(), Some("ENTRY(symbol)"));
    assert_eq!(entry.insert_snippet, None);
}

#[test]
fn top_level_snippets() {
    assert_eq!(
        item("$0", "MEMORY"),
        CompletionItem {
            label: "MEMORY".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some(
                "MEMORY { name [(attr)] : ORIGIN = origin, LENGTH = len ... }".to_string()
            ),
            insert_snippet: Some(
                "MEMORY\n{\n\t${1:FLASH} (rx) : ORIGIN = ${2:0x08000000}, LENGTH = ${3:512K}\n}"
                    .to_string()
            ),
        }
    );
    let sections = item("$0", "SECTIONS");
    assert_eq!(sections.kind, CompletionKind::Snippet);
    assert_eq!(
        sections.insert_snippet.as_deref(),
        Some("SECTIONS\n{\n\t$0\n}")
    );
}

#[test]
fn top_level_between_commands() {
    for text in [
        "ENTRY(main)\n$0",
        "ENTRY(main)\nSE$0",
        "SE$0",
        "ENTRY(main);\n$0",
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n$0",
        "SECTIONS { .t : { *(.text) } }\n$0\nENTRY(main)",
        "INCLUDE other.ld\n$0",
        "x = 1;\n$0",
        "ASSERT(1, \"m\")\n$0",
    ] {
        assert_contains(text, "SECTIONS");
    }
}

#[test]
fn nothing_inside_a_command_or_block() {
    assert_labels("ENTRY($0", &[]);
    assert_labels("ENTRY(main $0", &[]);
    assert_labels("MEMORY { $0 }", &[]);
    assert_labels("MEMORY { RAM : ORIGIN = 0, LENGTH = 1K\n$0 }", &[]);
    assert_labels("PHDRS { $0 }", &[]);
    assert_labels("SECTIONS $0", &[]);
    assert_labels("ENTRY(main)\nSECTIONS $0 {}", &[]);
    assert_labels("ENTRY $0", &[]);
    assert_labels("INCLUDE $0", &[]);
}

// Inside `SECTIONS`.

#[test]
fn sections_level_items() {
    for text in [
        "SECTIONS{ $0 }",
        "SECTIONS{ .t : {} $0 }",
        "MEMORY{RAM:o=0,l=1} SECTIONS{ .t : {} >RAM $0 }",
        "SECTIONS{ x = 1; $0 }",
        "SECTIONS{ .t : {} .d$0 }",
    ] {
        for label in ["OVERLAY", "PROVIDE", "ASSERT", "INCLUDE", "/DISCARD/"] {
            assert_contains(text, label);
        }
        for label in ["KEEP", "SECTIONS", "MEMORY", "ALIGN"] {
            assert_lacks(text, label);
        }
    }
}

// Output section bodies.

#[test]
fn body_keywords() {
    assert_contains("SECTIONS{.t:{ $0 }}", "KEEP");
}

#[test]
fn body_items() {
    for text in [
        "SECTIONS{.t:{ $0 }}",
        "SECTIONS{.t:{ KE$0 }}",
        "SECTIONS{.t:{ *(.text) $0 }}",
        "SECTIONS{.t:{ . = ALIGN(4); $0 }}",
        "SECTIONS{.t:{ KEEP(*(.init)) $0 }}",
        "SECTIONS{.t:{ foo.o $0 }}",
    ] {
        for label in [
            "KEEP",
            "SORT",
            "SORT_BY_NAME",
            "SORT_BY_ALIGNMENT",
            "EXCLUDE_FILE",
            "BYTE",
            "SHORT",
            "LONG",
            "QUAD",
            "SQUAD",
            "FILL",
            "PROVIDE",
            "*(...)",
        ] {
            assert_contains(text, label);
        }
        for label in ["SECTIONS", "ENTRY", "OVERLAY", "ALIGN"] {
            assert_lacks(text, label);
        }
    }
}

#[test]
fn body_snippet() {
    assert_eq!(
        item("SECTIONS{.t:{ $0 }}", "*(...)"),
        CompletionItem {
            label: "*(...)".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("input section description".to_string()),
            insert_snippet: Some("*(${1:.text*})".to_string()),
        }
    );
    let keep = item("SECTIONS{.t:{ $0 }}", "KEEP");
    assert_eq!(keep.kind, CompletionKind::Keyword);
    assert_eq!(
        keep.detail.as_deref(),
        Some("KEEP(input section description)")
    );
}

#[test]
fn unclosed_body_still_completes() {
    assert_contains("SECTIONS { .text : { *(.text)\n  $0", "KEEP");
    assert_contains("SECTIONS { .a : { *(.text\n .b : { $0 } }\nx = 1;", "KEEP");
    assert_contains("SECTIONS { .a : { *(.text\n}\n.b : { $0", "KEEP");
}

#[test]
fn nothing_inside_unclosed_parentheses_of_a_body_item() {
    assert_lacks("SECTIONS{.t:{ KEEP(*(.text) $0", "KEEP");
    assert_lacks("SECTIONS{.t:{ *(.text $0", "KEEP");
}

// Fragments.

#[test]
fn memory_fragment_has_no_top_level() {
    assert_eq!(
        complete_multi("//- /main.ld\nMEMORY { INCLUDE mem.ld }\n//- /mem.ld\n$0"),
        []
    );
    assert_eq!(
        complete_multi(
            "//- /main.ld\nMEMORY { INCLUDE mem.ld }\n\
             //- /mem.ld\nRAM : ORIGIN = 0, LENGTH = 1K\n$0"
        ),
        []
    );
}

#[test]
fn sections_fragment_offers_sections_level_items() {
    let items = complete_multi(
        "//- /main.ld\nSECTIONS { INCLUDE secs.ld }\n\
         //- /secs.ld\n.text : { *(.text) }\n$0",
    );
    let labels = labels(&items);
    assert!(labels.contains(&"OVERLAY"), "{labels:?}");
    assert!(!labels.contains(&"SECTIONS"), "{labels:?}");
    assert!(!labels.contains(&"KEEP"), "{labels:?}");
}

#[test]
fn output_section_fragment_offers_body_items() {
    let items = complete_multi(
        "//- /main.ld\nSECTIONS { .text : { INCLUDE body.ld } }\n\
         //- /body.ld\n*(.text)\n$0",
    );
    let labels = labels(&items);
    assert!(labels.contains(&"KEEP"), "{labels:?}");
    assert!(!labels.contains(&"SECTIONS"), "{labels:?}");
    assert!(!labels.contains(&"OVERLAY"), "{labels:?}");
}

#[test]
fn first_word_of_a_new_file_is_completed_as_a_script() {
    for text in [
        "SE$0",
        "/* new */\nME$0\n",
        "S$0E",
        "SECTIONS$0",
        "ENTRY$0",
        "SECTIONS$0 ",
    ] {
        assert_contains(text, "SECTIONS");
        assert_contains(text, "MEMORY");
        assert_lacks(text, "KEEP");
    }
    // After the keyword, only its `{` or `(` may follow.
    assert_labels("SECTIONS $0", &[]);
    assert_labels("ENTRY $0", &[]);
}

#[test]
fn first_word_of_an_included_fragment_stays_in_the_fragment() {
    let items = complete_multi(
        "//- /main.ld\nSECTIONS { .text : { INCLUDE body.ld } }\n\
         //- /body.ld\nKE$0",
    );
    let labels = labels(&items);
    assert!(labels.contains(&"KEEP"), "{labels:?}");
    assert!(!labels.contains(&"SECTIONS"), "{labels:?}");
}

// Comments and strings.

#[test]
fn nothing_in_comments() {
    assert_labels("/* $0 */", &[]);
    assert_labels("/* unterminated $0", &[]);
    assert_labels("/*$0", &[]);
    assert_labels("a = 1; x = /* $0 */ 1;", &[]);
    assert_labels("SECTIONS{.t:{ /* KE$0 */ }}", &[]);
    // Right after a comment, its context applies.
    assert_contains("/* c */$0", "SECTIONS");
    assert_contains("a = 1; x = /* c */ $0", "a");
}

#[test]
fn nothing_in_hash_comments() {
    // A `#` comment runs to the end of the line, also after `*/`.
    assert_labels("# $0", &[]);
    assert_labels("a = 1; # SEC$0", &[]);
    assert_labels("# a */$0", &[]);
    assert_labels("SECTIONS{.t:{ # KE$0\n }}", &[]);
    // On the next line, the context applies again.
    assert_contains("# c\n$0", "SECTIONS");
}

#[test]
fn nothing_in_strings() {
    assert_labels("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} >\"RA$0", &[]);
    assert_labels("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} >\"R$0A\" }", &[]);
    assert_labels("ASSERT(1, \"x$0\")", &[]);
    assert_labels("ASSERT(1, \"$0", &[]);
}

#[test]
fn out_of_bounds_and_mid_utf8_offsets_do_not_panic() {
    let (an, file, _) = fixture("/* ğ */\nx = 1;\n");
    let past_eof = crate::TextSize::of(an.file_text(file)) + crate::TextSize::from(5);
    assert!(completions(&an, file, past_eof).is_empty());
    assert!(completion_word(&an, file, past_eof).is_empty());
    // Byte 4 is the second byte of `ğ` (UTF-8: 0xC4 0x9F at bytes 3..5).
    let mid_char = crate::TextSize::from(4);
    assert!(!an.file_text(file).is_char_boundary(4));
    assert!(completions(&an, file, mid_char).is_empty());
    assert!(completion_word(&an, file, mid_char).is_empty());
}

#[test]
fn command_region_alias_and_insert_completions() {
    assert_labels("main = 1; other = 2; ENTRY($0)", &["main", "other"]);
    assert_labels("main = 1; other = 2; ENTRY(main, $0)", &[]);
    assert_labels("a = 1; b = 2; EXTERN($0)", &["a", "b"]);
    assert_labels("a = 1; b = 2; EXTERN(a $0)", &["a", "b"]);
    assert_labels("a = 1; b = 2; EXTERN(a, $0)", &["a", "b"]);
    assert_labels(
        "SECTIONS { .a : {} .b : {} } NOCROSSREFS($0)",
        &[".a", ".b"],
    );
    assert_labels(
        "SECTIONS { .a : {} .b : {} } NOCROSSREFS(.a $0)",
        &[".a", ".b"],
    );
    assert_labels(
        "SECTIONS { .a : {} .b : {} } NOCROSSREFS_TO(.a $0)",
        &[".a", ".b"],
    );
    assert_labels("MEMORY { RAM : o = 0, l = 1 } REGION_ALIAS($0)", &[]);
    assert_labels(
        "MEMORY { RAM : o = 0, l = 1 } REGION_ALIAS(\"A\", $0)",
        &["RAM"],
    );
    assert_labels(
        "MEMORY { RAM : o = 0, l = 1 } REGION_ALIAS(\"A\", RAM, $0)",
        &[],
    );
    assert_labels(
        "SECTIONS { .a : {} .b : {} } INSERT AFTER $0",
        &[".a", ".b"],
    );
    assert_labels(
        "SECTIONS { .a : {} .b : {} } INSERT BEFORE .a$0",
        &[".a", ".b"],
    );
}

#[test]
fn defined_segment_start_and_single_arg_call_limits() {
    // `DEFINED(...)` offers only symbols, not builtins or `.`.
    assert_labels("sym = 1; x = DEFINED($0);", &["sym", "x"]);
    assert_labels("sym = 1; x = DEFINED(sym, $0);", &[]);
    // `SEGMENT_START` arg 0 is a segment name, arg 1 is an expression.
    assert_labels("sym = 1; x = SEGMENT_START($0, 0);", &[]);
    assert_contains("sym = 1; x = SEGMENT_START(\"text-segment\", $0);", "sym");
    assert_contains("sym = 1; x = SEGMENT_START(\"text-segment\", $0);", "ALIGN");
    // 1-arg calls offer nothing after a comma.
    assert_labels("MEMORY { RAM : o = 0, l = 1 } x = ORIGIN(RAM, $0);", &[]);
    assert_labels("x = CONSTANT(MAXPAGESIZE, $0);", &[]);
    assert_labels("SECTIONS { .t : {} } x = SIZEOF(.t, $0);", &[]);
    assert_labels("a = 1; x = ABSOLUTE(a, $0);", &[]);
}

#[test]
fn body_includes_asciz_and_linker_version() {
    assert_contains("SECTIONS { .t : { $0 } }", "ASCIZ");
    assert_contains("SECTIONS { .t : { $0 } }", "LINKER_VERSION");
}
