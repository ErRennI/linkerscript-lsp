//! Document and workspace symbols.

use crate::test_utils::{fixture, multi_fixture};
use crate::{document_symbols, workspace_symbols, DocumentSymbol, SymbolKind};

use SymbolKind::*;

/// `name:kind[children]` of each symbol, nested.
fn outline(symbols: &[DocumentSymbol]) -> String {
    symbols
        .iter()
        .map(|s| {
            let children = if s.children.is_empty() {
                String::new()
            } else {
                format!("[{}]", outline(&s.children))
            };
            format!("{}:{:?}{children}", s.name, s.kind)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const SCRIPT: &str = "ENTRY(main)\n\
    top = 1;\n\
    MEMORY {\n\
        RAM : ORIGIN = 0, LENGTH = 1K\n\
        \"CC\" : ORIGIN = 4K, LENGTH = 1K\n\
    }\n\
    PHDRS { text PT_LOAD; }\n\
    SECTIONS {\n\
        . = 0;\n\
        .text : { _stext = .; *(.text) PROVIDE(_etext = .); } > RAM\n\
        OVERLAY : { .ov1 { *(.ov1) } .ov2 { v = 1; } }\n\
    }\n\
    VERSION { V1 { global: foo; }; }\n";

#[test]
fn document_symbols_tree() {
    let (an, file, _) = fixture(SCRIPT);
    let symbols = document_symbols(&an, file);
    assert_eq!(
        outline(&symbols),
        "top:Symbol MEMORY:Block[RAM:Region CC:Region] PHDRS:Block[text:Phdr] \
         SECTIONS:Block[.text:Section[_stext:Symbol _etext:Symbol] \
         OVERLAY:Block[.ov1:Section .ov2:Section[v:Symbol]]] VERSION:Block[V1:VersionNode]"
    );
    let text = an.file_text(file);
    let ram = &symbols[1].children[0];
    assert_eq!(&text[ram.selection_range], "RAM");
    assert_eq!(&text[ram.range], "RAM : ORIGIN = 0, LENGTH = 1K");
    let cc = &symbols[1].children[1];
    assert_eq!(&text[cc.selection_range], "\"CC\"");
    let etext = &symbols[3].children[0].children[1];
    assert_eq!(&text[etext.range], "PROVIDE(_etext = .);");
    assert_eq!(&text[etext.selection_range], "_etext");
    let memory = &symbols[1];
    assert_eq!(&text[memory.selection_range], "MEMORY");
    assert!(text[memory.range].starts_with("MEMORY {"));
    assert!(text[memory.range].ends_with('}'));
}

#[test]
fn outline_survives_unclosed_brace() {
    let (an, file, _) = fixture("SECTIONS {\n  .text : { *(.text\n  .data : { x = 1; }\n");
    let symbols = document_symbols(&an, file);
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].name, "SECTIONS");
    assert!(!symbols[0].children.is_empty());
}

#[test]
fn document_symbols_of_fragment_roots() {
    let (an, file) = multi_fixture(
        "//- /main.ld\nMEMORY { INCLUDE regions.ld }\n\
         //- /regions.ld\nRAM : ORIGIN = 0, LENGTH = 1K\nROM : ORIGIN = 4K, LENGTH = 1K\n",
    );
    let _ = file;
    let regions = an.file_for_path("/fixture/regions.ld".as_ref()).unwrap();
    assert_eq!(
        outline(&document_symbols(&an, regions)),
        "RAM:Region ROM:Region"
    );
}

#[test]
fn document_symbols_of_a_sections_fragment() {
    let (an, _) = multi_fixture(
        "//- /main.ld\nSECTIONS { INCLUDE secs.ld }\n\
         //- /secs.ld\n.text : { a = 1; }\n.data : { }\n",
    );
    let secs = an.file_for_path("/fixture/secs.ld".as_ref()).unwrap();
    assert_eq!(
        outline(&document_symbols(&an, secs)),
        ".text:Section[a:Symbol] .data:Section"
    );
}

#[test]
fn workspace_symbols_query() {
    let (an, _) = multi_fixture(
        "//- /a.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\nramp = 1;\n\
         //- /b.ld\nSECTIONS { .bss : { } .ram_code : { } }\nother = 2;\n",
    );
    let found = workspace_symbols(&an, "RAM");
    let mut names: Vec<_> = found.iter().map(|(n, k, _)| (n.as_str(), *k)).collect();
    names.sort_by_key(|n| n.0);
    assert_eq!(
        names,
        vec![(".ram_code", Section), ("RAM", Region), ("ramp", Symbol)]
    );
    assert_eq!(workspace_symbols(&an, "").len(), 5);
    assert!(workspace_symbols(&an, "zzz").is_empty());
}

#[test]
fn workspace_symbols_do_not_repeat_shared_definitions() {
    let (an, _) = multi_fixture(
        "//- /common.ld\nshared = 1;\n\
         //- /a.ld\nINCLUDE common.ld\n//- /b.ld\nINCLUDE common.ld\n",
    );
    assert_eq!(workspace_symbols(&an, "shared").len(), 1);
}

/// The output sections of the outline of `text`, and the errors of its
/// diagnostics.
fn sections_and_errors(text: &str) -> (Vec<String>, Vec<crate::Diagnostic>) {
    let (an, file, _) = fixture(text);
    let symbols = document_symbols(&an, file);
    let sections = symbols
        .iter()
        .filter(|s| s.name == "SECTIONS")
        .flat_map(|s| s.children.iter().map(|c| c.name.clone()))
        .collect();
    let errors = crate::diagnostics(&an, file)
        .into_iter()
        .filter(|d| d.severity == crate::Severity::Error)
        .collect();
    (sections, errors)
}

#[test]
fn half_typed_tail_keeps_next_section() {
    for tail in [">", "AT>", ":", "=", "AT("] {
        let text = format!("SECTIONS {{ .a : {{ *(.a) }} {tail}\n .b : {{ *(.b) }} }}");
        let (sections, errors) = sections_and_errors(&text);
        assert_eq!(sections, [".a", ".b"], "{tail}");
        assert_eq!(errors.len(), 1, "{tail}: {errors:?}");
        let first_line = text.find('\n').unwrap();
        assert!(
            usize::from(errors[0].range.end()) <= first_line,
            "{tail}: {errors:?}"
        );
    }
}

#[test]
fn unclosed_list_keeps_next_section() {
    let (sections, errors) = sections_and_errors("SECTIONS { .a : { *(.a\n .b 0x100 : { *(.b) } }");
    assert_eq!(sections, [".a", ".b"]);
    assert_eq!(errors.len(), 1, "{errors:?}");
}

#[test]
fn document_symbols_handles_region_alias_and_complex_bodies() {
    let (an, file, _) = fixture(
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n\
         REGION_ALIAS(\"DATA\", RAM);\n\
         SECTIONS {\n\
         \x20 .text (1 + 2) : {\n\
         \x20   KEEP(*(.isr_vector))\n\
         \x20   *(SORT_BY_NAME(.text.*))\n\
         \x20   LONG(0x1234)\n\
         \x20   PROVIDE_HIDDEN(__hidden = .);\n\
         \x20 } >RAM\n\
         }\n",
    );
    assert_eq!(
        outline(&document_symbols(&an, file)),
        "MEMORY:Block[RAM:Region] DATA:Region SECTIONS:Block[.text:Section[__hidden:Symbol]]"
    );
}
