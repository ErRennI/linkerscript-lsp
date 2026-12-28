//! The workspace, the INCLUDE graph and the semantic model.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::test_utils::{fixture, multi_fixture, multi_fixture_with_cursor};
use crate::{Analysis, DefKind, FileId, FragmentKind, Model, TextRange, TextSize};

use DefKind::*;

fn defs(an: &Analysis, file: FileId) -> Vec<(DefKind, String)> {
    an.model(file)
        .defs()
        .iter()
        .map(|d| (d.kind, d.name.clone()))
        .collect()
}

fn refs(an: &Analysis, file: FileId) -> Vec<(DefKind, String)> {
    an.model(file)
        .refs()
        .iter()
        .map(|r| (r.kind, r.name.clone()))
        .collect()
}

fn named(items: &[(DefKind, &str)]) -> Vec<(DefKind, String)> {
    items.iter().map(|&(k, n)| (k, n.to_string())).collect()
}

/// The range of the only occurrence of `needle` in `text`.
fn range_of(text: &str, needle: &str) -> TextRange {
    let start = text.find(needle).expect("needle in text");
    assert_eq!(text.matches(needle).count(), 1, "{needle:?} is ambiguous");
    TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of(needle))
}

/// A directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "linkerscript-analysis-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn defs_collected() {
    let (an, file, _) = fixture(
        "MEMORY { RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }\n\
         SECTIONS {\n    .data : { _sdata = .; *(.data) } > RAM\n}\n\
         PROVIDE(end = .);\n",
    );
    assert_eq!(
        defs(&an, file),
        named(&[
            (Region, "RAM"),
            (Section, ".data"),
            (Symbol, "_sdata"),
            (Symbol, "end")
        ])
    );
}

#[test]
fn def_ranges() {
    let text = "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n\
                SECTIONS { .data : { *(.data) } > RAM }\n\
                PROVIDE(end = .);\n_stack = 4;\n";
    let (an, file, _) = fixture(text);
    let model = an.model(file);
    let def = |kind, name| model.defs_named(kind, name).next().unwrap();

    let ram = def(Region, "RAM");
    assert_eq!(ram.file, file);
    assert_eq!(&text[ram.name_range], "RAM");
    assert_eq!(ram.name_range.start(), range_of(text, "RAM :").start());
    assert_eq!(&text[ram.full_range], "RAM : ORIGIN = 0, LENGTH = 1K");

    let data = def(Section, ".data");
    assert_eq!(&text[data.name_range], ".data");
    assert_eq!(&text[data.full_range], ".data : { *(.data) } > RAM");

    let end = def(Symbol, "end");
    assert_eq!(&text[end.name_range], "end");
    assert_eq!(&text[end.full_range], "PROVIDE(end = .);");

    let stack = def(Symbol, "_stack");
    assert_eq!(&text[stack.full_range], "_stack = 4;");
}

#[test]
fn defs_of_every_kind() {
    let (an, file, _) = fixture(
        "MEMORY { \"CC RAM\" : ORIGIN = 0, LENGTH = 1K }\n\
         REGION_ALIAS(\"ALIAS\", \"CC RAM\");\n\
         PHDRS { text PT_LOAD FILEHDR PHDRS; }\n\
         SECTIONS {\n\
             OVERLAY : { .ov1 { *(.ov1) } .ov2 { *(.ov2) } }\n\
             HIDDEN(h = 1);\n\
             PROVIDE_HIDDEN(ph = 2);\n\
             . = 0x100;\n\
         }\n\
         VERSION { V1 { global: foo; local: *; }; { bar; }; }\n",
    );
    assert_eq!(
        defs(&an, file),
        named(&[
            (Region, "CC RAM"),
            (Region, "ALIAS"),
            (Phdr, "text"),
            (Section, ".ov1"),
            (Section, ".ov2"),
            (Symbol, "h"),
            (Symbol, "ph"),
            (VersionNode, "V1"),
        ])
    );
}

#[test]
fn refs_classified() {
    let (an, file, _) = fixture("x = ORIGIN(RAM) + SIZEOF(.data);");
    assert_eq!(
        refs(&an, file),
        named(&[(Region, "RAM"), (Section, ".data")])
    );
}

#[test]
fn refs_of_every_kind() {
    let (an, file, _) = fixture(
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K  ROM : ORIGIN = ORIGIN(RAM) + base, LENGTH = 1K }\n\
         REGION_ALIAS(\"R\", ROM);\n\
         PHDRS { text PT_LOAD; }\n\
         ENTRY(start)\n\
         SECTIONS {\n\
             .text : { *(.text) } > RAM AT> R :text\n\
             a = ADDR(.text) + LOADADDR(.text) + ALIGNOF(.text) + LENGTH(RAM);\n\
             b = DEFINED(c) ? c : ABSOLUTE(d) + MAX(e, 1);\n\
             OVERLAY : { .ov { *(.ov) } :text } > RAM\n\
         }\n\
         VERSION { V1 { global: *; }; V2 { } V1; }\n",
    );
    assert_eq!(
        refs(&an, file),
        named(&[
            (Region, "RAM"),
            (Symbol, "base"),
            (Region, "ROM"),
            (Symbol, "start"),
            (Region, "RAM"),
            (Region, "R"),
            (Phdr, "text"),
            (Section, ".text"),
            (Section, ".text"),
            (Section, ".text"),
            (Region, "RAM"),
            (Symbol, "c"),
            (Symbol, "c"),
            (Symbol, "d"),
            (Symbol, "e"),
            (Phdr, "text"),
            (Region, "RAM"),
            (VersionNode, "V1"),
        ])
    );
}

#[test]
fn ref_ranges() {
    let text = "REGION_ALIAS(\"R\", ROM);\nENTRY(start)\nx = y;\n";
    let (an, file, _) = fixture(text);
    let model = an.model(file);
    let ranges: Vec<_> = model.refs().iter().map(|r| (r.file, r.range)).collect();
    assert_eq!(
        ranges,
        vec![
            (file, range_of(text, "ROM")),
            (file, range_of(text, "start")),
            (file, range_of(text, "y")),
        ]
    );
}

#[test]
fn builtins_and_keywords_are_not_refs() {
    let (an, file, _) = fixture(
        "SECTIONS {\n\
             . = SEGMENT_START(\"text-segment\", base) + SIZEOF_HEADERS;\n\
             . = SEGMENT_START(ldata , .) + sizeof_headers;\n\
             . = DATA_SEGMENT_ALIGN(CONSTANT(MAXPAGESIZE), CONSTANT(COMMONPAGESIZE));\n\
             .note (TYPE = SHT_NOTE) : { *(.note) }\n\
             .ro (READONLY (TYPE = SHT_PROGBITS)) : { *(.ro) }\n\
             x = ALIGN(8) + ALIGN(., 4) + NEXT(0x10);\n\
         }\n",
    );
    // GNU ld 2.42 knows `SIZEOF_HEADERS` in capitals only: `sizeof_headers`
    // is a symbol ("undefined symbol `sizeof_headers' referenced in
    // expression").
    assert_eq!(
        refs(&an, file),
        named(&[(Symbol, "base"), (Symbol, "sizeof_headers")])
    );
    assert_eq!(
        defs(&an, file),
        named(&[(Section, ".note"), (Section, ".ro"), (Symbol, "x")])
    );
}

#[test]
fn regions_and_sections_named_in_section_types_are_refs() {
    // Only symbols are no refs in `(TYPE = ...)`: the argument of `ORIGIN`,
    // `SIZEOF` and the like there still names a region or a section.
    let (an, file, _) = fixture(
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n\
         SECTIONS {\n\
             .data (TYPE = ORIGIN(RAM) ? 1 : 1) : { *(.data) } >RAM\n\
             .bss (TYPE = SIZEOF(.data) + SHT_NOBITS) : { *(.bss) }\n\
         }\n",
    );
    assert_eq!(
        refs(&an, file),
        named(&[(Region, "RAM"), (Region, "RAM"), (Section, ".data")])
    );
}

#[test]
fn phdr_none_is_not_a_ref() {
    // `:NONE` places a section in no segment; it names no definition.
    let (an, file, _) = fixture("PHDRS { text PT_LOAD; } SECTIONS { .a : {} :text .b : {} :NONE }");
    assert_eq!(refs(&an, file), named(&[(Phdr, "text")]));
}

#[test]
fn quoted_symbols_are_defs_and_refs() {
    // GNU ld reads a quoted name as a symbol, as a target and in an
    // expression; the message of `ASSERT` is no name.
    let (an, file, _) = fixture(
        "\"with a space\" = 1;\n\
         PROVIDE(\"p\" = \"with a space\" + 1);\n\
         SECTIONS { .t : { \"b\" += DEFINED(\"p\") ? \"p\" : 0; } }\n\
         ASSERT(\"b\", \"message\");\n",
    );
    assert_eq!(
        defs(&an, file),
        named(&[
            (Symbol, "with a space"),
            (Symbol, "p"),
            (Section, ".t"),
            (Symbol, "b"),
        ])
    );
    assert_eq!(
        refs(&an, file),
        named(&[
            (Symbol, "with a space"),
            (Symbol, "p"),
            (Symbol, "p"),
            (Symbol, "b"),
        ])
    );
}

#[test]
fn glued_names_are_one_name() {
    // GNU ld 2.42 reads these as one name each: nm lists the symbols
    // `y/2` and `a-b`, and `ORIGIN(RAM-2)` is the origin of `RAM-2`.
    let (an, file, _) = fixture(
        "MEMORY { RAM-2 : ORIGIN = 0x1000, LENGTH = 0x100 }\n\
         PHDRS { text-1 PT_LOAD; }\n\
         SECTIONS { .x+y : { *(.text) } >RAM-2 :text-1 }\n\
         y/2 = 4;\na-b = ORIGIN(RAM-2) + SIZEOF(.x+y);\n",
    );
    assert_eq!(
        defs(&an, file),
        named(&[
            (Region, "RAM-2"),
            (Phdr, "text-1"),
            (Section, ".x+y"),
            (Symbol, "y/2"),
            (Symbol, "a-b"),
        ])
    );
    assert_eq!(
        refs(&an, file),
        named(&[
            (Region, "RAM-2"),
            (Phdr, "text-1"),
            (Region, "RAM-2"),
            (Section, ".x+y"),
        ])
    );
}

#[test]
fn glued_names_in_expressions_are_one_ref() {
    // In expressions GNU ld 2.42 reads `y/2`, `a~b` and `./2` as one symbol
    // each, but `c-1` as a subtraction.
    let (an, file, _) = fixture("y = 8;\nx = y/2 + a~b * ./2 - c-1;\n");
    assert_eq!(defs(&an, file), named(&[(Symbol, "y"), (Symbol, "x")]));
    assert_eq!(
        refs(&an, file),
        named(&[
            (Symbol, "y/2"),
            (Symbol, "a~b"),
            (Symbol, "./2"),
            (Symbol, "c")
        ])
    );
}

#[test]
fn compound_assignment_target_is_a_def_not_a_ref() {
    let (an, file, _) = fixture("x = 1; x += y;");
    assert_eq!(defs(&an, file), named(&[(Symbol, "x"), (Symbol, "x")]));
    assert_eq!(refs(&an, file), named(&[(Symbol, "y")]));
}

/// `defs_named` gives what filtering `defs` gives, in the same order, for
/// names defined several times, as several kinds and in several files.
#[test]
fn defs_named_is_a_filter_of_defs() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE b.ld\nb = 1;\nMEMORY { b : o = 0, l = 1 a : o = 1, l = 1 }\n\
         SECTIONS { b : { a = 1; } b : { } }\na = b;\n\
         //- /b.ld\na = 2;\nb = 3;\nPROVIDE(a = 4);\n",
    );
    let model = an.model(main);
    let mut names: Vec<(DefKind, &str)> = model
        .defs()
        .iter()
        .map(|d| (d.kind, d.name.as_str()))
        .collect();
    names.extend([(Symbol, "missing"), (Phdr, "a")]);
    for (kind, name) in names {
        let filtered: Vec<_> = model
            .defs()
            .iter()
            .filter(|d| d.kind == kind && d.name == name)
            .collect();
        let named: Vec<_> = model.defs_named(kind, name).collect();
        assert_eq!(named, filtered, "{kind:?} {name}");
    }
    assert_eq!(model.defs_named(Symbol, "a").count(), 4);
}

#[test]
fn def_at_and_ref_at() {
    let (an, file, offset) =
        fixture("MEMORY { R$0AM : ORIGIN = 0, LENGTH = 1K } SECTIONS { .d : {} > RAM }");
    let model = an.model(file);
    assert_eq!(model.def_at(file, offset).unwrap().name, "RAM");
    assert!(model.ref_at(file, offset).is_none());

    let (an, file, offset) =
        fixture("MEMORY { RAM : ORIGIN = 0, LENGTH = 1K } SECTIONS { .d : {} > RAM$0 }");
    let model = an.model(file);
    let r = model.ref_at(file, offset).unwrap();
    assert_eq!((r.kind, r.name.as_str()), (Region, "RAM"));
    assert!(model.def_at(file, offset).is_none());

    let (an, file, offset) = fixture("x = 1;$0  ");
    assert!(an.model(file).def_at(file, offset).is_none());
    assert!(an.model(file).ref_at(file, offset).is_none());
}

#[test]
fn cursor_at_either_edge_of_a_name() {
    for text in ["SECTIONS { .t : {} >$0RAM }", "SECTIONS { .t : {} >RAM$0 }"] {
        let (an, file, offset) = fixture(text);
        let r = an.model(file).ref_at(file, offset).cloned().unwrap();
        assert_eq!((r.kind, r.name.as_str()), (Region, "RAM"));
    }
}

#[test]
fn def_at_is_per_file() {
    let (an, b, offset) =
        multi_fixture_with_cursor("//- /a.ld\nINCLUDE b.ld\n//- /b.ld\nx$0 = 1;\n");
    assert_eq!(an.file_path(b), Path::new("/fixture/b.ld"));
    assert_eq!(offset, TextSize::from(1));
    let a = an.file_for_path(Path::new("/fixture/a.ld")).unwrap();
    let model = an.model(a);
    assert_eq!(model.def_at(b, offset).unwrap().name, "x");
    assert!(model.def_at(a, offset).is_none());
}

#[test]
fn include_resolved_relative() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nINCLUDE b.ld\n\
         //- /b.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n",
    );
    let model = an.model(a);
    let ram = model.defs_named(Region, "RAM").next().unwrap();
    assert_eq!(an.file_path(ram.file), Path::new("/fixture/b.ld"));
    assert!(an.unresolved_includes(a).is_empty());
}

#[test]
fn include_relative_to_the_including_file() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nINCLUDE sub/b.ld\n\
         //- /sub/b.ld\nINCLUDE \"c.ld\"\n\
         //- /sub/c.ld\ny = 1;\n\
         //- /c.ld\nwrong = 1;\n",
    );
    assert_eq!(defs(&an, a), named(&[(Symbol, "y")]));
}

#[test]
fn include_cycle_terminates() {
    let (an, a) = multi_fixture("//- /a.ld\nINCLUDE b.ld\nx = 1;\n//- /b.ld\nINCLUDE a.ld\n");
    assert_eq!(an.model(a).defs_named(DefKind::Symbol, "x").count(), 1);
    let b = an.file_for_path(Path::new("/fixture/b.ld")).unwrap();
    assert_eq!(an.model(b).defs_named(DefKind::Symbol, "x").count(), 1);
}

#[test]
fn include_self_terminates() {
    let (an, a) = multi_fixture("//- /a.ld\nINCLUDE a.ld\nx = 1;\n");
    assert_eq!(an.include_closure(a), vec![a]);
    assert_eq!(defs(&an, a), named(&[(Symbol, "x")]));
}

#[test]
fn include_closure_is_bidirectional() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nINCLUDE b.ld\nx = 1;\n\
         //- /b.ld\nINCLUDE c.ld\n\
         //- /c.ld\ny = 2;\n\
         //- /d.ld\nz = 3;\n",
    );
    let id = |p: &str| an.file_for_path(Path::new(p)).unwrap();
    let (b, c, d) = (
        id("/fixture/b.ld"),
        id("/fixture/c.ld"),
        id("/fixture/d.ld"),
    );

    let closure = an.include_closure(c);
    assert_eq!(closure[0], c);
    let mut sorted = closure.clone();
    sorted.sort_by_key(|f| an.file_path(*f).to_path_buf());
    assert_eq!(sorted, vec![a, b, c]);
    assert_eq!(an.include_closure(d), vec![d]);

    // Every file of the closure sees the definitions of all of them.
    assert_eq!(defs(&an, c), named(&[(Symbol, "x"), (Symbol, "y")]));
    assert_eq!(defs(&an, d), named(&[(Symbol, "z")]));
}

#[test]
fn roots_sharing_an_include_stay_apart() {
    let (an, app) = multi_fixture(
        "//- /app.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\nINCLUDE common.ld\n\
         //- /boot.ld\nMEMORY { FLASH : ORIGIN = 0x8000, LENGTH = 1K }\nINCLUDE common.ld\n\
         //- /common.ld\nSECTIONS { .text : {} > FLASH }\n",
    );
    let id = |p: &str| an.file_for_path(Path::new(p)).unwrap();
    let (boot, common) = (id("/fixture/boot.ld"), id("/fixture/common.ld"));

    // The shared file sees both scripts that include it ...
    assert_eq!(an.include_closure(common), vec![common, app, boot]);
    assert_eq!(an.model(common).defs_named(Region, "FLASH").count(), 2);
    // ... but each script sees only itself and what it includes, also
    // after the shared file's model was built.
    assert_eq!(an.include_closure(app), vec![app, common]);
    assert_eq!(an.include_closure(boot), vec![boot, common]);
    let model = an.model(app);
    let flash: Vec<_> = model.defs_named(Region, "FLASH").collect();
    assert_eq!(flash.len(), 1);
    assert_eq!(flash[0].file, app);
}

#[test]
fn siblings_under_one_parent_see_each_other() {
    let (an, link) = multi_fixture(
        "//- /link.x\nINCLUDE memory.x\nINCLUDE sections.ld\n\
         //- /memory.x\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1K }\nINCLUDE regions.x\n\
         //- /regions.x\n_flash_size = 1K;\n\
         //- /sections.ld\nSECTIONS { .text : {} > FLASH }\n",
    );
    let id = |p: &str| an.file_for_path(Path::new(p)).unwrap();
    let (memory, regions, sections) = (
        id("/fixture/memory.x"),
        id("/fixture/regions.x"),
        id("/fixture/sections.ld"),
    );
    assert_eq!(
        an.include_closure(sections),
        vec![sections, link, memory, regions]
    );
    assert_eq!(
        defs(&an, sections),
        named(&[
            (Region, "FLASH"),
            (Symbol, "_flash_size"),
            (Section, ".text")
        ])
    );
}

#[test]
fn include_uses_search_dir_of_the_file() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nSEARCH_DIR(lib)\nINCLUDE mem.ld\n\
         //- /lib/mem.ld\nMEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n",
    );
    assert_eq!(defs(&an, a), named(&[(Region, "RAM")]));
}

#[test]
fn include_uses_search_dir_of_the_root() {
    // `c.ld` is neither next to `sub/b.ld` nor in a SEARCH_DIR of it, but
    // in one of the root `main.ld`.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSEARCH_DIR(\"inc\")\nINCLUDE sub/b.ld\n\
         //- /sub/b.ld\nINCLUDE c.ld\n\
         //- /inc/c.ld\nfound = 1;\n",
    );
    assert_eq!(defs(&an, main), named(&[(Symbol, "found")]));
    let b = an.file_for_path(Path::new("/fixture/sub/b.ld")).unwrap();
    assert!(an.unresolved_includes(b).is_empty());
}

#[test]
fn include_prefers_the_directory_of_the_including_file() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nSEARCH_DIR(other)\nINCLUDE x.ld\n\
         //- /other/x.ld\nthere = 1;\n\
         //- /x.ld\nhere = 1;\n",
    );
    assert_eq!(defs(&an, a), named(&[(Symbol, "here")]));
}

#[test]
fn unresolved_includes_are_listed() {
    let text = "INCLUDE missing.ld\nINCLUDE \"b.ld\"\nINCLUDE \"gone.ld\"\n";
    let (an, a) = multi_fixture(&format!("//- /a.ld\n{text}//- /b.ld\n"));
    assert_eq!(
        an.unresolved_includes(a),
        vec![
            (range_of(text, "missing.ld"), "missing.ld".to_string()),
            (range_of(text, "\"gone.ld\""), "gone.ld".to_string()),
        ]
    );
}

#[test]
fn same_path_same_id() {
    let mut an = Analysis::default();
    let a = an.set_file(PathBuf::from("/w/a.ld"), "x = 1;".into());
    let again = an.set_file(PathBuf::from("/w/sub/../a.ld"), "y = 1;".into());
    let b = an.set_file(PathBuf::from("/w/b.ld"), String::new());
    assert_eq!(a, again);
    assert_ne!(a, b);
    assert_eq!(an.file_for_path(Path::new("/w/./a.ld")), Some(a));
    assert_eq!(an.file_for_path(Path::new("/w/c.ld")), None);
    assert_eq!(an.file_path(a), Path::new("/w/a.ld"));
    assert_eq!(an.file_text(a), "y = 1;");
    assert_eq!(an.parse(a).syntax_node().to_string(), "y = 1;");
}

#[test]
fn set_file_invalidates_models() {
    let (mut an, a) = multi_fixture("//- /a.ld\nINCLUDE b.ld\nx = 1;\n//- /b.ld\ny = 1;\n");
    assert_eq!(defs(&an, a), named(&[(Symbol, "x"), (Symbol, "y")]));
    let b = an.set_file(PathBuf::from("/fixture/b.ld"), "z = 1;".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "x"), (Symbol, "z")]));
    assert_eq!(defs(&an, b), named(&[(Symbol, "x"), (Symbol, "z")]));
    an.set_file(PathBuf::from("/fixture/a.ld"), "w = 1;".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "w")]));
    assert_eq!(defs(&an, b), named(&[(Symbol, "z")]));
}

/// An edit leaves the models of files that cannot depend on it as they are.
#[test]
fn cache_invalidation_scoped() {
    let (mut an, a) =
        multi_fixture("//- /a.ld\nINCLUDE b.ld\na = 1;\n//- /b.ld\nb = 1;\n//- /c.ld\nc = 1;\n");
    let b = file(&an, "/fixture/b.ld");
    let c = file(&an, "/fixture/c.ld");
    let (model_a, model_c) = (an.model(a), an.model(c));
    an.set_file(PathBuf::from("/fixture/b.ld"), "b2 = 1;".into());
    assert!(
        Arc::ptr_eq(&model_c, &an.model(c)),
        "unrelated model rebuilt"
    );
    assert!(!Arc::ptr_eq(&model_a, &an.model(a)), "includer model kept");
    assert_eq!(defs(&an, a), named(&[(Symbol, "a"), (Symbol, "b2")]));

    let model_a = an.model(a);
    an.set_file(PathBuf::from("/fixture/c.ld"), "c2 = 1;".into());
    an.remove_file(c);
    assert!(
        Arc::ptr_eq(&model_a, &an.model(a)),
        "unrelated model rebuilt"
    );
    assert!(Arc::ptr_eq(&an.model(a), &an.model(a)), "model not cached");
    assert_eq!(defs(&an, b), named(&[(Symbol, "a"), (Symbol, "b2")]));
}

/// The files whose results a change can change are those connected to
/// the changed file through `INCLUDE`s.
#[test]
fn changed_files_are_the_connected_ones() {
    let (mut an, a) =
        multi_fixture("//- /a.ld\nINCLUDE b.ld\na = 1;\n//- /b.ld\nb = 1;\n//- /c.ld\nc = 1;\n");
    let b = file(&an, "/fixture/b.ld");
    let c = file(&an, "/fixture/c.ld");
    an.take_changed();
    an.set_file(PathBuf::from("/fixture/b.ld"), "b2 = 1;".into());
    assert_eq!(an.take_changed(), [a, b].into());
    assert_eq!(an.take_changed(), [].into());
    an.set_file(PathBuf::from("/fixture/c.ld"), "c2 = 1;".into());
    an.remove_file(c);
    assert_eq!(an.take_changed(), [c].into());
    // `a` no longer includes `b`: both were connected before the change.
    an.set_file(PathBuf::from("/fixture/a.ld"), "a = 1;".into());
    assert_eq!(an.take_changed(), [a, b].into());
}

/// Files with the same include closure have the same model, built once;
/// scripts that include the same file have closures of their own.
#[test]
fn files_with_one_closure_share_its_model() {
    let (mut an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE a.ld\nINCLUDE b.ld\n//- /a.ld\na = 1;\n//- /b.ld\nb = 1;\n\
         //- /other.ld\nINCLUDE b.ld\n",
    );
    let a = file(&an, "/fixture/a.ld");
    let other = file(&an, "/fixture/other.ld");
    assert!(Arc::ptr_eq(&an.model(main), &an.model(a)));
    assert!(!Arc::ptr_eq(&an.model(main), &an.model(other)));

    let before = an.model(a);
    an.set_file(PathBuf::from("/fixture/b.ld"), "b2 = 1;".into());
    assert!(!Arc::ptr_eq(&before, &an.model(a)));
    assert!(Arc::ptr_eq(&an.model(main), &an.model(a)));
    assert_eq!(defs(&an, a), named(&[(Symbol, "a"), (Symbol, "b2")]));
    assert_eq!(defs(&an, other), named(&[(Symbol, "b2")]));
}

/// An `INCLUDE` that names another file once one nearer is given drops the
/// file it named before from the closure of the includer, though neither
/// of them changed.
#[test]
fn include_retargeted_by_a_new_file() {
    let (mut an, q) = multi_fixture(
        "//- /q.ld\nSEARCH_DIR(lib)\nINCLUDE x.ld\nq = 1;\n//- /lib/x.ld\nfar = 1;\n",
    );
    let far = file(&an, "/fixture/lib/x.ld");
    assert_eq!(defs(&an, far), named(&[(Symbol, "q"), (Symbol, "far")]));
    let near = an.set_file(PathBuf::from("/fixture/x.ld"), "near = 1;".into());
    assert_eq!(defs(&an, far), named(&[(Symbol, "far")]));
    assert_eq!(defs(&an, q), named(&[(Symbol, "q"), (Symbol, "near")]));
    an.remove_file(near);
    assert_eq!(defs(&an, far), named(&[(Symbol, "q"), (Symbol, "far")]));
}

/// Random edits of random include graphs, in and out of blocks and with
/// search directories: each model the analysis gives after an edit,
/// whether it kept it from before the edit or not, is the one built anew
/// from the include closure.
#[test]
fn cached_models_match_fresh_ones_after_random_edits() {
    let words = [
        "INCLUDE a.ld",
        "INCLUDE b.ld",
        "INCLUDE c.ld",
        "INCLUDE d.ld",
        "SEARCH_DIR(sub)",
        "MEMORY {",
        "SECTIONS {",
        ".t : {",
        "}",
        "R : o = 0, l = 1",
        "*(.t)",
        "x = 1;",
        "y = x;",
    ];
    let paths = [
        "/fixture/a.ld",
        "/fixture/b.ld",
        "/fixture/c.ld",
        "/fixture/sub/b.ld",
        "/fixture/sub/d.ld",
        "/fixture/other/a.ld",
    ];
    // A fixed xorshift sequence keeps the test deterministic.
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % bound as u64) as usize
    };
    for _ in 0..200 {
        let mut an = Analysis::default();
        for _ in 0..12 {
            let path = PathBuf::from(paths[next(paths.len())]);
            match (next(6), an.file_for_path(&path)) {
                (0, Some(file)) => an.remove_file(file),
                _ => {
                    let text: Vec<&str> = (0..next(7)).map(|_| words[next(words.len())]).collect();
                    an.set_file(path, text.join("\n"));
                }
            }
            for file in an.files() {
                let mut closure = an.include_closure(file);
                closure.sort_by_key(|f| f.0);
                let fresh = Model::build(closure.iter().map(|&f| (f, an.parse(f))));
                let model = an.model(file);
                assert_eq!(
                    model.defs(),
                    fresh.defs(),
                    "{}",
                    an.file_path(file).display()
                );
                assert_eq!(
                    model.refs(),
                    fresh.refs(),
                    "{}",
                    an.file_path(file).display()
                );
            }
        }
    }
}

#[test]
fn remove_file() {
    let (mut an, a) = multi_fixture("//- /a.ld\nINCLUDE b.ld\nx = 1;\n//- /b.ld\ny = 1;\n");
    let b = an.file_for_path(Path::new("/fixture/b.ld")).unwrap();
    an.remove_file(b);
    assert_eq!(an.file_for_path(Path::new("/fixture/b.ld")), None);
    assert_eq!(an.file_text(b), "");
    assert_eq!(defs(&an, a), named(&[(Symbol, "x")]));
    assert_eq!(an.unresolved_includes(a).len(), 1);
    assert_eq!(an.include_closure(a), vec![a]);

    let again = an.set_file(PathBuf::from("/fixture/b.ld"), "y = 2;".into());
    assert_eq!(again, b);
    assert_eq!(defs(&an, a), named(&[(Symbol, "x"), (Symbol, "y")]));
}

#[test]
fn include_read_from_disk() {
    let dir = TempDir::new("include_read_from_disk");
    let memory = dir.write(
        "memory.x",
        "MEMORY { FLASH : ORIGIN = 0, LENGTH = 64K }\nINCLUDE extra.x\n",
    );
    dir.write("extra.x", "_extra = 1;\n");
    let mut an = Analysis::default();
    let link = an.set_file(
        dir.0.join("link.x"),
        "INCLUDE memory.x\nINCLUDE device.x\nSECTIONS { .text : {} > FLASH }\n".into(),
    );
    let mem = an.file_for_path(&memory).expect("memory.x read from disk");
    assert_eq!(an.file_text(mem), fs::read_to_string(&memory).unwrap());
    assert_eq!(
        defs(&an, link),
        // In FileId order: link.x, then the files read for it.
        named(&[(Section, ".text"), (Region, "FLASH"), (Symbol, "_extra")])
    );
    let unresolved: Vec<_> = an
        .unresolved_includes(link)
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    assert_eq!(unresolved, vec!["device.x".to_string()]);
}

#[test]
fn include_from_disk_via_relative_search_dir() {
    let dir = TempDir::new("include_from_disk_via_relative_search_dir");
    dir.write(
        "ld/regions.ld",
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1K }\n",
    );
    let mut an = Analysis::default();
    let main = an.set_file(
        dir.0.join("main.ld"),
        "SEARCH_DIR(ld)\nINCLUDE regions.ld\n".into(),
    );
    assert_eq!(defs(&an, main), named(&[(Region, "RAM")]));
}

#[test]
fn file_in_memory_wins_over_disk_until_removed() {
    let dir = TempDir::new("file_in_memory_wins_over_disk_until_removed");
    let b_path = dir.write("b.ld", "on_disk = 1;\n");
    let mut an = Analysis::default();
    let a = an.set_file(dir.0.join("a.ld"), "INCLUDE b.ld\n".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "on_disk")]));

    let b = an.set_file(b_path.clone(), "in_memory = 1;\n".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "in_memory")]));

    an.remove_file(b);
    assert_eq!(an.file_for_path(&b_path), Some(b));
    assert_eq!(defs(&an, a), named(&[(Symbol, "on_disk")]));
}

#[test]
fn files_read_from_disk_are_dropped_when_no_longer_included() {
    let dir = TempDir::new("files_read_from_disk_are_dropped");
    let b_path = dir.write("b.ld", "x = 1;\n");
    let mut an = Analysis::default();
    let a = an.set_file(dir.0.join("a.ld"), "INCLUDE b.ld\n".into());
    assert!(an.file_for_path(&b_path).is_some());
    an.set_file(dir.0.join("a.ld"), String::new());
    assert_eq!(an.file_for_path(&b_path), None);
    assert_eq!(an.include_closure(a), vec![a]);
}

/// Editing an unrelated file does not re-stat disk for another file's
/// unresolved `INCLUDE`s; [`Analysis::reload_disk_files`] retries them.
#[test]
fn file_that_appears_on_disk_is_found_by_reload_disk_files() {
    let dir = TempDir::new("file_that_appears_on_disk");
    let mut an = Analysis::default();
    let a = an.set_file(dir.0.join("a.ld"), "INCLUDE b.ld\na = 1;\n".into());
    an.set_file(dir.0.join("c.ld"), "c = 1;\n".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "a")]));
    let b_path = dir.write("b.ld", "b = 1;\n");
    // Unrelated edit in `c.ld` must not re-stat `b.ld`.
    an.set_file(dir.0.join("c.ld"), "c = 2;\n".into());
    assert_eq!(defs(&an, a), named(&[(Symbol, "a")]));
    // Explicit disk reload finds the newly created file.
    an.reload_disk_files(&[b_path]);
    assert_eq!(defs(&an, a), named(&[(Symbol, "a"), (Symbol, "b")]));
}

#[test]
fn fixture_without_cursor_starts_at_zero() {
    let (an, file, offset) = fixture("x = 1;");
    assert_eq!(offset, TextSize::from(0));
    assert_eq!(an.file_path(file), Path::new("/fixture/main.ld"));
    assert_eq!(an.file_text(file), "x = 1;");
}

#[test]
fn analysis_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Analysis>();
}

const REGIONS: &str =
    "FLASH (rx) : ORIGIN = 0, LENGTH = 1M\nRAM (rw) : ORIGIN = 0x20000000, LENGTH = 128K\n";

fn file(an: &Analysis, path: &str) -> FileId {
    an.file_for_path(Path::new(path)).unwrap()
}

/// Asserts that `file` is parsed in `kind`, without errors.
fn assert_parsed_in(an: &Analysis, file: FileId, kind: FragmentKind) {
    assert_eq!(an.fragment_kind(file), kind);
    let parse = an.parse(file);
    assert!(
        parse.errors().is_empty(),
        "{:?}\n{:#?}",
        parse.errors(),
        parse.syntax_node()
    );
}

#[test]
fn memory_fragment_defines_regions() {
    let (an, main) = multi_fixture(&format!(
        "//- /main.ld\nMEMORY {{ INCLUDE regions.ld }}\nSECTIONS {{ .text : {{}} > FLASH }}\n\
         //- /regions.ld\n{REGIONS}"
    ));
    let regions = file(&an, "/fixture/regions.ld");
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
    assert_eq!(an.fragment_kind(main), FragmentKind::Script);
    assert_eq!(
        defs(&an, main),
        named(&[(Section, ".text"), (Region, "FLASH"), (Region, "RAM")])
    );
    let flash = an.model(main).defs_named(Region, "FLASH").next().cloned();
    assert_eq!(flash.map(|d| d.file), Some(regions));
    assert_eq!(
        crate::region_bounds(&an, main, "RAM"),
        Some((0x2000_0000, 128 * 1024))
    );
}

#[test]
fn sections_fragment_defines_sections() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { FLASH : ORIGIN = 0, LENGTH = 1M }\nSECTIONS { INCLUDE sections.ld }\n\
         //- /sections.ld\n.text : { *(.text*) } > FLASH\n_etext = .;\nPROVIDE(_end = .);\n",
    );
    assert_parsed_in(
        &an,
        file(&an, "/fixture/sections.ld"),
        FragmentKind::SectionsBody,
    );
    assert_eq!(
        defs(&an, main),
        named(&[
            (Region, "FLASH"),
            (Section, ".text"),
            (Symbol, "_etext"),
            (Symbol, "_end")
        ])
    );
    assert_eq!(refs(&an, main), named(&[(Region, "FLASH")]));
}

#[test]
fn output_section_fragment_defines_symbols() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS { .text : { INCLUDE text.ld } }\n\
         //- /text.ld\n*(.text .text.*)\nKEEP(*(.init))\n. = ALIGN(4);\n_etext = .;\n",
    );
    assert_parsed_in(
        &an,
        file(&an, "/fixture/text.ld"),
        FragmentKind::OutputSectionBody,
    );
    assert_eq!(
        defs(&an, main),
        named(&[(Section, ".text"), (Symbol, "_etext")])
    );
}

#[test]
fn file_without_includer_is_a_script() {
    for text in ["", "x = 1;\n", "MEMORY { R : o = 0, l = 1 }\n"] {
        let (an, file, _) = fixture(text);
        assert_parsed_in(&an, file, FragmentKind::Script);
    }
    // A broken script stays one when no fragment kind parses it either.
    for text in [
        "SECTIONS { .text : { *(.text) }\n",
        "ENTRY(main\nMEMORY { R : o = 0, l = 1 }\n",
        "SECTOINS { .text : { *(.text) } }\n",
        "x = 1\n",
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(an.fragment_kind(file), FragmentKind::Script, "{text:?}");
        assert!(!an.parse(file).errors().is_empty(), "{text:?}");
    }
}

/// A file opened on its own that only parses as the inside of a block is
/// most likely included in one, so it is parsed as that block's inside.
#[test]
fn standalone_fragment_is_parsed_as_one() {
    let (an, regions, _) = fixture(REGIONS);
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
    assert_eq!(
        defs(&an, regions),
        named(&[(Region, "FLASH"), (Region, "RAM")])
    );

    let (an, sections, _) = fixture(".text : { *(.text*) } > FLASH\n_etext = .;\n");
    assert_parsed_in(&an, sections, FragmentKind::SectionsBody);
    assert_eq!(
        defs(&an, sections),
        named(&[(Section, ".text"), (Symbol, "_etext")])
    );

    let (an, body, _) = fixture("*(.text .text.*)\nKEEP(*(.init))\n");
    assert_parsed_in(&an, body, FragmentKind::OutputSectionBody);
}

/// A half-typed command or word parses without errors as an output
/// section body (a lone file name), but nothing in it is characteristic of
/// a block, and a file starting with a top-level keyword is a script.
#[test]
fn half_typed_command_alone_is_a_script() {
    for text in [
        "SECTIONS ",
        "ENTRY ",
        "SE",
        "SECTIONS",
        "MEMORY\n",
        "foo.o bar.o\n",
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(an.fragment_kind(file), FragmentKind::Script, "{text:?}");
    }
}

#[test]
fn file_starting_with_a_top_level_keyword_is_a_script() {
    // As a section body, the keyword reads as a file name and the input
    // section parses fine.
    for text in ["/* lead */ ENTRY\n*(.text)\n", "SECTIONS\n*(.text)\n"] {
        let (an, file, _) = fixture(text);
        assert_eq!(an.fragment_kind(file), FragmentKind::Script, "{text:?}");
    }
}

/// Statements allowed both at the top level and inside blocks do not mark
/// a script.
#[test]
fn fragment_may_start_with_a_statement() {
    for (text, kind) in [
        (
            "PROVIDE(__start = .);\n.text : { *(.text) }\n",
            FragmentKind::SectionsBody,
        ),
        (
            "INCLUDE base.ld\nFLASH (rx) : ORIGIN = 0, LENGTH = 1K\n",
            FragmentKind::MemoryBody,
        ),
        (
            "PROVIDE_HIDDEN(__a = .);\nHIDDEN(__b = .);\n*(.text)\n",
            FragmentKind::OutputSectionBody,
        ),
        (
            "ASSERT(1, \"m\")\n.text : { *(.text) }\n",
            FragmentKind::SectionsBody,
        ),
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(an.fragment_kind(file), kind, "{text:?}");
    }
}

#[test]
fn standalone_input_section_lines_are_a_body() {
    for text in [
        "*(.text)\n*(.rodata)\n",
        "KEEP(*(.init))\n",
        "LONG(0)\n",
        "FILL(0xff)\n",
        "SORT(*)(.ctors)\n",
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(
            an.fragment_kind(file),
            FragmentKind::OutputSectionBody,
            "{text:?}"
        );
    }
}

#[test]
fn standalone_fragment_includes_in_its_kind() {
    let (an, frag) =
        multi_fixture("//- /sections.ld\n.text : { INCLUDE text.ld }\n//- /text.ld\n*(.text*)\n");
    assert_parsed_in(&an, frag, FragmentKind::SectionsBody);
    assert_parsed_in(
        &an,
        file(&an, "/fixture/text.ld"),
        FragmentKind::OutputSectionBody,
    );
}

#[test]
fn standalone_fragment_becomes_a_script_when_edited() {
    let (mut an, file, _) = fixture(REGIONS);
    assert_parsed_in(&an, file, FragmentKind::MemoryBody);
    an.set_file(PathBuf::from("/fixture/main.ld"), "x = 1;\n".into());
    assert_parsed_in(&an, file, FragmentKind::Script);
    an.set_file(PathBuf::from("/fixture/main.ld"), REGIONS.into());
    assert_parsed_in(&an, file, FragmentKind::MemoryBody);
}

#[test]
fn fragment_follows_its_includer() {
    let (mut an, main) = multi_fixture(&format!(
        "//- /main.ld\nMEMORY {{ INCLUDE regions.ld }}\n//- /regions.ld\n{REGIONS}"
    ));
    let regions = file(&an, "/fixture/regions.ld");
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);

    // At the top level, the regions are not in a `MEMORY` block.
    an.set_file(
        PathBuf::from("/fixture/main.ld"),
        "INCLUDE regions.ld\n".into(),
    );
    assert_eq!(an.fragment_kind(regions), FragmentKind::Script);
    assert!(!an.parse(regions).errors().is_empty());
    assert_eq!(defs(&an, main), named(&[]));

    an.set_file(
        PathBuf::from("/fixture/main.ld"),
        "MEMORY { INCLUDE regions.ld }".into(),
    );
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
    assert_eq!(
        defs(&an, main),
        named(&[(Region, "FLASH"), (Region, "RAM")])
    );

    // Without its includer, the file is on its own, and only parses as
    // the inside of a `MEMORY` block.
    an.remove_file(main);
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
}

#[test]
fn fragment_edited_keeps_its_context() {
    let (mut an, main) = multi_fixture(&format!(
        "//- /main.ld\nMEMORY {{ INCLUDE regions.ld }}\n//- /regions.ld\n{REGIONS}"
    ));
    let regions = an.set_file(
        PathBuf::from("/fixture/regions.ld"),
        "ROM : ORIGIN = 0, LENGTH = 1K\n".into(),
    );
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
    assert_eq!(defs(&an, main), named(&[(Region, "ROM")]));
}

#[test]
fn nested_include_inherits_the_context() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY { INCLUDE a.ld }\n\
         //- /a.ld\nFLASH : ORIGIN = 0, LENGTH = 1M\nINCLUDE b.ld\n\
         //- /b.ld\nRAM : ORIGIN = 0x20000000, LENGTH = 128K\n",
    );
    assert_parsed_in(&an, file(&an, "/fixture/a.ld"), FragmentKind::MemoryBody);
    assert_parsed_in(&an, file(&an, "/fixture/b.ld"), FragmentKind::MemoryBody);
    assert_eq!(
        defs(&an, main),
        named(&[(Region, "FLASH"), (Region, "RAM")])
    );
}

#[test]
fn include_context_comes_from_the_fragment_parse() {
    // Only parsed as the inside of `SECTIONS` is `{ INCLUDE text.ld }` a
    // section body.
    let (an, main) = multi_fixture(
        "//- /main.ld\nSECTIONS { INCLUDE sections.ld }\n\
         //- /sections.ld\n.text : { INCLUDE text.ld }\n\
         //- /text.ld\n*(.text*)\n_etext = .;\n",
    );
    assert_parsed_in(
        &an,
        file(&an, "/fixture/sections.ld"),
        FragmentKind::SectionsBody,
    );
    assert_parsed_in(
        &an,
        file(&an, "/fixture/text.ld"),
        FragmentKind::OutputSectionBody,
    );
    assert_eq!(
        defs(&an, main),
        named(&[(Section, ".text"), (Symbol, "_etext")])
    );
}

#[test]
fn disagreeing_includers_lowest_id_wins() {
    let text = "//- /a.ld\nMEMORY { INCLUDE frag.ld }\n\
                //- /b.ld\nSECTIONS { INCLUDE frag.ld }\n\
                //- /frag.ld\nR : ORIGIN = 0, LENGTH = 1\n";
    let (an, _) = multi_fixture(text);
    assert_parsed_in(&an, file(&an, "/fixture/frag.ld"), FragmentKind::MemoryBody);

    let (an, _) = multi_fixture(
        "//- /a.ld\nSECTIONS { .t : { INCLUDE frag.ld } }\n\
         //- /b.ld\nINCLUDE frag.ld\n\
         //- /frag.ld\n*(.t)\n",
    );
    assert_parsed_in(
        &an,
        file(&an, "/fixture/frag.ld"),
        FragmentKind::OutputSectionBody,
    );

    // Within one file, the first `INCLUDE` decides.
    let (an, _) = multi_fixture(
        "//- /a.ld\nINCLUDE frag.ld\nMEMORY { INCLUDE frag.ld }\n//- /frag.ld\nx = 1;\n",
    );
    assert_parsed_in(&an, file(&an, "/fixture/frag.ld"), FragmentKind::Script);
}

#[test]
fn fragment_include_cycle_terminates() {
    let (an, a) = multi_fixture(
        "//- /a.ld\nMEMORY { INCLUDE b.ld }\n\
         //- /b.ld\nR : ORIGIN = 0, LENGTH = 1\nINCLUDE c.ld\n\
         //- /c.ld\nINCLUDE b.ld\nS : ORIGIN = 1, LENGTH = 1\n",
    );
    assert_parsed_in(&an, file(&an, "/fixture/b.ld"), FragmentKind::MemoryBody);
    assert_parsed_in(&an, file(&an, "/fixture/c.ld"), FragmentKind::MemoryBody);
    assert_eq!(defs(&an, a), named(&[(Region, "R"), (Region, "S")]));
}

#[test]
fn fragment_read_from_disk() {
    let dir = TempDir::new("fragment_read_from_disk");
    let regions_path = dir.write("regions.ld", REGIONS);
    let mut an = Analysis::default();
    let main = an.set_file(
        dir.0.join("main.ld"),
        "MEMORY { INCLUDE regions.ld }\n".into(),
    );
    let regions = an
        .file_for_path(&regions_path)
        .expect("regions.ld read from disk");
    assert_parsed_in(&an, regions, FragmentKind::MemoryBody);
    assert_eq!(
        defs(&an, main),
        named(&[(Region, "FLASH"), (Region, "RAM")])
    );
}

/// Scripts that include each other at random, in and out of blocks. Whatever
/// contexts they settle in, each file is parsed losslessly, and nothing
/// hangs or panics.
#[test]
fn random_include_graphs_settle() {
    let words = [
        "INCLUDE a.ld",
        "INCLUDE b.ld",
        "INCLUDE c.ld",
        "MEMORY {",
        "SECTIONS {",
        ".t : {",
        "OVERLAY : {",
        "}",
        "R : o = 0, l = 1",
        "*(.t)",
        "x = 1;",
        "\n",
    ];
    // A fixed xorshift sequence keeps the test deterministic.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % bound as u64) as usize
    };
    for _ in 0..500 {
        let mut an = Analysis::default();
        let mut files = Vec::new();
        for name in ["a", "b", "c"] {
            let mut text = String::new();
            for _ in 0..next(8) {
                text.push_str(words[next(words.len())]);
                text.push(' ');
            }
            let path = PathBuf::from(format!("/fixture/{name}.ld"));
            files.push((an.set_file(path, text.clone()), text));
        }
        for (file, text) in &files {
            assert_eq!(an.parse(*file).syntax_node().to_string(), *text);
            an.model(*file);
        }
    }
}

#[test]
fn extern_insert_and_nocrossrefs_names_are_refs() {
    let (an, file, _) = fixture(
        "EXTERN(ext1 ext2)\n\
         SECTIONS {\n\
             .a : { *(.a) }\n\
             NOCROSSREFS(.a .b)\n\
             NOCROSSREFS_TO(.a .b)\n\
         }\n\
         INSERT AFTER .a\n",
    );
    assert_eq!(
        refs(&an, file),
        named(&[
            (Symbol, "ext1"),
            (Symbol, "ext2"),
            (Section, ".a"),
            (Section, ".b"),
            (Section, ".a"),
            (Section, ".b"),
            (Section, ".a"),
        ])
    );
}

#[test]
fn quoted_builtin_arguments_are_refs() {
    let text = "x = ORIGIN(\"CC RAM\") + SIZEOF(\".note.gnu.build-id\");\n";
    let (an, file, _) = fixture(text);
    let model = an.model(file);
    assert_eq!(
        refs(&an, file),
        named(&[(Region, "CC RAM"), (Section, ".note.gnu.build-id")])
    );
    assert_eq!(&text[model.refs()[0].range], "\"CC RAM\"");
    assert_eq!(&text[model.refs()[1].range], "\".note.gnu.build-id\"");
}

#[test]
fn empty_compound_assignment_does_not_mark_previous_def_compound() {
    let (an, file, _) = fixture("MEMORY { RAM : o = 0, l = 1K }\n\"\" += 1;\n");
    let model = an.model(file);
    let ram = model.defs_named(Region, "RAM").next().unwrap();
    assert!(!ram.compound);
}

#[test]
fn transitive_search_dir_along_include_chain() {
    let (an, main) = multi_fixture(
        "//- /main.ld\nINCLUDE mid.ld\n\
         //- /mid.ld\nSEARCH_DIR(inc)\nINCLUDE leaf.ld\n\
         //- /leaf.ld\nINCLUDE target.ld\n\
         //- /inc/target.ld\nfound = 1;\n",
    );
    assert_eq!(defs(&an, main), named(&[(Symbol, "found")]));
}

#[test]
fn reload_disk_files_empty_and_targeted_preserves_open_buffers() {
    let dir = TempDir::new("reload_disk_files");
    let disk_path = dir.write("disk.ld", "from_disk_v1 = 1;\n");
    let open_path = dir.write("open.ld", "on_disk_ignored = 1;\n");
    let mut an = Analysis::default();
    let main = an.set_file(
        dir.0.join("main.ld"),
        "INCLUDE disk.ld\nINCLUDE open.ld\nINCLUDE late.ld\n".into(),
    );
    let open = an.set_file(open_path.clone(), "in_buffer = 1;\n".into());
    let unrelated = an.set_file(dir.0.join("other.ld"), "other = 1;\n".into());
    let other_model = an.model(unrelated);
    an.take_changed();

    // Update disk.ld on disk and reload only disk.ld: open buffer and unrelated
    // open document stay untouched.
    dir.write("disk.ld", "from_disk_v2 = 1;\n");
    an.reload_disk_files(std::slice::from_ref(&disk_path));
    assert_eq!(
        defs(&an, main),
        named(&[(Symbol, "from_disk_v2"), (Symbol, "in_buffer")])
    );
    assert!(Arc::ptr_eq(&other_model, &an.model(unrelated)));

    // Create late.ld and remove disk.ld, then reload all disk files (`&[]`).
    dir.write("late.ld", "late = 1;\n");
    fs::remove_file(&disk_path).unwrap();
    an.reload_disk_files(&[]);
    assert_eq!(
        defs(&an, main),
        named(&[(Symbol, "in_buffer"), (Symbol, "late")])
    );
    assert_eq!(an.file_for_path(&disk_path), None);
    assert_eq!(an.file_text(open), "in_buffer = 1;\n");
}

#[test]
fn relative_virtual_path_does_not_read_from_server_cwd() {
    // Cargo.toml exists in the repo CWD, but a non-absolute virtual document
    // path must never resolve relative INCLUDEs against disk.
    let mut an = Analysis::default();
    let a = an.set_file(PathBuf::from("virtual.ld"), "INCLUDE Cargo.toml\n".into());
    assert_eq!(an.unresolved_includes(a).len(), 1);
    assert_eq!(an.file_for_path(Path::new("Cargo.toml")), None);
}

#[test]
fn standalone_output_section_body_recognizes_additional_commands() {
    for text in [
        "ASCIZ \"hello\"\n",
        "CREATE_OBJECT_SYMBOLS\n",
        "CONSTRUCTORS\n",
        "LINKER_VERSION\n",
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(
            an.fragment_kind(file),
            FragmentKind::OutputSectionBody,
            "{text:?}"
        );
    }
}

#[test]
fn broken_script_with_top_level_block_after_assignment_stays_script() {
    let (an, file, _) = fixture("x = 1;\nSECTIONS { .text : { *(.text) }\n");
    assert_eq!(an.fragment_kind(file), FragmentKind::Script);
    assert!(!an.parse(file).errors().is_empty());
}
