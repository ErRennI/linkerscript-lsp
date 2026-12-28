//! Diagnostics, the keyword documentation table and the known symbols of
//! the Rust embedded runtimes.

use std::fs;
use std::path::{Path, PathBuf};

use crate::docs::{self, DocKind};
use crate::known_symbols::lookup_known;
use crate::test_utils::{fixture, multi_fixture};
use crate::{
    diagnostics, Analysis, Diagnostic, FileId, FragmentKind, Severity, TextRange, TextSize,
};

fn diags(text: &str) -> Vec<Diagnostic> {
    let (an, file, _) = fixture(text);
    diagnostics(&an, file)
}

fn codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags.iter().map(|d| d.code).collect()
}

/// Asserts that the diagnostics of `text`, in order, have the codes
/// `expected`.
#[track_caller]
fn assert_codes(text: &str, expected: &[&str]) {
    let d = diags(text);
    assert_eq!(codes(&d), expected, "{text:?}\n{d:#?}");
}

/// The only diagnostic of `text` with `code`, and the text it covers.
#[track_caller]
fn only(text: &str, code: &str) -> (Diagnostic, String) {
    let found: Vec<_> = diags(text).into_iter().filter(|d| d.code == code).collect();
    assert_eq!(found.len(), 1, "{text:?}\n{found:#?}");
    let d = found.into_iter().next().unwrap();
    let covered = text[d.range].to_string();
    (d, covered)
}

fn file(an: &Analysis, path: &str) -> FileId {
    an.file_for_path(Path::new(path)).unwrap()
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/tests/corpus")
}

fn read_corpus(name: &str) -> String {
    let path = corpus_dir().join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn errors(diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diags
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

// Whole scripts.

#[test]
fn valid_corpus_has_no_errors() {
    let mut names: Vec<String> = fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert!(names.len() >= 9, "{names:?}");
    for name in names {
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from(format!("/corpus/{name}")), read_corpus(&name));
        let errors = errors(diagnostics(&an, file));
        assert!(errors.is_empty(), "{name}: {errors:#?}");
    }
}

#[test]
fn rust_corpus_no_errors() {
    let mut link = read_corpus("cortex_m_rt_link.x");
    if !link.ends_with('\n') {
        link.push('\n');
    }
    let memory = read_corpus("cortex_m_memory.x");
    let (an, link_file) = multi_fixture(&format!("//- /link.x\n{link}//- /memory.x\n{memory}"));
    let d = diagnostics(&an, link_file);
    // Only `device.x`, which a device crate writes to `OUT_DIR`, is missing.
    assert_eq!(codes(&d), ["include-not-found"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(&link[d[0].range], "device.x");

    let memory_file = file(&an, "/fixture/memory.x");
    let d = diagnostics(&an, memory_file);
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn valid_script_has_no_diagnostics() {
    assert_codes(
        "MEMORY { RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }\n\
         ENTRY(main)\n\
         SECTIONS {\n\
             .data : { _sdata = .; *(.data*) _edata = .; } > RAM\n\
         }\n\
         _size = _edata - _sdata;\n",
        &[],
    );
}

// syntax

#[test]
fn syntax_error_is_error() {
    let (d, _) = only("SECTIONS { .text : { *(.text) }\n", "syntax");
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(d.message, "expected `}`");
}

// undefined-region

#[test]
fn undefined_region_in_a_section_type() {
    // The argument of `LENGTH` names a region there too.
    let text = "MEMORY{RAM : o = 0, l = 1K} SECTIONS{.x (TYPE = LENGTH(NOPE)) :{}}";
    let (d, covered) = only(text, "undefined-region");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "NOPE");
}

#[test]
fn undefined_region() {
    // GNU ld only warns, and places the section in its default region.
    let text = "MEMORY{RAM : o = 0, l = 1K} SECTIONS{.d :{} >FLSH}";
    assert_codes(text, &["undefined-region"]);
    let (d, covered) = only(text, "undefined-region");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "FLSH");
    assert_eq!(
        d.message,
        "memory region `FLSH` is not defined (ld will warn and place the section in \
         its default region)"
    );
}

#[test]
fn region_alias_counts() {
    assert_codes(
        "MEMORY{RAM : o = 0, l = 1K} REGION_ALIAS(\"R\", RAM) SECTIONS{.d :{}>R}",
        &[],
    );
}

#[test]
fn undefined_region_everywhere_a_region_is_named() {
    let d = diags(
        "MEMORY{RAM : o = 0, l = 1K}\n\
         REGION_ALIAS(\"R\", ROM)\n\
         SECTIONS{.d :{} >RAM AT>FLSH}\n\
         x = ORIGIN(NOPE) + LENGTH(NOPE);\n",
    );
    let found: Vec<_> = d.iter().map(|d| (d.code, d.severity)).collect();
    use Severity::*;
    // ld rejects only the alias of an undefined region, which an earlier
    // `-T` script may declare.
    assert_eq!(
        found,
        [
            ("undefined-region", Warning),
            ("undefined-region", Warning),
            ("undefined-region", Warning),
            ("undefined-region", Warning),
        ],
        "{d:#?}"
    );
    assert_eq!(
        d[0].message,
        "memory region `ROM` is not defined; ld stops with an error at a \
         `REGION_ALIAS` of it unless a script read before declares it"
    );
    assert!(
        d[1].message.contains("place the load address"),
        "{}",
        d[1].message
    );
    assert!(
        d[2].message.contains("read `ORIGIN(NOPE)` as 0"),
        "{}",
        d[2].message
    );
    assert!(
        d[3].message
            .contains("read `LENGTH(NOPE)` as 0xffffffffffffffff"),
        "{}",
        d[3].message
    );
}

#[test]
fn region_from_include() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE regions.ld\nSECTIONS { .t : {} > FLASH }\n\
         //- /regions.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1M }\n",
    );
    let d = diagnostics(&an, main);
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn region_from_memory_fragment() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { INCLUDE regions.ld }\nSECTIONS { .t : {} > FLASH }\n\
         //- /regions.ld\nFLASH : ORIGIN = 0, LENGTH = 1M, RAM : ORIGIN = 1M, LENGTH = 1M\n",
    );
    assert!(diagnostics(&an, main).is_empty());
    let regions = file(&an, "/fixture/regions.ld");
    assert!(diagnostics(&an, regions).is_empty());
}

// undefined-phdr

#[test]
fn undefined_phdr() {
    let text = "PHDRS { text PT_LOAD; } SECTIONS { .t : {} :text :data }";
    assert_codes(text, &["undefined-phdr"]);
    let (d, covered) = only(text, "undefined-phdr");
    // GNU ld 2.42 stops with `section `.t' assigned to non-existent phdr
    // `data'` where it makes a section placed in the segment, which the
    // inputs may decide, also where that section ends up empty, as with
    // `. = .;`; it links where a `PHDRS` in another script given with
    // `-T`, before or after this one, defines the segment (probes
    // accept_undefined_phdr_of_empty_section, linkfail_undefined_phdr,
    // linkfail_undefined_phdr_of_made_empty_section).
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "data");
    assert_eq!(
        d.message,
        "segment `data` is not defined in `PHDRS`; ld stops with an error if it makes a \
         section placed in it, unless a `PHDRS` in another script given with `-T` defines \
         the segment"
    );
    // ld does the same without any `PHDRS`.
    let (d, _) = only("SECTIONS { .t : {} :text }", "undefined-phdr");
    assert_eq!(d.severity, Severity::Warning);
}

#[test]
fn an_undefined_segment_is_a_warning_whatever_makes_the_section() {
    // ld makes the section whatever the inputs (`LONG`, an assignment,
    // `FILL`, `SPECIAL`), only where an input section goes in it
    // (`*(.text)`, `ONLY_IF_RO`), or never (an empty body, `/DISCARD/`,
    // `ONLY_IF_RW` with no input section description): each checked with
    // ld 2.42 and the 8 input sets. Another script given with `-T` may
    // define the segment in every case.
    for section in [
        ".t : { LONG(0) } :foo",
        ".t : { . = .; } :foo",
        ".t : { x = 1; } :foo",
        ".t : { FILL(0) } :foo",
        ".t : SPECIAL { LONG(0) } :foo",
        ".t (NOLOAD) : { LONG(0) } :foo",
        ".t : { *(.text) } :foo",
        ".t : ONLY_IF_RO { *(.text) } :foo",
        ".t 0x1000 : { *(.zzz) } :foo",
        ".t : {} :foo",
        "/DISCARD/ : { *(.text) } :foo",
        ".t : ONLY_IF_RW { LONG(0) } :foo",
    ] {
        let text = format!("PHDRS {{ text PT_LOAD; }}\nSECTIONS {{ {section} }}\n");
        let (d, covered) = only(&text, "undefined-phdr");
        assert_eq!(covered, "foo", "{text}");
        assert_eq!(d.severity, Severity::Warning, "{text}");
    }
}

#[test]
fn names_glued_after_section_bodies_are_read_as_ld_reads_them() {
    // GNU ld 2.42 reads `RAM:text` as one region, warns "memory region
    // `RAM:text' not declared" and links (probe accept_glued_tail_names).
    let memory = "MEMORY { RAM : ORIGIN = 0x1000, LENGTH = 0x1000 }\n";
    for text in [
        format!("{memory}SECTIONS {{ .t : {{ *(.text) }} >RAM:text }}"),
        format!("{memory}PHDRS {{ text PT_LOAD; }}\nSECTIONS {{ .t : {{}} >RAM:text :text }}"),
        format!("{memory}SECTIONS {{ .t : {{}} >RAM AT>RAM:text }}"),
    ] {
        assert_codes(&text, &["undefined-region"]);
        let (d, covered) = only(&text, "undefined-region");
        assert_eq!(d.severity, Severity::Warning, "{text}");
        assert_eq!(covered, "RAM:text");
    }
    // A segment `text=0x90` does not exist: "section `.t' assigned to
    // non-existent phdr `text=0x90'" (probe linkfail_glued_tail_phdr).
    let text = "PHDRS { text PT_LOAD; } SECTIONS { .t : { *(.text) } :text=0x90 }";
    let (d, covered) = only(text, "undefined-phdr");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "text=0x90");
}

/// The GNU ld manual writes a space before the `(` of
/// `INPUT_SECTION_FLAGS`; ld 2.42 links these and places the sections by
/// their flags (probe accept_section_flags_spaced).
#[test]
fn section_flags_after_a_space_are_read_as_flags() {
    for text in [
        "SECTIONS { .t : { INPUT_SECTION_FLAGS (SHF_ALLOC) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS\n(SHF_ALLOC) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS /* c */ (SHF_ALLOC) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS (SHF_MERGE & SHF_STRINGS) *(.text) } \
         .u : { INPUT_SECTION_FLAGS (!SHF_WRITE) *(.text) } }",
    ] {
        assert_codes(text, &[]);
    }
    let text = "SECTIONS { .t : { INPUT_SECTION_FLAGS ( SHF_NOPE) *(.text) } }";
    let (d, covered) = only(text, "unknown-section-flag");
    assert_eq!(covered, "SHF_NOPE");
    assert!(d.message.contains("`SHF_NOPE`"), "{}", d.message);
}

#[test]
fn unknown_section_flags_get_a_warning() {
    // GNU ld 2.42 warns "unrecognized INPUT_SECTION_FLAG SHF_ALLOC/*c*/"
    // and the description matches no section (probe
    // accept_glued_section_flag).
    for (flags, unknown) in [
        ("SHF_ALLOC/*c*/", "SHF_ALLOC/*c*/"),
        ("SHF_ALLOC/*c*/ & SHF_WRITE", "SHF_ALLOC/*c*/"),
        ("SHF_ALLOCX", "SHF_ALLOCX"),
        ("SHF_WRITE & 0x2", "0x2"),
        ("!!SHF_WRITE", "!!SHF_WRITE"),
        ("SHF_ALLOC&shf_write", "shf_write"),
    ] {
        let text = format!("SECTIONS {{ .t : {{ INPUT_SECTION_FLAGS({flags}) *(.text) }} }}");
        assert_codes(&text, &["unknown-section-flag"]);
        let (d, covered) = only(&text, "unknown-section-flag");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(covered, unknown);
        let name = unknown.strip_prefix('!').unwrap_or(unknown);
        assert_eq!(
            d.message,
            format!(
                "ld does not know the section flag `{name}`: it warns \"unrecognized \
                 INPUT_SECTION_FLAG\" and this input section description matches no section"
            )
        );
    }
    // The flags ld 2.42 knows, `SHF_ARM_PURECODE` on ARM targets.
    assert_codes(
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_WRITE & SHF_ALLOC & SHF_EXECINSTR & \
         SHF_MERGE & SHF_STRINGS & SHF_INFO_LINK & SHF_LINK_ORDER & SHF_OS_NONCONFORMING & \
         SHF_GROUP & SHF_TLS & SHF_MASKOS & SHF_EXCLUDE & !SHF_ARM_PURECODE) *(.text) } }",
        &[],
    );
}

#[test]
fn unclosed_quote_is_skipped_as_ld_skips_it() {
    // GNU ld 2.42 warns "ignoring invalid character `\"' in expression"
    // and links (probe accept_unclosed_quote).
    let text = "abc = 1;\nx = \"abc;\nSECTIONS { .text : { *(.text) } }\n";
    assert_codes(text, &["invalid-character"]);
    let (d, covered) = only(text, "invalid-character");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "\"");
}

#[test]
fn bare_assert_messages_name_no_symbol() {
    // GNU ld 2.42 links these: the message is one name, not an expression
    // (probe accept_bare_assert_messages).
    for text in [
        "a = 1;\nASSERT(1, a/2);",
        "ASSERT(1, stack_overflow);",
        "a = 1;\nx = ASSERT(1, a/2x);",
    ] {
        assert_codes(text, &[]);
        let (an, file, _) = crate::test_utils::fixture(text);
        let actions = crate::code_actions(
            &an,
            file,
            TextRange::up_to(TextSize::of(an.file_text(file))),
        );
        assert!(actions.is_empty(), "{text:?}: {actions:#?}");
    }
}

#[test]
fn quoted_phdr_is_defined() {
    // GNU ld 2.42 links this: `"p"` defines the segment `p`.
    assert_codes(
        "PHDRS { \"p\" PT_LOAD ; } \
         SECTIONS { .text : { *(.text) } :p .data : { *(.data) } :\"p\" }",
        &[],
    );
}

#[test]
fn a_segment_type_name_is_no_symbol() {
    // GNU ld 2.42 reads a name alone as the type of a segment, also quoted
    // or in parentheses, and links each (probe accept_segment_type_names).
    for ty in [
        "\"PT_LOAD\"",
        "(PT_LOAD)",
        "((\"PT_LOAD\"))",
        "\"PT_LOAD\" FLAGS(5)",
    ] {
        assert_codes(
            &format!("PHDRS {{ \"p\" {ty} ; }} SECTIONS {{ .text : {{ *(.text) }} :p }}"),
            &[],
        );
    }
    // In an expression it is a symbol, as ld reads it, which makes the type
    // nonconstant for ld.
    assert_codes(
        "PHDRS { p PT_LOAD + x ; } SECTIONS { .text : { *(.text) } :p }",
        &["segment-type", "undefined-symbol", "undefined-symbol"],
    );
}

#[test]
fn defined_phdr_and_none() {
    assert_codes(
        "PHDRS { text PT_LOAD; } SECTIONS { .t : {} :text .u : {} :NONE }",
        &[],
    );
}

// Downgrading undefined regions and segments.

#[test]
fn unresolved_include_downgrades_undefined_region() {
    let text = "INCLUDE memory.x\nSECTIONS { .t : {} > FLASH }\n";
    assert_codes(text, &["include-not-found", "undefined-region"]);
    let (d, _) = only(text, "undefined-region");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(
        d.message,
        "memory region `FLASH` is not defined in the files found; it may be in \
         `memory.x`, which was not found"
    );
}

#[test]
fn unresolved_include_elsewhere_in_the_closure_downgrades() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE a.ld\nSECTIONS { .t : {} > FLASH :text }\n\
         //- /a.ld\nINCLUDE missing.ld\n",
    );
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["undefined-region", "undefined-phdr"], "{d:#?}");
    assert!(d.iter().all(|d| d.severity == Severity::Warning), "{d:#?}");
    assert!(d[1].message.contains("`missing.ld`"), "{}", d[1].message);
    let a = file(&an, "/fixture/a.ld");
    assert_eq!(codes(&diagnostics(&an, a)), ["include-not-found"]);
}

#[test]
fn unresolved_include_downgrades_region_alias_and_phdr() {
    let text = "INCLUDE memory.x
REGION_ALIAS(\"R\", FLASH)
SECTIONS { .t : {} :text }
";
    let d = diags(text);
    assert_eq!(
        codes(&d),
        ["include-not-found", "undefined-region", "undefined-phdr"],
        "{d:#?}"
    );
    assert!(d.iter().all(|d| d.severity == Severity::Warning), "{d:#?}");
}

#[test]
fn include_in_another_context_downgrades() {
    // `frag.ld` is parsed as `a.ld` reads it, so the region `b.ld` gets
    // from it is not seen.
    let (an, _) = multi_fixture(
        "//- /a.ld\nSECTIONS { INCLUDE frag.ld }\n\
         //- /b.ld\nMEMORY { INCLUDE frag.ld }\nSECTIONS { .u : {} > FLASH }\n\
         //- /frag.ld\nFLASH : ORIGIN = 0, LENGTH = 1M\n",
    );
    let b = file(&an, "/fixture/b.ld");
    assert_eq!(
        an.fragment_kind(file(&an, "/fixture/frag.ld")),
        FragmentKind::SectionsBody
    );
    let d = diagnostics(&an, b);
    assert_eq!(codes(&d), ["undefined-region"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert!(d[0].message.contains("`frag.ld`"), "{}", d[0].message);
}

#[test]
fn standalone_fragment_downgrades_undefined_region() {
    let text = ".text : { *(.text) } > FLASH\n";
    let (an, file, _) = fixture(text);
    assert_eq!(an.fragment_kind(file), FragmentKind::SectionsBody);
    let d = diagnostics(&an, file);
    assert_eq!(codes(&d), ["undefined-region"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert!(
        d[0].message.contains("includes `main.ld`"),
        "{}",
        d[0].message
    );
}

// overlapping-regions

#[test]
fn overlap() {
    let text = "MEMORY{A : o = 0, l = 0x100 B : o = 0x80, l = 0x100}";
    assert_codes(text, &["overlapping-regions"]);
    let (d, covered) = only(text, "overlapping-regions");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "B");
    assert!(d.message.contains("`A`"), "{}", d.message);
}

#[test]
fn touching_not_overlap() {
    assert_codes("MEMORY{A : o = 0, l = 0x100 B : o = 0x100, l = 0x100}", &[]);
    assert_codes("MEMORY{A : o = 0, l = 0 B : o = 0, l = 0x100}", &[]);
}

#[test]
fn an_empty_region_overlaps_nothing() {
    // An empty region holds no address, wherever it is.
    let text = "MEMORY { Z : ORIGIN = 0x80, LENGTH = 0\n A : ORIGIN = 0, LENGTH = 0x100 }\n";
    assert_codes(text, &[]);
}

#[test]
fn overlap_needs_known_bounds() {
    assert_codes(
        "MEMORY{A : o = CONSTANT(MAXPAGESIZE), l = 0x100 B : o = 0x80, l = 0x100}",
        &[],
    );
    assert_codes(
        "MEMORY{A : o = ABSOLUTE(0), l = 0x100 B : o = 0x80, l = 0x100}",
        &["overlapping-regions"],
    );
}

#[test]
fn overlap_at_the_top_of_the_address_space() {
    assert_codes(
        "MEMORY{A : o = 0xFFFFFFFFFFFFFF00, l = 0x100 B : o = 0xFFFFFFFFFFFFFFF0, l = 0x10}",
        &["overlapping-regions"],
    );
}

#[test]
fn alias_does_not_overlap_its_region() {
    assert_codes("MEMORY{A : o = 0, l = 0x100} REGION_ALIAS(\"B\", A)", &[]);
}

#[test]
fn overlap_across_include() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { A : o = 0, l = 0x100 }\nINCLUDE more.ld\n\
         //- /more.ld\nMEMORY { B : o = 0x80, l = 0x100 }\n",
    );
    assert!(diagnostics(&an, main).is_empty());
    let more = file(&an, "/fixture/more.ld");
    assert_eq!(codes(&diagnostics(&an, more)), ["overlapping-regions"]);
}

// duplicate-region

#[test]
fn duplicate_region() {
    // GNU ld only warns, and the later ORIGIN and LENGTH win.
    let text = "MEMORY { R : o = 0, l = 1  S : o = 1, l = 1  R : o = 2, l = 1 }";
    assert_codes(text, &["duplicate-region"]);
    let (d, _) = only(text, "duplicate-region");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(usize::from(d.range.start()), text.rfind("R :").unwrap());
    assert_eq!(
        d.message,
        "memory region `R` is already defined (ld will warn and use this ORIGIN and \
         LENGTH for it)"
    );
}

#[test]
fn duplicate_region_alias() {
    // GNU ld rejects an alias whose name is taken.
    let d = diags(
        "MEMORY{A : o = 0, l = 1} REGION_ALIAS(\"A\", A) REGION_ALIAS(\"B\", A) REGION_ALIAS(\"B\", A)",
    );
    assert_eq!(codes(&d), ["duplicate-region", "duplicate-region"]);
    assert!(d.iter().all(|d| d.severity == Severity::Error), "{d:#?}");
    assert_eq!(
        d[0].message,
        "memory region `A` is already defined; ld stops with an error at this \
         `REGION_ALIAS`"
    );
}

#[test]
fn region_after_alias_of_the_same_name_is_warning() {
    // ld warns and redefines the region the alias stands for.
    let text = "MEMORY{A : o = 0, l = 1}\nREGION_ALIAS(\"R\", A)\nMEMORY{R : o = 0x300, l = 1}\n";
    let (d, covered) = only(text, "duplicate-region");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "R");
}

/// The diagnostics of each file of `fixture`, by path, for comparing
/// analyses of the same files opened in different orders.
fn diagnostics_by_path(fixture: &str) -> Vec<(String, Vec<Diagnostic>)> {
    let (an, _) = multi_fixture(fixture);
    let mut paths: Vec<String> = fixture
        .lines()
        .filter_map(|l| l.strip_prefix("//- "))
        .map(|p| format!("/fixture{}", p.trim()))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let d = diagnostics(&an, file(&an, &p));
            (p, d)
        })
        .collect()
}

/// `files` (`//- /path` sections) as one fixture, in the given order.
fn fixture_of(files: &[&str]) -> String {
    files.concat()
}

// GNU ld reads an `INCLUDE`d file where the `INCLUDE` is, so that is where
// its definitions come in the order of definitions.

const READ_ORDER_REGIONS: [&str; 2] = [
    "//- /main.ld\nINCLUDE more.ld\nMEMORY { RAM : ORIGIN = 0x1000, LENGTH = 1M }\n\
     SECTIONS { .text : { *(.text) } > RAM }\n",
    "//- /more.ld\nMEMORY { RAM : ORIGIN = 0x2000, LENGTH = 1M }\n",
];

#[test]
fn duplicate_region_across_include() {
    // ld 2.42: `main.ld:2: warning: redeclaration of memory region `RAM'`,
    // and `.text` is at 0x1000.
    let text = READ_ORDER_REGIONS[0]
        .strip_prefix("//- /main.ld\n")
        .unwrap();
    let (an, main) = multi_fixture(&fixture_of(&READ_ORDER_REGIONS));
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["duplicate-region"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(usize::from(d[0].range.start()), text.find("RAM :").unwrap());
    assert!(d[0].message.contains("use this ORIGIN"), "{}", d[0].message);
    let more = file(&an, "/fixture/more.ld");
    assert!(diagnostics(&an, more).is_empty());
}

#[test]
fn duplicate_region_from_memory_fragment() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { INCLUDE more.ld }\nMEMORY { RAM : o = 0x1000, l = 1M }\n\
         //- /more.ld\nRAM : o = 0x2000, l = 1M\n",
    );
    assert_eq!(codes(&diagnostics(&an, main)), ["duplicate-region"]);
    let more = file(&an, "/fixture/more.ld");
    assert!(diagnostics(&an, more).is_empty());
}

const READ_ORDER_ALIAS: [&str; 2] = [
    "//- /main.ld\nINCLUDE mem.ld\nREGION_ALIAS(\"RAM\", FLASH)\n",
    "//- /mem.ld\nMEMORY { FLASH : o = 0x100000, l = 1M  RAM : o = 0x1000, l = 0x1000 }\n",
];

/// GNU ld reads a script in order: a region placed in with `>A` before
/// `REGION_ALIAS("A", ...)` is made up there, and the alias is then a
/// redefinition; an alias of a region declared only after it is of no
/// region. It stops at either (probes linkfail_region_alias_after_use,
/// linkfail_region_alias_before_region, accept_region_alias_order).
#[test]
fn region_aliases_out_of_order_stop_ld() {
    const MEMORY: &str = "MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }\n";
    for (text, covered) in [
        (
            format!("{MEMORY}SECTIONS {{ .t : {{ *(.t) }} > A }}\nREGION_ALIAS(\"A\", RAM);\n"),
            "A",
        ),
        (
            format!(
                "{MEMORY}SECTIONS {{ .t : {{ *(.t) }} > RAM AT> A }}\nREGION_ALIAS(\"A\", RAM);\n"
            ),
            "A",
        ),
    ] {
        let (d, found) = only(&text, "region-alias-order");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Error, covered),
            "{text:?}"
        );
    }
    // The region of a `REGION_ALIAS` declared only after it: an earlier
    // `-T` script that declares it makes ld link, a Warning.
    for (text, covered) in [
        (
            format!("REGION_ALIAS(\"A\", RAM);\n{MEMORY}SECTIONS {{ .t : {{ *(.t) }} > A }}\n"),
            "RAM",
        ),
        (
            format!("{MEMORY}REGION_ALIAS(\"B\", A);\nREGION_ALIAS(\"A\", RAM);\n"),
            "A",
        ),
    ] {
        let (d, found) = only(&text, "region-alias-order");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Warning, covered),
            "{text:?}"
        );
    }
    for text in [
        format!("{MEMORY}REGION_ALIAS(\"A\", RAM);\nSECTIONS {{ .t : {{ *(.t) }} > A }}\n"),
        format!("{MEMORY}REGION_ALIAS(\"A\", RAM);\nREGION_ALIAS(\"B\", A);\n"),
        // ORIGIN and LENGTH are evaluated later, and make up no region.
        format!("{MEMORY}x = ORIGIN(A) + LENGTH(A);\nREGION_ALIAS(\"A\", RAM);\n"),
    ] {
        assert_codes(&text, &[]);
    }
}

/// Across an `INCLUDE`, the order is that in which ld reads the files.
#[test]
fn region_alias_order_follows_includes() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1M }\n\
         SECTIONS { .t : { *(.t) } > A }\nINCLUDE alias.ld\n\
         //- /alias.ld\nREGION_ALIAS(\"A\", RAM);\n",
    );
    assert_eq!(codes(&diagnostics(&an, main)), ["region-alias-order"]);
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1M }\nINCLUDE alias.ld\n\
         SECTIONS { .t : { *(.t) } > A }\n\
         //- /alias.ld\nREGION_ALIAS(\"A\", RAM);\n",
    );
    assert!(diagnostics(&an, main).is_empty());
}

/// GNU ld stops at an `INCLUDE` of a file it is reading: "linker script
/// file 'a.ld' appears multiple times". Reading a file twice, one after
/// the other, is no such cycle (probes in `included/`: cycle_a.ld and
/// cycle_b.ld, linkfail_include_cycle, accept_include_twice).
#[test]
fn include_cycles_stop_ld() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nINCLUDE b.ld\nSECTIONS { .t : { *(.t) } }\n\
         //- /b.ld\nx = 1;\nINCLUDE a.ld\n",
    );
    let b = file(&an, "/fixture/b.ld");
    for (file, covered) in [(a, "b.ld"), (b, "a.ld")] {
        let d = diagnostics(&an, file);
        assert_eq!(codes(&d), ["include-cycle"], "{d:#?}");
        // ld finds an INCLUDE from its working directory and the `-L`
        // paths, which may hold another file.
        assert_eq!(d[0].severity, Severity::Warning);
        assert_eq!(&an.file_text(file)[d[0].range], covered);
    }
    let (an, main) = multi_fixture("//- /main.ld\nINCLUDE main.ld\n");
    assert_eq!(codes(&diagnostics(&an, main)), ["include-cycle"]);
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE x.ld\nSECTIONS { .t : { *(.t) } }\nINCLUDE x.ld\n\
         //- /x.ld\ny = 1;\n",
    );
    assert!(diagnostics(&an, main).is_empty());
}

/// A chain of `n` files, each but the last including the next.
fn include_chain(n: usize) -> String {
    let mut text = String::new();
    for k in 1..=n {
        text.push_str(&format!("//- /f{k}.ld\n"));
        if k < n {
            text.push_str(&format!("INCLUDE f{}.ld\n", k + 1));
        } else {
            text.push_str("x = 1;\n");
        }
    }
    text
}

#[test]
fn includes_nested_too_deeply_stop_ld() {
    // ld 2.42 reads 10 files of an INCLUDE chain at most: "includes nested
    // too deeply" at the INCLUDE of the 11th.
    let (an, f1) = multi_fixture(&include_chain(11));
    let d = diagnostics(&an, f1);
    assert_eq!(codes(&d), ["include-depth"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(&an.file_text(f1)[d[0].range], "f2.ld");
    // The next file starts a chain of 10, which ld reads; but it may be
    // read through more INCLUDEs, as here.
    let f2 = file(&an, "/fixture/f2.ld");
    assert!(diagnostics(&an, f2).is_empty());
    let (an, f1) = multi_fixture(&include_chain(10));
    assert!(diagnostics(&an, f1).is_empty());
}

#[test]
fn alias_after_included_region_is_error() {
    // ld 2.42: `main.ld:2: error: redefinition of memory region alias `RAM'`.
    let (an, main) = multi_fixture(&fixture_of(&READ_ORDER_ALIAS));
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["duplicate-region"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Error);
    assert_eq!(
        d[0].message,
        "memory region `RAM` is already defined; ld stops with an error at this \
         `REGION_ALIAS`"
    );
    let mem = file(&an, "/fixture/mem.ld");
    assert!(diagnostics(&an, mem).is_empty());
}

#[test]
fn region_after_alias_across_include_is_warning() {
    // ld 2.42: `mem.ld:1: warning: redeclaration of memory region `R'`, and
    // the region `A` that `R` stands for moves to 0x3000.
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { A : o = 0x1000, l = 0x1000 }\nREGION_ALIAS(\"R\", A)\n\
         INCLUDE mem.ld\n\
         //- /mem.ld\nMEMORY { R : o = 0x3000, l = 0x1000 }\n",
    );
    assert!(diagnostics(&an, main).is_empty());
    let mem = file(&an, "/fixture/mem.ld");
    let d = diagnostics(&an, mem);
    assert_eq!(codes(&d), ["duplicate-region"]);
    assert_eq!(d[0].severity, Severity::Warning);
}

#[test]
fn duplicate_section_across_include() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS { INCLUDE sec.ld .text : { *(.data) } }\n\
         //- /sec.ld\n.text : { *(.text) }\n",
    );
    assert_eq!(codes(&diagnostics(&an, main)), ["duplicate-section"]);
    let sec = file(&an, "/fixture/sec.ld");
    assert!(diagnostics(&an, sec).is_empty());
}

#[test]
fn duplicates_do_not_depend_on_the_order_files_are_opened() {
    for files in [READ_ORDER_REGIONS, READ_ORDER_ALIAS] {
        let forward = diagnostics_by_path(&fixture_of(&files));
        let backward = diagnostics_by_path(&fixture_of(&[files[1], files[0]]));
        assert_eq!(forward, backward);
        assert!(forward.iter().any(|(_, d)| !d.is_empty()), "{forward:#?}");
    }
}

/// GNU ld reads such a file twice and warns about the regions it declares
/// again; the definitions count where the file is first read, and the
/// second `INCLUDE` is what is reported.
#[test]
fn included_twice_duplicate_region() {
    let main_text = "INCLUDE m.ld\nINCLUDE m.ld\n";
    let (an, main) = multi_fixture(&format!(
        "//- /a.ld\n{main_text}//- /m.ld\nMEMORY {{ R : o = 0, l = 1 }}\n"
    ));
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["included-twice"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(
        usize::from(d[0].range.start()),
        main_text.rfind("m.ld").unwrap()
    );
    assert!(
        d[0].message.contains("`m.ld`") && d[0].message.contains("`R`"),
        "{}",
        d[0].message
    );
    // Not repeated at the definitions.
    let m = file(&an, "/fixture/m.ld");
    assert!(diagnostics(&an, m).is_empty());
}

#[test]
fn included_twice_alias_is_error() {
    let (an, main) = multi_fixture(
        "//- /a.ld\nINCLUDE m.ld\nINCLUDE m.ld\n\
         //- /m.ld\nMEMORY { R : o = 0, l = 1 }\nREGION_ALIAS(\"A\", R)\n",
    );
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["included-twice"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Error);
    assert_eq!(
        d[0].message,
        "`m.ld` is already included, and reading it again defines memory region `R` and \
         region alias `A` again (ld stops with an error at the `REGION_ALIAS`)"
    );
    let m = file(&an, "/fixture/m.ld");
    assert!(diagnostics(&an, m).is_empty());
}

#[test]
fn included_twice_without_regions_is_silent() {
    // ld reads the same output section statements twice without complaint.
    let (an, main) = multi_fixture(
        "//- /a.ld\nINCLUDE m.ld\nINCLUDE m.ld\n\
         //- /m.ld\nSECTIONS { .t : { *(.text) } }\nx = 1;\n",
    );
    assert!(diagnostics(&an, main).is_empty());
}

#[test]
fn included_twice_through_another_file_is_reported_where_it_happens() {
    let (an, main) = multi_fixture(
        "//- /a.ld\nINCLUDE m.ld\nINCLUDE b.ld\n\
         //- /b.ld\nINCLUDE m.ld\n\
         //- /m.ld\nMEMORY { R : o = 0, l = 1 }\n",
    );
    assert!(diagnostics(&an, main).is_empty());
    let b = file(&an, "/fixture/b.ld");
    assert_eq!(codes(&diagnostics(&an, b)), ["included-twice"]);
}

#[test]
fn duplicates_in_an_include_cycle_terminate() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nMEMORY { R : o = 0, l = 1 }\nINCLUDE b.ld\n\
         //- /b.ld\nINCLUDE a.ld\nMEMORY { R : o = 2, l = 1 }\n",
    );
    let b = file(&an, "/fixture/b.ld");
    // Read from `a.ld`, the region of `b.ld` comes second. (ld stops at
    // the cycle; see `include_cycles_stop_ld`.)
    assert_eq!(
        codes(&diagnostics(&an, b)),
        ["include-cycle", "duplicate-region"]
    );
    assert_eq!(codes(&diagnostics(&an, a)), ["include-cycle"]);
}

#[test]
fn shared_include_is_no_duplicate_across_roots() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nINCLUDE common.ld\nMEMORY { RAM : o = 0, l = 1 }\n\
         SECTIONS { .t : {} > RAM }\n\
         //- /b.ld\nINCLUDE common.ld\nMEMORY { RAM : o = 0, l = 1 }\n\
         SECTIONS { .t : {} > RAM }\n\
         //- /common.ld\nMEMORY { FLASH : o = 0x100, l = 1 }\nSECTIONS { .c : {} > FLASH }\n",
    );
    let common = file(&an, "/fixture/common.ld");
    // The model of the shared file sees both scripts.
    let model = an.model(common);
    assert_eq!(model.defs_named(crate::DefKind::Region, "RAM").count(), 2);
    for f in [a, file(&an, "/fixture/b.ld"), common] {
        let d = diagnostics(&an, f);
        assert!(d.is_empty(), "{d:#?}");
    }
}

// duplicate-section

#[test]
fn duplicate_section_is_warning() {
    let text = "SECTIONS { .a : { *(.a) } .a : { *(.b) } }";
    assert_codes(text, &["duplicate-section"]);
    let (d, _) = only(text, "duplicate-section");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(usize::from(d.range.start()), text.rfind(".a :").unwrap());
}

#[test]
fn discard_and_constrained_sections_are_not_duplicates() {
    assert_codes(
        "SECTIONS {\n\
             /DISCARD/ : { *(.x) }\n\
             /DISCARD/ : { *(.y) }\n\
             .e : ONLY_IF_RO { *(.e) }\n\
             .e : ONLY_IF_RW { *(.e) }\n\
         }",
        &[],
    );
}

// include-not-found

#[test]
fn include_not_found_is_warning() {
    let text = "INCLUDE nope.ld\n";
    let (d, covered) = only(text, "include-not-found");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "nope.ld");
    assert_codes(text, &["include-not-found"]);
}

#[test]
fn found_include_is_no_diagnostic() {
    let (an, main) = multi_fixture("//- /main.ld\nINCLUDE \"b.ld\"\n//- /b.ld\nx = 1;\n");
    assert!(diagnostics(&an, main).is_empty());
}

// undefined-symbol

#[test]
fn undefined_symbol_is_warning() {
    let text = "x = foo + 1;\n";
    assert_codes(text, &["undefined-symbol"]);
    let (d, covered) = only(text, "undefined-symbol");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "foo");
}

#[test]
fn defined_symbols_are_not_warned() {
    assert_codes(
        "a = 1;\nPROVIDE(b = 2);\nSECTIONS { .t : { c = .; } }\nx = a + b + c + d;\nd = 4;\n",
        &[],
    );
}

#[test]
fn symbol_from_include_is_defined() {
    let (an, main) =
        multi_fixture("//- /main.ld\nINCLUDE syms.ld\nx = foo;\n//- /syms.ld\nfoo = 1;\n");
    assert!(diagnostics(&an, main).is_empty());
}

#[test]
fn exempt_names_are_not_warned() {
    assert_codes(
        "ENTRY(start)\n\
         EXTERN(ext1 ext2)\n\
         x = DEFINED(maybe) ? 1 : 0;\n\
         SECTIONS {\n\
             . = SIZEOF_HEADERS;\n\
             .n (TYPE = SHT_NOTE) : { *(.n) }\n\
         }\n\
         y = CONSTANT(MAXPAGESIZE) + SEGMENT_START(text , 0);\n",
        &[],
    );
}

#[test]
fn defined_guard_exempts_the_guarded_use() {
    assert_codes("x = DEFINED(foo) ? foo : 0;\n", &[]);
    assert_codes("x = DEFINED(foo) ? bar : 0;\n", &["undefined-symbol"]);
}

#[test]
fn defined_negated_guard_still_warns() {
    let (d, covered) = only("x = !DEFINED(foo) ? foo : 0;\n", "undefined-symbol");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "foo");
}

#[test]
fn defined_else_branch_still_warns() {
    let (d, covered) = only("x = DEFINED(foo) ? 0 : foo;\n", "undefined-symbol");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "foo");
}

#[test]
fn defined_guards_silence_only_the_uses_they_guard() {
    assert_codes("x = DEFINED(foo) ? foo : 0;\n", &[]);
    assert_codes("x = !DEFINED(foo) ? 0 : foo;\n", &[]);
    assert_codes("x = (DEFINED(foo)) ? foo : 0;\n", &[]);
    assert_codes("x = DEFINED(foo) && DEFINED(bar) ? foo + bar : 0;\n", &[]);
    assert_codes(
        "x = !(DEFINED(foo) || DEFINED(bar)) ? 0 : foo;\n",
        &["undefined-symbol"],
    );
}

#[test]
fn defined_guard_through_or_and_and_follows_polarity() {
    // `a || b` is true when only `bar` is defined, so `foo` may be undefined.
    assert_codes(
        "x = DEFINED(foo) || DEFINED(bar) ? foo : 0;\n",
        &["undefined-symbol"],
    );
    // The `else` branch of `a || b` is taken when neither is defined.
    assert_codes(
        "x = DEFINED(foo) || DEFINED(bar) ? 0 : foo;\n",
        &["undefined-symbol"],
    );
    // `!(a && b)` is false only when both are defined.
    assert_codes("x = !(DEFINED(foo) && DEFINED(bar)) ? 0 : foo;\n", &[]);
}

#[test]
fn cortex_m_rt_symbols_not_warned() {
    assert_codes(
        "PROVIDE(NonMaskableInt = DefaultHandler);\n\
         EXTERN(__EXCEPTIONS);\n\
         ENTRY(Reset);\n\
         x = __pre_init;\n\
         y = DefaultHandler_ + HardFault_ + DefaultPreInit;\n",
        &[],
    );
}

#[test]
fn riscv_rt_symbols_not_warned() {
    assert_codes(
        "PROVIDE(hal_main = main);\n\
         PROVIDE(ExceptionHandler = abort);\n\
         x = _start + _setup_interrupts + _default_start_trap + _start_trap_rust;\n",
        &[],
    );
}

#[test]
fn known_symbols_name_their_crate() {
    let reset = lookup_known("Reset").unwrap();
    assert_eq!(reset.source, "cortex-m-rt");
    assert!(!reset.doc.is_empty());
    assert_eq!(lookup_known("_start").unwrap().source, "riscv-rt");
    assert_eq!(lookup_known("_mp_hook").unwrap().source, "riscv-rt");
    let pre_init = lookup_known("__pre_init").unwrap().source;
    assert!(
        pre_init.contains("cortex-m-rt") && pre_init.contains("riscv-rt"),
        "{pre_init}"
    );
    assert!(lookup_known("not_a_runtime_symbol").is_none());
}

// glued-operator

#[test]
fn glued_operator_warning() {
    // GNU ld 2.42 fails this link with "undefined symbol `y/2' referenced
    // in expression" (probe linkfail_glued_slash).
    let text = "y = 8; x = y/2;";
    let d = diags(text);
    assert_eq!(codes(&d), ["glued-operator"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(&text[d[0].range], "y/2");
    assert!(d[0].message.contains("one symbol name"), "{}", d[0].message);
    assert!(d[0].message.contains("spaces"), "{}", d[0].message);
    assert!(d[0].message.contains("`/`"), "{}", d[0].message);
}

#[test]
fn glued_operator_names_the_operator_ld_read_on_through() {
    for (text, name, op) in [
        ("a = 1; b = 2; x = a~b;", "a~b", "`~`"),
        ("x = ./2;", "./2", "`/`"),
        // ld reads the `*` as a product, so that spaces around `/` would
        // make no division.
        ("y = 8; x = y/*2;", "y/", "`/*`"),
        (
            "MEMORY { R : ORIGIN = base/2, LENGTH = 1K }",
            "base/2",
            "`/`",
        ),
        ("x = a~b/2;", "a~b/2", "`~`"),
    ] {
        let (d, covered) = only(text, "glued-operator");
        assert_eq!(covered, name, "{text}");
        assert!(d.message.contains(op), "{text}: {}", d.message);
        assert_eq!(d.severity, Severity::Warning, "{text}");
        assert!(!codes(&diags(text)).contains(&"undefined-symbol"), "{text}");
    }
}

#[test]
fn a_comment_glued_to_a_name_is_no_comment_for_ld() {
    // GNU ld 2.42 reads `_end/` and then `* c */`, a syntax error (probe
    // reject_comment_glued_to_expression_name); with a space before `/*`,
    // the comment is one (probe accept_comment_after_a_name_with_a_space).
    let text = "x = _end/* c */;";
    let (d, covered) = only(text, "glued-operator");
    assert_eq!(covered, "_end/");
    assert_eq!(
        d.message,
        "ld reads `_end/` as one symbol name, which is not defined in the script: \
         right after a name, `/*` starts no comment for ld; with a space before \
         `/*`, it does"
    );
    assert_codes("_end = 1; x = _end /* c */;", &[]);
    // With no `*/` after it, ld reads the `*` as a product: `x/ * 2`
    // (probe accept_address_word_glued_comment).
    for text in [
        "x = _end/* 2;",
        "SECTIONS { .text x/* 2 : { *(.text) } }",
        "SECTIONS { .text x/*(y) : { *(.text) } }",
    ] {
        let (d, _) = only(text, "glued-operator");
        assert!(
            d.message.ends_with(
                "and the `*` after it as a product: right after a name, `/*` starts no \
                 comment for ld"
            ),
            "{text}: {}",
            d.message
        );
    }
}

#[test]
fn glued_tilde_advice_says_it_is_a_prefix_operator() {
    // `x = a ~ b;` is a syntax error for GNU ld 2.42 (probe
    // reject_spaced_tilde): `~` is the complement, a prefix operator only.
    let (d, _) = only("a = 1; b = 2; x = a~b;", "glued-operator");
    assert_eq!(
        d.message,
        "ld reads `a~b` as one symbol name, which is not defined in the script; `~` is only \
         a prefix operator for ld (the complement), so `a ~ b` is no expression either"
    );
    let (d, _) = only("x = a~ + 1;", "glued-operator");
    assert!(
        d.message.ends_with("so `a ~` is no expression either"),
        "{}",
        d.message
    );
}

#[test]
fn glued_names_that_are_defined_or_quoted_are_no_glued_operators() {
    // GNU ld 2.42 links these: the glued names are defined, or guarded by
    // `DEFINED`, and the division has spaces.
    assert_codes("y/2 = 4; x = y/2;", &[]);
    assert_codes("\"a~b\" = 1; x = a~b;", &[]);
    assert_codes("y = 8; x = y / 2;", &[]);
    assert_codes("x = DEFINED(y/2) ? y/2 : 0;", &[]);
    // A quoted name is read as written: an undefined one is no glued
    // operator.
    assert_codes("x = \"y/2\";", &["undefined-symbol"]);
}

/// A `~` that starts the first word of an output section's address is part
/// of the name for GNU ld, which reads that word as in commands: `~y/20`
/// is one symbol there, as `y/20` is in expressions, where a `~` before a
/// name is the complement (probe accept_address_tilde_names).
#[test]
fn a_tilde_that_starts_the_first_word_of_an_address_is_part_of_the_name() {
    let text = "y = 0x40000;\nSECTIONS { .text ~y/20 : { *(.text) } }\n";
    let (d, found) = only(text, "glued-operator");
    assert_eq!(found, "~y/20");
    assert_eq!(
        d.message,
        "ld reads `~y/20`, the first word of the address, as one symbol name, which is not \
         defined in the script"
    );
    let (d, found) = only(
        "y = 1;\nSECTIONS { .text ~y : { *(.text) } }\n",
        "glued-operator",
    );
    assert_eq!(found, "~y");
    assert!(
        d.message
            .ends_with("; in parentheses, as `(~y)`, ld reads an expression"),
        "{}",
        d.message
    );
}

/// The script of `ld --verbose`, if GNU ld is on the `PATH`.
fn ld_default_script() -> Option<String> {
    let out = std::process::Command::new("ld")
        .arg("--verbose")
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let rule = "==================================================";
    let start = text.find(rule)? + rule.len();
    let end = start + text[start..].find(rule)?;
    Some(text[start..end].trim_start_matches('\n').to_string())
}

/// The scripts in `/usr/lib/*/ldscripts/` (the ones binutils installs), if
/// that directory exists; none otherwise.
fn binutils_ldscripts() -> Vec<(String, String)> {
    let Ok(libs) = std::fs::read_dir("/usr/lib") else {
        return Vec::new();
    };
    let mut scripts = Vec::new();
    for dir in libs.flatten().map(|e| e.path().join("ldscripts")) {
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in files.flatten().map(|e| e.path()) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                scripts.push((path.display().to_string(), text));
            }
        }
    }
    scripts
}

/// The codes of the warnings that real scripts must never get.
const NEW_WARNINGS: &[&str] = &[
    "glued-operator",
    "glued-comma",
    "assignment-as-file",
    "undefined-section",
    "unknown-section-flag",
];

/// The diagnostics with a code of [`NEW_WARNINGS`] of the script `text`.
fn new_warnings(name: &str, text: &str) -> Vec<Diagnostic> {
    let mut an = Analysis::default();
    let file = an.set_file(PathBuf::from(format!("/real/{name}")), text.to_string());
    diagnostics(&an, file)
        .into_iter()
        .filter(|d| NEW_WARNINGS.contains(&d.code))
        .collect()
}

#[test]
fn new_warnings_silent_on_real_scripts() {
    // The check does find them where they apply.
    assert_eq!(new_warnings("glued.ld", "y = 8; x = y/2;").len(), 1);
    let as_file = "SECTIONS { .t : { _etext=.; } }";
    assert_eq!(new_warnings("as-file.ld", as_file).len(), 1);
    let flag = "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOCX) *(.a) } }";
    assert_eq!(new_warnings("flag.ld", flag).len(), 1);
    let mut scripts = crate::test_utils::corpus();
    match ld_default_script() {
        Some(script) => {
            assert!(script.contains("SECTIONS"), "{script}");
            scripts.push(("ld --verbose".to_string(), script));
        }
        None => eprintln!("GNU ld is not on the PATH: its default script is not checked"),
    }
    scripts.extend(binutils_ldscripts());
    let found: Vec<String> = scripts
        .iter()
        .flat_map(|(name, text)| {
            new_warnings(name, text)
                .into_iter()
                .map(move |d| format!("{name}: {} at {:?}: {}", d.code, d.range, d.message))
        })
        .collect();
    assert!(found.is_empty(), "{}", found.join("\n"));
}

// glued-comma

#[test]
fn glued_comma_warning() {
    let text = "SECTIONS { .foo : { *(.text, .data) } }";
    assert_codes(text, &["glued-comma"]);
    let (d, covered) = only(text, "glued-comma");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, ".text,");
    assert!(d.message.contains("`.text,`"), "{}", d.message);
    assert!(d.message.contains("no `.text` sections"), "{}", d.message);
    // All the commas glued to the name are part of the pattern.
    let text = "SECTIONS { .foo : { *(.text,, .data) } }";
    let (d, covered) = only(text, "glued-comma");
    assert_eq!(covered, ".text,,");
    assert!(d.message.contains("`.text,,`"), "{}", d.message);
    assert!(d.message.contains("no `.text` sections"), "{}", d.message);
}

#[test]
fn comma_glued_before_a_pattern() {
    // GNU ld 2.42 reads `,.data` as one pattern: its map places no `.data`
    // in `.foo` (probe accept_comma_before_pattern).
    for (text, covered, name) in [
        ("SECTIONS { .foo : { *(.text ,.data) } }", ",.data", ".data"),
        ("SECTIONS { .foo : { *(.a ,.b, .c) } }", ",.b,", ".b"),
        (
            "SECTIONS { .o : { *(EXCLUDE_FILE(a.o ,b.o) .t) } }",
            ",b.o",
            "b.o",
        ),
    ] {
        assert_codes(text, &["glued-comma"]);
        let (d, got) = only(text, "glued-comma");
        assert_eq!(got, covered, "{text}");
        assert!(
            d.message.contains(&format!("`{covered}`"))
                && d.message.contains(&format!("no `{name}`")),
            "{text}: {}",
            d.message
        );
    }
}

#[test]
fn glued_comma_in_every_pattern_context() {
    for (text, covered) in [
        ("SECTIONS { .o : { KEEP(*(.a, .b)) } }", ".a,"),
        ("SECTIONS { .o : { *(SORT(.a,) .b) } }", ".a,"),
        ("SECTIONS { .o : { *(EXCLUDE_FILE(a.o, b.o) .t) } }", "a.o,"),
        ("SECTIONS { .o : { EXCLUDE_FILE(a.o, b.o) *(.t) } }", "a.o,"),
        ("SECTIONS { .o : { *, (.t) } }", "*,"),
    ] {
        assert_codes(text, &["glued-comma"]);
        assert_eq!(only(text, "glued-comma").1, covered, "{text}");
    }
}

#[test]
fn comma_in_a_file_name() {
    // ld 2.42 reads a comma that starts a file name pattern as part of it:
    // `,*` matches no file, and `.a` is not placed here (its map); a comma
    // written after a file name, or alone, makes ld look for a file of that
    // name ("cannot find a.o,", "cannot find ,").
    for (text, covered, says) in [
        (
            "SECTIONS { .o : { *(.text) ,*(.a) } }",
            ",*",
            "matches no file",
        ),
        (
            "SECTIONS { .o : { KEEP(,*(.a)) } }",
            ",*",
            "matches no file",
        ),
        ("SECTIONS { .o : { a.o,(.t) } }", "a.o,", "cannot find a.o,"),
        (
            "SECTIONS { .o : { *(.text) , *(.a) } }",
            ",",
            "cannot find ,",
        ),
    ] {
        let (d, got) = only(text, "glued-comma");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(got, covered, "{text}");
        assert!(d.message.contains(says), "{text}: {}", d.message);
    }
}

#[test]
fn glued_comma_spaced_is_silent() {
    assert_codes("SECTIONS { .foo : { *(.text .data) } }", &[]);
    // A comma alone is a name of its own for ld, which matches no section
    // and leaves the names around it as they are.
    assert_codes("SECTIONS { .foo : { *(.text , .data) } }", &[]);
    // `INPUT(a.o, b.o)` is a link error in ld, not a misplacement.
    assert_codes("INPUT(a.o, b.o)", &[]);
}

// assignment-as-file

#[test]
fn assignment_read_as_file_name() {
    let text = "SECTIONS { .t : { _etext=.; } }";
    assert_codes(text, &["assignment-as-file"]);
    let (d, covered) = only(text, "assignment-as-file");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "_etext=.");
    assert!(d.message.contains("`_etext=.`"), "{}", d.message);
    assert!(d.message.contains("spaces around `=`"), "{}", d.message);
    // Up to the `;`, over every name ld reads there.
    for (text, covered, op) in [
        ("SECTIONS { .t : { x =1; } }", "x =1", "="),
        ("SECTIONS { .t : { . =ALIGN(4); } }", ". =ALIGN(4)", "="),
        ("SECTIONS { .t : { *(.a) x+=1; } }", "x+=1", "+="),
        ("SECTIONS { OVERLAY : { .o { x=1; } } }", "x=1", "="),
    ] {
        let (d, got) = only(text, "assignment-as-file");
        assert_eq!(got, covered, "{text}");
        assert!(
            d.message.contains(&format!("spaces around `{op}`")),
            "{}",
            d.message
        );
    }
    // The symbol is not defined for ld.
    assert_codes(
        "SECTIONS { .t : { _etext=.; } } x = _etext;",
        &["assignment-as-file", "undefined-symbol"],
    );
}

#[test]
fn assignment_read_as_file_name_without_a_semicolon() {
    // ld 2.42 reads the file names `x=.`, `x=1,` and `x` and `=1` here,
    // whatever follows: "cannot find x=.". Where no `;` ends them, the
    // Warning covers what reads as the assignment, up to its value.
    for (text, covered) in [
        ("SECTIONS { .t : { x=. *(.data) *(.text) } }", "x=."),
        ("SECTIONS { .t : { *(.text) x=.\n } }", "x=."),
        ("SECTIONS { .t : { *(.text) x=1, y = 2; } }", "x=1,"),
        ("SECTIONS { .t : { x =1 *(.data) } }", "x =1"),
        ("SECTIONS { .t : { x= 1 *(.data) } }", "x= 1"),
    ] {
        let (d, got) = only(text, "assignment-as-file");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(got, covered, "{text:?}");
        // An assignment there needs a `;` after it too, but where ld reads
        // the comma as a separator.
        let needs_semicolon = !covered.ends_with(',');
        assert_eq!(
            d.message.contains("and a `;` after it"),
            needs_semicolon,
            "{}",
            d.message
        );
    }
}

#[test]
fn assignment_read_as_file_name_spaced_is_silent() {
    assert_codes("SECTIONS { .t : { _etext = .; } } x = _etext;", &[]);
    assert_codes("x = 0; SECTIONS { .t : { . = ALIGN(4); x += 1; } }", &[]);
    // Outside a section body, ld reads an assignment glued to its `=` as
    // one name and stops with a syntax error, not as a file name.
    assert_codes("x=1;", &["syntax"]);
    assert_codes("SECTIONS { x=1; }", &["syntax"]);
    // Nor does it make a file that holds nothing else a section body
    // included by a script that is not open.
    assert_codes("x=ALIGN(4);", &["syntax"]);
    assert_codes("x = 1;\ny=SIZEOF(.text);", &["syntax"]);
}

// unknown-function

#[test]
fn unknown_function() {
    let text = "x = FOO(1);\n";
    assert_codes(text, &["unknown-function"]);
    let (d, covered) = only(text, "unknown-function");
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(covered, "FOO");
}

#[test]
fn known_functions() {
    assert_codes(
        "MEMORY { R : o = 0, l = 1 }\n\
         SECTIONS { .t : { *(.t) } }\n\
         x = ALIGN(4) + MAX(1, 2) + MIN(1, 2) + ABSOLUTE(0) + LOG2CEIL(8) + NEXT(4)\n\
             + BLOCK(4) + ADDR(.t) + SIZEOF(.t) + ALIGNOF(.t) + LOADADDR(.t)\n\
             + ORIGIN(R) + LENGTH(R) + CONSTANT(COMMONPAGESIZE) + DEFINED(x);\n\
         SECTIONS {\n\
             . = DATA_SEGMENT_ALIGN(CONSTANT(MAXPAGESIZE), CONSTANT(COMMONPAGESIZE));\n\
             . = DATA_SEGMENT_RELRO_END(0, .);\n\
             . = DATA_SEGMENT_END(.);\n\
             . = SEGMENT_START(\"text-segment\", 0x400000);\n\
             . = ASSERT(. < 0x1000, \"too big\");\n\
         }\n",
        &[],
    );
}

#[test]
fn keywords_that_are_no_functions() {
    assert_codes("x = KEEP(1);\n", &["unknown-function"]);
    assert_codes("x = align(4);\n", &["unknown-function"]);
}

// arg-count

#[test]
fn arg_count() {
    let text = "x = MAX(1);\n";
    assert_codes(text, &["arg-count"]);
    let (d, _) = only(text, "arg-count");
    assert_eq!(d.severity, Severity::Error);
    assert_codes("x = ALIGN(1, 2, 3);\n", &["arg-count"]);
    assert_codes("x = ABSOLUTE();\n", &["arg-count"]);
    assert_codes("x = ALIGN(4) + ALIGN(., 4);\n", &[]);
}

/// `SIZEOF_HEADERS` is no function for GNU ld but a value of its own,
/// written without parentheses: `SIZEOF_HEADERS()` is a syntax error
/// (probe reject_sizeof_headers_call).
#[test]
fn sizeof_headers_takes_no_parentheses() {
    for text in ["x = SIZEOF_HEADERS();\n", "x = SIZEOF_HEADERS (1);\n"] {
        let (d, _) = only(text, "arg-count");
        assert_eq!(d.severity, Severity::Error);
        assert_eq!(
            d.message,
            "`SIZEOF_HEADERS` is written without parentheses for GNU ld"
        );
    }
    assert_codes("x = SIZEOF_HEADERS;\n", &[]);
}

#[test]
fn arg_count_is_not_reported_on_syntax_errors() {
    assert_codes("x = MAX(1, );\n", &["syntax"]);
}

/// In expressions GNU ld reads `ABh` and `$1f` as numbers, no symbols,
/// and `bad` as the number 0 (probe accept_hex_words).
#[test]
fn hexadecimal_words_are_numbers_in_expressions() {
    assert_codes(
        "x = ABh + ABX + $1f + $10M + Dh;\nSECTIONS { .t $1000 : { } }\n",
        &[],
    );
    let (d, covered) = only("x = bad;\n", "invalid-number");
    assert_eq!((d.severity, covered.as_str()), (Severity::Warning, "bad"));
    assert_codes(
        "x = $AB/2 + ABh/2;\n",
        &["glued-operator", "glued-operator"],
    );
}

// segment-type

/// GNU ld knows twelve names of segment types, and stops with "unknown phdr
/// type" at any other name, quoted or in parentheses; an expression for a
/// type must be constant as ld reads the script: a symbol in it stops ld
/// with "nonconstant expression for program header type" (probes
/// linkfail_unknown_segment_type, linkfail_nonconstant_segment_type,
/// accept_segment_types).
#[test]
fn segment_types_ld_does_not_take() {
    for (text, covered) in [
        ("PHDRS { p PT_load; }\n", "PT_load"),
        ("PHDRS { p PT_GNU_SFRAME FLAGS(4); }\n", "PT_GNU_SFRAME"),
        ("PHDRS { p \"pt_load\"; }\n", "\"pt_load\""),
        ("PHDRS { p (T); }\nT = 1;\n", "T"),
        ("PHDRS { p T + 0; }\nT = 1;\n", "T"),
        ("PHDRS { p 1 + SIZEOF_HEADERS; }\n", "SIZEOF_HEADERS"),
        ("PHDRS { p (x ? 1 : 2); }\nx = 1;\n", "x"),
        ("PHDRS { p MIN(x, 1); }\nx = 1;\n", "x"),
        ("PHDRS { p 1 + NEXT(4); }\n", "NEXT(4)"),
        // Names in that state, not numbers.
        ("PHDRS { p ABg; }\n", "ABg"),
        ("PHDRS { p ABh/2; }\n", "ABh/2"),
    ] {
        let (d, found) = only(text, "segment-type");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
        assert_eq!(found, covered, "{text:?}");
    }
    for text in [
        "PHDRS { a PT_NULL; b PT_LOAD; c PT_DYNAMIC; d PT_INTERP; e PT_NOTE; f PT_SHLIB; }\n",
        "PHDRS { g PT_PHDR; h PT_TLS; i PT_GNU_EH_FRAME; j PT_GNU_STACK; k PT_GNU_RELRO; }\n",
        "PHDRS { l PT_GNU_PROPERTY; m \"PT_LOAD\"; n (PT_NOTE); o 0x6474e550; p 1 + 0; }\n",
        "PHDRS { q (1); r -1; s 1 ? 1 : x; t MAX(1, 1); u ABSOLUTE(1); }\n",
        "PHDRS { v DEFINED(x); w CONSTANT(MAXPAGESIZE); }\n",
        // Words that ld's EXPRESSION state, which reads the type, reads as
        // numbers (readelf shows type 0xab for `ABh`).
        "PHDRS { a ABh; b ab; c cafeh; d ffx; e DEADh; f ABh FLAGS(5); g AB FILEHDR; }\n",
    ] {
        assert!(
            !diags(text).iter().any(|d| d.code == "segment-type"),
            "{text:?}\n{:#?}",
            diags(text)
        );
    }
}

// nonconstant-fill

/// GNU ld wants a fill it can work out as it reads the script, in
/// `FILL(...)` and after `=`: a symbol there, defined or not, stops it
/// with "nonconstant expression for fill value", and so do
/// `SIZEOF_HEADERS`, `ALIGN(n)`, `NEXT`, `BLOCK`, the `DATA_SEGMENT_`
/// functions and the address or size of a section (probes
/// linkfail_nonconstant_fill, linkfail_nonconstant_fill_command,
/// accept_constant_fills).
#[test]
fn nonconstant_fills_stop_ld() {
    const START: &str = "MEMORY { R : o = 0x1000, l = 1M }\nx = 0x90;\n";
    for (body, tail, covered) in [
        ("", " >R =x", "x"),
        ("", " >R =x+0", "x"),
        ("", " >R =(x)", "x"),
        ("", " >R =\"x\"", "\"x\""),
        ("", " >R =SIZEOF_HEADERS", "SIZEOF_HEADERS"),
        ("", " >R =ALIGN(1)", "ALIGN(1)"),
        ("FILL(x)", " >R", "x"),
        ("FILL(ADDR(.text))", " >R", "ADDR(.text)"),
        ("FILL(MIN(x, 1))", " >R", "x"),
        ("FILL(x ? 1 : 1)", " >R", "x"),
        ("FILL(NEXT(4))", " >R", "NEXT(4)"),
    ] {
        let text = format!("{START}SECTIONS {{ .text : {{ *(.text) {body} }}{tail} }}\n");
        let (d, found) = only(&text, "nonconstant-fill");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Error, covered),
            "{text:?}"
        );
    }
    for (body, tail) in [
        ("", " >R =0x90909090"),
        ("", " >R =1 ? 2 : x"),
        ("", " >R =DEFINED(x) + ORIGIN(R) + CONSTANT(MAXPAGESIZE)"),
        (
            "",
            " >R =ABSOLUTE(1) + MAX(1, 2) + ALIGN(0, 4) + LOG2CEIL(8)",
        ),
        ("", " >R =."),
        ("FILL(0 ? x : 1)", " >R"),
        ("FILL(SEGMENT_START(\"text\", 0) + LENGTH(R))", " >R"),
    ] {
        let text = format!("{START}SECTIONS {{ .text : {{ *(.text) {body} }}{tail} }}\n");
        assert!(
            !diags(&text).iter().any(|d| d.code == "nonconstant-fill"),
            "{text:?}"
        );
    }
}

// nonconstant-alignment

/// GNU ld works out the `ALIGN(...)` of an output section as it makes the
/// section, before it places any: the address, size or alignment of a
/// section there, earlier or later, stops it with "nonconstant expression
/// for section alignment", and so do `SIZEOF_HEADERS`, `ALIGN(n)`, `NEXT`,
/// `BLOCK` and the `DATA_SEGMENT_` functions; symbols and `.` do not
/// (probes reject_nonconstant_alignment, accept_constant_alignments).
#[test]
fn nonconstant_alignments_stop_ld() {
    const START: &str = "x = 8;\nSECTIONS { .a 0x100 : { *(.text) } .b : ";
    for (align, covered) in [
        ("ADDR(.a)", "ADDR(.a)"),
        ("SIZEOF(.a)", "SIZEOF(.a)"),
        ("ALIGNOF(.a)", "ALIGNOF(.a)"),
        ("LOADADDR(.a)", "LOADADDR(.a)"),
        ("ABSOLUTE(ADDR(.b))", "ADDR(.b)"),
        ("ADDR(.a) - ADDR(.a) + 4", "ADDR(.a)"),
        ("LOG2CEIL(SIZEOF(.a))", "SIZEOF(.a)"),
        ("SIZEOF_HEADERS", "SIZEOF_HEADERS"),
        ("ALIGN(4)", "ALIGN(4)"),
        ("NEXT(4)", "NEXT(4)"),
        ("BLOCK(4)", "BLOCK(4)"),
        ("DATA_SEGMENT_END(.)", "DATA_SEGMENT_END(.)"),
        ("x + SIZEOF(.a)", "SIZEOF(.a)"),
    ] {
        let text = format!("{START}ALIGN({align}) {{ LONG(0) *(.data) }} }}\n");
        let (d, found) = only(&text, "nonconstant-alignment");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Error, covered),
            "{text:?}"
        );
        assert!(d.message.contains("section alignment"), "{}", d.message);
    }
    for align in [
        "x",
        "y",
        ".",
        "CONSTANT(MAXPAGESIZE)",
        "DEFINED(x) ? 4 : 8",
        "ALIGN(., 4)",
        "ALIGN(8, 4)",
        "MAX(4, 8)",
        "ABSOLUTE(4)",
        "SEGMENT_START(\"x\", 8)",
        "1 ? 4 : SIZEOF(.a)",
        "DEFINED(x) ? SIZEOF(.a) : 4",
    ] {
        let text = format!("{START}ALIGN({align}) {{ *(.data) }} }}\ny = 8;\n");
        assert!(
            !diags(&text).iter().any(|d| d.severity == Severity::Error),
            "{text:?}: {:?}",
            diags(&text)
        );
    }
    // `SUBALIGN` takes the address of a section placed before.
    let text = format!("{START}SUBALIGN(ADDR(.a)) {{ *(.data) }} }}\n");
    assert_eq!(diags(&text), [], "{text:?}");
}

/// GNU ld works out the alignment where it makes the section, and it
/// makes it for a statement of its body that is no input section
/// description: an assignment, `PROVIDE`, data, a fill, `ASSERT` or
/// `CREATE_OBJECT_SYMBOLS`. Otherwise only an input section placed there
/// makes it, which may be an orphan of its name: that depends on the
/// inputs, a Warning. A constraint keeps the section or not by its input
/// sections; with no description that places one, `ONLY_IF_RO` keeps it
/// and `ONLY_IF_RW` drops it whatever the inputs, and `SPECIAL` keeps it
/// (probes accept_alignment_of_sections_ld_may_not_make,
/// reject_nonconstant_alignment_of_kept_section, checked with ld 2.42).
#[test]
fn nonconstant_alignments_of_sections_ld_may_not_make_are_warnings() {
    use Severity::{Error, Warning};
    let at = |constraint: &str, body: &str| {
        let text = format!(
            "SECTIONS {{ .text : {{ *(.text) }} .x : ALIGN(SIZEOF(.text)) {constraint} {{ {body} }} }}\n"
        );
        let found: Vec<_> = diags(&text)
            .into_iter()
            .filter(|d| d.code == "nonconstant-alignment")
            .map(|d| d.severity)
            .collect();
        assert!(found.len() <= 1, "{text:?}");
        found.first().copied()
    };
    for body in [
        "x = .;",
        ". = . + 1;",
        "HIDDEN(h = 1);",
        "PROVIDE(p = 1);",
        "PROVIDE_HIDDEN(p = 1);",
        "LONG(0)",
        "ASCIZ \"x\"",
        "FILL(0)",
        "ASSERT(1, \"m\");",
        "CREATE_OBJECT_SYMBOLS",
    ] {
        assert_eq!(at("", body), Some(Error), "{body:?}");
        assert_eq!(at("SPECIAL", body), Some(Error), "{body:?}");
        assert_eq!(at("ONLY_IF_RO", body), Some(Error), "{body:?}");
        assert_eq!(at("ONLY_IF_RW", body), None, "{body:?}");
    }
    assert_eq!(at("", "*(.none) x = .;"), Some(Error));
    assert_eq!(at("SPECIAL", "*(.none) x = .;"), Some(Error));
    assert_eq!(at("ONLY_IF_RO", "*(.none) x = .;"), Some(Warning));
    assert_eq!(at("ONLY_IF_RW", "*(.none) x = .;"), Some(Warning));
    for body in [
        "",
        "*(.data)",
        "KEEP(*(.none))",
        "CONSTRUCTORS",
        "LINKER_VERSION",
    ] {
        assert_eq!(at("", body), Some(Warning), "{body:?}");
        assert_eq!(at("SPECIAL", body), Some(Warning), "{body:?}");
        assert_eq!(at("ONLY_IF_RO", body), Some(Warning), "{body:?}");
    }
    for body in ["*(.data)", "KEEP(*(.none))", "CONSTRUCTORS"] {
        assert_eq!(at("ONLY_IF_RW", body), Some(Warning), "{body:?}");
    }
    for body in ["", "LINKER_VERSION"] {
        assert_eq!(at("ONLY_IF_RW", body), None, "{body:?}");
    }
}

// discarded-statement

/// GNU ld makes no output section of `/DISCARD/`, and stops with "illegal
/// use of `/DISCARD/' section" where something in it would need one: an
/// assignment, data, a fill, an `ASSERT` or `CREATE_OBJECT_SYMBOLS`, even
/// with no input section to discard (probes reject_discard_assignment,
/// accept_discard_input_sections).
#[test]
fn statements_in_discard_stop_ld() {
    for (body, covered) in [
        ("x = 1;", "x = 1;"),
        (". = 4;", ". = 4;"),
        (". = ALIGN(4);", ". = ALIGN(4);"),
        ("LONG(0)", "LONG(0)"),
        ("FILL(0)", "FILL(0)"),
        ("ASSERT(1, \"m\");", "ASSERT(1, \"m\")"),
        ("PROVIDE(y = 1);", "PROVIDE(y = 1);"),
        ("PROVIDE_HIDDEN(y = 1);", "PROVIDE_HIDDEN(y = 1);"),
        ("CREATE_OBJECT_SYMBOLS", "CREATE_OBJECT_SYMBOLS"),
        ("*(.comment) x = 1;", "x = 1;"),
        ("ASCIZ \"x\"", "ASCIZ \"x\""),
    ] {
        let text = format!("SECTIONS {{ /DISCARD/ : {{ {body} }} .text : {{ *(.text) }} }}\n");
        let (d, found) = only(&text, "discarded-statement");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Error, covered),
            "{text:?}"
        );
        assert!(d.message.contains("illegal use"), "{}", d.message);
    }
    let text = "SECTIONS { OVERLAY : { /DISCARD/ { x = 1; } } .text : { *(.text) } }\n";
    assert_eq!(codes(&diags(text)), ["discarded-statement"]);
    // ld takes the name quoted as the same section.
    let text = "SECTIONS { .text : { *(.text) } \"/DISCARD/\" : { x = .; } }\n";
    let (d, _) = only(text, "discarded-statement");
    assert_eq!(d.severity, Severity::Error, "{text:?}");
    // With a constraint, ld keeps the section or not by its input
    // sections: `ONLY_IF_RW { x = .; *(.data) }` links, and with a
    // writable input section stops ld; that depends on the inputs. With
    // no input section description, `ONLY_IF_RO` keeps it and
    // `ONLY_IF_RW` drops it whatever the inputs; `SPECIAL` keeps it
    // (probes reject_discard_kept_by_constraint,
    // accept_discard_dropped_by_constraint).
    for (constraint, body, expected) in [
        ("ONLY_IF_RW", "x = .; *(.data)", Some(Severity::Warning)),
        ("ONLY_IF_RO", "x = .; *(.data)", Some(Severity::Warning)),
        ("ONLY_IF_RO", "LONG(0)", Some(Severity::Error)),
        ("ONLY_IF_RO", "x = .;", Some(Severity::Error)),
        ("SPECIAL", "x = .;", Some(Severity::Error)),
        ("SPECIAL", "x = .; *(.data)", Some(Severity::Error)),
        ("ONLY_IF_RW", "LONG(0)", None),
        ("ONLY_IF_RW", "x = .;", None),
    ] {
        let text = format!("SECTIONS {{ /DISCARD/ : {constraint} {{ {body} }} }}\n");
        let found: Vec<_> = diags(&text)
            .into_iter()
            .filter(|d| d.code == "discarded-statement")
            .map(|d| d.severity)
            .collect();
        assert_eq!(found, Vec::from_iter(expected), "{text:?}");
    }
    for text in [
        "SECTIONS { /DISCARD/ : { *(.comment) KEEP(*(.note)) CONSTRUCTORS } }\n",
        "SECTIONS { /DISCARD/ 0x100 : AT(0x100) { *(.comment) } =0 }\n",
        "SECTIONS { .text : { x = 1; LONG(0) } }\n",
    ] {
        assert_eq!(diags(text), [], "{text:?}");
    }
}

// dot-in-dropped-section

/// GNU ld stops with "invalid assignment to location counter" at an
/// assignment to `.` in the body of a section that its constraint drops:
/// whatever the inputs for `ONLY_IF_RW` with no input section description,
/// an Error; by its input sections otherwise, a Warning, but an Error in
/// `/DISCARD/`, where ld stops with "illegal use of `/DISCARD/' section"
/// if it keeps the section (probes reject_dot_in_dropped_section,
/// accept_dot_in_kept_sections, reject_discard_constrained_dot,
/// reject_discard_constrained_dot_dropped, accept_discard_constrained).
#[test]
fn assignments_to_dot_in_dropped_sections_stop_ld() {
    use Severity::{Error, Warning};
    for (constraint, body, covered, expected) in [
        ("ONLY_IF_RW", ". = 4;", ". = 4;", Error),
        ("ONLY_IF_RW", ". += 1;", ". += 1;", Error),
        ("ONLY_IF_RW", "x = .; . = ALIGN(4);", ". = ALIGN(4);", Error),
        ("ONLY_IF_RW", "HIDDEN(. = 4);", ". = 4", Error),
        ("ONLY_IF_RW", "*(.a) . = . + 1;", ". = . + 1;", Warning),
        ("ONLY_IF_RO", ". = . + 1; *(.a)", ". = . + 1;", Warning),
        ("ONLY_IF_RO", "*(.a) HIDDEN(. = 4);", ". = 4", Warning),
    ] {
        for name in [".x", "/DISCARD/"] {
            let text = format!("SECTIONS {{ {name} : {constraint} {{ {body} }} }}\n");
            let (d, found) = only(&text, "dot-in-dropped-section");
            let discarded = name == "/DISCARD/";
            let expected = if discarded { Error } else { expected };
            assert_eq!(
                (d.severity, found.as_str()),
                (expected, covered),
                "{text:?}"
            );
            if discarded {
                // One Error tells both ways that ld stops.
                assert_codes(&text, &["dot-in-dropped-section"]);
            }
            assert!(
                d.message.contains("invalid assignment to location counter"),
                "{}",
                d.message
            );
        }
    }
    for text in [
        "SECTIONS { .x : ONLY_IF_RO { . = 4; } }\n",
        "SECTIONS { .x : SPECIAL { . = 4; *(.a) } }\n",
        "SECTIONS { .x : { . = 4; *(.a) } }\n",
        "SECTIONS { .x : ONLY_IF_RW { x = .; LONG(0) } }\n",
        "SECTIONS { OVERLAY : { .o1 { . = 4; } } }\n",
    ] {
        assert!(
            !diags(text)
                .iter()
                .any(|d| d.code == "dot-in-dropped-section"),
            "{text:?}"
        );
    }
}

// provided-dot

/// GNU ld stops with "can not PROVIDE assignment to location counter" at
/// a `PROVIDE` or `PROVIDE_HIDDEN` of `.`, wherever it is; `HIDDEN` of `.`
/// is an assignment to it (probes reject_provide_dot,
/// accept_provide_symbols).
#[test]
fn provided_location_counter_stops_ld() {
    for text in [
        "PROVIDE(. = 4);\nSECTIONS { .text : { *(.text) } }\n",
        "SECTIONS { PROVIDE_HIDDEN(. = 4); .text : { *(.text) } }\n",
        "SECTIONS { .text : { *(.text) PROVIDE(. = 4); } }\n",
    ] {
        let (d, found) = only(text, "provided-dot");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
        assert_eq!(found, ".", "{text:?}");
        assert!(d.message.contains("can not PROVIDE"), "{}", d.message);
    }
    let text = "SECTIONS { .text : { *(.text) PROVIDE(x = .); HIDDEN(. = 4); } }\n";
    assert_eq!(diags(text), [], "{text:?}");
}

// failing-assert

/// GNU ld stops with the message of an `ASSERT` whose condition is 0,
/// wherever it surely evaluates it (probes reject_failing_assert,
/// accept_assert_conditions).
#[test]
fn asserts_that_always_fail_stop_ld() {
    const S: &str = "SECTIONS { .text : { *(.text) } }\n";
    for (text, covered) in [
        (format!("ASSERT(0, \"no\")\n{S}"), "0"),
        (format!("ASSERT(0x0, \"no\")\n{S}"), "0x0"),
        (format!("ASSERT(4 - 2 * 2, \"no\")\n{S}"), "4 - 2 * 2"),
        (format!("ASSERT(1 ? 0 : 1, \"no\")\n{S}"), "1 ? 0 : 1"),
        (
            "SECTIONS { .text : { *(.text) } ASSERT(1 - 1, \"no\") }\n".to_string(),
            "1 - 1",
        ),
        (
            "SECTIONS { .text : { *(.text) ASSERT(0, \"no\"); } }\n".to_string(),
            "0",
        ),
        (
            "SECTIONS { .text : { *(.text) } x = ASSERT(0, \"no\"); }\n".to_string(),
            "0",
        ),
    ] {
        let (d, found) = only(&text, "failing-assert");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Error, covered),
            "{text:?}"
        );
        assert!(d.message.contains("\"no\""), "{}", d.message);
    }
    for text in [
        format!("ASSERT(1, \"yes\")\n{S}"),
        format!("ASSERT(DEFINED(x) ? 1 : 0, \"maybe\")\n{S}"),
        format!("ASSERT(SIZEOF(.text) > 0, \"maybe\")\n{S}"),
        format!("x = 0 ? ASSERT(0, \"never\") : 1;\n{S}"),
        "SECTIONS { .text : { *(.text) } PROVIDE(x = ASSERT(0, \"unused\")); }\n".to_string(),
        // ld works out the `AT(...)` and `FLAGS(...)` of a segment without
        // stopping at an `ASSERT` (probe accept_assert_in_segment_attributes).
        format!("PHDRS {{ p PT_LOAD AT(ASSERT(0, \"no\")) FLAGS(ASSERT(0, \"no\")); }}\n{S}"),
    ] {
        assert!(
            !diags(&text).iter().any(|d| d.code == "failing-assert"),
            "{text:?}"
        );
    }
}

/// GNU ld checks the condition of an `ASSERT` in its last pass over the
/// script, which runs assignments, data and `ASSERT` statements, also in
/// the body of a section that a constraint drops. It works out the
/// attributes of a section or an overlay, fills and memory regions before
/// that, and never stops at an `ASSERT` there, whatever the inputs
/// (checked with GNU ld 2.42, linked with no matching input section, a
/// read-only one and a writable one; probe
/// accept_assert_where_ld_checks_none).
#[test]
fn asserts_fail_only_where_ld_checks_them() {
    const A: &str = "ASSERT(0, \"no\")";
    for text in [
        format!("SECTIONS {{ .text : {{ *(.text) LONG({A}) }} }}\n"),
        format!("SECTIONS {{ .text : {{ *(.text) QUAD(1 + {A}) }} }}\n"),
        format!("SECTIONS {{ .text : {{ *(.text) HIDDEN(x = {A}); }} }}\n"),
        format!("SECTIONS {{ .text : {{ *(.text) . = ALIGN({A} + 1); }} }}\n"),
        format!("SECTIONS {{ . = 0x1000 + {A}; .text : {{ *(.text) }} }}\n"),
        format!("SECTIONS {{ .x : ONLY_IF_RW {{ x = {A}; }} }}\n"),
        format!("SECTIONS {{ .x : ONLY_IF_RW {{ {A}; }} }}\n"),
        format!("SECTIONS {{ OVERLAY : {{ .o1 {{ *(.a) LONG({A}) }} }} }}\n"),
        format!("x = SEGMENT_START(\"text\", {A});\n"),
    ] {
        let (d, _) = only(&text, "failing-assert");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
    }
    for text in [
        format!("SECTIONS {{ .x {A} : {{ x = .; }} }}\n"),
        format!("SECTIONS {{ .x : AT({A}) {{ LONG(0) }} }}\n"),
        format!("SECTIONS {{ .x : ALIGN({A}) {{ *(.a) LONG(0) }} }}\n"),
        format!("SECTIONS {{ .x : SUBALIGN({A}) {{ *(.a) }} }}\n"),
        format!("SECTIONS {{ .x : {{ *(.a) FILL({A}) }} }}\n"),
        format!("SECTIONS {{ .x : {{ *(.a) LONG(0) }} ={A} }}\n"),
        format!("SECTIONS {{ .x SEGMENT_START(\"text\", {A}) : {{ *(.a) }} }}\n"),
        format!("SECTIONS {{ OVERLAY 0x1000 + {A} : AT({A}) {{ .o1 {{ *(.a) }} ={A} }} ={A} }}\n"),
        format!("MEMORY {{ R : ORIGIN = {A}, LENGTH = 1M + {A} }}\n"),
    ] {
        assert!(
            !diags(&text).iter().any(|d| d.code == "failing-assert"),
            "{text:?}: {:?}",
            diags(&text)
        );
    }
}

// unplaced-section

/// GNU ld places output sections one after the other, and knows the
/// address of one (`ADDR`) only once it has placed it, its contents
/// included, and its load address (`LOADADDR`) once it has worked that out
/// too. Where it surely evaluates either before, in the address,
/// `SUBALIGN` or `AT(...)` of an output section, in the address or
/// `AT(...)` of an overlay, or in an assignment to `.`, it stops ("non
/// constant or forward reference address expression", "invalid assignment
/// to location counter" and the like): unless a script that ld reads
/// before places the section, which makes it a Warning (probes
/// linkfail_unplaced_section_address, linkfail_unplaced_section_dot,
/// accept_placed_sections).
#[test]
fn sections_used_before_ld_places_them() {
    const B: &str = " .b : { *(.data) } }\n";
    for (text, covered, ld) in [
        (
            format!("SECTIONS {{ .a ADDR(.b) : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "address expression for section .a",
        ),
        (
            format!("SECTIONS {{ .a ADDR(.a) : {{ *(.text) }}{B}"),
            "ADDR(.a)",
            "address expression for section .a",
        ),
        (
            format!("SECTIONS {{ .a 0x100 + ADDR(.b) * 0 : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "address expression",
        ),
        (
            format!("SECTIONS {{ /DISCARD/ ADDR(.b) : {{ *(.comment) }}{B}"),
            "ADDR(.b)",
            "for section /DISCARD/",
        ),
        (
            format!("SECTIONS {{ .a : AT(ADDR(.b)) {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "load base",
        ),
        (
            format!("SECTIONS {{ .a : AT(LOADADDR(.b)) {{ *(.text) }}{B}"),
            "LOADADDR(.b)",
            "load base",
        ),
        (
            format!("SECTIONS {{ .a : AT(LOADADDR(.a)) {{ *(.text) }}{B}"),
            "LOADADDR(.a)",
            "load base",
        ),
        (
            format!("SECTIONS {{ .a : SUBALIGN(ADDR(.b)) {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "subsection alignment",
        ),
        (
            format!("SECTIONS {{ .a : SUBALIGN(ADDR(.a)) {{ *(.text) }}{B}"),
            "ADDR(.a)",
            "subsection alignment",
        ),
        (
            format!("SECTIONS {{ . = ADDR(.b); .a : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ . += ADDR(.b); .a : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ . = 0 && ADDR(.b); .a : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ . = ADDR(.b) ? 0 : 0; .a : {{ *(.text) }}{B}"),
            "ADDR(.b)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ .a : {{ *(.text) . = ADDR(.b); }}{B}"),
            "ADDR(.b)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ .a : {{ *(.text) . = ADDR(.a) + 4; }}{B}"),
            "ADDR(.a)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ .a : {{ *(.text) . = LOADADDR(.a); }}{B}"),
            "LOADADDR(.a)",
            "location counter",
        ),
        (
            format!("SECTIONS {{ OVERLAY ADDR(.b) : {{ .a {{ *(.text) }} }}{B}"),
            "ADDR(.b)",
            "address expression for section .a",
        ),
        (
            "SECTIONS { OVERLAY : AT(ADDR(.d)) { .c { *(.c) } .d { *(.data) } } }\n".to_string(),
            "ADDR(.d)",
            "load base",
        ),
        (
            "SECTIONS { OVERLAY : AT(LOADADDR(.c)) { .c { *(.c) } .d { *(.data) } } }\n"
                .to_string(),
            "LOADADDR(.c)",
            "load base",
        ),
        (
            "SECTIONS { OVERLAY : { .c { . = ADDR(.d); } .d { *(.data) } } }\n".to_string(),
            "ADDR(.d)",
            "location counter",
        ),
        (
            "SECTIONS { OVERLAY : SUBALIGN(ADDR(.c)) { .c { *(.c) } .d { *(.data) } } }\n"
                .to_string(),
            "ADDR(.c)",
            "subsection alignment",
        ),
    ] {
        let (d, found) = only(&text, "unplaced-section");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Warning, covered),
            "{text:?}"
        );
        assert!(d.message.contains(ld), "{text:?}: {}", d.message);
        assert_eq!(codes(&diags(&text)), ["unplaced-section"], "{text:?}");
    }
    for text in [
        format!("SECTIONS {{ .a : {{ *(.text) LONG(ADDR(.b)) }}{B}"),
        format!("SECTIONS {{ .a : {{ *(.text) }} x = ADDR(.b);{B}"),
        format!("SECTIONS {{ .a : {{ *(.text) }} ASSERT(ADDR(.b) > 0, \"m\"){B}"),
        format!("SECTIONS {{ .a : AT(ADDR(.a)) {{ *(.text) }}{B}"),
        format!("SECTIONS {{ .a : AT(SIZEOF(.b)) {{ *(.text) }}{B}"),
        format!("SECTIONS {{ . = 1 ? 0 : ADDR(.b); .a : {{ *(.text) }}{B}"),
        format!("SECTIONS {{ . = DEFINED(x) ? ADDR(.b) : 0; .a : {{ *(.text) }}{B}"),
        "SECTIONS { .a : { *(.text) } .b ADDR(.a) + 0x100 : AT(LOADADDR(.a) + 0x100) { . += ADDR(.a); *(.data) } . = ADDR(.b); }\n".to_string(),
        "SECTIONS { .a : { *(.text) } OVERLAY ADDR(.a) + 0x100 : AT(ADDR(.c)) { .c { *(.c) } .d { . = ADDR(.c); } } }\n".to_string(),
        "SECTIONS { .b : { *(.data) } }\nSECTIONS { . = ADDR(.b); .c : { *(.c) } }\n".to_string(),
    ] {
        assert_eq!(diags(&text), [], "{text:?}");
    }
    // A section that an `INCLUDE` read before places.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS { INCLUDE b.ld .a ADDR(.b) + 0x100 : { *(.text) } }\n\
         //- /b.ld\n.b : { *(.data) }\n",
    );
    assert_eq!(diagnostics(&an, main), []);
    // And one that the `INCLUDE` places later.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS { .a ADDR(.b) : { *(.text) } INCLUDE b.ld }\n\
         //- /b.ld\n.b : { *(.data) }\n",
    );
    assert_eq!(codes(&diagnostics(&an, main)), ["unplaced-section"]);
}

// unknown-constant

/// GNU ld knows two names in `CONSTANT(...)`, and stops with "unknown
/// constant" where it evaluates any other: wherever it is, but in a branch
/// of `?:` or a `PROVIDE` it may not (probes linkfail_unknown_constant,
/// accept_known_constants).
#[test]
fn unknown_constants_stop_ld() {
    for (text, severity) in [
        ("x = CONSTANT(FOO);\n", Severity::Error),
        ("x = CONSTANT(\"maxpagesize\");\n", Severity::Error),
        ("HIDDEN(x = 0 && CONSTANT(FOO));\n", Severity::Error),
        (
            "SECTIONS { .t CONSTANT(FOO) : { LONG(1) } }\n",
            Severity::Error,
        ),
        ("x = CONSTANT(FOO) ? 1 : 2;\n", Severity::Error),
        ("x = DEFINED(y) ? CONSTANT(FOO) : 1;\n", Severity::Warning),
        ("PROVIDE(x = CONSTANT(FOO));\n", Severity::Warning),
        (
            "SECTIONS { PROVIDE_HIDDEN(x = CONSTANT(FOO)); }\n",
            Severity::Warning,
        ),
    ] {
        let (d, covered) = only(text, "unknown-constant");
        assert_eq!(d.severity, severity, "{text:?}");
        assert!(
            covered.contains("FOO") || covered.contains("maxpagesize"),
            "{text:?}"
        );
    }
    for text in [
        "x = CONSTANT(MAXPAGESIZE) + CONSTANT(\"COMMONPAGESIZE\");\n",
        // Never evaluated.
        "x = 1 ? 1 : CONSTANT(FOO);\n",
        "x = (2 - 2) ? (0 ? CONSTANT(FOO) : 1) : 1;\n",
    ] {
        assert_codes(text, &[]);
    }
    let (d, _) = only("x = 0 ? 1 : (y ? 1 : CONSTANT(FOO));\n", "unknown-constant");
    assert_eq!(d.severity, Severity::Warning);
}

// constant-division

/// GNU ld works out an operator whose operands are constant as it reads
/// the script, so that it stops at a constant division by zero wherever
/// it is, in a branch never taken or a `PROVIDE` never used too, and
/// crashes on the quotient of the smallest 64-bit value by -1 (probes
/// reject_constant_division_*, accept_constant_divisions).
#[test]
fn constant_divisions_ld_stops_at() {
    for (text, covered) in [
        ("x = 1 / 0;\n", "/ 0"),
        ("x = 1 ? 1 : 1 % 0;\n", "% 0"),
        ("PROVIDE(x = 2 / (1 - 1));\n", "/ (1 - 1)"),
        ("x = 1 ? 1 : 1 / MAX(0, 0x0);\n", "/ MAX(0, 0x0)"),
        ("x = MAX(1, 4 / 0);\n", "/ 0"),
        ("ASSERT(1 / (2 / 0), \"m\")\n", "/ 0"),
        ("SECTIONS { .t : { LONG(1 % 0) } }\n", "% 0"),
        ("x = 1 ? 1 : 1 / (0 ? 1 : 0) + y;\n", "/ (0 ? 1 : 0)"),
        ("x = 1 ? 1 : 1 / 0 * y;\n", "/ 0"),
        ("x = 1 ? 1 : 1 / !1;\n", "/ !1"),
        ("x = 1 ? 1 : 1 / 0K;\n", "/ 0K"),
        ("x = 1 ? 1 : 1 / (0 || 0);\n", "/ (0 || 0)"),
        ("x = 1 ? 1 : -0x8000000000000000 / -1;\n", "/ -1"),
        (
            "x = 1 ? 1 : 0x8000000000000000 % 0xffffffffffffffff;\n",
            "% 0xffffffffffffffff",
        ),
    ] {
        let (d, found) = only(text, "constant-division");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
        assert_eq!(found, covered, "{text:?}");
    }
    // Not constant for ld as it reads the script, and not used.
    for text in [
        "x = 1 ? 1 : y * 1 / 0;\n",
        "x = 1 ? 1 : 1 / (0 ? y : 0);\n",
        "x = 1 ? 1 : 1 / (0 && y);\n",
        "x = 1 ? 1 : 1 / ABSOLUTE(0);\n",
        "x = 1 ? 1 : 1 / ALIGN(0, 4);\n",
        "x = 1 ? 1 : 1 / DEFINED(y);\n",
        "x = 1 / (1 << 64);\n",
        "x = 1 / (-1 > 1);\n",
        "x = 0x8000000000000000 / 1;\n",
    ] {
        assert!(
            !diags(text).iter().any(|d| d.code == "constant-division"),
            "{text:?}"
        );
    }
}

/// GNU ld stops with "/ by zero" where it evaluates a division whose
/// divisor is 0 whatever the input files and the command line, though ld
/// does not work it out as it reads the script: `ABSOLUTE(0)`,
/// `CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE)` (for any page size), or
/// 0 after a symbol, as in `y / 0`. Where ld may not evaluate it, in a
/// `PROVIDE` or a branch of `?:`, that is a Warning; in the `AT(...)` and
/// `FLAGS(...)` of a segment, which ld works out without stopping at
/// it, nothing (probes reject_division_by_zero_as_ld_evaluates,
/// accept_divisions_ld_does_not_stop_at).
/// GNU ld takes no command in a section body but `ASSERT`, `INCLUDE` and
/// the `PROVIDE`s: there `ENTRY(.text)` names the file `ENTRY`, and ld
/// stops with "cannot find ENTRY" unless there is such a file (checked
/// with GNU ld 2.42), a Warning.
#[test]
fn command_words_in_a_section_body_are_files_for_ld() {
    for (body, covered) in [
        ("ENTRY(.text)", "ENTRY"),
        ("KEEP(INPUT(.data))", "INPUT"),
        ("FLOAT", "FLOAT"),
        ("INSERT AFTER .x", "INSERT"),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} *(.t) }} }}\n");
        let (d, at) = only(&text, "command-as-file");
        assert_eq!(d.severity, Severity::Warning, "{text:?}");
        assert_eq!(at, covered, "{text:?}");
    }
    for body in [
        "\"ENTRY\"(.text)",
        "ENTRY*(.text)",
        "entry(.text)",
        "*(ENTRY)",
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}\n");
        assert_codes(&text, &[]);
    }
    // The keywords of commands that ld takes there are syntax errors alone.
    for body in ["ASSERT *(.t)", "INCLUDE)"] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}\n");
        assert!(diags(&text).iter().all(|d| d.code == "syntax"), "{text:?}");
    }
}

#[test]
fn divisions_by_zero_that_ld_meets_as_it_evaluates() {
    for (text, covered, severity) in [
        ("x = 1 / ABSOLUTE(0);\n", "/ ABSOLUTE(0)", Severity::Error),
        (
            "x = 1 / (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE));\n",
            "/ (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE))",
            Severity::Error,
        ),
        (
            "x = 1 % (CONSTANT(COMMONPAGESIZE) & ~CONSTANT(COMMONPAGESIZE));\n",
            "% (CONSTANT(COMMONPAGESIZE) & ~CONSTANT(COMMONPAGESIZE))",
            Severity::Error,
        ),
        ("x = y / 0;\ny = 1;\n", "/ 0", Severity::Error),
        // The scaling by `K` wraps to 0.
        (
            "x = y / 0x40000000000000K;\ny = 1;\n",
            "/ 0x40000000000000K",
            Severity::Error,
        ),
        (
            "x = 1 / (0 + ABSOLUTE(1 - 1));\n",
            "/ (0 + ABSOLUTE(1 - 1))",
            Severity::Error,
        ),
        (
            "SECTIONS { .t : { LONG(SIZEOF_HEADERS % ABSOLUTE(0)) } }\n",
            "% ABSOLUTE(0)",
            Severity::Error,
        ),
        (
            "MEMORY { R : ORIGIN = 0, LENGTH = 1 / ABSOLUTE(0) }\n",
            "/ ABSOLUTE(0)",
            Severity::Error,
        ),
        (
            "PROVIDE(x = 1 / ABSOLUTE(0));\n",
            "/ ABSOLUTE(0)",
            Severity::Warning,
        ),
        ("x = DEFINED(z) ? y / 0 : 1;\n", "/ 0", Severity::Warning),
    ] {
        let (d, found) = only(text, "constant-division");
        assert_eq!(
            (d.severity, found.as_str()),
            (severity, covered),
            "{text:?}"
        );
        assert!(
            d.message.contains("/ by zero") || d.message.contains("% by zero"),
            "{}",
            d.message
        );
    }
    for text in [
        "x = 0 ? 1 / ABSOLUTE(0) : 1;\n",
        "x = 1 / CONSTANT(MAXPAGESIZE);\n",
        // 0 only for a page size below 0x1000, which `-z max-page-size`
        // may set.
        "x = 1 / (CONSTANT(MAXPAGESIZE) / 0x1000);\n",
        "PHDRS { p PT_LOAD FLAGS(1 / ABSOLUTE(0)) AT(y / 0); }\nSECTIONS { .t : { *(.t) } :p }\n",
    ] {
        assert!(
            !diags(text).iter().any(|d| d.code == "constant-division"),
            "{text:?}: {:?}",
            diags(text)
        );
    }
}

/// `DEFINED(y)` is 0 where GNU ld evaluates it unless something defines
/// `y` before: an input file named before the script, a `--defsym` before
/// it, or the script (ld 2.42 links `x = 1 / DEFINED(y);` with `t.o -T`
/// where `t.o` defines `y`, or with `--defsym y=1 -T`, and stops with "/
/// by zero" with `-T script t.o`). So a divisor that is 0 where every
/// `DEFINED(...)` is 0 is a Warning, where the script defines none of
/// their names; where it does, the order decides, which the server does
/// not follow (probe linkfail_division_by_defined).
#[test]
fn divisions_by_defined_symbols_are_warnings() {
    for (text, covered) in [
        ("x = 1 / DEFINED(y);\n", "/ DEFINED(y)"),
        (
            "x = 1 % (DEFINED(a) + DEFINED(b));\n",
            "% (DEFINED(a) + DEFINED(b))",
        ),
        (
            "SECTIONS { .text : { *(.text) LONG(4 / DEFINED(y)) } }\n",
            "/ DEFINED(y)",
        ),
        ("x = 1 / (DEFINED(y) * 4 + 0);\n", "/ (DEFINED(y) * 4 + 0)"),
    ] {
        let (d, found) = only(text, "constant-division");
        assert_eq!(
            (d.severity, found.as_str()),
            (Severity::Warning, covered),
            "{text:?}"
        );
        assert!(d.message.contains("unless"), "{}", d.message);
    }
    for text in [
        "y = 1;\nx = 1 / DEFINED(y);\n",
        "x = 1 / DEFINED(y);\nPROVIDE(y = 1);\n",
        "x = 1 / !DEFINED(y);\n",
        "x = 1 / (DEFINED(y) + 1);\n",
        "x = 0 ? 1 / DEFINED(y) : 1;\n",
        "INCLUDE other.ld\nx = 1 / DEFINED(y);\n",
    ] {
        assert!(
            !diags(text).iter().any(|d| d.code == "constant-division"),
            "{text:?}: {:?}",
            diags(text)
        );
    }
}

/// GNU ld evaluates the address of an output section where the constraint
/// of the section keeps it, its `AT(...)` and `ALIGN(...)` where it makes
/// the section, and its `SUBALIGN(...)` where it places an input section
/// in it by a description of its body. A constraint keeps a section by
/// its input sections: with none in the body, `ONLY_IF_RO` keeps it and
/// `ONLY_IF_RW` drops it whatever the inputs. An input section of the
/// name of the section that no description takes (an orphan) makes the
/// section too. So a divisor that is 0 there is an Error where ld does
/// that whatever the inputs, a Warning where the inputs decide it, and
/// nothing where it never does (checked with GNU ld 2.42, linked with no
/// input section that matches, with a read-only one, a writable one and
/// an orphan; probes reject_division_in_section_attributes,
/// accept_division_in_section_attributes).
#[test]
fn divisions_by_zero_in_section_attributes_where_ld_evaluates_them() {
    use Severity::{Error, Warning};
    let division = |before: &str, after: &str, constraint: &str, body: &str| {
        let text = format!(
            "SECTIONS {{ .text : {{ *(.text) }} .x {before}: {after} {constraint} {{ {body} }} }}\n"
        );
        let found: Vec<_> = diags(&text)
            .into_iter()
            .filter(|d| d.code == "constant-division")
            .map(|d| d.severity)
            .collect();
        (text, found)
    };
    let d = "1/ABSOLUTE(0)";
    let address = format!("{d} ");
    let at = format!("AT({d})");
    let align = format!("ALIGN({d})");
    let subalign = format!("SUBALIGN({d})");
    let mut cases: Vec<(&str, &str, &str, &str, Option<Severity>)> = vec![
        (&address, "", "", "*(.nonex)", Some(Error)),
        (&address, "", "", "", Some(Error)),
        (&address, "", "SPECIAL", "", Some(Error)),
        (&address, "", "ONLY_IF_RO", "LONG(0)", Some(Error)),
        (&address, "", "ONLY_IF_RO", "", Some(Error)),
        (&address, "", "ONLY_IF_RO", "*(.nonex)", Some(Warning)),
        (
            &address,
            "",
            "ONLY_IF_RW",
            "*(.nonex) x = .;",
            Some(Warning),
        ),
        (&address, "", "ONLY_IF_RW", "x = .;", None),
        (&address, "", "ONLY_IF_RW", "", None),
        ("", &subalign, "", "*(.nonex)", Some(Warning)),
        (
            "",
            &subalign,
            "ONLY_IF_RO",
            "*(.nonex) x = .;",
            Some(Warning),
        ),
        ("", &subalign, "", "CONSTRUCTORS", Some(Warning)),
        ("", &subalign, "", "LONG(0)", None),
        ("", &subalign, "", "", None),
        ("", &subalign, "ONLY_IF_RW", "x = .;", None),
    ];
    for attribute in [&at, &align] {
        cases.extend([
            ("", attribute.as_str(), "", "x = .;", Some(Error)),
            ("", attribute, "", "*(.nonex) LONG(0)", Some(Error)),
            ("", attribute, "SPECIAL", "x = .;", Some(Error)),
            ("", attribute, "ONLY_IF_RO", "LONG(0)", Some(Error)),
            ("", attribute, "", "*(.nonex)", Some(Warning)),
            ("", attribute, "", "", Some(Warning)),
            ("", attribute, "", "CONSTRUCTORS", Some(Warning)),
            (
                "",
                attribute,
                "ONLY_IF_RO",
                "*(.nonex) x = .;",
                Some(Warning),
            ),
            (
                "",
                attribute,
                "ONLY_IF_RW",
                "*(.nonex) LONG(0)",
                Some(Warning),
            ),
            ("", attribute, "ONLY_IF_RW", "LONG(0)", None),
            ("", attribute, "ONLY_IF_RW", "", None),
        ]);
    }
    for (before, after, constraint, body, expected) in cases {
        let (text, found) = division(before, after, constraint, body);
        assert_eq!(found, Vec::from_iter(expected), "{text:?}");
    }
    // ld makes no section of `/DISCARD/`, but works out its address.
    for (text, expected) in [
        (
            "SECTIONS { /DISCARD/ : AT(1/ABSOLUTE(0)) ALIGN(1/ABSOLUTE(0)) \
             SUBALIGN(1/ABSOLUTE(0)) { *(.nonex) } }\n",
            vec![],
        ),
        (
            "SECTIONS { \"/DISCARD/\" : AT(1/ABSOLUTE(0)) { *(.nonex) } }\n",
            vec![],
        ),
        ("SECTIONS { /DISCARD/ 1/ABSOLUTE(0) : { } }\n", vec![Error]),
        // The `SUBALIGN(...)` of an overlay is that of each of its
        // sections; its address and `AT(...)` ld works out always.
        (
            "SECTIONS { OVERLAY : SUBALIGN(1/ABSOLUTE(0)) { .o1 { LONG(0) } } }\n",
            vec![],
        ),
        (
            "SECTIONS { OVERLAY : SUBALIGN(1/ABSOLUTE(0)) { .o1 { LONG(0) } .o2 { *(.nonex) } } }\n",
            vec![Warning],
        ),
        (
            "SECTIONS { OVERLAY 1/ABSOLUTE(0) : AT(1/ABSOLUTE(0)) { .o1 { } } }\n",
            vec![Error, Error],
        ),
    ] {
        let found: Vec<_> = diags(text)
            .into_iter()
            .filter(|d| d.code == "constant-division")
            .map(|d| d.severity)
            .collect();
        assert_eq!(found, expected, "{text:?}");
    }
    let (d, _) = only(
        "SECTIONS { .x : AT(1/ABSOLUTE(0)) { *(.nonex) } }\n",
        "constant-division",
    );
    assert!(
        d.message.contains("where it makes the output section"),
        "{}",
        d.message
    );
    // The same holds for a `CONSTANT(...)` that ld does not know.
    for (text, expected) in [
        (
            "SECTIONS { .x : AT(CONSTANT(FOO)) { LONG(0) } }\n",
            vec![Error],
        ),
        ("SECTIONS { .x : AT(CONSTANT(FOO)) { } }\n", vec![Warning]),
        (
            "SECTIONS { .x : ALIGN(CONSTANT(FOO)) { *(.nonex) } }\n",
            vec![Warning],
        ),
        (
            "SECTIONS { .x : SUBALIGN(CONSTANT(FOO)) { LONG(0) } }\n",
            vec![],
        ),
        (
            "SECTIONS { .x CONSTANT(FOO) : ONLY_IF_RW { LONG(0) } }\n",
            vec![],
        ),
        ("SECTIONS { .x CONSTANT(FOO) : { } }\n", vec![Error]),
    ] {
        let found: Vec<_> = diags(text)
            .into_iter()
            .filter(|d| d.code == "unknown-constant")
            .map(|d| d.severity)
            .collect();
        assert_eq!(found, expected, "{text:?}");
    }
}

// invalid-number

#[test]
fn invalid_number_that_ld_reads() {
    // The values GNU ld 2.42 gives these: a digit invalid in the base ends
    // the number, a suffix letter sets the base, overflow saturates.
    for (number, value) in [
        ("08", "0"),
        ("019", "1"),
        ("0x", "0"),
        ("8o", "0"),
        ("1Ad", "1"),
        ("2b", "0"),
        ("0x10000000000000000", "0xffffffffffffffff"),
        ("99999999999999999999", "0xffffffffffffffff"),
        ("18446744073709551615K", "0xfffffffffffffc00"),
    ] {
        let text = format!("MEMORY {{ R : o = 0, l = {number} }}\n");
        assert_codes(&text, &["invalid-number"]);
        let (d, covered) = only(&text, "invalid-number");
        assert_eq!(d.severity, Severity::Warning, "{number}");
        assert_eq!(covered, number);
        assert_eq!(
            d.message,
            format!("`{number}` is not a valid number; ld reads it as {value}")
        );
    }
}

#[test]
fn invalid_number_that_ld_rejects() {
    for number in ["0b101", "1_000", "1e", "0xGG", "1KM", "1Fhk", "0x1h"] {
        let text = format!("x = {number};\n");
        assert_codes(&text, &["invalid-number"]);
        let (d, covered) = only(&text, "invalid-number");
        assert_eq!(d.severity, Severity::Error, "{number}");
        assert_eq!(covered, number);
        assert_eq!(
            d.message,
            format!("`{number}` is not a number; ld stops with a syntax error")
        );
    }
}

#[test]
fn valid_numbers_and_names_with_digits() {
    assert_codes(
        "x = 0x10K + 1Fh + 101b + 017 + 4M + 0 + 12x + 1FX;\n\
         OUTPUT_ARCH(i386:x86-64)\n\
         SECTIONS { .t : { 2ndfile.o(.text) *(.text.1x) } }\n",
        &[],
    );
}

// The result as a whole.

#[test]
fn diagnostics_are_sorted_and_only_in_the_file() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE other.ld\ny = BAR(1);\nx = foo;\n\
         //- /other.ld\nz = baz;\nw = QUX(1);\n",
    );
    let d = diagnostics(&an, main);
    assert_eq!(
        codes(&d),
        ["unknown-function", "undefined-symbol"],
        "{d:#?}"
    );
    let len = an.file_text(main).len();
    assert!(d.iter().all(|d| usize::from(d.range.end()) <= len));
    assert!(d
        .windows(2)
        .all(|w| w[0].range.start() <= w[1].range.start()));
}

#[test]
fn standalone_memory_fragment_has_no_diagnostics() {
    let text =
        "FLASH (rx) : ORIGIN = 0, LENGTH = 1M\nRAM (rw) : ORIGIN = 0x20000000, LENGTH = 128K\n";
    let (an, file, _) = fixture(text);
    assert_eq!(an.fragment_kind(file), FragmentKind::MemoryBody);
    assert!(diagnostics(&an, file).is_empty());
}

#[test]
fn standalone_script_with_syntax_error_reports_it() {
    let text = "ENTRY(main\nSECTIONS { .text : { *(.text) } }\n";
    let (an, file, _) = fixture(text);
    assert_eq!(an.fragment_kind(file), FragmentKind::Script);
    assert!(codes(&diagnostics(&an, file)).contains(&"syntax"));
}

#[test]
fn half_typed_command_alone_reports_its_syntax_error() {
    let (an, file, _) = fixture("SECTIONS ");
    assert_eq!(an.fragment_kind(file), FragmentKind::Script);
    assert_eq!(codes(&diagnostics(&an, file)), ["syntax"]);
}

#[test]
fn standalone_fragment_starting_with_a_statement() {
    let (an, file, _) = fixture("PROVIDE(__start = .);\n.text : { *(.text) }\n");
    assert_eq!(an.fragment_kind(file), FragmentKind::SectionsBody);
    let d = diagnostics(&an, file);
    assert!(d.is_empty(), "{d:#?}");

    let (an, file, _) = fixture("INCLUDE base.ld\nFLASH (rx) : ORIGIN = 0, LENGTH = 1K\n");
    assert_eq!(an.fragment_kind(file), FragmentKind::MemoryBody);
    let d = diagnostics(&an, file);
    assert_eq!(codes(&d), ["include-not-found"], "{d:#?}");
    assert_eq!(d[0].severity, Severity::Warning);
}

#[test]
fn half_typed_code_reports_once_and_goes_on() {
    let d = diags("MEMORY { RAM : o = 0, l = 1K }\nSECTIONS { .text : { *(.text\n");
    assert_eq!(codes(&d), ["syntax"], "{d:#?}");
}

// After edits: each check below asks for the diagnostics of every file
// before the edit, so that whatever an analysis keeps from them is there.

fn all_diagnostics(an: &Analysis) -> Vec<Vec<Diagnostic>> {
    an.files().into_iter().map(|f| diagnostics(an, f)).collect()
}

/// Sets `path` to `text` and returns the codes of the diagnostics of
/// `of`.
fn codes_after_edit(an: &mut Analysis, path: &str, text: &str, of: &str) -> Vec<&'static str> {
    all_diagnostics(an);
    an.set_file(PathBuf::from(path), text.to_string());
    codes(&diagnostics(an, file(an, of)))
}

#[test]
fn includer_diagnostics_follow_an_edit_of_the_included_file() {
    let (mut an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE regions.ld\nSECTIONS { .text : {} > FLASH }\n\
         //- /regions.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\n",
    );
    assert_eq!(codes(&diagnostics(&an, main)), Vec::<&str>::new());
    let renamed = "MEMORY { ROM : ORIGIN = 0, LENGTH = 1K }\n";
    let after = codes_after_edit(&mut an, "/fixture/regions.ld", renamed, "/fixture/main.ld");
    assert_eq!(after, ["undefined-region"]);
    let back = "MEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\n";
    let after = codes_after_edit(&mut an, "/fixture/regions.ld", back, "/fixture/main.ld");
    assert_eq!(after, Vec::<&str>::new());
}

#[test]
fn sibling_diagnostics_follow_an_edit_of_the_other_sibling() {
    let (mut an, _) = multi_fixture(
        "//- /main.ld\nINCLUDE regions.ld\nINCLUDE sections.ld\n\
         //- /regions.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\n\
         //- /sections.ld\nSECTIONS { .text : {} > FLASH }\n",
    );
    let renamed = "MEMORY { ROM : ORIGIN = 0, LENGTH = 1K }\n";
    let after = codes_after_edit(
        &mut an,
        "/fixture/regions.ld",
        renamed,
        "/fixture/sections.ld",
    );
    assert_eq!(after, ["undefined-region"]);
}

#[test]
fn diagnostics_follow_an_include_added_and_removed() {
    let (mut an, _) = multi_fixture(
        "//- /main.ld\n_offset = 4;\nSECTIONS { .text : {} > FLASH }\n\
         //- /regions.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\n\
         _flash_end = ORIGIN(FLASH) + LENGTH(FLASH) - _offset;\n",
    );
    let main = "/fixture/main.ld";
    let regions = "/fixture/regions.ld";
    let without = "_offset = 4;\nSECTIONS { .text : {} > FLASH }\n";
    let with = "INCLUDE regions.ld\n_offset = 4;\nSECTIONS { .text : {} > FLASH }\n";

    assert_eq!(
        codes_after_edit(&mut an, main, with, main),
        Vec::<&str>::new()
    );
    // The included file now sees the symbol of its new includer.
    assert_eq!(
        codes(&diagnostics(&an, file(&an, regions))),
        Vec::<&str>::new()
    );

    assert_eq!(
        codes_after_edit(&mut an, main, without, main),
        ["undefined-region"]
    );
    assert_eq!(
        codes(&diagnostics(&an, file(&an, regions))),
        ["undefined-symbol"]
    );
}

// The documentation table.

#[test]
fn docs_cover_every_command_and_function() {
    let commands = [
        "ENTRY",
        "INCLUDE",
        "INPUT",
        "GROUP",
        "AS_NEEDED",
        "OUTPUT",
        "SEARCH_DIR",
        "STARTUP",
        "OUTPUT_FORMAT",
        "OUTPUT_ARCH",
        "TARGET",
        "REGION_ALIAS",
        "EXTERN",
        "FORCE_COMMON_ALLOCATION",
        "INHIBIT_COMMON_ALLOCATION",
        "FORCE_GROUP_ALLOCATION",
        "INSERT",
        "NOCROSSREFS",
        "NOCROSSREFS_TO",
        "LD_FEATURE",
        "MEMORY",
        "SECTIONS",
        "PHDRS",
        "VERSION",
        "PROVIDE",
        "PROVIDE_HIDDEN",
        "HIDDEN",
    ];
    for name in commands {
        let doc = docs::lookup(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(doc.kind, DocKind::Command, "{name}");
    }
    let functions = [
        ("ABSOLUTE", 1, 1),
        ("ADDR", 1, 1),
        ("ALIGN", 1, 2),
        ("ALIGNOF", 1, 1),
        ("ASSERT", 2, 2),
        ("BLOCK", 1, 1),
        ("CONSTANT", 1, 1),
        ("DATA_SEGMENT_ALIGN", 2, 2),
        ("DATA_SEGMENT_END", 1, 1),
        ("DATA_SEGMENT_RELRO_END", 2, 2),
        ("DEFINED", 1, 1),
        ("LENGTH", 1, 1),
        ("LOADADDR", 1, 1),
        ("LOG2CEIL", 1, 1),
        ("MAX", 2, 2),
        ("MIN", 2, 2),
        ("NEXT", 1, 1),
        ("ORIGIN", 1, 1),
        ("SEGMENT_START", 2, 2),
        ("SIZEOF", 1, 1),
        ("SIZEOF_HEADERS", 0, 0),
    ];
    for (name, min, max) in functions {
        let doc = docs::lookup(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(doc.kind, DocKind::Function, "{name}");
        assert_eq!((doc.min_args, doc.max_args), (min, max), "{name}");
    }
    for name in [
        "KEEP",
        "SORT_BY_NAME",
        "AT",
        "NOLOAD",
        "FILL",
        "LONG",
        "/DISCARD/",
    ] {
        let doc = docs::lookup(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(doc.kind, DocKind::SectionKeyword, "{name}");
    }
    for name in ["r", "w", "x", "a", "i", "l", "!"] {
        let doc = docs::lookup(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(doc.kind, DocKind::MemoryAttr, "{name}");
    }
    assert!(docs::lookup("NOT_A_KEYWORD").is_none());
}

#[test]
fn docs_are_well_formed() {
    let all = docs::all();
    for (i, doc) in all.iter().enumerate() {
        assert!(
            all[..i].iter().all(|other| other.name != doc.name),
            "{} is listed twice",
            doc.name
        );
        assert!(doc.min_args <= doc.max_args, "{}", doc.name);
        assert!(doc.signature.contains(doc.name), "{}", doc.name);
        let sentences = doc.doc.matches(". ").count() + 1;
        assert!(
            doc.doc.ends_with('.') && (1..=3).contains(&sentences),
            "{}: {:?}",
            doc.name,
            doc.doc
        );
    }
    // A function with forms of different arity has one line per form.
    assert_eq!(
        docs::lookup("ALIGN").unwrap().signature,
        "ALIGN(align)\nALIGN(exp, align)"
    );
}

// Comments and characters GNU ld reads in its own way.

#[test]
fn hash_comments_run_to_the_end_of_the_line() {
    // GNU ld 2.42 links this script (`x` is 4, as nm shows): `#` starts a
    // comment anywhere, as in the line markers of the C preprocessor.
    let text = "# 1 \"link.ld.S\"\n# 1 \"<built-in>\"\n\
                x = 1 + # 2 junk ) (\n 3;\n\
                SECTIONS # a comment\n{\n .text#name\n : { *(.te#xt\n) *(.text) } # c\n}\n";
    assert_eq!(errors(diags(text)), []);
}

#[test]
fn invalid_characters_are_warnings() {
    // GNU ld 2.42 links this script, warning "ignoring invalid character"
    // for each character.
    let text = "x = 1 @ + 2;\nSECTIONS { .text : { *(.te@xt) } }\n` ' \u{e9}\n";
    let d = diags(text);
    assert_eq!(errors(d.clone()), []);
    let invalid: Vec<&Diagnostic> = d.iter().filter(|d| d.code == "invalid-character").collect();
    let covered: Vec<&str> = invalid.iter().map(|d| &text[d.range]).collect();
    assert_eq!(covered, ["@", "@", "`", "'", "\u{e9}"]);
    assert!(invalid.iter().all(|d| d.severity == Severity::Warning));
    assert!(
        invalid[0].message.contains("ld ignores"),
        "{}",
        invalid[0].message
    );
}

#[test]
fn skipped_characters_in_file_lists_are_warnings() {
    // In `INPUT` and `GROUP` lists GNU ld 2.42 skips the characters that
    // start no file name, `#` among them: it prints them, with no warning
    // (probes accept_input_hash and linkfail_input_list_skipped_chars).
    let text = "INPUT(a.o # b.o)\nGROUP(AS_NEEDED(2.o))\nx = 1 @ + 2;\n";
    let d = diags(text);
    assert_eq!(errors(d.clone()), []);
    let invalid: Vec<&Diagnostic> = d.iter().filter(|d| d.code == "invalid-character").collect();
    let covered: Vec<&str> = invalid.iter().map(|d| &text[d.range]).collect();
    assert_eq!(covered, ["#", "2", "@"]);
    assert!(invalid.iter().all(|d| d.severity == Severity::Warning));
    assert_eq!(
        invalid[0].message,
        "`#` starts no comment in a file list; ld skips it, printing it, and reads \
         the names after it as files"
    );
    assert_eq!(
        invalid[1].message,
        "`2` is not valid in a file list; ld skips it, printing it"
    );
    assert_eq!(
        invalid[2].message,
        "`@` is not valid here; ld ignores it with a warning"
    );
}

#[test]
fn skipped_punctuation_in_file_lists_is_a_warning() {
    // GNU ld 2.42 skips `;`, `{` and `}` in a file list too, printing them,
    // and links `a.o` and `b.o` (probe
    // accept_input_list_skipped_punctuation).
    let text = "INPUT(a.o ; b.o)\nGROUP(a.o { b.o })\n";
    let d = diags(text);
    assert_eq!(errors(d.clone()), []);
    let invalid: Vec<&Diagnostic> = d.iter().filter(|d| d.code == "invalid-character").collect();
    let covered: Vec<&str> = invalid.iter().map(|d| &text[d.range]).collect();
    assert_eq!(covered, [";", "{", "}"]);
    assert!(invalid.iter().all(|d| d.severity == Severity::Warning));
    assert_eq!(
        invalid[0].message,
        "`;` is not valid in a file list; ld skips it, printing it"
    );
}

#[test]
fn skipped_characters_before_a_body_operator_are_warnings() {
    // In a section body GNU ld 2.42 skips `>` and `<`, warning "ignoring
    // invalid character", and assigns 1 to `x` (probe
    // accept_body_assignment_skipped_operator_chars).
    let text = "SECTIONS { .t : { *(.t) x >= 1; PROVIDE(y <= 2); } }";
    let d = diags(text);
    assert_eq!(errors(d.clone()), []);
    assert_eq!(codes(&d), ["invalid-character", "invalid-character"]);
    assert_eq!(
        d.iter().map(|d| &text[d.range]).collect::<Vec<_>>(),
        [">", "<"]
    );
    assert_eq!(
        d[0].message,
        "`>` is not valid here; ld ignores it with a warning"
    );
}

#[test]
fn spacing_that_ld_does_not_take_is_a_warning() {
    // GNU ld 2.42 reads only spaces, tabs and line breaks as whitespace;
    // it links this, warning "ignoring invalid character `\014'".
    let text = "SECTIONS {\u{c} .text : { *(.text) } }\n";
    let (d, covered) = only(text, "invalid-character");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "\u{c}");
    assert_eq!(
        d.message,
        "`\\u{c}` is not valid here; ld ignores it with a warning"
    );
    assert_eq!(errors(diags(text)), []);
}

#[test]
fn byte_order_mark_is_a_warning() {
    // GNU ld 2.42 links a script that starts with a byte order mark, with
    // a warning for each of its three bytes.
    let (d, covered) = only(
        "\u{feff}SECTIONS { .text : { *(.text) } }\n",
        "invalid-character",
    );
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "\u{feff}");
    assert!(d.message.contains("byte order mark"), "{}", d.message);
}

#[test]
fn compound_assignments_read_their_symbol() {
    // ld 2.42: `x += 1` reads `x`, "undefined symbol `x' referenced in
    // expression" where nothing assigns it with `=` or `PROVIDE`, before or
    // after; an input file may define it.
    let sections = "SECTIONS { .text : { *(.text) } }\n";
    for text in ["x += 1;\n", "x |= 1;\nx -= 2;\n", "y = x;\nx += 1;\n"] {
        let text = format!("{sections}{text}");
        let d: Vec<_> = diags(&text)
            .into_iter()
            .filter(|d| d.code == "undefined-symbol")
            .collect();
        assert!(!d.is_empty(), "{text:?}");
        for d in &d {
            assert_eq!(d.severity, Severity::Warning);
            assert_eq!(&text[d.range], "x", "{text:?}");
        }
        assert!(d.iter().any(|d| d.message.contains("` reads it")), "{d:?}");
    }
    for text in [
        "x += 1;\nx = 2;\n",
        "PROVIDE(x = 2);\nx += 1;\n",
        "x += 1;\nPROVIDE_HIDDEN(x = 2);\n",
        ". += 4;\n",
    ] {
        let text = format!("{sections}{text}");
        assert_eq!(diags(&text), [], "{text:?}");
    }
}

#[test]
fn segments_that_no_section_is_assigned_to() {
    // ld 2.42: "no sections assigned to phdrs" where `PHDRS` declares
    // segments and no output section names one, unless another script
    // given with `-T` assigns one.
    for text in [
        "PHDRS { text PT_LOAD; }\nSECTIONS { .text : { *(.text) } }\n",
        "PHDRS { headers PT_PHDR PHDRS; text PT_LOAD FILEHDR PHDRS; }\n",
    ] {
        let (d, covered) = only(text, "unassigned-phdrs");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(covered, "PHDRS", "{text:?}");
    }
    for text in [
        "PHDRS { text PT_LOAD; }\nSECTIONS { .text : { *(.text) } :text }\n",
        "PHDRS { text PT_LOAD; }\nSECTIONS { OVERLAY : { .a { *(.a) } } :text }\n",
        "PHDRS { }\nSECTIONS { .text : { *(.text) } }\n",
        // `:NONE` assigns a section to no segment: ld links with "not in
        // segment" warnings (probe accept_phdrs_none_only).
        "PHDRS { text PT_LOAD; }\nSECTIONS { .text : { *(.text) } :NONE }\n",
    ] {
        assert_eq!(diags(text), [], "{text:?}");
    }
    let (an, main) = multi_fixture(
        "//- /main.ld\nPHDRS { text PT_LOAD; }\nINCLUDE s.ld\n\
         //- /s.ld\nSECTIONS { .text : { *(.text) } :NONE }\n",
    );
    assert_eq!(diagnostics(&an, main), []);
}

#[test]
fn first_word_of_an_address_is_a_name_for_ld() {
    // ld 2.42 reads the first word of an output section's address as it
    // reads names in commands: "non constant or forward reference address
    // expression for section .text" where no symbol `base+0x10` is defined.
    for (address, word) in [
        ("base+0x10", "base+0x10"),
        ("base-2", "base-2"),
        (".+4", ".+4"),
        ("~b-2", "~b-2"),
        ("$1000-2", "$1000-2"),
        ("base+0x10 + 4", "base+0x10"),
    ] {
        let text = format!("base = 0x100;\nSECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        let (d, covered) = only(&text, "glued-operator");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(covered, word, "{text}");
        assert!(d.message.contains(&format!("`({word})`")), "{}", d.message);
        assert_eq!(codes(&diags(&text)), ["glued-operator"], "{text}");
    }
    // Words that are no expression in parentheses either, and one that
    // starts with `/`, which ld reads as a name there too.
    for (address, word) in [
        ("base,x", "base,x"),
        ("base=1", "base=1"),
        ("/b-2", "/b-2"),
        ("y/2+0x10", "y/2+0x10"),
        ("ba~se+0x10", "ba~se+0x10"),
        // Before the `:` of the section (ld: "non constant or forward
        // reference address expression").
        ("base:", "base:"),
    ] {
        let text = format!("base = 0x100;\nSECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        let (d, covered) = only(&text, "glued-operator");
        assert_eq!(covered, word, "{text}");
        assert!(!d.message.contains("parentheses"), "{}", d.message);
        assert_eq!(codes(&diags(&text)), ["glued-operator"], "{text}");
    }
    let text = "\"/b-2\" = 0x1000;\nSECTIONS { .t /b-2 : { *(.text) } }\n";
    assert_eq!(diags(text), [], "{text}");
    // There `~0` is the symbol `~0` for ld ("non constant or forward
    // reference address expression"), and `(~0)` the complement of 0.
    let text = "SECTIONS { .text ~0 : { *(.text) } }\n";
    let (d, covered) = only(text, "glued-operator");
    assert_eq!(covered, "~0");
    assert!(
        d.message.contains("the first word of the address")
            && d.message.contains("`(~0)`")
            && !d.message.contains("only a prefix operator"),
        "{}",
        d.message
    );
    // A call after the first word: ld reads `base+ALIGN` and then a `(`, a
    // syntax error.
    let text = "base = 0x100;\nSECTIONS { .text base+ALIGN(16) : { *(.text) } }\n";
    let (d, covered) = only(text, "syntax");
    assert_eq!(covered, "(");
    assert!(d.message.contains("`base+ALIGN`"), "{}", d.message);
    assert_eq!(codes(&diags(text)), ["syntax"]);
    // An operator that is no character of names, spaces, parentheses, and
    // `OVERLAY`, whose address ld reads as an expression from the start.
    for text in [
        "base = 0x100;\nSECTIONS { .text base*2 : { *(.text) } }\n",
        "SECTIONS { .text 0x1000-2 : { *(.text) } }\n",
        "base = 0x100;\nSECTIONS { .text !base-2 : { *(.text) } }\n",
        "base = 0x100;\nSECTIONS { .text base + 0x10 : { *(.text) } }\n",
        "base = 0x100;\nSECTIONS { .text (base+0x10) : { *(.text) } }\n",
        "base = 0x100;\nSECTIONS { OVERLAY base+0x10 : { .a { *(.a) } } }\n",
    ] {
        assert_eq!(diags(text), [], "{text}");
    }
}

#[test]
fn unary_plus_and_operator_chains_are_fine() {
    // GNU ld 2.42 links all of these.
    let text = format!(
        "x = +1;\ny = + + 2;\nz = 3 + + 4;\nw = -+5;\nv = +(1 + 2) * 3;\n\
         c = 1{};\n\
         SECTIONS {{ .text +0x10 : {{ *(.text) }} =+0x90 }}\n",
        " + 1".repeat(20_000)
    );
    assert_eq!(diags(&text), []);
}

#[test]
fn fill_expression_ends_before_discard() {
    // GNU ld 2.42 links these: it reads `/DISCARD/` as one token, also
    // right after an expression.
    for text in [
        "SECTIONS { .text : { *(.text) } =0x90 /DISCARD/ : { *(.comment) } }",
        "SECTIONS { .text : { *(.text) } =0x90/DISCARD/ : { *(.comment) } }",
        "PHDRS { text PT_LOAD; }\n\
         SECTIONS { .text : { *(.text) } :text = 0x90 /DISCARD/ : { *(.comment) } }",
    ] {
        assert_eq!(diags(text), [], "{text}");
    }
}

#[test]
fn bracket_and_slash_names_in_the_first_word_of_an_address_are_symbols() {
    // GNU ld 2.42 reads them as symbols there (probe
    // accept_address_bracket_and_slash_names): fine where the script
    // defines them, a Warning where it does not, as for any symbol.
    for address in ["x[1]", "x[", "/", "a[b]c + 1", "/ (NOLOAD)", "x[1]/* 2"] {
        let defined = "\"x[1]\" = 1;\n\"x[\" = 2;\n\"/\" = 3;\n\"a[b]c\" = 4;\n\"x[1]/\" = 5;\n";
        let text = format!("{defined}SECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        assert_eq!(diags(&text), [], "{text}");
        let text = format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        let d = diags(&text);
        assert!(!d.is_empty(), "{text}");
        assert!(
            d.iter().all(|d| d.severity == Severity::Warning),
            "{text}: {d:?}"
        );
    }
}

#[test]
fn a_slash_or_tilde_that_starts_a_name_is_no_glued_operator() {
    // `/` and `/x` as the first word of an address are symbols for GNU ld;
    // written with spaces, `/ x` is a syntax error, so advice about spaces
    // around `/` would mislead. `~x` is one too, which `(~x)` is not.
    for (address, code, advice) in [
        ("/", "undefined-symbol", ""),
        ("/x", "undefined-symbol", ""),
        ("~x", "glued-operator", "as `(~x)`, ld reads an expression"),
        ("/x/y", "glued-operator", "with spaces around `/`"),
    ] {
        let text = format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        let d = diags(&text);
        assert_eq!(codes(&d), [code], "{text}: {d:?}");
        assert_eq!(d[0].severity, Severity::Warning, "{text}");
        assert!(d[0].message.contains(advice), "{text}: {}", d[0].message);
    }
}

#[test]
fn bind_addresses_are_fine() {
    // GNU ld 2.42 reads `BIND(addr)` as the address of an output section,
    // with `BLOCK(align)` after it, whose expression it never evaluates
    // (probe accept_address_bind).
    let memory = "MEMORY { RAM : ORIGIN = 0, LENGTH = 0x100000 }\nx = 0x6000;\n";
    for address in [
        "BIND(0x4000)",
        "BIND (x)",
        "BIND(0x4000) BLOCK(16)",
        "BIND(ORIGIN(RAM)) (NOLOAD)",
        "BIND(0x4000) BLOCK(16) (NOLOAD)",
        "BIND(0x4000) BLOCK(1 / DEFINED(y))",
        "BIND(0x4000) BLOCK(CONSTANT(FOO))",
    ] {
        let text = format!("{memory}SECTIONS {{ .text {address} : {{ *(.text) }} > RAM }}\n");
        assert_eq!(diags(&text), [], "{text}");
    }
    // Anywhere else, `BIND` is a syntax error for ld, as are a `BIND`
    // with no argument or two, and an expression after it.
    for address in [
        "1 + BIND(0x4000)",
        "(BIND(0x4000))",
        "BIND()",
        "BIND(1, 2)",
        "BIND(0x4000) + 1",
        "BIND(o(RAM))",
    ] {
        let text = format!("{memory}SECTIONS {{ .text {address} : {{ *(.text) }} > RAM }}\n");
        let d = diags(&text);
        assert!(
            d.iter().any(|d| d.severity == Severity::Error),
            "{text}: {d:?}"
        );
    }
    for text in [
        "x = BIND(1);\n",
        "SECTIONS { OVERLAY BIND(0x4000) : { .a { *(.a) } } }\n",
        "SECTIONS { .text 0 : AT(BIND(1)) { *(.text) } }\n",
    ] {
        let d = diags(text);
        assert!(
            d.iter().any(|d| d.severity == Severity::Error),
            "{text}: {d:?}"
        );
    }
}

#[test]
fn origin_and_length_abbreviations_start_an_address() {
    // GNU ld 2.42 reads `o` and `org` as `ORIGIN`, and `l` and `len` as
    // `LENGTH`, in the first word of an output section's address (probe
    // accept_address_origin_abbreviations); `NOLOAD` names a region there.
    let memory = "MEMORY { RAM : ORIGIN = 0x4000, LENGTH = 0x100000,\n\
                  NOLOAD : ORIGIN = 0x200000, LENGTH = 0x1000 }\n";
    for address in [
        "o(RAM)",
        "org (RAM)",
        "l(RAM) - 0x1000",
        "len (RAM) - 0x1000",
        "o (NOLOAD)",
        "org(RAM) * 2",
    ] {
        let text = format!("{memory}SECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        assert_eq!(diags(&text), [], "{text}");
    }
    let text = format!("{memory}SECTIONS {{ .text o(NOPE) : {{ *(.text) }} }}\n");
    let d = diags(&text);
    assert_eq!(codes(&d), ["undefined-region"], "{d:?}");
    assert!(d[0].message.contains("read `ORIGIN(NOPE)` as 0"), "{d:?}");
    // Elsewhere ld reads them as names, which no `(` follows.
    for (address, at) in [
        ("o(RAM) - o(RAM)", "o(RAM)"),
        ("1 + l(RAM)", "l"),
        ("(org(RAM))", "org"),
    ] {
        let text = format!("{memory}SECTIONS {{ .text {address} : {{ *(.text) }} }}\n");
        let d = diags(&text);
        let errors: Vec<_> = d.iter().filter(|d| d.severity == Severity::Error).collect();
        assert_eq!(errors.len(), 1, "{text}: {d:?}");
        let start = usize::from(errors[0].range.start());
        assert!(text[start..].starts_with(at), "{text}: {d:?}");
        assert!(text[start..].rfind(at).is_some());
    }
    let text = format!("{memory}SECTIONS {{ OVERLAY o(RAM) : {{ .a {{ *(.a) }} }} }}\n");
    assert!(
        diags(&text).iter().any(|d| d.severity == Severity::Error),
        "{text}"
    );
}

#[test]
fn glued_names_where_ld_reads_file_names_are_fine() {
    // GNU ld 2.42 links each of these (checked with `ld -T`), reading
    // `RAM-2`, `.x+y`, `y/2` and the like as one name.
    for text in [
        "MEMORY { RAM-2 (rwx) : ORIGIN = 0x1000, LENGTH = 0x10000 }\n\
         SECTIONS { .text : { *(.text) } >RAM-2 AT>RAM-2 .data : { *(.data) } >RAM-2 }\n\
         x = ORIGIN(RAM-2);\ny = LENGTH(RAM-2);\n",
        "SECTIONS { .x+y : { *(.text) } .d+e : { *(.data) } }\n\
         a = SIZEOF(.x+y);\nb = ADDR(.d+e) + LOADADDR(.d+e) + ALIGNOF(.x+y);\n",
        "SECTIONS { .text : { *(.te\\xt) *(.text~) ~*.o(.b) *(.text) } }\n",
        "PHDRS { text 0x60000000 + 1; data (0x1 + 0) FLAGS(6); }\n\
         SECTIONS { .text : { *(.text) } :text .data : { *(.data) } :data }\n",
        "PHDRS { text-1 PT_LOAD; }\nSECTIONS { .text : { *(.text) } :text-1 }\n",
        "SECTIONS { .text : { y = FLOAT; *(.text) } }\n\
         \"FLOAT\" = 1;\n\"NOFLOAT\" = 4;\n\"INSERT\" = 2;\n\
         \"FORCE_COMMON_ALLOCATION\" = 3;\n\
         x = FLOAT + INSERT * FORCE_COMMON_ALLOCATION + NOFLOAT;\n",
        "SECTIONS { .text : { build/2/*.o(.text) *(.text) } }\nx = 4/2/*a comment*/;\n",
        "y/2 = 4;\na-b = 1;\na.b+c = 1;\n\
         SECTIONS { s-t = 2; .text : { *(.text) u/v = 3; } }\n",
    ] {
        assert_eq!(diags(text), [], "{text}");
    }
}

#[test]
fn quoted_assignment_targets_are_fine() {
    // From the GNU ld manual; ld 2.42 links this script.
    let text = "\"SECTION\" = 9;\n\
                \"with a space\" = \"also with a space\" + 10;\n\
                \"also with a space\" = 1;\n\
                PROVIDE(\"qux\" = 1);\n\
                HIDDEN(\"h\" = 2);\n\
                q = qux + \"SECTION\";\n\
                SECTIONS {\n\
                    \"foo\" = 1;\n\
                    .text : { \"bar\" = .; *(.text) \"baz\" = 2; \"baz\" += 2; \
                              PROVIDE_HIDDEN(\"p h\" = 1); }\n\
                }\n\
                ASSERT(q, \"q must be set\");\n";
    assert_eq!(diags(text), []);
    // A quoted use of an undefined symbol is one, as a bare use is.
    let (d, covered) = only("x = \"not defined\";", "undefined-symbol");
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(covered, "\"not defined\"");
}

// undefined-section

#[test]
fn undefined_section_in_a_function_of_a_section() {
    for func in ["ADDR", "SIZEOF", "LOADADDR", "ALIGNOF"] {
        let text = format!("SECTIONS {{ .text : {{}} x = {func}(.nosuch); }}");
        assert_codes(&text, &["undefined-section"]);
        let (d, covered) = only(&text, "undefined-section");
        // The section may come from an input file.
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(covered, ".nosuch");
    }
}

#[test]
fn undefined_section_not_where_ld_accepts_it() {
    for text in [
        "NOCROSSREFS(.a .nosuch) SECTIONS { .a : {} }",
        "SECTIONS { .a : {} } NOCROSSREFS_TO(.a .nosuch)",
        // The sections of the default script are output sections too.
        "x = ADDR(.text);",
        "SECTIONS { x = SIZEOF(NEXT_SECTION) + ALIGNOF(NEXT_SECTION); .a : {} }",
        "SECTIONS { .a : {} x = ADDR(.text); } INSERT AFTER .data;",
    ] {
        let d = diags(text);
        assert!(!codes(&d).contains(&"undefined-section"), "{text:?} {d:#?}");
    }
}

#[test]
fn undefined_section_says_where_it_may_be() {
    let text = "INCLUDE gone.ld\nSECTIONS { x = ADDR(.nosuch); }";
    let (d, _) = only(text, "undefined-section");
    assert!(d.message.contains("`gone.ld`"), "{}", d.message);
}

#[test]
fn undefined_section_message_says_when_ld_stops() {
    let (d, _) = only("SECTIONS { x = ADDR(.nosuch); }", "undefined-section");
    assert_eq!(
        d.message,
        "`.nosuch` is not an output section; ld stops with an error if it evaluates this, \
         unless an input section of that name ends up as an orphan output section"
    );
}

#[test]
fn undefined_section_not_after_a_syntax_error() {
    // The error may have swallowed the definition.
    let text = "SECTIONS { x =\n .data : {} y = ADDR(.data); z = ADDR(.nosuch); }";
    let d = diags(text);
    assert!(codes(&d).contains(&"syntax"), "{d:#?}");
    assert!(!codes(&d).contains(&"undefined-section"), "{d:#?}");
    let (an, file) = multi_fixture(
        "//- /main.ld
SECTIONS { x = ADDR(.nosuch); }
INCLUDE broken.ld
//- /broken.ld
y = ;
",
    );
    assert_eq!(diagnostics(&an, file), []);
}

#[test]
fn section_type_only_evaluated_when_body_emits_data() {
    // Empty, input-only, assignment-only, /DISCARD/, and dropped ONLY_IF_RW
    // sections do not evaluate `TYPE = expr` in GNU ld 2.42.
    for text in [
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : { } }",
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : { *(.data) } }",
        "SECTIONS { .a (TYPE = CONSTANT(NOPE)) : { x = 1; } }",
        "SECTIONS { /DISCARD/ (TYPE = 1 / ABSOLUTE(0)) : { *(.data) } }",
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : ONLY_IF_RW { LONG(0) } }",
    ] {
        assert!(
            errors(diags(text)).is_empty(),
            "{text:?}\n{:#?}",
            diags(text)
        );
    }
    // Kept section with explicit data evaluates `TYPE = expr`: Error.
    for text in [
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : { LONG(0) } }",
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : { ASCIZ \"hi\" } }",
        "SECTIONS { .a (READONLY (TYPE = 1 / ABSOLUTE(0))) : { LONG(0) } }",
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : ONLY_IF_RO { LONG(0) } }",
    ] {
        let (d, _) = only(text, "constant-division");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
    }
    // Constrained section with inputs and explicit data: Warning.
    let (d, _) = only(
        "SECTIONS { .a (TYPE = 1 / ABSOLUTE(0)) : ONLY_IF_RO { *(.data) LONG(0) } }",
        "constant-division",
    );
    assert_eq!(d.severity, Severity::Warning);
}

#[test]
fn empty_overlay_does_not_evaluate_address_or_lma() {
    let text = "SECTIONS { .text : { *(.text) } OVERLAY 1 / ABSOLUTE(0) : AT(CONSTANT(NOPE)) { } }";
    assert_eq!(diags(text), []);
    // With a section in the overlay, both are evaluated: Errors.
    let d = diags(
        "SECTIONS { .text : { *(.text) } OVERLAY 1 / ABSOLUTE(0) : AT(CONSTANT(NOPE)) { .a { } } }",
    );
    assert_eq!(codes(&d), ["constant-division", "unknown-constant"]);
    assert!(d.iter().all(|d| d.severity == Severity::Error), "{d:#?}");
}

#[test]
fn phdr_segment_type_expressions_are_checked() {
    let (d, _) = only(
        "PHDRS { p CONSTANT(NOPE); } SECTIONS { .text : { *(.text) } :p }",
        "unknown-constant",
    );
    assert_eq!(d.severity, Severity::Error);
    let (d, _) = only(
        "PHDRS { p BOGUS(1); } SECTIONS { .text : { *(.text) } :p }",
        "unknown-function",
    );
    assert_eq!(d.severity, Severity::Error);
    let (d, _) = only(
        "PHDRS { p ABSOLUTE(1 / ABSOLUTE(0)); } SECTIONS { .text : { *(.text) } :p }",
        "constant-division",
    );
    assert_eq!(d.severity, Severity::Error);
    // `AT(...)` and `FLAGS(...)` qualifiers remain exempt from division errors.
    assert_codes(
        "PHDRS { p PT_LOAD AT(1 / ABSOLUTE(0)) FLAGS(1 / ABSOLUTE(0)); } \
         SECTIONS { .text : { *(.text) } :p }",
        &[],
    );
}

#[test]
fn self_region_alias_is_unconditional_error() {
    let (d, covered) = only("REGION_ALIAS(\"A\", A)", "duplicate-region");
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(covered, "\"A\"");
}

#[test]
fn unplaced_section_across_include_and_in_fragments() {
    // Forward reference to a section defined in an INCLUDEd file after `. = ADDR(.later)`.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS {\n    . = ADDR(.later);\n    INCLUDE sections.ld\n}\n\
         //- /sections.ld\n.later : { *(.later) }\n",
    );
    let d = diagnostics(&an, main);
    assert_eq!(codes(&d), ["unplaced-section"], "{d:#?}");

    // Backward reference after INCLUDE is fine.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS {\n    INCLUDE sections.ld\n    . = ADDR(.earlier);\n}\n\
         //- /sections.ld\n.earlier : { *(.earlier) }\n",
    );
    assert_eq!(diagnostics(&an, main), []);

    // Dot assignment inside a SectionsBody fragment.
    let (an, _) = multi_fixture(
        "//- /main.ld\nSECTIONS { INCLUDE s.ld }\n\
         //- /s.ld\n. = ADDR(.later);\n.later : { *(.later) }\n",
    );
    let s = file(&an, "/fixture/s.ld");
    assert_eq!(codes(&diagnostics(&an, s)), ["unplaced-section"]);

    // Dot assignment inside an OutputSectionBody fragment referencing a later section or its own enclosing section.
    let (an, _) = multi_fixture(
        "//- /main.ld\nSECTIONS { .a : { INCLUDE body.ld } .b : { *(.b) } }\n\
         //- /body.ld\n. = ADDR(.a);\n. = ADDR(.b);\n",
    );
    let body = file(&an, "/fixture/body.ld");
    assert_eq!(
        codes(&diagnostics(&an, body)),
        ["unplaced-section", "unplaced-section"]
    );
}

#[test]
fn overlaps_follows_read_order_and_redeclared_region_bounds() {
    // `a.ld` is included before `B`, so `B` (in `main.ld`) is the later region
    // and gets the warning, not `A` (in `a.ld`).
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE a.ld\nMEMORY { B : o = 0x80, l = 0x100 }\n\
         //- /a.ld\nMEMORY { A : o = 0, l = 0x100 }\n",
    );
    let a = file(&an, "/fixture/a.ld");
    assert_eq!(diagnostics(&an, a), []);
    assert_eq!(codes(&diagnostics(&an, main)), ["overlapping-regions"]);

    // When `A` is redeclared at 0x1000..0x1100, `B` at 0x80..0x180 no longer
    // overlaps `A`'s effective bounds.
    let d = diags(
        "MEMORY { A : o = 0, l = 0x100 }\n\
         MEMORY { A : o = 0x1000, l = 0x100 }\n\
         MEMORY { B : o = 0x80, l = 0x100 }\n",
    );
    assert_eq!(codes(&d), ["duplicate-region"], "{d:#?}");
}

#[test]
fn eval_time_divisions_skip_untaken_ternary_branches_and_catch_overflow_and_quoted_constant() {
    assert_codes("x = DEFINED(a) ? (1 / DEFINED(a)) : 1;", &[]);
    assert_codes("x = ABSOLUTE(0) ? (1 / ABSOLUTE(0)) : 1;", &[]);
    assert_codes("x = ABSOLUTE(1) ? 1 : (1 / ABSOLUTE(0));", &[]);
    assert_codes(
        "x = ABSOLUTE(0) ? (ABSOLUTE(-0x8000000000000000) / ABSOLUTE(-1)) : 1;",
        &[],
    );

    let (d, _) = only(
        "x = DEFINED(a) ? 1 : (1 / DEFINED(a));",
        "constant-division",
    );
    assert_eq!(d.severity, Severity::Warning);

    for text in [
        "x = ABSOLUTE(-0x8000000000000000) / ABSOLUTE(-1);",
        "x = ABSOLUTE(-0x8000000000000000) % ABSOLUTE(-1);",
        "x = ABSOLUTE(-0x8000000000000000) / 0xFFFFFFFFFFFFFFFF;",
        "x = 1 / (CONSTANT(\"MAXPAGESIZE\") - CONSTANT(\"MAXPAGESIZE\"));",
    ] {
        let (d, _) = only(text, "constant-division");
        assert_eq!(d.severity, Severity::Error, "{text:?}");
    }
}

#[test]
fn glued_comma_detects_interior_commas_outside_brackets_and_strings() {
    for (text, covered) in [
        ("SECTIONS { .o : { *(.text,.data) } }", ".text,.data"),
        (
            "SECTIONS { .o : { *(EXCLUDE_FILE(a.o,b.o) .t) } }",
            "a.o,b.o",
        ),
        ("SECTIONS { .o : { a.o,b.o(.text) } }", "a.o,b.o"),
    ] {
        let (d, got) = only(text, "glued-comma");
        assert_eq!(d.severity, Severity::Warning, "{text}");
        assert_eq!(got, covered, "{text}");
    }
    // Commas inside `[...]` character classes or quoted strings are fine.
    assert_codes("SECTIONS { .o : { *(.a[a,b]) } }", &[]);
    assert_codes("SECTIONS { .o : { *(\".text,.data\") } }", &[]);
}

#[test]
fn glued_slash_star_checks_close_before_later_comment() {
    let (d, _) = only("x = a/* b; /* real comment */", "glued-operator");
    assert!(
        !d.message.contains("with a space before `/*`, it does"),
        "{}",
        d.message
    );
}

#[test]
fn compound_assignment_reports_actual_operator() {
    let (d, _) = only("x -= 1;", "undefined-symbol");
    assert!(d.message.contains("`-=`"), "{}", d.message);
    let (s, _) = only("PROVIDE(x -= 1);", "syntax");
    assert!(s.message.contains("only `=` is allowed"), "{}", s.message);
}

#[test]
fn empty_compound_target_does_not_corrupt_previous_def() {
    let d = diags("MEMORY { RAM : o = 0, l = 1K }\n\"\" += 1;\n");
    assert!(
        !d.iter().any(|d| d.code == "undefined-symbol"),
        "preceding def must not be marked compound: {d:#?}"
    );
}

#[test]
fn call_arg_count_still_checked_when_syntax_error_follows_immediately() {
    let d = diags("x = ALIGN(1, 2, 3) y = 1;");
    assert!(
        d.iter().any(|d| d.code == "arg-count"),
        "syntax error at range.end() must not suppress arg-count: {d:#?}"
    );
}

#[test]
fn region_alias_order_prefers_error_across_multiple_roots() {
    // `root_complete.ld` has no unresolved includes (so `> A` before
    // `REGION_ALIAS("A", RAM)` is an Error), while `root_partial.ld` has an
    // unresolved include (Warning). `finish()` must keep the Error.
    let (an, _) = multi_fixture(
        "//- /root_partial.ld\nINCLUDE missing.ld\nINCLUDE shared.ld\n\
         //- /root_complete.ld\nINCLUDE shared.ld\n\
         //- /shared.ld\nMEMORY { RAM : o = 0, l = 1K }\n\
         SECTIONS { .t : { *(.t) } > A }\nREGION_ALIAS(\"A\", RAM);\n",
    );
    let shared = file(&an, "/fixture/shared.ld");
    let found: Vec<_> = diagnostics(&an, shared)
        .into_iter()
        .filter(|d| d.code == "region-alias-order")
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].severity, Severity::Error);
}
