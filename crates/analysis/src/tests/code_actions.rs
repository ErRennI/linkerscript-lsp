//! Quick fixes.

use crate::test_utils::{fixture, multi_fixture};
use crate::{code_actions, diagnostics, CodeAction, TextRange, TextSize};

/// The quick fixes anywhere in `text`.
fn actions(text: &str) -> Vec<CodeAction> {
    let (an, file, _) = fixture(text);
    code_actions(
        &an,
        file,
        TextRange::up_to(TextSize::of(an.file_text(file))),
    )
}

fn titles(actions: &[CodeAction]) -> Vec<&str> {
    actions.iter().map(|a| a.title.as_str()).collect()
}

/// `text` with the only edit of `action` made.
fn apply(text: &str, action: &CodeAction) -> String {
    let [edit] = action.edits.as_slice() else {
        panic!("{:?}", action.edits);
    };
    let mut text = text.to_string();
    text.replace_range(std::ops::Range::<usize>::from(edit.range), &edit.new_text);
    text
}

/// The only fix of `text`: it is titled `title`, and making it gives
/// `fixed`, which has no diagnostic.
#[track_caller]
fn assert_fix(text: &str, title: &str, fixed: &str) {
    let found = actions(text);
    assert_eq!(titles(&found), [title], "{text:?}");
    let got = apply(text, &found[0]);
    assert_eq!(got, fixed);
    let (an, file, _) = fixture(&got);
    assert_eq!(diagnostics(&an, file), [], "{got:?}");
}

#[test]
fn did_you_mean_region() {
    let text = "MEMORY { RAM : o = 0, l = 1 } SECTIONS { .t : {} >RAN }";
    assert_fix(
        text,
        "Change to `RAM`",
        "MEMORY { RAM : o = 0, l = 1 } SECTIONS { .t : {} >RAM }",
    );
    let action = &actions(text)[0];
    assert_eq!(action.diagnostic_code, "undefined-region");
    assert_eq!(&text[action.diagnostic_range], "RAN");
}

#[test]
fn no_suggestion_when_far() {
    let text = "MEMORY { RAM : o = 0, l = 1 } SECTIONS { .t : {} >XYZQ }";
    assert_eq!(titles(&actions(text)), Vec::<&str>::new());
}

#[test]
fn did_you_mean_phdr() {
    assert_fix(
        "PHDRS { text PT_LOAD; } SECTIONS { .t : {} :txt }",
        "Change to `text`",
        "PHDRS { text PT_LOAD; } SECTIONS { .t : {} :text }",
    );
}

#[test]
fn did_you_mean_symbol() {
    assert_fix(
        "_stack_top = 8; x = _stack_tpo;",
        "Change to `_stack_top`",
        "_stack_top = 8; x = _stack_top;",
    );
}

#[test]
fn did_you_mean_section() {
    for func in ["ADDR", "SIZEOF", "LOADADDR", "ALIGNOF"] {
        let text = format!("SECTIONS {{ .data : {{}} x = {func}(.dat); }}");
        let fixed = format!("SECTIONS {{ .data : {{}} x = {func}(.data); }}");
        assert_fix(&text, "Change to `.data`", &fixed);
    }
}

#[test]
fn at_most_three_suggestions_by_distance_then_name() {
    // Distances from `region_x`: `region_x1` 1, `region_y` 1, `region_a` 1,
    // `region_yz` 2, `Region_X` 2 (names are case sensitive).
    let text = "MEMORY {
        region_yz : o = 0, l = 1
        region_y : o = 0, l = 1
        region_x1 : o = 0, l = 1
        Region_X : o = 0, l = 1
        region_a : o = 0, l = 1
    }
    SECTIONS { .t : {} >region_x }";
    assert_eq!(
        titles(&actions(text)),
        [
            "Change to `region_a`",
            "Change to `region_x1`",
            "Change to `region_y`"
        ]
    );
}

#[test]
fn a_distance_over_a_third_of_the_length_is_too_far() {
    // Five characters allow one edit, six allow two.
    assert_eq!(actions("abcde = 1; x = abcxy;"), []);
    assert_eq!(
        titles(&actions("abcdef = 1; x = abcdxy;")),
        ["Change to `abcdef`"]
    );
    // Characters count, not bytes.
    assert_eq!(
        actions("MEMORY { \"ğğğ\" : o = 0, l = 1 } x = ORIGIN(\"ğab\");"),
        []
    );
}

#[test]
fn only_the_use_at_fault_changes_and_quotes_stay() {
    assert_fix(
        "MEMORY { RAM : o = 0, l = 1 } x = ORIGIN(\"RAN\"); y = ORIGIN(RAM);",
        "Change to `RAM`",
        "MEMORY { RAM : o = 0, l = 1 } x = ORIGIN(\"RAM\"); y = ORIGIN(RAM);",
    );
}

#[test]
fn a_name_that_needs_quotes_gets_them() {
    assert_fix(
        "\"top-end\" = 1; x = topend;",
        "Change to `top-end`",
        "\"top-end\" = 1; x = \"top-end\";",
    );
}

#[test]
fn the_definition_around_the_use_is_not_suggested() {
    assert_eq!(actions("count = counts + 1;"), []);
    assert_eq!(
        actions("MEMORY { RAM : o = 0, l = 1 } REGION_ALIAS(\"RAM1\", RAM2)")
            .iter()
            .map(|a| a.title.clone())
            .collect::<Vec<_>>(),
        ["Change to `RAM`"]
    );
}

#[test]
fn dot_and_discard_are_not_suggested() {
    assert_eq!(actions("SECTIONS { . = 8; x = a; }"), []);
    assert_eq!(
        actions("SECTIONS { /DISCARD/ : { *(.a) } x = ADDR(\"/DISCARD\"); }"),
        []
    );
}

#[test]
fn glued_names_get_no_change_to() {
    assert_eq!(actions("y = 8; y2 = 1; x = y/2;"), []);
}

#[test]
fn only_actions_of_diagnostics_in_the_range() {
    let text = "MEMORY { RAM : o = 0, l = 1 }\nSECTIONS {\n.a : {} >RAN\n.b : {} >RAMM\n}\n";
    let (an, file, _) = fixture(text);
    let at = |needle: &str| TextSize::try_from(text.find(needle).unwrap()).unwrap();
    for (range, expected) in [
        (TextRange::empty(at("RAN")), 1),
        // At the end of the name.
        (TextRange::empty(at("RAN") + TextSize::from(3)), 1),
        (TextRange::empty(at(".b")), 0),
        (TextRange::new(at("RAN"), at("RAMM") + TextSize::from(1)), 2),
    ] {
        assert_eq!(code_actions(&an, file, range).len(), expected, "{range:?}");
    }
}

#[test]
fn suggestions_come_from_the_include_closure() {
    let (an, file) = multi_fixture(
        "//- /main.ld
INCLUDE mem.ld
SECTIONS { .t : {} >RAN }
//- /mem.ld
MEMORY { RAM : o = 0, l = 1 }
",
    );
    let found = code_actions(
        &an,
        file,
        TextRange::up_to(TextSize::of(an.file_text(file))),
    );
    assert_eq!(titles(&found), ["Change to `RAM`"]);
    assert_eq!(found[0].edits[0].file, file);
}

/// The titles of the fixes of `text` once its `@` is `func(.dat)`.
fn section_titles(text: &str, func: &str) -> Vec<String> {
    let text = text.replace('@', &format!("{func}(.dat)"));
    actions(&text).into_iter().map(|a| a.title).collect()
}

const SECTION_FUNCS: [&str; 4] = ["ADDR", "LOADADDR", "SIZEOF", "ALIGNOF"];

#[test]
fn a_section_address_is_not_offered_a_section_ld_has_not_placed() {
    // ld needs the address or load address there when it reads the header.
    for header in [
        ".data @ + 8 : {}",
        ".data ALIGN(@, 8) : {}",
        ".data (@) : {}",
        ".data @ (NOLOAD) : {}",
        ".data : SUBALIGN(@) {}",
        "OVERLAY @ : { .data {} }",
        "OVERLAY : SUBALIGN(@) { .data {} }",
    ] {
        for func in ["ADDR", "LOADADDR"] {
            // The section itself.
            let own = format!("SECTIONS {{ {header} }}");
            assert_eq!(section_titles(&own, func), Vec::<String>::new(), "{own}");
            // A later one.
            let later = format!(
                "SECTIONS {{ {} .data : {{}} }}",
                header.replace(".data", ".text")
            );
            assert_eq!(
                section_titles(&later, func),
                Vec::<String>::new(),
                "{later}"
            );
            // An earlier one.
            let earlier = format!(
                "SECTIONS {{ .data : {{}} {} }}",
                header.replace(".data", ".text")
            );
            assert_eq!(
                section_titles(&earlier, func),
                ["Change to `.data`"],
                "{earlier}"
            );
        }
        for func in ["SIZEOF", "ALIGNOF"] {
            let own = format!("SECTIONS {{ {header} }}");
            assert_eq!(section_titles(&own, func), ["Change to `.data`"], "{own}");
        }
    }
}

#[test]
fn a_load_address_is_offered_the_sections_ld_has_placed() {
    for (own, later) in [
        (
            "SECTIONS { .data : AT(@) {} }",
            "SECTIONS { .text : AT(@) {} .data : {} }",
        ),
        (
            "SECTIONS { OVERLAY : AT(@) { .data {} } }",
            "SECTIONS { OVERLAY : AT(@) { .text {} } .data : {} }",
        ),
    ] {
        assert_eq!(section_titles(own, "ADDR"), ["Change to `.data`"]);
        assert_eq!(section_titles(own, "LOADADDR"), Vec::<String>::new());
        for func in ["ADDR", "LOADADDR"] {
            assert_eq!(section_titles(later, func), Vec::<String>::new());
        }
        for func in ["SIZEOF", "ALIGNOF"] {
            assert_eq!(section_titles(later, func), ["Change to `.data`"]);
        }
    }
}

#[test]
fn no_section_is_offered_where_ld_takes_no_section_function() {
    for text in [
        "SECTIONS { .data : {} .text : ALIGN(@) {} }",
        "SECTIONS { .data : {} .text : {} =@ }",
        "SECTIONS { .data : {} OVERLAY : { .text {} =@ } }",
    ] {
        for func in SECTION_FUNCS {
            assert_eq!(section_titles(text, func), Vec::<String>::new(), "{text}");
        }
    }
}

#[test]
fn every_section_is_offered_in_bodies_and_assignments() {
    for text in [
        "SECTIONS { .text : { x = @; } .data : {} }",
        "SECTIONS { x = @; .data : {} }",
        "SECTIONS { .text : { LONG(@) FILL(@) } .data : {} }",
    ] {
        let fills = text.matches('@').count();
        for func in SECTION_FUNCS {
            assert_eq!(
                section_titles(text, func),
                vec!["Change to `.data`"; fills],
                "{text}"
            );
        }
    }
}

#[test]
fn an_earlier_section_of_an_included_file_is_offered() {
    let (an, file) = multi_fixture(
        "//- /main.ld
SECTIONS { INCLUDE first.ld .text ADDR(.dat) : {} INCLUDE last.ld }
//- /first.ld
.data : {}
//- /last.ld
.datb : {}
",
    );
    let found = code_actions(
        &an,
        file,
        TextRange::up_to(TextSize::of(an.file_text(file))),
    );
    assert_eq!(titles(&found), ["Change to `.data`"]);
}

#[test]
fn names_ld_reads_whole_stay_unquoted() {
    assert_fix(
        "SECTIONS { .note.gnu.build-id : {} x = SIZEOF(.note.gnu.build_id); }",
        "Change to `.note.gnu.build-id`",
        "SECTIONS { .note.gnu.build-id : {} x = SIZEOF(.note.gnu.build-id); }",
    );
    assert_fix(
        "SECTIONS { .a+b : {} x = ADDR(.a_b); }",
        "Change to `.a+b`",
        "SECTIONS { .a+b : {} x = ADDR(.a+b); }",
    );
    assert_fix(
        "MEMORY { RAM-2 : o = 0, l = 1 } x = ORIGIN(RAM_2);",
        "Change to `RAM-2`",
        "MEMORY { RAM-2 : o = 0, l = 1 } x = ORIGIN(RAM-2);",
    );
    assert_fix(
        "MEMORY { RAM-2 : o = 0, l = 1 } SECTIONS { .t : {} >RAM_2 }",
        "Change to `RAM-2`",
        "MEMORY { RAM-2 : o = 0, l = 1 } SECTIONS { .t : {} >RAM-2 }",
    );
}
