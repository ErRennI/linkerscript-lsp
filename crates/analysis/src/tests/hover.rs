//! Hover.

use crate::hover;
use crate::test_utils::{fixture, multi_fixture_with_cursor};

/// The hover at `$0` in `text`.
fn at(text: &str) -> Option<(String, String)> {
    let (an, file, offset) = fixture(text);
    let result = hover(&an, file, offset)?;
    let shown = an.file_text(file)[result.range].to_string();
    Some((shown, result.markdown))
}

#[track_caller]
fn md(text: &str) -> String {
    at(text).unwrap_or_else(|| panic!("{text:?}: no hover")).1
}

const MEM: &str = "MEMORY { RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }\n";

#[test]
fn hover_function_doc() {
    let (shown, md) = at("x = AL$0IGN(4);").unwrap();
    assert_eq!(shown, "ALIGN");
    assert!(
        md.starts_with("```ld\nALIGN(align)\nALIGN(exp, align)\n```"),
        "{md}"
    );
    assert!(md.contains(crate::docs::lookup("ALIGN").unwrap().doc));
}

#[test]
fn hover_command_and_section_keyword() {
    assert!(md("ENT$0RY(main)").contains("ENTRY("));
    assert!(md("SECTIONS { .text : { KE$0EP(*(.isr)) } }").contains("KEEP("));
}

#[test]
fn hover_region_shows_end() {
    let md = md(&format!("{MEM}SECTIONS {{ .text : {{ }} > R$0AM }}"));
    assert!(
        md.contains("origin 0x20000000 · length 128 KiB · end 0x20020000"),
        "{md}"
    );
    assert!(md.contains("(rwx)"), "{md}");
}

#[test]
fn hover_region_lengths_use_exact_units() {
    let md1 = md("MEMORY { R$0 : ORIGIN = 0, LENGTH = 2M }");
    assert!(md1.contains("length 2 MiB"), "{md1}");
    let md2 = md("MEMORY { R$0 : ORIGIN = 0, LENGTH = 1500 }");
    assert!(md2.contains("length 1500 bytes"), "{md2}");
    let md3 = md("MEMORY { R$0 : ORIGIN = 0, LENGTH = 0 }");
    assert!(md3.contains("length 0 bytes"), "{md3}");
}

#[test]
fn hover_region_alias() {
    let md = md(&format!("{MEM}REGION_ALIAS(\"FL$0ASH\", RAM)"));
    assert!(md.contains("alias of RAM"), "{md}");
    assert!(md.contains("origin 0x20000000"), "{md}");
}

#[test]
fn hover_symbol_value() {
    let md = md(&format!(
        "{MEM}_estack = ORIGIN(RAM) + LENGTH(RAM);\nx = _est$0ack;"
    ));
    assert!(md.contains("= 0x20020000"), "{md}");
    assert!(md.contains("_estack = ORIGIN(RAM) + LENGTH(RAM);"), "{md}");
}

#[test]
fn hover_quoted_symbol() {
    let md = md("\"a b\" = 0x10;\nx = $0\"a b\" + 1;");
    assert!(md.contains("\"a b\" = 0x10;"), "{md}");
    assert!(md.contains("= 0x10"), "{md}");
}

#[test]
fn hover_symbol_definition_site() {
    let md = md(&format!("{MEM}_est$0ack = ORIGIN(RAM) + LENGTH(RAM);"));
    assert!(md.contains("= 0x20020000"), "{md}");
}

#[test]
fn hover_provide_default() {
    let md = md("PROVIDE(_stack = 0x1000);\nx = _st$0ack;");
    assert!(
        md.contains("PROVIDE default (an object file may override it)"),
        "{md}"
    );
    assert!(md.contains("0x1000"), "{md}");
}

#[test]
fn hover_symbol_without_value() {
    let md = md("x = . + 4;\ny = x$0;");
    assert!(!md.contains("= 0x"), "{md}");
    assert!(md.contains("x = . + 4;"), "{md}");
}

#[test]
fn glued_name_has_no_quotient() {
    // GNU ld 2.42 reads `y/2` as one symbol, which is not defined here.
    let glued = md("y = 8; x$0 = y/2;");
    assert!(!glued.contains("= 0x"), "{glued}");
    assert!(glued.contains("x = y/2;"), "{glued}");
    assert_eq!(at("y = 8; x = y/$02;"), None);
    // With spaces it is a division.
    let spaced = md("y = 8; x$0 = y / 2;");
    assert!(spaced.contains("= 0x4"), "{spaced}");
}

#[test]
fn hover_on_a_glued_name_is_that_of_the_whole_name() {
    // GNU ld 2.42 reads `SIZEOF_HEADERS/2` and `ALIGN/2` as symbols, not
    // as the keywords they start with (probe linkfail_glued_keywords): an
    // undefined one has no hover, and no keyword doc.
    for text in [
        "x = SIZEOF_HEA$0DERS/2;",
        "x = AL$0IGN/2;",
        "x = ALIGN/$02;",
        "SECTIONS { .t : { *(.text) } > RAM$0:text }",
    ] {
        assert_eq!(at(text), None, "{text}");
    }
    // A defined one shows its definition, and the hover covers all of it.
    for (text, name, def) in [
        ("y/2 = 4; x = y$0/2;", "y/2", "y/2 = 4;"),
        ("y/2 = 4; x = y/$02;", "y/2", "y/2 = 4;"),
        ("y$0/2 = 4; x = y/2;", "y/2", "y/2 = 4;"),
        ("ALIGN/2 = 4; x = AL$0IGN/2;", "ALIGN/2", "ALIGN/2 = 4;"),
        (
            "SIZEOF_HEADERS/2 = 4; x = SIZEOF_HEA$0DERS/2;",
            "SIZEOF_HEADERS/2",
            "SIZEOF_HEADERS/2 = 4;",
        ),
    ] {
        let (shown, md) = at(text).unwrap_or_else(|| panic!("{text:?}: no hover"));
        assert_eq!(shown, name, "{text}");
        assert!(md.contains(def), "{text}: {md}");
    }
}

#[test]
fn hover_known_runtime_symbol() {
    let md = md("EXTERN(x);\nPROVIDE(a = Defaul$0tHandler);");
    assert!(
        md.contains("defined in Rust code by `cortex-m-rt, riscv-rt`"),
        "{md}"
    );
}

#[test]
fn hover_known_symbol_also_defined_in_script() {
    let md = md("DefaultHandler = 0x10;\nx = Defaul$0tHandler;");
    let def = md.find("DefaultHandler = 0x10;").expect("definition first");
    let used = md.find("also uses it").expect("runtime note");
    assert!(def < used, "{md}");
    assert!(md.contains("cortex-m-rt"), "{md}");
}

#[test]
fn hover_section() {
    let md = md(&format!(
        "{MEM}SECTIONS {{ .te$0xt : {{ *(.text) }} > RAM AT> RAM }}"
    ));
    assert!(md.contains(".text"), "{md}");
    assert!(md.contains(">RAM"), "{md}");
    assert!(md.contains("AT>RAM") || md.contains("AT> RAM"), "{md}");
    assert!(!md.contains("*(.text)"), "{md}");
}

#[test]
fn hover_shows_the_wrapped_value() {
    // ld assigns 0xffffffffffffffff to `0 - 1` (nm on ld 2.42).
    let (_, md) = at("x = 0 $0- 1;").unwrap();
    assert!(md.contains("= 0xffffffffffffffff"), "{md}");
}

#[test]
fn hover_expression_value() {
    let (shown, md) = at("x = 0x$01000 + 4;").unwrap();
    assert_eq!(shown, "0x1000");
    assert!(md.contains("= 0x1000"), "{md}");
    let (shown, md) = at("x = 0x1000 $0+ 4;").unwrap();
    assert_eq!(shown, "+");
    assert!(md.contains("= 0x1004"), "{md}");
    assert_eq!(at("x = . $0+ 4;"), None);
    // An operator of a chain shows the value of the whole chain.
    let (shown, md) = at("x = 1 $0+ 2 - 3 + 4;").unwrap();
    assert_eq!(shown, "+");
    assert!(md.contains("= 0x4"), "{md}");
    let (_, md) = at("x = $0+5;").unwrap();
    assert!(md.contains("= 0x5"), "{md}");
}

#[test]
fn hover_phdr() {
    let md = md("PHDRS { te$0xt PT_LOAD FLAGS(5); }");
    assert!(md.contains("text PT_LOAD"), "{md}");
}

#[test]
fn hover_include_path() {
    let (an, file, offset) = multi_fixture_with_cursor(
        "//- /main.ld\nINCLUDE \"in$0c.ld\"\nINCLUDE missing.ld\n//- /inc.ld\nx = 1;\n",
    );
    let r = hover(&an, file, offset).unwrap();
    assert!(r.markdown.contains("/fixture/inc.ld"), "{}", r.markdown);

    let md = md("INCLUDE miss$0ing.ld");
    assert!(md.contains("not found"), "{md}");
}

#[test]
fn hover_unknown_none() {
    assert_eq!(at("x = fo$0o;"), None);
    assert_eq!(at("x = 1;$0 \n"), None);
    assert_eq!(at("/* AL$0IGN */ x = 1;"), None);
    assert_eq!(at("x = 1;  $0  y = 2;"), None);
    assert_eq!(at("x = 1; $0"), None);
}

#[test]
fn hover_memory_attrs() {
    let (shown, md) = at("MEMORY { R ($0rx) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "r");
    assert!(md.contains("Read-only"), "{md}");

    let (shown, md) = at("MEMORY { R (r$0x) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "x");
    assert!(md.contains("Executable"), "{md}");

    let (shown, md) = at("MEMORY { R (r$0wx) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "w");
    assert!(md.contains("Read/write"), "{md}");

    let (shown, md) = at("MEMORY { R ($0R) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "R");
    assert!(md.contains("Read-only"), "{md}");

    let (shown, md) = at("MEMORY { R (r$0!w) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "!");
    assert!(md.contains("Inverts"), "{md}");

    let (shown, md) = at("MEMORY { R (r!$0w) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "w");
    assert!(md.contains("Read/write"), "{md}");

    let (shown, md) = at("MEMORY { R ($0l) : ORIGIN = 0, LENGTH = 1 }").unwrap();
    assert_eq!(shown, "l");
    assert!(md.contains("initialized sections"), "{md}");
}

#[test]
fn hover_does_not_evaluate_non_expression_literals() {
    assert_eq!(at("SECTIONS { .t : { ASCIZ 1$023 } }"), None);
    assert_eq!(at("ASSERT(1, 4$02)"), None);
    assert_eq!(at("SECTIONS { . = ASSERT(1, 4$02); }"), None);
    let (_, md) = at("ASSERT($01, 42)").unwrap();
    assert!(md.contains("= 0x1"), "{md}");
}

#[test]
fn hover_ref_takes_precedence_over_keyword_doc() {
    let out =
        md("MEMORY { NOLOAD : ORIGIN = 0x1000, LENGTH = 1K }\nSECTIONS { .t : {} >NOL$0OAD }");
    assert!(out.contains("origin 0x1000"), "{out}");
    assert!(!out.contains("(NOLOAD)"), "{out}");

    let out = md("SECTIONS { COPY : { *(.text) } }\nx = SIZEOF(CO$0PY);");
    assert!(out.contains("```ld\nCOPY\n```"), "{out}");
    assert!(!out.contains("(COPY)"), "{out}");
}

#[test]
fn hover_section_preserves_ternary_and_colons_in_header() {
    let out = md("a = 1;\nSECTIONS { .te$0xt (a ? 0x1000 : 0x2000) : { *(.text) } }");
    assert!(out.contains(".text (a ? 0x1000 : 0x2000)"), "{out}");

    let out = md("SECTIONS { \".fo$0o:bar\" : { *(.text) } }");
    assert!(out.contains("\".foo:bar\""), "{out}");

    let out = md("SECTIONS { .te$0xt /* a:b */ : { *(.text) } }");
    assert!(out.contains(".text /* a:b */"), "{out}");
}
