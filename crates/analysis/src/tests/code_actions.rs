//! Quick fixes.

use std::path::PathBuf;

use crate::test_utils::{fixture, multi_fixture, Ld};
use crate::{
    code_actions, code_actions_for, diagnostics, format, Analysis, CodeAction, FileEdit, FileId,
    Severity, TextRange, TextSize,
};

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

/// The kind of a fix titled `title`: its title up to the first name.
fn kind(title: &str) -> &str {
    title.split('`').next().unwrap_or(title)
}

/// The titles of the "Change to" fixes of `actions`.
fn change_titles(actions: &[CodeAction]) -> Vec<&str> {
    titles(actions)
        .into_iter()
        .filter(|t| kind(t) == "Change to ")
        .collect()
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

/// The only fix of its kind of `text`: it is titled `title`, and making it
/// gives `fixed`, which has no diagnostic.
#[track_caller]
fn assert_fix(text: &str, title: &str, fixed: &str) {
    let found: Vec<CodeAction> = actions(text)
        .into_iter()
        .filter(|a| kind(&a.title) == kind(title))
        .collect();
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
    assert_eq!(change_titles(&actions(text)), Vec::<&str>::new());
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
        change_titles(&actions(text)),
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
        change_titles(&actions(
            "MEMORY { \"ğğğ\" : o = 0, l = 1 } x = ORIGIN(\"ğab\");"
        )),
        Vec::<&str>::new()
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

/// After a `"` that no `"` follows, which ld skips with a warning, a
/// quoted name would pair with it: GNU ld 2.42 links the script as it is
/// and stops with a syntax error at `>"RAM:dataI"`. No such change is
/// offered.
#[test]
fn no_change_to_a_quoted_name_after_a_lone_quote() {
    let text = "MEMORY { RAM : ORIGIN = 0x400000, LENGTH = 0x100000\n  \
                \"RAM:dataI : ORIGIN = 0x600000, LENGTH = 0x100000 }\n\
                SECTIONS { .text : { *(.text) } >RAM  .data : { *(.data) } >RAM:data }\n";
    assert_eq!(change_titles(&actions(text)), Vec::<&str>::new());
}

/// So also where the quoted name makes no syntax error, but an empty
/// string and a division, as `""/abc"` after `x = "abc` (fuzz, fix round
/// 4): the name changed is not the one meant.
#[test]
fn no_change_to_a_quoted_name_that_pairs_with_a_lone_quote() {
    let text = "/abc = 0x1000;\nx = \"abc;\nSECTIONS { .text : { *(.text) } }\n";
    assert_eq!(change_titles(&actions(text)), Vec::<&str>::new());
}

#[test]
fn a_name_ld_reads_as_a_number_gets_quotes() {
    // In an expression ld reads `ABH` as 0xab, and `$AB` as 0xab anywhere.
    // (`ABX` would be the number 0xab too, no symbol.)
    assert_fix(
        "ABH = 4; x = ABG;",
        "Change to `ABH`",
        "ABH = 4; x = \"ABH\";",
    );
    assert_fix(
        "\"$AB\" = 4; x = $AG;",
        "Change to `$AB`",
        "\"$AB\" = 4; x = \"$AB\";",
    );
    // A region is declared with its name: one that reads as a number up to
    // a `-` gets quotes where it is used too.
    for (region, written) in [
        ("FD-CAN", "\"FD-CAN\""),
        ("$AB-1", "\"$AB-1\""),
        ("RAM-AB", "RAM-AB"),
    ] {
        let script = |at: &str| {
            format!("MEMORY {{ \"{region}\" : o = 0, l = 1 }} SECTIONS {{ .t : {{}} >{at} }}")
        };
        let typo = format!("{region}x");
        assert_fix(
            &script(&typo),
            &format!("Change to `{region}`"),
            &script(written),
        );
    }
}

#[test]
fn the_definition_around_the_use_is_not_suggested() {
    assert_eq!(actions("count = counts + 1;"), []);
    assert_eq!(
        change_titles(&actions(
            "MEMORY { RAM : o = 0, l = 1 } REGION_ALIAS(\"RAM1\", RAM2)"
        )),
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
    assert_eq!(
        change_titles(&actions("y = 8; y2 = 1; x = y/2;")),
        Vec::<&str>::new()
    );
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
        let found = code_actions(&an, file, range);
        assert_eq!(change_titles(&found).len(), expected, "{range:?}");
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
    assert_eq!(change_titles(&found), ["Change to `RAM`"]);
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
fn an_assignment_to_dot_is_offered_the_sections_ld_has_placed() {
    // ld evaluates an assignment to `.` as it places the sections, where
    // it stops at `ADDR` or `LOADADDR` of one not placed yet; the section
    // around it is placed only once its contents are.
    for func in ["ADDR", "LOADADDR"] {
        for text in [
            "SECTIONS { . = @; .data : {} }",
            "SECTIONS { .data : { . = @; } }",
            "SECTIONS { .text : { . = @ + 4; } .data : {} }",
            "SECTIONS { OVERLAY : { .text { . = @; } .data {} } }",
        ] {
            assert_eq!(section_titles(text, func), Vec::<String>::new(), "{text}");
        }
        for text in [
            "SECTIONS { .data : {} . = @; }",
            "SECTIONS { .data : {} .text : { . = @; } }",
            "SECTIONS { .text : { x = @; } .data : {} }",
        ] {
            assert_eq!(section_titles(text, func), ["Change to `.data`"], "{text}");
        }
    }
    // The `AT(...)` of an overlay is that of its first section.
    let text = "SECTIONS { OVERLAY : AT(@) { .data {} .text {} } }";
    assert_eq!(section_titles(text, "ADDR"), ["Change to `.data`"]);
    let text = "SECTIONS { OVERLAY : AT(@) { .text {} .data {} } }";
    assert_eq!(section_titles(text, "ADDR"), Vec::<String>::new());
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
fn each_section_fix_of_one_request_sees_what_ld_has_placed_there() {
    // The fixes of one request share how ld reads the script.
    let text = "SECTIONS { .text ADDR(.dat) : {} .data : {} .bss ADDR(.dat) : {} }";
    assert_eq!(change_titles(&actions(text)), ["Change to `.data`"]);
    let (an, file, _) = fixture(text);
    let found = code_actions(&an, file, TextRange::up_to(TextSize::of(text)));
    let second = TextSize::try_from(text.rfind(".dat)").unwrap()).unwrap();
    assert_eq!(
        found
            .iter()
            .map(|a| (a.title.as_str(), a.diagnostic_range.start()))
            .collect::<Vec<_>>(),
        [("Change to `.data`", second)]
    );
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

/// The texts of the files of `an` that `action` edits, with its edits
/// made.
fn edited(an: &Analysis, action: &CodeAction) -> Vec<(FileId, String)> {
    let mut files: Vec<FileId> = action.edits.iter().map(|e| e.file).collect();
    files.sort_by_key(|&f| an.file_path(f).to_path_buf());
    files.dedup();
    files
        .into_iter()
        .map(|file| {
            let mut edits: Vec<&FileEdit> =
                action.edits.iter().filter(|e| e.file == file).collect();
            edits.sort_by_key(|e| std::cmp::Reverse(e.range.start()));
            let mut text = an.file_text(file).to_string();
            for edit in edits {
                text.replace_range(std::ops::Range::<usize>::from(edit.range), &edit.new_text);
            }
            (file, text)
        })
        .collect()
}

/// The fix titled `title` among those of the diagnostics of `file`.
#[track_caller]
fn find_fix(an: &Analysis, file: FileId, title: &str) -> CodeAction {
    let found = code_actions(an, file, TextRange::up_to(TextSize::of(an.file_text(file))));
    let mut matching = found.iter().filter(|a| a.title == title);
    let action = matching
        .next()
        .unwrap_or_else(|| panic!("no {title:?} in {:?}", titles(&found)));
    assert!(matching.next().is_none(), "{title:?} twice");
    action.clone()
}

/// The fix titled `title` of `text` edits it only, into `fixed`, which
/// has no diagnostic.
#[track_caller]
fn assert_edit(text: &str, title: &str, fixed: &str) {
    assert_edit_leaving(text, title, fixed, &[]);
}

/// The fix titled `title` of `text` edits it only, into `fixed`, which
/// has no diagnostics but those with the codes `left`.
#[track_caller]
fn assert_edit_leaving(text: &str, title: &str, fixed: &str, left: &[&str]) {
    let (an, file, _) = fixture(text);
    let action = find_fix(&an, file, title);
    assert_eq!(
        edited(&an, &action),
        [(file, fixed.to_string())],
        "{text:?}"
    );
    let (an, file, _) = fixture(fixed);
    let codes: Vec<&str> = diagnostics(&an, file).iter().map(|d| d.code).collect();
    assert_eq!(codes, left, "{fixed:?}");
}

/// The titles of the fixes of `text` that are not "Change to".
fn other_titles(text: &str) -> Vec<String> {
    actions(text)
        .into_iter()
        .map(|a| a.title)
        .filter(|t| kind(t) != "Change to ")
        .collect()
}

// Add to MEMORY

#[test]
fn add_region_at_the_end_of_memory() {
    let text = "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 1K\n}\nSECTIONS\n{\n    .t : { *(.t) } >CCM\n}\n";
    let (an, file, _) = fixture(text);
    let action = find_fix(&an, file, "Add `CCM` to MEMORY");
    assert_eq!(action.diagnostic_code, "undefined-region");
    assert_eq!(&text[action.diagnostic_range], "CCM");
    let at = TextSize::try_from(text.find("}\nSECTIONS").unwrap()).unwrap();
    assert_eq!(
        action.edits,
        [FileEdit {
            file,
            range: TextRange::empty(at),
            new_text: "    CCM : ORIGIN = 0, LENGTH = 0\n".to_string(),
        }]
    );
    assert_edit(
        text,
        "Add `CCM` to MEMORY",
        "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 1K\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n\
         SECTIONS\n{\n    .t : { *(.t) } >CCM\n}\n",
    );
}

#[test]
fn add_each_region_of_one_request_apart() {
    // The fixes of one request share where they add regions; each edit
    // adds its own.
    let text = "MEMORY { ROM : ORIGIN = 0, LENGTH = 1K }\n\
                SECTIONS { .a : { *(.a) } >AAA .b : { *(.b) } >BBB }\n";
    let (an, file, _) = fixture(text);
    let all = TextRange::up_to(TextSize::of(text));
    let found = code_actions(&an, file, all);
    assert_eq!(
        other_titles(text),
        ["Add `AAA` to MEMORY", "Add `BBB` to MEMORY"]
    );
    // ld reads `BBB` as a number where it is declared.
    for (name, written) in [("AAA", "AAA"), ("BBB", "\"BBB\"")] {
        assert_edit_leaving(
            text,
            &format!("Add `{name}` to MEMORY"),
            &format!(
                "MEMORY {{ ROM : ORIGIN = 0, LENGTH = 1K\n    {written} : ORIGIN = 0, LENGTH = 0\n}}\n\
                 SECTIONS {{ .a : {{ *(.a) }} >AAA .b : {{ *(.b) }} >BBB }}\n"
            ),
            &["undefined-region"],
        );
    }
    // From the diagnostics that a caller has already.
    assert_eq!(
        code_actions_for(&an, file, all, &diagnostics(&an, file)),
        found
    );
}

#[test]
fn add_region_to_a_memory_block_on_one_line() {
    for (memory, fixed) in [
        (
            "MEMORY { RAM : o = 0, l = 1 }",
            "MEMORY { RAM : o = 0, l = 1\n    CCM : ORIGIN = 0, LENGTH = 0\n}",
        ),
        ("MEMORY {}", "MEMORY {\n    CCM : ORIGIN = 0, LENGTH = 0\n}"),
        (
            "MEMORY { }",
            "MEMORY {\n    CCM : ORIGIN = 0, LENGTH = 0\n}",
        ),
        (
            "MEMORY\n{\n    RAM : o = 0, l = 1 /* main */ }",
            "MEMORY\n{\n    RAM : o = 0, l = 1 /* main */\n    CCM : ORIGIN = 0, LENGTH = 0\n}",
        ),
    ] {
        let uses = " SECTIONS { .t : {} >CCM }";
        assert_edit(
            &format!("{memory}{uses}"),
            "Add `CCM` to MEMORY",
            &format!("{fixed}{uses}"),
        );
    }
}

#[test]
fn add_region_keeps_the_line_ending_of_the_file() {
    assert_edit(
        "MEMORY\r\n{\r\n    RAM : ORIGIN = 0, LENGTH = 1K\r\n}\r\nSECTIONS { .t : {} >CCM }\r\n",
        "Add `CCM` to MEMORY",
        "MEMORY\r\n{\r\n    RAM : ORIGIN = 0, LENGTH = 1K\r\n    CCM : ORIGIN = 0, LENGTH = 0\r\n}\r\n\
         SECTIONS { .t : {} >CCM }\r\n",
    );
    assert_edit(
        "MEMORY { } SECTIONS\r\n{\r\n    .t : {} >CCM\r\n}\r\n",
        "Add `CCM` to MEMORY",
        "MEMORY {\r\n    CCM : ORIGIN = 0, LENGTH = 0\r\n} SECTIONS\r\n{\r\n    .t : {} >CCM\r\n}\r\n",
    );
}

#[test]
fn add_region_quotes_the_names_ld_reads_as_numbers() {
    // ld reads the name of a region declared after another one in the
    // lookahead of the expression before it, where hex digits and a radix
    // letter are a number (`BBB` is `BB` in binary), and with them it
    // stops with a syntax error.
    let memory = "MEMORY { RAM : o = 0, l = 1 }\n";
    for (name, written) in [
        ("BBB", "\"BBB\""),
        ("FAB", "\"FAB\""),
        ("CCB", "\"CCB\""),
        ("bbb", "\"bbb\""),
        ("DEB", "\"DEB\""),
        ("A0B", "\"A0B\""),
        ("FEED", "\"FEED\""),
        ("ABH", "\"ABH\""),
        ("AAX", "\"AAX\""),
        ("ad", "\"ad\""),
        // Not all of the name is a number.
        ("B", "B"),
        ("D1", "D1"),
        ("RAMB", "RAMB"),
        ("C0DE", "C0DE"),
        ("_BB", "_BB"),
        ("ABHX", "ABHX"),
        ("Ob", "Ob"),
        ("$x", "$x"),
        // ld ends that name at `-` and `+`, and reads a number before them.
        ("FD-CAN", "\"FD-CAN\""),
        ("BB+SRAM", "\"BB+SRAM\""),
        ("$AB-1", "\"$AB-1\""),
        ("RAM-2", "RAM-2"),
        ("RAM-AB", "RAM-AB"),
    ] {
        let uses = format!("SECTIONS {{ .t : {{}} >{name} }}");
        assert_edit(
            &format!("{memory}{uses}"),
            &format!("Add `{name}` to MEMORY"),
            &format!(
                "MEMORY {{ RAM : o = 0, l = 1\n    {written} : ORIGIN = 0, LENGTH = 0\n}}\n{uses}"
            ),
        );
    }
}

#[test]
fn add_region_quotes_the_names_that_need_it() {
    let memory = "MEMORY { RAM : o = 0, l = 1 }\n";
    let line = |name: &str| {
        format!("MEMORY {{ RAM : o = 0, l = 1\n    {name} : ORIGIN = 0, LENGTH = 0\n}}\n")
    };
    for (uses, title, name) in [
        (
            "SECTIONS { .t : {} >\"CC RAM\" }",
            "Add `CC RAM` to MEMORY",
            "\"CC RAM\"",
        ),
        // Quoted where it is used, quoted where it is defined.
        ("x = ORIGIN(\"CCM\");", "Add `CCM` to MEMORY", "\"CCM\""),
        (
            "SECTIONS { .t : {} >RAM-2 }",
            "Add `RAM-2` to MEMORY",
            "RAM-2",
        ),
        ("x = LENGTH(RAM-2);", "Add `RAM-2` to MEMORY", "RAM-2"),
        (
            "SECTIONS { .t : {} AT>ROM2 }",
            "Add `ROM2` to MEMORY",
            "ROM2",
        ),
        // ld reads these names on through `:`, `,` and `=`, and declares
        // them quoted (probe accept_glued_tail_names).
        (
            "SECTIONS { .t : {} >RAM:text }",
            "Add `RAM:text` to MEMORY",
            "\"RAM:text\"",
        ),
        (
            "SECTIONS { .t : {} >RAM AT>ROM, }",
            "Add `ROM,` to MEMORY",
            "\"ROM,\"",
        ),
        (
            "SECTIONS { .t : {} >RAM=0x90 }",
            "Add `RAM=0x90` to MEMORY",
            "\"RAM=0x90\"",
        ),
    ] {
        assert_edit(
            &format!("{memory}{uses}"),
            title,
            &format!("{}{uses}", line(name)),
        );
    }
}

#[test]
fn add_region_makes_a_memory_block_after_leading_comments() {
    let block = "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 0\n}\n";
    let uses = "SECTIONS\n{\n    .t : {} >RAM\n}\n";
    for (before, after) in [
        (String::new(), format!("{block}\n")),
        ("\n\n".to_string(), format!("{block}\n")),
        (
            "/* Firmware. */\n".to_string(),
            format!("/* Firmware. */\n\n{block}\n"),
        ),
        ("/* a */ ".to_string(), format!("/* a */\n\n{block}\n")),
        (
            "/* a */\n\n# b\n\n\n".to_string(),
            format!("/* a */\n\n# b\n\n{block}\n"),
        ),
        // After a byte order mark, which ld warns about.
        ("\u{feff}".to_string(), format!("\u{feff}{block}\n")),
        (
            "\u{feff}/* a */\n".to_string(),
            format!("\u{feff}/* a */\n\n{block}\n"),
        ),
    ] {
        let left: &[&str] = if before.starts_with('\u{feff}') {
            &["invalid-character"]
        } else {
            &[]
        };
        assert_edit_leaving(
            &format!("{before}{uses}"),
            "Add `RAM` to MEMORY",
            &format!("{after}{uses}"),
            left,
        );
    }
    // A character that ld skips stays after the comments.
    assert_edit_leaving(
        "/* a */\n\u{1}\nx = ORIGIN(RAM);",
        "Add `RAM` to MEMORY",
        &format!("/* a */\n\n{block}\n\u{1}\nx = ORIGIN(RAM);"),
        &["invalid-character"],
    );
    // A file of comments and the use.
    assert_edit(
        "/* a */\nx = ORIGIN(RAM);",
        "Add `RAM` to MEMORY",
        &format!("/* a */\n\n{block}\nx = ORIGIN(RAM);"),
    );
    assert_edit(
        "/* a */\r\nSECTIONS { .t : {} >RAM }\r\n",
        "Add `RAM` to MEMORY",
        "/* a */\r\n\r\nMEMORY\r\n{\r\n    RAM : ORIGIN = 0, LENGTH = 0\r\n}\r\n\r\nSECTIONS { .t : {} >RAM }\r\n",
    );
}

#[test]
fn add_region_to_the_first_memory_block_ld_reads() {
    // The block of this file, then the first that ld reads.
    let (an, file) = multi_fixture(
        "//- /main.ld
INCLUDE b.ld
MEMORY { RAM : o = 0, l = 1 }
SECTIONS { .t : {} >CCM }
//- /b.ld
MEMORY { ROM : o = 0, l = 1 }
",
    );
    let action = find_fix(&an, file, "Add `CCM` to MEMORY");
    assert_eq!(action.edits[0].file, file);
    let (an, file) = multi_fixture(
        "//- /main.ld
SECTIONS { .t : {} >CCM }
INCLUDE b.ld
INCLUDE a.ld
//- /a.ld
MEMORY { RAM : o = 0, l = 1 }
//- /b.ld
INCLUDE c.ld
//- /c.ld
MEMORY { ROM : o = 0, l = 1 }
",
    );
    let action = find_fix(&an, file, "Add `CCM` to MEMORY");
    let c = an
        .file_for_path(std::path::Path::new("/fixture/c.ld"))
        .unwrap();
    assert_eq!(
        edited(&an, &action),
        [(
            c,
            "MEMORY { ROM : o = 0, l = 1\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n".to_string()
        )]
    );
}

#[test]
fn add_region_to_a_memory_block_that_includes_the_regions() {
    let (an, file) = multi_fixture(
        "//- /main.ld
MEMORY
{
    INCLUDE regions.ld
}
SECTIONS { .t : {} >CCM }
//- /regions.ld
RAM : ORIGIN = 0, LENGTH = 1K
",
    );
    let action = find_fix(&an, file, "Add `CCM` to MEMORY");
    assert_eq!(
        edited(&an, &action),
        [(
            file,
            "MEMORY\n{\n    INCLUDE regions.ld\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n\
             SECTIONS { .t : {} >CCM }\n"
                .to_string()
        )]
    );
}

#[test]
fn add_region_not_to_a_file_read_twice() {
    for fixture_text in [
        "//- /main.ld
INCLUDE mem.ld
INCLUDE mem.ld
SECTIONS { .t : {} >CCM }
//- /mem.ld
MEMORY { RAM : o = 0, l = 1 }
",
        // Read twice through the file that includes it.
        "//- /main.ld
INCLUDE a.ld
INCLUDE a.ld
SECTIONS { .t : {} >CCM }
//- /a.ld
INCLUDE mem.ld
//- /mem.ld
MEMORY { }
",
        // The first file with a MEMORY block is read twice: the next one is
        // not taken instead.
        "//- /main.ld
INCLUDE mem.ld
INCLUDE other.ld
INCLUDE mem.ld
SECTIONS { .t : {} >CCM }
//- /mem.ld
MEMORY { RAM : o = 0, l = 1 }
//- /other.ld
MEMORY { ROM : o = 0, l = 1 }
",
        // This file, read twice by the script that includes it.
        "//- /sections.ld
SECTIONS { .t : {} >CCM }
//- /main.ld
INCLUDE sections.ld
INCLUDE sections.ld
",
    ] {
        let (an, file) = multi_fixture(fixture_text);
        let found = code_actions(
            &an,
            file,
            TextRange::up_to(TextSize::of(an.file_text(file))),
        );
        assert_eq!(titles(&found), Vec::<&str>::new(), "{fixture_text}");
    }
}

#[test]
fn add_region_stays_in_the_workspace() {
    let text = "//- /project/main.ld
INCLUDE ../mem.ld
INCLUDE other.ld
SECTIONS { .t : {} >CCM }
//- /mem.ld
MEMORY { RAM : o = 0, l = 1 }
//- /project/other.ld
MEMORY { ROM : o = 0, l = 1 }
";
    let (mut an, file) = multi_fixture(text);
    let mem = an
        .file_for_path(std::path::Path::new("/fixture/mem.ld"))
        .unwrap();
    let all = TextRange::up_to(TextSize::of(an.file_text(file)));
    let targets = |an: &Analysis| -> Vec<FileId> {
        code_actions(an, file, all)
            .iter()
            .flat_map(|a| a.edits.iter().map(|e| e.file))
            .collect()
    };
    // With no root known, any file.
    assert_eq!(targets(&an), [mem]);
    an.set_workspace_roots(vec![PathBuf::from("/fixture")]);
    assert_eq!(targets(&an), [mem]);
    // The first file with a MEMORY block is outside the workspace: the
    // next one is not taken instead.
    an.set_workspace_roots(vec![
        PathBuf::from("/other"),
        PathBuf::from("/fixture/project/"),
    ]);
    assert_eq!(targets(&an), Vec::<FileId>::new());
    // This file is edited wherever it is.
    let (mut an, file) =
        multi_fixture("//- /main.ld\nMEMORY { RAM : o = 0, l = 1 }\nSECTIONS { .t : {} >CCM }\n");
    an.set_workspace_roots(vec![PathBuf::from("/elsewhere")]);
    let all = TextRange::up_to(TextSize::of(an.file_text(file)));
    assert_eq!(
        titles(&code_actions(&an, file, all)),
        ["Add `CCM` to MEMORY"]
    );
}

#[test]
fn add_region_only_before_a_region_alias_of_it() {
    // GNU ld (2.42) stops at a `REGION_ALIAS` of a region it has not read
    // yet: "memory region `CCM' for alias `A' does not exist".
    for text in [
        "REGION_ALIAS(\"A\", CCM)\nMEMORY { RAM : o = 0, l = 1 }\n",
        "SECTIONS { .t : {} >CCM }\nREGION_ALIAS(\"A\", CCM)\nMEMORY { RAM : o = 0, l = 1 }\n",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
    let (an, file) = multi_fixture(
        "//- /main.ld
REGION_ALIAS(\"A\", CCM)
INCLUDE mem.ld
//- /mem.ld
MEMORY { RAM : o = 0, l = 1 }
",
    );
    let all = TextRange::up_to(TextSize::of(an.file_text(file)));
    assert_eq!(titles(&code_actions(&an, file, all)), Vec::<&str>::new());
    // Before it, it is.
    assert_edit(
        "MEMORY { RAM : o = 0, l = 1 }\nREGION_ALIAS(\"A\", CCM)\n",
        "Add `CCM` to MEMORY",
        "MEMORY { RAM : o = 0, l = 1\n    CCM : ORIGIN = 0, LENGTH = 0\n}\nREGION_ALIAS(\"A\", CCM)\n",
    );
    assert_edit(
        "REGION_ALIAS(\"A\", CCM)\n",
        "Add `CCM` to MEMORY",
        "MEMORY\n{\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n\nREGION_ALIAS(\"A\", CCM)\n",
    );
}

#[test]
fn add_region_only_before_a_memory_region_that_uses_it() {
    // In a memory region, GNU ld (2.42) reads `ORIGIN(CCM)` as 0 and
    // `LENGTH(CCM)` as the largest length if it has not read `CCM` yet,
    // without a warning.
    for text in [
        "MEMORY { R : ORIGIN = ORIGIN(CCM), LENGTH = 1K }\n",
        "MEMORY { R : ORIGIN = 0, LENGTH = LENGTH(CCM) }\n",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
    assert_edit(
        "MEMORY { R : ORIGIN = 4K, LENGTH = 1K }\nMEMORY { Q : ORIGIN = ORIGIN(CCM), LENGTH = 1K }\n",
        "Add `CCM` to MEMORY",
        "MEMORY { R : ORIGIN = 4K, LENGTH = 1K\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n\
         MEMORY { Q : ORIGIN = ORIGIN(CCM), LENGTH = 1K }\n",
    );
    // A use outside MEMORY gets the region that ld reads after it.
    assert_edit(
        "x = ORIGIN(CCM);\nMEMORY { R : ORIGIN = 0, LENGTH = 1K }\n",
        "Add `CCM` to MEMORY",
        "x = ORIGIN(CCM);\nMEMORY { R : ORIGIN = 0, LENGTH = 1K\n    CCM : ORIGIN = 0, LENGTH = 0\n}\n",
    );
}

#[test]
fn add_region_not_where_its_definition_may_be_unseen() {
    // In a file that was not found, or in the script that includes this
    // fragment.
    for text in [
        "INCLUDE missing.ld\nMEMORY { RAM : o = 0, l = 1 }\nSECTIONS { .t : {} >CCM }\n",
        ".t : {} >CCM\n",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
    // A fragment gets no MEMORY block of its own.
    let (an, file) = multi_fixture(
        "//- /body.ld
.t : {} >CCM
//- /main.ld
SECTIONS { INCLUDE body.ld }
",
    );
    let all = TextRange::up_to(TextSize::of(an.file_text(file)));
    assert_eq!(titles(&code_actions(&an, file, all)), Vec::<&str>::new());
}

// glued-comma

#[test]
fn remove_a_glued_comma() {
    for (text, fixed) in [
        ("*(.a, .b)", "*(.a .b)"),
        ("*(.a,)", "*(.a)"),
        ("KEEP(*(.a, .b))", "KEEP(*(.a .b))"),
        ("*(SORT(.a,) .b)", "*(SORT(.a) .b)"),
        (
            "*(EXCLUDE_FILE(a.o, b.o) .t)",
            "*(EXCLUDE_FILE(a.o b.o) .t)",
        ),
        (
            "EXCLUDE_FILE(a.o, b.o) *(.t)",
            "EXCLUDE_FILE(a.o b.o) *(.t)",
        ),
        ("*, (.t)", "* (.t)"),
        ("x.*,(.t)", "x.*(.t)"),
        // A file name pattern that starts with a comma, a file name that
        // ends with one, and a comma alone where a file name goes.
        ("*(.text) ,*(.a)", "*(.text) *(.a)"),
        ("KEEP(,*(.a))", "KEEP(*(.a))"),
        ("a.o,(.t)", "a.o(.t)"),
        ("*(.text) , *(.a)", "*(.text)  *(.a)"),
    ] {
        let wrap = |body: &str| format!("SECTIONS {{ .o : {{ {body} }} }}");
        let text = wrap(text);
        // A comma glued to the pattern before it stays in it with a space
        // after it, and one alone is a pattern of its own for ld.
        assert_eq!(titles(&actions(&text)), ["Remove the comma"], "{text}");
        assert_edit(&text, "Remove the comma", &wrap(fixed));
    }
}

#[test]
fn remove_all_the_commas_glued_to_a_pattern() {
    // ld reads `.a,,` as one pattern too: all its commas go at once.
    for (text, fixed) in [
        ("*(.a,, .b)", "*(.a .b)"),
        ("*(.a,,,)", "*(.a)"),
        ("*,,(.t)", "*(.t)"),
        // Those before and after a file name pattern (a fuzz find).
        ("*(.text) ,*.a,(.data)", "*(.text) *.a(.data)"),
        ("*(.text) ,,x.o,(.data)", "*(.text) x.o(.data)"),
    ] {
        let wrap = |body: &str| format!("SECTIONS {{ .o : {{ {body} }} }}");
        let text = wrap(text);
        assert_eq!(titles(&actions(&text)), ["Remove the commas"], "{text}");
        assert_edit(&text, "Remove the commas", &wrap(fixed));
    }
}

#[test]
fn no_fix_for_a_glued_comma_ld_rejects_either_way() {
    // ld takes one pattern in `SORT(...)`: it stops with a syntax error at
    // `SORT(.a, .b)` and at `SORT(.a .b)`.
    assert_eq!(actions("SECTIONS { .o : { *(SORT(.a, .b)) } }"), []);
}

// glued-operator

#[test]
fn add_spaces_around_glued_slashes() {
    for (text, fixed) in [
        ("y = 8; x = y/2;", "y = 8; x = y / 2;"),
        (
            "a = 1; b = 2; c = 3; x = a/b/c;",
            "a = 1; b = 2; c = 3; x = a / b / c;",
        ),
        ("x = ./2;", "x = . / 2;"),
        ("y = 8; x = y/0x10;", "y = 8; x = y / 0x10;"),
        ("y = 8; x = y/4K;", "y = 8; x = y / 4K;"),
        // A number with a base suffix, as ld reads it.
        ("y = 8; x = y/10x;", "y = 8; x = y / 10x;"),
        // A complement after the slash.
        ("a = 1; b = 2; x = a/~b;", "a = 1; b = 2; x = a / ~b;"),
        // A name that ends in the slash, read up to what follows.
        ("y = 8; x = y/ 2;", "y = 8; x = y / 2;"),
        ("y = 8; x = y/-1;", "y = 8; x = y / -1;"),
        ("y = 8; x = y/(2);", "y = 8; x = y / (2);"),
        ("y = 8; x = y/MAX(1, 2);", "y = 8; x = y / MAX(1, 2);"),
        // A builtin value without parentheses.
        ("x = SIZEOF_HEADERS/2;", "x = SIZEOF_HEADERS / 2;"),
        (
            "y = 8; x = y/SIZEOF_HEADERS;",
            "y = 8; x = y / SIZEOF_HEADERS;",
        ),
        (
            "y = 8; x = y/~SIZEOF_HEADERS;",
            "y = 8; x = y / ~SIZEOF_HEADERS;",
        ),
        (
            "base = 8; MEMORY { R : ORIGIN = base/2, LENGTH = 1K }",
            "base = 8; MEMORY { R : ORIGIN = base / 2, LENGTH = 1K }",
        ),
        (
            "y = 8; SECTIONS { .t y/2 : { *(.t) } }",
            "y = 8; SECTIONS { .t y / 2 : { *(.t) } }",
        ),
    ] {
        assert_edit(text, "Add spaces around `/`", fixed);
    }
}

/// Right after a name, `/*` opens no comment for GNU ld: a space before it
/// does. Spaces around the `/` would break the comment up (`y / * c */`),
/// a syntax error for ld (probes reject_comment_glued_to_expression_name,
/// reject_segment_type_glued_comment).
#[test]
fn a_space_before_a_comment_glued_to_a_name() {
    assert_fix(
        "y = 8;\nx = y/* c */;\n",
        "Add a space before `/*`",
        "y = 8;\nx = y /* c */;\n",
    );
    assert_fix(
        "y = 8;\nx = y/2/**/;\n",
        "Add spaces around `/`",
        "y = 8;\nx = y / 2 /**/;\n",
    );
    assert_fix(
        "PHDRS { p PT_LOAD/* c */; }\nSECTIONS { .text : { *(.text) } :p }\n",
        "Add a space before `/*`",
        "PHDRS { p PT_LOAD /* c */; }\nSECTIONS { .text : { *(.text) } :p }\n",
    );
}

#[test]
fn no_spaces_where_ld_would_reject_them() {
    // `~` is only a prefix operator for ld: `a ~ b` and `a ~b` are syntax
    // errors. A name that does not read as an operand after the slash, or
    // nothing that does after a name ending in it, would be one too.
    for text in [
        "a = 1; b = 2; x = a~b;",
        "a = 1; b = 2; c = 3; x = a/b~c;",
        "a = 1; x = a~;",
        "y = 8; x = y/*2;",
        "y = 8; x = y/;",
        "y = 8; x = y//2;",
        "y = 8; x = y/2q;",
        "y = 8; x = y/abs(2);",
        // `SIZEOF_HEADERS` is no function: `SIZEOF_HEADERS(2)` is a syntax
        // error for ld.
        "y = 8; x = y/SIZEOF_HEADERS(2);",
        // ld would read `ABH` as the number 0xab, not as the symbol.
        "ABH = 4; y = 8; x = y/ABH;",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
}

// assignment-as-file

#[test]
fn add_spaces_around_an_assignment_read_as_files() {
    for (body, title, fixed) in [
        ("_etext=.;", "Add spaces around `=`", "_etext = .;"),
        ("x=1;", "Add spaces around `=`", "x = 1;"),
        ("x =1;", "Add spaces around `=`", "x = 1;"),
        ("x= 1;", "Add spaces around `=`", "x = 1;"),
        (". =ALIGN(4);", "Add spaces around `=`", ". = ALIGN(4);"),
        ("x+=1;", "Add spaces around `+=`", "x += 1;"),
        ("x*=1;", "Add spaces around `*=`", "x *= 1;"),
        ("*(.t) x-=1;", "Add spaces around `-=`", "*(.t) x -= 1;"),
        // Ended by the comma, which ld then reads as the separator.
        (
            "*(.t) x=1, y = 2;",
            "Add spaces around `=`",
            "*(.t) x = 1, y = 2;",
        ),
        // Ended by nothing: ld wants a `;`.
        (
            "x=. *(.t)",
            "Add spaces around `=` and a `;`",
            "x = .; *(.t)",
        ),
        (
            "x =1 *(.t)",
            "Add spaces around `=` and a `;`",
            "x = 1; *(.t)",
        ),
        (
            "*(.t) x=.\n",
            "Add spaces around `=` and a `;`",
            "*(.t) x = .;\n",
        ),
    ] {
        let wrap = |body: &str| format!("x = 0; SECTIONS {{ .t : {{ {body} }} }}");
        let text = wrap(body);
        assert_eq!(titles(&actions(&text)), [title], "{text}");
        assert_edit(&text, title, &wrap(fixed));
    }
    assert_edit(
        "SECTIONS { OVERLAY : { .o { x=1; } } }",
        "Add spaces around `=`",
        "SECTIONS { OVERLAY : { .o { x = 1; } } }",
    );
}

#[test]
fn no_spaces_around_an_assignment_whose_value_ld_would_reject() {
    // ld links each (the item is a file name), but with spaces around the
    // operator it stops with a syntax error: `1NOCROSSREFS` is no number,
    // `RALIGN` no function, and `ALIGN` takes one or two arguments.
    for body in [
        "*(.text) x*=1NOCROSSREFS;",
        ". =RALIGN(4);",
        "x=ALIGN(1,2,3);",
        "x=0x1G;",
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}");
        assert_eq!(other_titles(&text), Vec::<String>::new(), "{text}");
    }
}

/// In the first word of an output section's address GNU ld reads names as
/// in commands, where a `~` that starts one is part of it: `~y/20` is one
/// name, and with spaces around `/` the name `~y` is left (probe
/// accept_address_tilde_names). No fix is offered there; `~y` alone is
/// put in parentheses, where ld reads the complement.
#[test]
fn a_name_that_starts_with_a_tilde_in_an_address() {
    let text = "y = 0x40000;\nSECTIONS { .text ~y/20 : { *(.text) } }\n";
    assert_eq!(other_titles(text), Vec::<String>::new());
    let text = "y = 0x40000;\nSECTIONS { .text ~y : { *(.text) } }\n";
    assert_eq!(other_titles(text), ["Put `~y` in parentheses"]);
}

#[test]
fn no_spaces_around_an_assignment_that_leaves_files_after_it() {
    // With spaces around the first `=`, ld reads `x = a` and then the file
    // name `y=.` after the `,`: the assignment-as-file Warning would stay,
    // on what follows, and no fix that does not resolve it is offered.
    for text in [
        "SECTIONS { .t : { *(.text) x=a, y=.; } }",
        "SECTIONS { .t : { *(.text) _Rtext=ame, whic=.` as a.; } }",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
}

/// A fix is offered only where the file has no more Errors of any kind
/// after it, wherever they are: spaces around the `=` of
/// `x= CONSTANT(PAGESIZE);` in a section body make an assignment of an
/// unknown constant, at which ld stops, though the edit is only at the
/// `=`. A file that no `INCLUDE` names is parsed after the fix as what it
/// would then be read as: `x = SIZEOF(.text)...` holds nothing that only a
/// section body holds, and is a script with errors (fuzz finds of the
/// re-review, where ld fails only as it cannot find the files).
#[test]
fn no_fix_that_adds_an_error_anywhere() {
    for text in [
        "SECTIONS { .text : { x= CONSTANT(PAGESIZE); *(.text) } }",
        "SECTIONS { .text : { *(.text) } .x : { yI= CONSTANT(FOO); } }",
        "SECTIONS { .text : { *(.text) } .x : { x SEARCH_DIR= 1 / 0; *(.a) } }",
        "SECTIONS { .text : { ,LONG(1/0) *(.text) } }",
        "x ,= SIZEOF(.text)+SIZEOF(.data);\nSECTIO",
        "x ,= SERT(0);\nS",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn no_change_to_an_alias_ld_reads_after_the_use() {
    // A use before `REGION_ALIAS("A", ...)` makes ld make up a region `A`
    // and stop at the alias: "Change to `A`" would lead there (a fuzz
    // find).
    let text = "MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }\n\
                SECTIONS { .text : { *(.text) } >DA }\nREGION_ALIAS(\"A\", RAM);\n";
    assert_eq!(change_titles(&actions(text)), Vec::<&str>::new());
    let text = "MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }\nREGION_ALIAS(\"A\", RAM);\n\
                SECTIONS { .text : { *(.text) } >DA }\n";
    assert_eq!(change_titles(&actions(text)), ["Change to `A`"]);
}

#[test]
fn no_change_to_a_symbol_that_only_a_compound_assignment_defines() {
    // `x += 1` reads `x`: it defines `x` only where something else does,
    // and a use changed to `x` keeps its Warning (a fuzz find).
    let text = "SECTIONS { .t xt : { *(.text) } }\nx += 1;\n";
    assert_eq!(change_titles(&actions(text)), Vec::<&str>::new());
    let text = "SECTIONS { .t xt : { *(.text) } }\nx = 0;\nx += 1;\n";
    assert_eq!(change_titles(&actions(text)), ["Change to `x`"]);
}

#[test]
fn no_fix_makes_a_statement_ld_rejects() {
    // An assignment in `/DISCARD/` stops ld ("illegal use of `/DISCARD/'
    // section"), as a file name `_a=.` there does not: no spaces are
    // offered (a fuzz find).
    for text in [
        "SECTIONS { /DISCARD/ : { *(.comment) _a=.; } }",
        "SECTIONS { /DISCARD/ : { *(.comment) _a=. } }",
        "SECTIONS { /DISCARD/ : { *(.comment) _a =1; } }",
    ] {
        assert_eq!(other_titles(text), Vec::<String>::new(), "{text}");
    }
}

/// The object that [`every_quick_fix_resolves_its_diagnostic`] links the
/// fixed scripts with: code with an entry point, and data in `.data`, `.a`
/// and `.b`.
const OBJECT: &str =
    ".text\n.globl _start\n_start: nop\n.data\n.long 1\n.section .a,\"aw\"\n.long 2\n.section .b,\"aw\"\n.long 3\n";

/// What GNU ld read in a script, as its output shows.
enum Reads {
    /// The symbol has the value.
    Symbol(&'static str, u64),
    /// The output section has the size: that of the input sections that
    /// went into it.
    Size(&'static str, u64),
    /// The symbols have the same value, which is not 0.
    Same(&'static str, &'static str),
}

use Reads::{Same, Size, Symbol};

/// Scripts with one diagnostic each that a quick fix is offered for (the
/// first file is the script), the titles of the fixes of the first file,
/// and what ld reads in the fixed scripts, as meant. The fixed scripts link
/// with GNU ld 2.42; a region added to MEMORY is empty (a section placed in
/// it would overflow its length 0).
const QUICK_FIX_FIXTURES: &[(&str, &[&str], &[Reads])] = &[
    (
        "//- /main.ld
MEMORY
{
    ROM : ORIGIN = 0x1000, LENGTH = 0x1000
}
SECTIONS
{
    .text : { *(.text) } >ROM
    .data : { *(.data) *(.a) *(.b) } >ROM
    .x : { *(.nosuch) } >RON
}
",
        &["Change to `ROM`", "Add `RON` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
INCLUDE mem.ld
SECTIONS
{
    .text : { *(.text) } >ROM
    .data : { *(.data) *(.a) *(.b) } >ROM
    .x : { *(.nosuch) } >CCM
}
//- /mem.ld
MEMORY
{
    ROM : ORIGIN = 0x1000, LENGTH = 0x1000
}
",
        &["Add `CCM` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
MEMORY
{
    ROM : ORIGIN = 0x1000, LENGTH = 0x1000
}
SECTIONS
{
    .text : { *(.text) } >ROM
    .data : { *(.data) *(.a) *(.b) } >ROM
    .x : { *(.nosuch) } >BBB
}
",
        &["Add `BBB` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
MEMORY { ROM : o = 0x1000, l = 0x1000 }
SECTIONS
{
    .text : { *(.text) } >ROM
    .data : { *(.data) *(.a) *(.b) } >ROM
    .x : { *(.nosuch) } >FD-CAN
}
",
        &["Add `FD-CAN` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
/* No MEMORY yet. */
SECTIONS
{
    /DISCARD/ : { *(.text) *(.data) *(.a) *(.b) }
    .x : { *(.nosuch) } >CCM
}
",
        &["Add `CCM` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
MEMORY { ROM : ORIGIN = 0x1000, LENGTH = 0x1000 }
REGION_ALIAS(\"TEXT\", \"CC RAM\")
SECTIONS
{
    .text : { *(.text) } >ROM
    .data : { *(.data) *(.a) *(.b) } >ROM
    .x : { *(.nosuch) } >TEXT
}
",
        &["Add `CC RAM` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
MEMORY { ROM : ORIGIN = 0x1000, LENGTH = 0x1000 }
MEMORY { RAM : ORIGIN = ORIGIN(CCM) + 0x8000, LENGTH = 0x1000 }
SECTIONS { .text : { *(.text) } >ROM .data : { *(.data) *(.a) *(.b) } >RAM }
",
        &["Add `CCM` to MEMORY"],
        &[],
    ),
    (
        "//- /main.ld
PHDRS { text PT_LOAD; }
SECTIONS { .text : { *(.text) } :txt .data : { *(.data) *(.a) *(.b) } :text }
",
        &["Change to `text`"],
        &[],
    ),
    (
        "//- /main.ld\n_stack_top = 8;\nx = _stack_tpo;\n",
        &["Change to `_stack_top`"],
        &[],
    ),
    (
        "//- /main.ld\nABH = 4;\nx = ABG;\n",
        &["Change to `ABH`"],
        &[Symbol("x", 4)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(.data) } x = SIZEOF(.dat); }\n",
        &["Change to `.data`"],
        &[],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(.data, .a) *(.b) } }\n",
        &["Remove the comma"],
        &[Size(".data", 12)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(.data,, .a) *(.b) } }\n",
        &["Remove the commas"],
        &[Size(".data", 12)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { KEEP(*(.data, .a)) } }\n",
        &["Remove the comma"],
        &[Size(".data", 8)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(SORT(.a,) .data) } }\n",
        &["Remove the comma"],
        &[Size(".data", 8)],
    ),
    (
        "//- /main.ld
SECTIONS { .text : { *(.text) } .data : { *(EXCLUDE_FILE(a.o, b.o) .data) } }
",
        &["Remove the comma"],
        &[],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { EXCLUDE_FILE(a.o, b.o) *(.data) } }\n",
        &["Remove the comma"],
        &[],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *, (.data) } }\n",
        &["Remove the comma"],
        &[],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(.data) ,*(.a) *(.b) } }\n",
        &["Remove the comma"],
        &[Size(".data", 12)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) } .data : { *(.data) , *(.a) *(.b) } }\n",
        &["Remove the comma"],
        &[Size(".data", 12)],
    ),
    (
        "//- /main.ld\ny = 8;\nx = y/2;\n",
        &["Add spaces around `/`"],
        &[Symbol("x", 4)],
    ),
    (
        "//- /main.ld\ny = 8;\nx = y/ 2;\n",
        &["Add spaces around `/`"],
        &[Symbol("x", 4)],
    ),
    (
        "//- /main.ld\na = 64;\nb = 4;\nc = 2;\nx = a/b/c;\n",
        &["Add spaces around `/`"],
        &[Symbol("x", 8)],
    ),
    (
        "//- /main.ld\ny = 8;\nx = y/-1;\n",
        &["Add spaces around `/`"],
        &[],
    ),
    (
        "//- /main.ld\na = 64;\nb = -3;\nx = a/~b;\n",
        &["Add spaces around `/`"],
        &[Symbol("x", 32)],
    ),
    (
        "//- /main.ld\ny = 8;\nx = y/MAX(1, 2);\n",
        &["Add spaces around `/`"],
        &[Symbol("x", 4)],
    ),
    (
        "//- /main.ld\nhalf = SIZEOF_HEADERS / 2;\nx = SIZEOF_HEADERS/2;\n",
        &["Add spaces around `/`"],
        &[Same("x", "half")],
    ),
    (
        "//- /main.ld\ny = 0x10000;\nq = y / SIZEOF_HEADERS;\nx = y/SIZEOF_HEADERS;\n",
        &["Add spaces around `/`"],
        &[Same("x", "q")],
    ),
    (
        "//- /main.ld
base = 0x2000;
MEMORY { RAM : ORIGIN = base/2, LENGTH = 0x1000 }
SECTIONS { .text : { *(.text) } >RAM .data : { *(.data) *(.a) *(.b) } >RAM }
",
        &["Add spaces around `/`"],
        &[],
    ),
    (
        "//- /main.ld\ny = 0x2000;\nSECTIONS { .text y/2 : { *(.text) } }\n",
        &["Add spaces around `/`"],
        &[],
    ),
    (
        "//- /main.ld\nbase = 0x100;\nSECTIONS { .text base+0x10 : { *(.text) } x = ADDR(.text); }\n",
        &["Put `base+0x10` in parentheses"],
        &[Symbol("x", 0x110)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text 0x100 : { *(.text) } .data .+4 : { *(.data) } x = ADDR(.data); }\n",
        &["Put `.+4` in parentheses"],
        &[Symbol("x", 0x105)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) _etext=.; } }\n",
        &["Add spaces around `=`"],
        &[Symbol("_etext", 1)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) x =1; } }\n",
        &["Add spaces around `=`"],
        &[Symbol("x", 1)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) _etext=.\n} }\n",
        &["Add spaces around `=` and a `;`"],
        &[Symbol("_etext", 1)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { x=. *(.text) } .data : { *(.data) } }\n",
        &["Add spaces around `=` and a `;`"],
        &[Symbol("x", 0)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) x=1, y = 2; } }\n",
        &["Add spaces around `=`"],
        &[Symbol("x", 1), Symbol("y", 2)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) x= 1; } }\n",
        &["Add spaces around `=`"],
        &[Symbol("x", 1)],
    ),
    (
        "//- /main.ld\nSECTIONS { .text : { *(.text) . =ALIGN(16); } }\n",
        &["Add spaces around `=`"],
        &[Size(".text", 16)],
    ),
    (
        "//- /main.ld\nx = 2;\nSECTIONS { .text : { *(.text) x+=1; } }\n",
        &["Add spaces around `+=`"],
        &[Symbol("x", 3)],
    ),
    (
        "//- /main.ld\nSECTIONS { OVERLAY 0x100 : { .o1 { *(.a) x=1; } .o2 { *(.b) } } }\n",
        &["Add spaces around `=`"],
        // In an output section, ld reads a number assigned as an offset
        // in it.
        &[Symbol("x", 0x101)],
    ),
];

/// `(path, code, message)` of the errors in the files of `an`.
fn errors(an: &Analysis) -> Vec<(PathBuf, &'static str, String)> {
    an.files()
        .into_iter()
        .flat_map(|f| {
            diagnostics(an, f)
                .into_iter()
                .filter(|d| d.severity == Severity::Error)
                .map(move |d| (an.file_path(f).to_path_buf(), d.code, d.message))
        })
        .collect()
}

#[test]
fn every_quick_fix_resolves_its_diagnostic() {
    let ld = Ld::new("quick-fixes", OBJECT);
    // Each fixture as written, and with CRLF line endings.
    let fixtures = QUICK_FIX_FIXTURES
        .iter()
        .flat_map(|&(text, titles, reads)| {
            [
                (text.to_string(), titles, reads),
                (text.replace('\n', "\r\n"), titles, reads),
            ]
        });
    for (text, expected, reads) in fixtures {
        let (an, file) = multi_fixture(&text);
        let found = code_actions(
            &an,
            file,
            TextRange::up_to(TextSize::of(an.file_text(file))),
        );
        assert_eq!(titles(&found), expected, "{text}");
        let errors_before = errors(&an);
        for action in &found {
            let what = format!("{:?} in\n{text}", action.title);
            let changed = edited(&an, action);
            // The analysis of the fixed files.
            let mut fixed = Analysis::default();
            let mut files = Vec::new();
            for f in an.files() {
                let text = changed
                    .iter()
                    .find(|(c, _)| *c == f)
                    .map_or(an.file_text(f), |(_, text)| text.as_str());
                let path = an.file_path(f).to_path_buf();
                let relative = path.strip_prefix("/fixture").unwrap().to_path_buf();
                files.push((relative.display().to_string(), text.to_string()));
                fixed.set_file(path, text.to_string());
            }
            let main = fixed.file_for_path(an.file_path(file)).unwrap();
            let count = |an: &Analysis, file| {
                diagnostics(an, file)
                    .iter()
                    .filter(|d| d.code == action.diagnostic_code)
                    .count()
            };
            assert!(
                count(&fixed, main) < count(&an, file),
                "{what}: {:#?}",
                diagnostics(&fixed, main)
            );
            for error in errors(&fixed) {
                assert!(
                    errors_before.contains(&error),
                    "{what}: new error {error:?}"
                );
            }
            if let Some(ld) = &ld {
                let linked = ld
                    .link(&files)
                    .unwrap_or_else(|message| panic!("{what}: ld fails:\n{message}"));
                for read in reads {
                    match *read {
                        Symbol(name, value) => {
                            assert_eq!(linked.symbol(name), Some(value), "{what}: `{name}`");
                        }
                        Size(name, size) => {
                            assert_eq!(linked.section_size(name), Some(size), "{what}: `{name}`");
                        }
                        Same(name, other) => {
                            let value = linked.symbol(other).filter(|&v| v != 0);
                            assert!(value.is_some(), "{what}: `{other}`");
                            assert_eq!(linked.symbol(name), value, "{what}: `{name}`");
                        }
                    }
                }
            }
            // The fixed files format, and their formatting is stable.
            for (f, _) in &changed {
                let path = an.file_path(*f).to_path_buf();
                let f = fixed.file_for_path(&path).unwrap();
                let once = format(&fixed, f).unwrap_or_else(|| panic!("{what}: no format"));
                fixed.set_file(path, once.clone());
                assert_eq!(format(&fixed, f), Some(once), "{what}");
            }
        }
    }
}

#[test]
fn space_slashes_does_not_swallow_code_into_later_comment() {
    // Adding a space before `/*` here would comment out `b + c; /* real comment`
    // up to the later `*/`, silently deleting code.
    let text = "a = 8; b = 2; c = 1; x = a/* b + c; /* real comment */\n";
    assert_eq!(other_titles(text), Vec::<String>::new());
}

#[test]
fn remove_comma_handles_sibling_leading_commas() {
    for (text, fixed) in [
        (
            "SECTIONS { .t : { *(.text ,.data) } }\n",
            "SECTIONS { .t : { *(.text .data) } }\n",
        ),
        (
            "SECTIONS { .t : { *(,.text) } }\n",
            "SECTIONS { .t : { *(.text) } }\n",
        ),
        (
            "SECTIONS { .t : { EXCLUDE_FILE(a.o ,b.o) *(.text) } }\n",
            "SECTIONS { .t : { EXCLUDE_FILE(a.o b.o) *(.text) } }\n",
        ),
        (
            "SECTIONS { .t : { *(SORT_BY_NAME(,.a)) } }\n",
            "SECTIONS { .t : { *(SORT_BY_NAME(.a)) } }\n",
        ),
    ] {
        assert_fix(text, "Remove the comma", fixed);
    }
}

#[test]
fn usable_sections_rejects_cross_file_forward_sections() {
    let (an, _) = multi_fixture(
        "//- /main.ld\n\
         SECTIONS {\n\
         \x20 .before : { *(.before) }\n\
         \x20 INCLUDE sub.ld\n\
         \x20 .after : { *(.after) }\n\
         }\n\
         //- /sub.ld\n\
         . = ADDR(.afte);\n\
         . = ADDR(.befor);\n",
    );
    let sub = an.file_for_path("/fixture/sub.ld".as_ref()).unwrap();
    let found = code_actions(&an, sub, TextRange::up_to(TextSize::of(an.file_text(sub))));
    assert_eq!(change_titles(&found), ["Change to `.before`"]);
}

#[test]
fn change_to_compound_assignment_target() {
    assert_fix(
        "my_symbol = 0; my_symbl += 4;",
        "Change to `my_symbol`",
        "my_symbol = 0; my_symbol += 4;",
    );
}

#[test]
fn space_assignment_skips_comment_before_semicolon() {
    assert_fix(
        "SECTIONS { .t : { *(.text) _etext=. /* end */ ; } }\n",
        "Add spaces around `=`",
        "SECTIONS { .t : { *(.text) _etext = . /* end */ ; } }\n",
    );
}

#[test]
fn space_slashes_accepts_hex_number_operands() {
    assert_fix("x = $10/2;", "Add spaces around `/`", "x = $10 / 2;");
    assert_fix("x = ABh/2;", "Add spaces around `/`", "x = ABh / 2;");
    assert_fix(
        "y = 0x200; x = y/$10;",
        "Add spaces around `/`",
        "y = 0x200; x = y / $10;",
    );
    assert_fix(
        "y = 0x200; x = y/ABh;",
        "Add spaces around `/`",
        "y = 0x200; x = y / ABh;",
    );
}
