//! Signature help: the form of a call and the argument at the cursor.

use crate::docs;
use crate::test_utils::fixture;
use crate::{signature_help, SignatureHelp};

fn help(text: &str) -> Option<SignatureHelp> {
    let (an, file, offset) = fixture(text);
    signature_help(&an, file, offset)
}

#[track_caller]
fn some_help(text: &str) -> SignatureHelp {
    help(text).unwrap_or_else(|| panic!("{text:?}: no signature help"))
}

/// The label and active parameter of the help at `$0` in `text`.
#[track_caller]
fn check(text: &str, label: &str, active_param: u32) {
    let help = some_help(text);
    assert_eq!(
        (help.label.as_str(), help.active_param),
        (label, active_param),
        "{text:?}"
    );
}

/// The text of each parameter of `help`, as its ranges cut its label.
fn param_texts(help: &SignatureHelp) -> Vec<&str> {
    help.params.iter().map(|&r| &help.label[r]).collect()
}

#[test]
fn sig_help_align_second_param() {
    check("x = ALIGN(., $0", "ALIGN(exp, align)", 1);
}

#[test]
fn align_first_param_picks_the_one_argument_form() {
    let help = some_help("x = ALIGN($0");
    assert_eq!(help.label, "ALIGN(align)");
    assert_eq!(help.active_param, 0);
    assert_eq!(param_texts(&help), ["align"]);
    assert_eq!(help.doc, docs::lookup("ALIGN").unwrap().doc);
    check("x = ALIGN(4$0)", "ALIGN(align)", 0);
}

#[test]
fn params_are_ranges_in_the_label() {
    let help = some_help("x = ALIGN(., $0");
    assert_eq!(param_texts(&help), ["exp", "align"]);
    let help = some_help("OUTPUT_FORMAT(elf32-littlearm, $0");
    assert_eq!(help.label, "OUTPUT_FORMAT(default, big, little)");
    assert_eq!(param_texts(&help), ["default", "big", "little"]);
    assert_eq!(help.active_param, 1);
}

#[test]
fn closed_call() {
    check("x = MAX(a, b$0);", "MAX(exp1, exp2)", 1);
    check("x = MAX(a$0, b);", "MAX(exp1, exp2)", 0);
    check("x = MAX($0a, b);", "MAX(exp1, exp2)", 0);
    check("x = MAX(a, $0b);", "MAX(exp1, exp2)", 1);
    check("x = MAX(a, b $0);", "MAX(exp1, exp2)", 1);
}

#[test]
fn innermost_call_wins() {
    check("x = MAX(MIN(a, $0", "MIN(exp1, exp2)", 1);
    check("x = MAX(MIN(a, b), $0", "MAX(exp1, exp2)", 1);
    check("x = MAX(MIN(a, b)$0", "MAX(exp1, exp2)", 0);
    check("x = MAX((a + $0", "MAX(exp1, exp2)", 0);
    check("x = MAX(1, ORIGIN($0", "ORIGIN(memory)", 0);
}

#[test]
fn none_outside_of_parentheses() {
    assert_eq!(help("x = ALIGN(4)$0;"), None);
    assert_eq!(help("x = ALIGN$0(4);"), None);
    assert_eq!(help("x = $0"), None);
    assert_eq!(help("$0"), None);
    assert_eq!(help("x = (1 + $0"), None);
}

#[test]
fn none_in_an_undocumented_call() {
    assert_eq!(help("x = FOO($0"), None);
    assert_eq!(help("x = MAX(FOO($0"), None);
}

#[test]
fn none_in_a_comment() {
    assert_eq!(help("x = ALIGN(/* $0 */"), None);
}

#[test]
fn too_many_arguments_keep_the_longest_form() {
    check("x = MIN(a, b, $0", "MIN(exp1, exp2)", 2);
    check("x = ALIGN(a, b, $0", "ALIGN(exp, align)", 2);
}

#[test]
fn list_of_any_length_stays_on_its_last_param() {
    check("INPUT(a.o, b.o, $0", "INPUT(file, file, ...)", 2);
    check("INPUT(a.o, b.o, c.o, $0", "INPUT(file, file, ...)", 2);
    check("INPUT(a.o, $0", "INPUT(file, file, ...)", 1);
}

#[test]
fn assert_command_and_function() {
    check("ASSERT(. < 4, $0", "ASSERT(exp, message)", 1);
    check("SECTIONS { . = ASSERT($0", "ASSERT(exp, message)", 0);
    check("ASSERT(1, \"msg$0", "ASSERT(exp, message)", 1);
}

#[test]
fn commands() {
    check("ENTRY($0", "ENTRY(symbol)", 0);
    check("REGION_ALIAS(a, $0)", "REGION_ALIAS(alias, region)", 1);
    check("GROUP(a.a AS_NEEDED($0", "AS_NEEDED(file, file, ...)", 0);
    check("PROVIDE(x = $0);", "PROVIDE(symbol = expression)", 0);
}

#[test]
fn section_keywords() {
    check(
        "SECTIONS { .t : { KEEP($0 } }",
        "KEEP(input section description)",
        0,
    );
    check("SECTIONS { .t : AT($0) {} }", "AT(lma)", 0);
    check("SECTIONS { .t : ALIGN($0) {} }", "ALIGN(align)", 0);
    check("SECTIONS { .t : SUBALIGN($0) {} }", "SUBALIGN(align)", 0);
    check("SECTIONS { .t : { LONG($0) } }", "LONG(exp)", 0);
    check("SECTIONS { .t : { FILL($0) } }", "FILL(expression)", 0);
    check(
        "SECTIONS { .t : { *(SORT_BY_NAME($0)) } }",
        "SORT_BY_NAME(pattern)",
        0,
    );
    check(
        "SECTIONS { .t : { KEEP(*(.ctors) SORT($0",
        "SORT(pattern)",
        0,
    );
    check(
        "SECTIONS { .t : { EXCLUDE_FILE($0) *(.text) } }",
        "EXCLUDE_FILE(file ...)",
        0,
    );
}

#[test]
fn flags_bind_and_address_abbreviations() {
    check("PHDRS { text PT_LOAD FLAGS($0); }", "FLAGS(flags)", 0);
    check("SECTIONS { .t BIND($0) : {} }", "BIND(address)", 0);
    check("SECTIONS { .t o($0) : {} }", "ORIGIN(memory)", 0);
    check("SECTIONS { .t org($0) : {} }", "ORIGIN(memory)", 0);
    check("SECTIONS { .t l($0) : {} }", "LENGTH(memory)", 0);
    check("SECTIONS { .t len($0) : {} }", "LENGTH(memory)", 0);
    // Outside the start of an output section's address, `o(...)` is not valid.
    assert_eq!(help("x = o($0);"), None);
}

#[test]
fn space_separated_varargs_clamp_active_param() {
    for (text, label) in [
        ("EXTERN(a, b, $0)", "EXTERN(symbol symbol ...)"),
        (
            "NOCROSSREFS(.a, .b, $0)",
            "NOCROSSREFS(section section ...)",
        ),
        (
            "NOCROSSREFS_TO(.a, .b, $0)",
            "NOCROSSREFS_TO(to_section from_section ...)",
        ),
        (
            "SECTIONS { .t : { EXCLUDE_FILE(a.o, $0) *(.text) } }",
            "EXCLUDE_FILE(file ...)",
        ),
        (
            "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC, $0) *(.text) } }",
            "INPUT_SECTION_FLAGS(flag & !flag ...)",
        ),
    ] {
        let h = some_help(text);
        assert_eq!(h.label, label, "{text:?}");
        assert_eq!(h.active_param, 0, "{text:?}");
        assert!((h.active_param as usize) < h.params.len(), "{text:?}");
    }
}

#[test]
fn added_keyword_docs_and_section_keyword_arity() {
    for name in [
        "FLAGS",
        "FILEHDR",
        "BIND",
        "SPECIAL",
        "ASCIZ",
        "LINKER_VERSION",
        "AFTER",
        "BEFORE",
        "o",
        "org",
        "len",
    ] {
        assert!(docs::lookup(name).is_some(), "missing doc for {name}");
    }
    for name in [
        "KEEP",
        "SORT",
        "SORT_BY_NAME",
        "SORT_BY_ALIGNMENT",
        "SORT_BY_INIT_PRIORITY",
        "SORT_NONE",
        "REVERSE",
    ] {
        let doc = docs::lookup(name).expect(name);
        assert_eq!((doc.min_args, doc.max_args), (1, 1), "{name}");
    }
}
