//! Goto definition, references and rename.

use crate::test_utils::{fixture, multi_fixture, multi_fixture_with_cursor};
use crate::{
    code_actions, diagnostics, document_highlights, document_links, goto_definition,
    prepare_rename, references, rename, Analysis, FileId, FileRange, TextRange, TextSize,
};

/// `(file name, text)` of each range.
fn texts(an: &Analysis, ranges: &[FileRange]) -> Vec<(String, String)> {
    ranges
        .iter()
        .map(|r| {
            let path = an.file_path(r.file);
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                an.file_text(r.file)[r.range].to_string(),
            )
        })
        .collect()
}

fn pair(file: &str, text: &str) -> (String, String) {
    (file.to_string(), text.to_string())
}

const REGIONS: &str = "MEMORY { RAM : ORIGIN = 0x1000, LENGTH = 4K }\n\
    SECTIONS {\n\
        .data : { *(.data) } >$0RAM AT>RAM\n\
        _s = ORIGIN(RAM) + LENGTH(\"RAM\");\n\
    }\n";

#[test]
fn goto_region_from_gt() {
    let (an, file, at) = fixture(REGIONS);
    let defs = goto_definition(&an, file, at);
    assert_eq!(texts(&an, &defs), vec![pair("main.ld", "RAM")]);
    assert_eq!(defs[0].range.start(), 9.into());
}

#[test]
fn goto_from_the_definition_itself() {
    let (an, file, at) = fixture("MEMORY { R$0AM : ORIGIN = 0, LENGTH = 1 }");
    let defs = goto_definition(&an, file, at);
    assert_eq!(texts(&an, &defs), vec![pair("main.ld", "RAM")]);
}

#[test]
fn goto_returns_every_definition() {
    let (an, file, at) = fixture("a = 1;\nb = $0a;\na = 2;\n");
    let defs = goto_definition(&an, file, at);
    assert_eq!(defs.len(), 2);
}

#[test]
fn goto_nothing_on_keywords_and_undefined_names() {
    let (an, file, at) = fixture("SECTIONS { .t : { x = und$0efined; } }");
    assert!(goto_definition(&an, file, at).is_empty());
    let (an, file, at) = fixture("SEC$0TIONS { }");
    assert!(goto_definition(&an, file, at).is_empty());
}

#[test]
fn goto_symbol_across_include() {
    let (an, file, at) = multi_fixture_with_cursor(
        "//- /main.ld\nINCLUDE sym.ld\nx = $0shared;\n//- /sym.ld\nshared = 4;\n",
    );
    let defs = goto_definition(&an, file, at);
    assert_eq!(texts(&an, &defs), vec![pair("sym.ld", "shared")]);
}

#[test]
fn goto_include_path() {
    let (an, file, at) =
        multi_fixture_with_cursor("//- /main.ld\nINCLUDE $0sym.ld\n//- /sym.ld\nshared = 4;\n");
    let defs = goto_definition(&an, file, at);
    assert_eq!(defs.len(), 1);
    assert_eq!(an.file_path(defs[0].file).file_name().unwrap(), "sym.ld");
    assert_eq!(defs[0].range, TextRange::empty(0.into()));
}

#[test]
fn goto_unresolved_include_path_is_empty() {
    let (an, file, at) = fixture("INCLUDE $0missing.ld\n");
    assert!(goto_definition(&an, file, at).is_empty());
}

#[test]
fn goto_quoted_argument() {
    let (an, file, at) =
        fixture("MEMORY { \"CC RAM\" : ORIGIN = 0, LENGTH = 1 }\nx = ORIGIN($0\"CC RAM\");\n");
    let defs = goto_definition(&an, file, at);
    assert_eq!(texts(&an, &defs), vec![pair("main.ld", "\"CC RAM\"")]);
}

#[test]
fn references_region_all_kinds() {
    let (an, file, at) = fixture(REGIONS);
    let refs = references(&an, file, at, true);
    assert_eq!(
        texts(&an, &refs),
        vec![
            pair("main.ld", "RAM"),
            pair("main.ld", "RAM"),
            pair("main.ld", "RAM"),
            pair("main.ld", "RAM"),
            pair("main.ld", "\"RAM\""),
        ]
    );
    let starts: Vec<_> = refs.iter().map(|r| r.range.start()).collect();
    assert!(starts.windows(2).all(|w| w[0] < w[1]));
    let without = references(&an, file, at, false);
    assert_eq!(without.len(), 4);
    assert!(without.iter().all(|r| r.range.start() != 9.into()));
}

#[test]
fn references_to_a_region_named_in_a_section_type() {
    let text = "MEMORY { $0RAM : ORIGIN = 0, LENGTH = 1K }\nSECTIONS {\n  \
                .data (TYPE = ORIGIN(RAM) ? 1 : 1) : { *(.data) } >RAM\n}\n";
    let (an, file, at) = fixture(text);
    let ranges: Vec<TextRange> = references(&an, file, at, true)
        .iter()
        .map(|r| r.range)
        .collect();
    let range = |start: u32, end: u32| TextRange::new(start.into(), end.into());
    assert_eq!(ranges, [range(9, 12), range(75, 78), range(105, 108)]);
}

#[test]
fn references_include_extern_insert_and_nocrossrefs() {
    let (an, file, at) = fixture(
        "EXTERN(sy$0m)\nsym = 1;\nSECTIONS { .a : { } NOCROSSREFS(.a .b) }\nINSERT AFTER .a\n",
    );
    assert_eq!(references(&an, file, at, true).len(), 2);
    let (an, file, at) = fixture(
        "EXTERN(sym)\nsym = 1;\nSECTIONS { $0.a : { } NOCROSSREFS(.a .b) }\nINSERT AFTER .a\n",
    );
    assert_eq!(references(&an, file, at, true).len(), 3);
}

#[test]
fn references_from_a_shared_file_cover_every_root() {
    let (an, file, at) = multi_fixture_with_cursor(
        "//- /common.ld\nMEMORY { $0RAM : ORIGIN = 0, LENGTH = 1 }\n\
         //- /a.ld\nINCLUDE common.ld\nSECTIONS { .a : { } > RAM }\n\
         //- /b.ld\nINCLUDE common.ld\nSECTIONS { .b : { } > RAM }\n",
    );
    let refs = references(&an, file, at, true);
    assert_eq!(
        texts(&an, &refs),
        vec![
            pair("a.ld", "RAM"),
            pair("b.ld", "RAM"),
            pair("common.ld", "RAM"),
        ]
    );
}

#[test]
fn references_from_a_root_find_the_other_roots_too() {
    let (an, file, at) = multi_fixture_with_cursor(
        "//- /common.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\n\
         //- /a.ld\nINCLUDE common.ld\nSECTIONS { .a : { } > $0RAM }\n\
         //- /b.ld\nINCLUDE common.ld\nSECTIONS { .b : { } > RAM }\n",
    );
    assert_eq!(references(&an, file, at, true).len(), 3);
}

#[test]
fn references_to_an_undefined_name() {
    let (an, file, at) = fixture("a = $0nope;\nb = nope + 1;\n");
    let refs = references(&an, file, at, true);
    assert_eq!(refs.len(), 2);
}

#[test]
fn references_are_empty_without_a_name() {
    let (an, file, at) = fixture("SEC$0TIONS { }");
    assert!(references(&an, file, at, true).is_empty());
}

fn apply(an: &Analysis, edits: &[(FileId, TextRange, String)], file: FileId) -> String {
    let mut text = an.file_text(file).to_string();
    for (f, range, new) in edits.iter().rev() {
        if *f == file {
            text.replace_range(std::ops::Range::<usize>::from(*range), new);
        }
    }
    text
}

#[test]
fn rename_region_across_files() {
    let (an, file, at) = multi_fixture_with_cursor(
        "//- /common.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\n\
         //- /a.ld\nINCLUDE common.ld\nSECTIONS { .a : { } > $0RAM x = ORIGIN(RAM); }\n\
         //- /b.ld\nINCLUDE common.ld\nSECTIONS { .b : { } > RAM }\n",
    );
    let edits = rename(&an, file, at, "SRAM").unwrap();
    assert_eq!(edits.len(), 4);
    let mut sorted = edits.clone();
    sorted.sort_by_key(|(f, r, _)| (an.file_path(*f).to_path_buf(), r.start()));
    assert_eq!(edits, sorted);
    let common = an.file_for_path("/fixture/common.ld".as_ref()).unwrap();
    assert_eq!(
        apply(&an, &edits, common),
        "MEMORY { SRAM : ORIGIN = 0, LENGTH = 1 }\n"
    );
    assert_eq!(
        apply(&an, &edits, file),
        "INCLUDE common.ld\nSECTIONS { .a : { } > SRAM x = ORIGIN(SRAM); }\n"
    );
}

#[test]
fn rename_keeps_quotes_of_quoted_occurrences() {
    let (an, file, at) =
        fixture("MEMORY { \"CC RAM\" : ORIGIN = 0, LENGTH = 1 }\nx = ORIGIN($0\"CC RAM\");\n");
    let edits = rename(&an, file, at, "DDR 2").unwrap();
    assert_eq!(
        apply(&an, &edits, file),
        "MEMORY { \"DDR 2\" : ORIGIN = 0, LENGTH = 1 }\nx = ORIGIN(\"DDR 2\");\n"
    );
}

#[test]
fn rename_quoted_symbols() {
    let (an, file, at) = fixture("\"a b\" = 1;\nx = $0\"a b\" + 1;\nPROVIDE(\"a b\" = 2);\n");
    let edits = rename(&an, file, at, "c d").unwrap();
    assert_eq!(
        apply(&an, &edits, file),
        "\"c d\" = 1;\nx = \"c d\" + 1;\nPROVIDE(\"c d\" = 2);\n"
    );
    let (an, file, at) = fixture("$0y = 1;\nx = \"y\" + y;\n");
    let edits = rename(&an, file, at, "z").unwrap();
    assert_eq!(apply(&an, &edits, file), "z = 1;\nx = \"z\" + z;\n");
}

#[test]
fn rename_mixed_quoted_and_bare_keeps_both_forms() {
    let (an, file, at) =
        fixture("MEMORY { $0RAM : ORIGIN = 0, LENGTH = 1 }\nx = ORIGIN(\"RAM\");\n");
    let edits = rename(&an, file, at, "DDR").unwrap();
    assert_eq!(
        apply(&an, &edits, file),
        "MEMORY { DDR : ORIGIN = 0, LENGTH = 1 }\nx = ORIGIN(\"DDR\");\n"
    );
    assert!(rename(&an, file, at, "DDR 2").is_err());
}

#[test]
fn rename_keyword_rejected() {
    let (an, file, at) = fixture("SEC$0TIONS { }");
    assert!(rename(&an, file, at, "x").is_err());
    assert_eq!(prepare_rename(&an, file, at), None);
    let (an, file, at) = fixture("x = AL$0IGN(4);");
    assert!(rename(&an, file, at, "y").is_err());
}

#[test]
fn rename_dot_discard_and_runtime_symbols_rejected() {
    let (an, file, at) = fixture("SECTIONS { $0. = 4; }");
    assert!(rename(&an, file, at, "y").is_err());
    let (an, file, at) = fixture("SECTIONS { /DIS$0CARD/ : { *(.x) } }");
    assert!(rename(&an, file, at, "y").is_err());
    let (an, file, at) = fixture("PROVIDE(a = Default$0Handler);");
    assert_eq!(
        rename(&an, file, at, "y").unwrap_err(),
        "no definition found"
    );
}

#[test]
fn rename_invalid_name_rejected() {
    let (an, file, at) = fixture("x$0 = 1;\ny = x;\n");
    assert!(rename(&an, file, at, "a b").is_err());
    assert!(rename(&an, file, at, "").is_err());
    assert!(rename(&an, file, at, "1abc").is_err());
    assert!(rename(&an, file, at, "a+b").is_err());
    assert!(rename(&an, file, at, "MEMORY").is_err());
    assert!(rename(&an, file, at, ".").is_err());
    assert!(rename(&an, file, at, "ok_name").is_ok());
    assert!(rename(&an, file, at, "x").is_ok());
}

#[test]
fn rename_quoted_name_rejects_quotes_and_newlines() {
    let (an, file, at) = fixture("MEMORY { $0\"A B\" : ORIGIN = 0, LENGTH = 1 }");
    assert!(rename(&an, file, at, "a\"b").is_err());
    assert!(rename(&an, file, at, "a\nb").is_err());
    assert!(rename(&an, file, at, "c d").is_ok());
}

#[test]
fn prepare_rename_is_the_name_inside_the_quotes() {
    let text = "MEMORY { \"A B\" : ORIGIN = 0, LENGTH = 1 }";
    let (an, file, at) = fixture(&text.replace("\"A", "\"$0A"));
    let range = prepare_rename(&an, file, at).unwrap();
    assert_eq!(&an.file_text(file)[range], "A B");
    let (an, file, at) = fixture("a$0 = 1;");
    let range = prepare_rename(&an, file, at).unwrap();
    assert_eq!(&an.file_text(file)[range], "a");
}

#[test]
fn rename_edits_are_unique_and_do_not_overlap() {
    let (an, file, at) = fixture("a$0 = 1;\nb = a + a;\nEXTERN(a)\n");
    let edits = rename(&an, file, at, "z").unwrap();
    assert_eq!(edits.len(), 4);
    for pair in edits.windows(2) {
        assert!(pair[0].1.end() <= pair[1].1.start());
    }
}

/// Renames from the first occurrence of `needle` in each of `files` and
/// returns the edits, asserting they are all the same.
fn rename_from_everywhere(
    an: &Analysis,
    starts: &[(&str, &str)],
    new_name: &str,
) -> Vec<(FileId, TextRange, String)> {
    let mut all = Vec::new();
    for (path, needle) in starts {
        let file = an
            .file_for_path(format!("/fixture/{path}").as_ref())
            .unwrap();
        let at = an.file_text(file).find(needle).expect("needle") as u32;
        all.push(rename(an, file, at.into(), new_name).unwrap());
    }
    for edits in &all[1..] {
        assert_eq!(edits, &all[0]);
    }
    all.remove(0)
}

fn edited_files(an: &Analysis, edits: &[(FileId, TextRange, String)]) -> Vec<String> {
    let mut files: Vec<String> = edits
        .iter()
        .map(|(f, _, _)| {
            an.file_path(*f)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into()
        })
        .collect();
    files.dedup();
    files
}

#[test]
fn rename_covers_regions_defined_in_every_root() {
    let (an, _) = multi_fixture(
        "//- /common.ld\nSECTIONS { .text : { } > RAM }\n\
         //- /a.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\nINCLUDE common.ld\n\
         //- /b.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\nINCLUDE common.ld\n",
    );
    let edits = rename_from_everywhere(
        &an,
        &[("a.ld", "RAM"), ("b.ld", "RAM"), ("common.ld", "RAM")],
        "SRAM",
    );
    assert_eq!(edits.len(), 3);
    assert_eq!(edited_files(&an, &edits), ["a.ld", "b.ld", "common.ld"]);
}

#[test]
fn rename_symbol_keeps_every_root_consistent() {
    let (an, _) = multi_fixture(
        "//- /common.ld\nx = 1;\n\
         //- /a.ld\nINCLUDE common.ld\nx = 2;\ny = x;\n\
         //- /b.ld\nINCLUDE common.ld\nz = x;\n",
    );
    let edits = rename_from_everywhere(
        &an,
        &[("b.ld", "x"), ("a.ld", "x = 2"), ("common.ld", "x")],
        "w",
    );
    assert_eq!(edits.len(), 4);
    assert_eq!(edited_files(&an, &edits), ["a.ld", "b.ld", "common.ld"]);
    let a = an.file_for_path("/fixture/a.ld".as_ref()).unwrap();
    assert_eq!(apply(&an, &edits, a), "INCLUDE common.ld\nw = 2;\ny = w;\n");
}

#[test]
fn every_entry_point_survives_offsets_past_the_end() {
    let (an, file, _) = fixture("x = 1;\ny = x;\n");
    let at = TextSize::of(an.file_text(file)) + TextSize::from(3);
    assert!(goto_definition(&an, file, at).is_empty());
    assert!(references(&an, file, at, true).is_empty());
    assert_eq!(prepare_rename(&an, file, at), None);
    assert!(rename(&an, file, at, "z").is_err());
}

#[test]
fn rename_rejects_names_the_context_reserves() {
    let (an, file, at) = fixture("MEMORY { $0RAM : ORIGIN = 0, LENGTH = 1 }\n");
    for name in ["o", "org", "ORIGIN", "l", "len", "LENGTH"] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    let (an, file, at) = fixture("PHDRS { $0text PT_LOAD; }\n");
    for name in ["NONE", "FILEHDR", "PHDRS", "AT", "FLAGS"] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    let (an, file, at) = fixture("SECTIONS { $0.a : { } }\nx = 1;\n");
    for name in [
        "MAP", "HLL", "SYSLIB", "FLOAT", "NOFLOAT", "AFTER", "BEFORE",
    ] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    let (an, file, at) = fixture("$0x = 1;\n");
    for name in ["FLOAT", "AFTER"] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    assert!(rename(&an, file, at, "NONE").is_ok());
}

#[test]
fn rename_rejects_names_ld_reads_as_numbers() {
    // In expressions, and where a region is declared after another one, ld
    // reads hex digits and a radix letter as a number; `$` and hex digits
    // it reads as one anywhere.
    let (an, file, at) = fixture("$0x = 1;\ny = x;\n");
    for name in ["BBB", "ABH", "ad", "$AB", "$abk"] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    for name in ["B", "BBBQ", "Ob", "$x", "$ABG"] {
        assert!(rename(&an, file, at, name).is_ok(), "{name}");
    }
    let (an, file, at) = fixture("MEMORY { ROM : o = 0, l = 1 $0RAM : o = 1, l = 1 }\n");
    assert!(rename(&an, file, at, "BBB").is_err());
    assert!(rename(&an, file, at, "RAMB").is_ok());
    // A bare name with `-` is refused as any other with it is.
    assert_eq!(
        rename(&an, file, at, "FD-CAN").unwrap_err(),
        "`FD-CAN` is not a valid name"
    );
    // After a fill expression, ld reads the next section name in expression
    // lookahead, so hex-suffixed words like `BBB`, `dead` and `ABh` read as
    // numbers too.
    let (an, file, at) = fixture("SECTIONS { $0.a : { } }\nx = SIZEOF(.a);\n");
    for name in ["BBB", "dead", "ABh", "$AB"] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
    for name in [".dead", "RAMB"] {
        assert!(rename(&an, file, at, name).is_ok(), "{name}");
    }
}

#[test]
fn memory_attribute_letters_are_not_keywords_when_renaming() {
    let (an, file, at) = fixture("a$0 /*c*/ = 1;\n");
    assert_eq!(rename(&an, file, at, "b").map(|e| e.len()), Ok(1));
    let (an, file, at) = fixture("r$0 = 1;\n");
    assert_eq!(rename(&an, file, at, "q").map(|e| e.len()), Ok(1));
    // Not a name, and a memory attribute letter is no keyword to report.
    let (an, file, at) = fixture("x = CONSTANT(r$0);\n");
    assert_eq!(
        rename(&an, file, at, "q").unwrap_err(),
        "nothing to rename here"
    );
}

/// `(path as covered, name of the target file)` of each link of `file`.
fn links(an: &Analysis, file: FileId) -> Vec<(String, String)> {
    document_links(an, file)
        .into_iter()
        .map(|(range, target)| {
            let name = an.file_path(target).file_name().unwrap();
            (
                an.file_text(file)[range].to_string(),
                name.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

const LINKS: &str = "//- /main.ld\nINCLUDE sym.ld\nSECTIONS {\n  INCLUDE \"out sec.ld\"\n}\n\
    //- /sym.ld\nshared = 4;\n//- /out sec.ld\n.text : { *(.text) }\n";

#[test]
fn links_for_resolved_includes() {
    let (an, main) = multi_fixture(LINKS);
    // A link covers the path, not the quotes around it.
    assert_eq!(
        links(&an, main),
        [pair("sym.ld", "sym.ld"), pair("out sec.ld", "out sec.ld")]
    );
}

#[test]
fn no_link_for_unresolved_include() {
    let (an, main) =
        multi_fixture("//- /main.ld\nINCLUDE missing.ld\nINCLUDE sym.ld\n//- /sym.ld\na = 1;\n");
    assert_eq!(links(&an, main), [pair("sym.ld", "sym.ld")]);
}

/// `(start, text, is a definition)` of each highlight at the `$0` of `text`.
fn highlights(text: &str) -> Vec<(usize, String, bool)> {
    let (an, file, at) = if text.starts_with("//- ") {
        multi_fixture_with_cursor(text)
    } else {
        fixture(text)
    };
    document_highlights(&an, file, at)
        .into_iter()
        .map(|(range, write)| {
            let start = usize::from(range.start());
            (start, an.file_text(file)[range].to_string(), write)
        })
        .collect()
}

/// The texts and kinds of [`highlights`], `W` for a definition and `R` for
/// a use.
fn kinds(text: &str) -> Vec<String> {
    highlights(text)
        .into_iter()
        .map(|(_, name, write)| format!("{} {name}", if write { 'W' } else { 'R' }))
        .collect()
}

const HIGHLIGHT: &str = "MEMORY { RAM : ORIGIN = 0, LENGTH = 4K }\n\
    SECTIONS {\n  .data : { *(.data) } >$0RAM\n}\nx = ORIGIN(RAM);\n";

#[test]
fn highlight_def_and_uses() {
    let found = highlights(HIGHLIGHT);
    let text = HIGHLIGHT.replace("$0", "");
    let starts: Vec<usize> = text.match_indices("RAM").map(|(at, _)| at).collect();
    assert_eq!(
        found,
        [
            (starts[0], "RAM".to_string(), true),
            (starts[1], "RAM".to_string(), false),
            (starts[2], "RAM".to_string(), false),
        ]
    );
}

#[test]
fn highlight_every_kind_of_name() {
    // A region, used by `>`, `AT>` and `ORIGIN()`, and as an alias target.
    assert_eq!(
        kinds(
            "MEMORY { R$0 : ORIGIN = 0, LENGTH = 1K }\nREGION_ALIAS(\"A\", R);\n\
             SECTIONS { .d : { } >R AT>R }\nx = ORIGIN(R);\n"
        ),
        ["W R", "R R", "R R", "R R", "R R"]
    );
    // An alias.
    assert_eq!(
        kinds(
            "MEMORY { R : ORIGIN = 0, LENGTH = 1K }\nREGION_ALIAS(\"A\", R);\n\
             SECTIONS { .d : { } >$0A }\n"
        ),
        ["W \"A\"", "R A"]
    );
    // A program header.
    assert_eq!(
        kinds("PHDRS { text PT_LOAD; }\nSECTIONS { .t : { *(.t) } :te$0xt }\n"),
        ["W text", "R text"]
    );
    // An output section, not the input sections of its name.
    assert_eq!(
        kinds("SECTIONS { .t : { *(.t) } }\na = ADDR(.t$0);\nb = SIZEOF(.t);\n"),
        ["W .t", "R .t", "R .t"]
    );
    // A symbol: assignments and `PROVIDE` define it.
    assert_eq!(
        kinds("s = 1;\nPROVIDE(s = 2);\nx = s$0 + 1;\ns += s;\n"),
        ["W s", "W s", "R s", "W s", "R s"]
    );
    // A name with no definition in sight.
    assert_eq!(kinds("x = gone$0 + gone;\n"), ["R gone", "R gone"]);
}

#[test]
fn highlight_only_in_the_current_file() {
    let files = "//- /main.ld\nINCLUDE sym.ld\nx = $0shared;\ny = shared;\n\
        //- /sym.ld\nshared = 4;\nz = shared;\n";
    assert_eq!(kinds(files), ["R shared", "R shared"]);
    // A file included twice is highlighted once for each of its own names.
    let twice = "//- /main.ld\nINCLUDE sym.ld\nINCLUDE sym.ld\nx = shared;\n\
        //- /sym.ld\nshared = 4;\nz = sha$0red;\n";
    assert_eq!(kinds(twice), ["W shared", "R shared"]);
}

#[test]
fn no_highlight_off_a_name() {
    for text in [
        "SEC$0TIONS { }\na = 1;",
        "a = 10$000;",
        "/* a$0 */\na = 1;",
        "a = 1;\n\n$0\nb = a;",
        "a =$0 1;",
        "INCLUDE mis$0sing.ld\n",
        "a = 1; $0",
        "",
    ] {
        assert_eq!(kinds(text), Vec::<String>::new(), "{text:?}");
    }
}

/// `text` with CRLF line endings.
fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// Where `range` of `lf` is in [`crlf`] of `lf`: one byte further for each
/// line break before.
fn shifted(lf: &str, range: TextRange) -> TextRange {
    let at = |offset: TextSize| {
        let breaks = lf[..usize::from(offset)].matches('\n').count();
        offset + TextSize::try_from(breaks).unwrap()
    };
    TextRange::new(at(range.start()), at(range.end()))
}

#[test]
fn crlf_ranges_for_new_features() {
    // Links.
    let (an, main) = multi_fixture(LINKS);
    let (crlf_an, crlf_main) = multi_fixture(&crlf(LINKS));
    assert_eq!(links(&crlf_an, crlf_main), links(&an, main));
    let expected: Vec<(TextRange, FileId)> = document_links(&an, main)
        .into_iter()
        .map(|(range, target)| (shifted(an.file_text(main), range), target))
        .collect();
    assert_eq!(expected.len(), 2);
    assert_eq!(document_links(&crlf_an, crlf_main), expected);

    // Highlights.
    let (an, file, at) = fixture(HIGHLIGHT);
    let (crlf_an, crlf_file, crlf_at) = fixture(&crlf(HIGHLIGHT));
    let expected: Vec<(TextRange, bool)> = document_highlights(&an, file, at)
        .into_iter()
        .map(|(range, write)| (shifted(an.file_text(file), range), write))
        .collect();
    assert_eq!(expected.len(), 3);
    assert_eq!(document_highlights(&crlf_an, crlf_file, crlf_at), expected);

    // Warnings.
    for (lf, code, covered) in [
        ("y = 8;\n\nx = y/2;\n", "glued-operator", "y/2"),
        (
            "SECTIONS\n{\n  .o : {\n    *(.a, .b)\n  }\n}\n",
            "glued-comma",
            ".a,",
        ),
        (
            "SECTIONS\n{\n  .t : {\n    _etext=.;\n  }\n}\n",
            "assignment-as-file",
            "_etext=.",
        ),
    ] {
        let (an, file, _) = fixture(lf);
        let (crlf_an, crlf_file, _) = fixture(&crlf(lf));
        let found = diagnostics(&crlf_an, crlf_file);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].code, code);
        assert_eq!(&crlf_an.file_text(crlf_file)[found[0].range], covered);
        assert_eq!(found[0].range, shifted(lf, diagnostics(&an, file)[0].range));
    }

    // A quick fix that inserts lines.
    let lf = "MEMORY\n{\n  RAM : ORIGIN = 0, LENGTH = 1\n}\nSECTIONS\n{\n  .t : {} >FLASH\n}\n";
    let fixed = |text: &str| {
        let (an, file, _) = fixture(text);
        let all = TextRange::up_to(TextSize::of(text));
        let action = code_actions(&an, file, all)
            .into_iter()
            .find(|a| a.title == "Add `FLASH` to MEMORY")
            .expect("the fix");
        let [edit] = action.edits.as_slice() else {
            panic!("{:?}", action.edits);
        };
        let mut text = text.to_string();
        text.replace_range(std::ops::Range::<usize>::from(edit.range), &edit.new_text);
        (edit.range, text)
    };
    let (range, result) = fixed(lf);
    let (crlf_range, crlf_result) = fixed(&crlf(lf));
    assert_eq!(crlf_range, shifted(lf, range));
    assert_eq!(crlf_result, crlf(&result));
}

#[test]
fn rename_refuses_files_outside_workspace() {
    let mut an = Analysis::default();
    an.set_workspace_roots(vec!["/ws".into()]);
    let ext = an.set_file(
        "/sdk/memory.ld".into(),
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n".into(),
    );
    let main = an.set_file(
        "/ws/main.ld".into(),
        "INCLUDE ../sdk/memory.ld\nSECTIONS { .t : {} > RAM }\n".into(),
    );
    let at = TextSize::from(an.file_text(main).find("RAM").unwrap() as u32);
    assert_eq!(prepare_rename(&an, main, at), None);
    assert!(rename(&an, main, at, "SRAM").is_err());

    let ext_at = TextSize::from(an.file_text(ext).find("RAM").unwrap() as u32);
    assert_eq!(prepare_rename(&an, ext, ext_at), None);
    assert!(rename(&an, ext, ext_at, "SRAM").is_err());
}

#[test]
fn rename_rejects_lexer_keywords() {
    let (an, file, at) = fixture("$0x = 1;\n");
    for name in [
        "BIND",
        "SPECIAL",
        "o",
        "org",
        "l",
        "len",
        "ASCIZ",
        "LINKER_VERSION",
    ] {
        assert!(rename(&an, file, at, name).is_err(), "{name}");
    }
}

#[test]
fn rename_rejects_collisions_and_discard_target() {
    let (an, file, at) = fixture("$0a = 1;\nb = 2;\n");
    assert!(rename(&an, file, at, "b").is_err());
    assert!(rename(&an, file, at, "a").is_ok());

    // Different DefKind does not collide.
    let (an, file, at) = fixture("MEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\n$0x = 1;\n");
    assert!(rename(&an, file, at, "RAM").is_ok());

    // Cross-file collision.
    let (an, _) = multi_fixture(
        "//- /common.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1 }\n\
         //- /a.ld\nINCLUDE common.ld\nSECTIONS { .a : {} > RAM }\n\
         //- /b.ld\nINCLUDE common.ld\nMEMORY { SRAM : ORIGIN = 1, LENGTH = 1 }\n",
    );
    let a = an.file_for_path("/fixture/a.ld".as_ref()).unwrap();
    let at = TextSize::from(an.file_text(a).find("RAM").unwrap() as u32);
    assert!(rename(&an, a, at, "SRAM").is_err());

    // Renaming any section to `/DISCARD/` is rejected (bare or quoted).
    let (an, file, at) = fixture("SECTIONS { $0.text : { *(.text) } }\n");
    assert!(rename(&an, file, at, "/DISCARD/").is_err());
    let (an, file, at) = fixture("SECTIONS { \"$0.text\" : { *(.text) } }\n");
    assert!(rename(&an, file, at, "/DISCARD/").is_err());
}

#[test]
fn prepare_rename_matches_rename_on_compound_only_symbol() {
    let (an, file, at) = fixture("$0x += 1;\n");
    assert_eq!(prepare_rename(&an, file, at), None);
    assert!(rename(&an, file, at, "y").is_err());

    let (an, file, at) = fixture("x = 0;\n$0x += 1;\n");
    assert!(prepare_rename(&an, file, at).is_some());
    assert!(rename(&an, file, at, "y").is_ok());
}
