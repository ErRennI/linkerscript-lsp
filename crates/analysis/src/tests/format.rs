//! Formatting.

use std::path::PathBuf;

use expect_test::{expect, Expect};
use syntax::{lex, parse_fragment, FragmentKind, NodeOrToken, SyntaxKind, WalkEvent};

use crate::test_utils::{corpus, fixture, multi_fixture};
use crate::{format, Analysis, FileId};

/// The kind and text of each token of `text` that is not trivia.
fn tokens(text: &str) -> Vec<(SyntaxKind, &str)> {
    let mut offset = 0;
    lex(text)
        .into_iter()
        .filter_map(|token| {
            let start = offset;
            offset += usize::from(token.len);
            (!token.kind.is_trivia()).then(|| (token.kind, &text[start..offset]))
        })
        .collect()
}

/// The tree of `text` parsed as `kind`, without trivia: node kinds and
/// token texts in preorder.
fn shape(text: &str, kind: FragmentKind) -> String {
    let parse = parse_fragment(text, kind);
    assert!(parse.errors().is_empty(), "{:?}", parse.errors());
    let mut out = String::new();
    for event in parse.syntax_node().preorder_with_tokens() {
        match event {
            WalkEvent::Enter(NodeOrToken::Node(node)) => {
                out.push_str(&format!("{:?}(", node.kind()))
            }
            WalkEvent::Leave(NodeOrToken::Node(_)) => out.push(')'),
            WalkEvent::Enter(NodeOrToken::Token(token)) if !token.kind().is_trivia() => {
                out.push_str(&format!("{:?}", token.text()));
            }
            _ => {}
        }
    }
    out
}

/// Formats `file`, checking that the result means the same (same tokens,
/// same tree) and is formatted already.
fn format_checked(an: &mut Analysis, file: FileId) -> String {
    let before = an.file_text(file).to_string();
    let kind = an.fragment_kind(file);
    let after = format(an, file).expect("the file has no syntax errors");
    assert_eq!(tokens(&before), tokens(&after), "tokens changed:\n{after}");
    assert_eq!(
        shape(&before, kind),
        shape(&after, kind),
        "tree changed:\n{after}"
    );
    let path = an.file_path(file).to_path_buf();
    an.set_file(path, after.clone());
    assert_eq!(an.fragment_kind(file), kind);
    assert_eq!(
        format(an, file).as_deref(),
        Some(after.as_str()),
        "formatting is not idempotent"
    );
    after
}

fn check(text: &str, expect: Expect) {
    let (mut an, file, _) = fixture(text);
    expect.assert_eq(&format_checked(&mut an, file));
}

#[test]
fn format_basic() {
    check(
        "MEMORY\n\
         {\n\
         \x20 FLASH(rx):ORIGIN=0x08000000,LENGTH=512K\n\
         \x20   RAM (rwx) : ORIGIN = 0x20000000 , LENGTH = 128K\n\
         }\n\
         ENTRY( Reset_Handler ) ;\n\
         SECTIONS\n\
         {\n\
         \x20 .text :\n\
         \x20 {\n\
         \x20   KEEP (*(.isr_vector)) *(.text .text.*)\n\
         \x20   . = ALIGN( 4 ) ;\n\
         \x20 } >FLASH\n\
         \x20 _etext=.;   \n\
         \n\
         \n\
         \x20 .data : AT ( _etext ) { *(.data) } > RAM AT> FLASH\n\
         \x20 .bss (NOLOAD) : { *(.bss) *(COMMON) } > RAM\n\
         \x20 PROVIDE ( end = . ) ; x = -1 + ( a<<2 ) ? b : c;\n\
         \x20 /DISCARD/ : { }\n\
         }",
        expect![[r#"
            MEMORY {
                FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
                RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K
            }
            ENTRY(Reset_Handler);
            SECTIONS {
                .text : {
                    KEEP(*(.isr_vector))
                    *(.text .text.*)
                    . = ALIGN(4);
                } >FLASH
                _etext = .;

                .data : AT(_etext) {
                    *(.data)
                } >RAM AT>FLASH
                .bss (NOLOAD) : {
                    *(.bss)
                    *(COMMON)
                } >RAM
                PROVIDE(end = .);
                x = -1 + (a << 2) ? b : c;
                /DISCARD/ : {}
            }
        "#]],
    );
}

#[test]
fn format_preserves_comments() {
    check(
        "/* Header comment. */\n\
         \n\
         \n\
         MEMORY { /* after the brace */\n\
         \x20 RAM : ORIGIN = 0, LENGTH = 1K /* trailing */\n\
         \n\
         \x20 /* own line,\n\
         \x20    two lines */\n\
         \x20 ROM : ORIGIN = 0x100, LENGTH = 1K\n\
         \x20     /* before the brace */\n\
         }\n\
         SECTIONS {\n\
         \x20 .text : {\n\
         \x20     /* 0 */ LONG(0)\n\
         \x20   *(.text)/* glued */\n\
         \x20 }\n\
         \x20 x = 1 + /* inline */ 2;\n\
         \x20 y = 1 + /* line end */\n\
         \x20 2;\n\
         }\n\
         /* last */",
        expect![[r#"
            /* Header comment. */

            MEMORY { /* after the brace */
                RAM : ORIGIN = 0, LENGTH = 1K /* trailing */

                /* own line,
                 two lines */
                ROM : ORIGIN = 0x100, LENGTH = 1K
                /* before the brace */
            }
            SECTIONS {
                .text : {
                    /* 0 */ LONG(0)
                    *(.text) /* glued */
                }
                x = 1 + /* inline */ 2;
                y = 1 + /* line end */
                    2;
            }
            /* last */
        "#]],
    );
}

#[test]
fn format_every_block_kind() {
    check(
        "PHDRS { text PT_LOAD FILEHDR PHDRS ; data PT_LOAD FLAGS ( 6 ) ; }\n\
         SECTIONS {\n\
         \x20 OVERLAY 0x1000 : NOCROSSREFS AT ( 0x4000 ) { .ov1 { *(.ov1) } .ov2 { *(.ov2) } :text } >RAM\n\
         \x20 .text 0x100 (READONLY ( TYPE = SHT_PROGBITS )) : SUBALIGN(4) { *(.text) } :text :data = 0x90,\n\
         \x20 .data : { INPUT_SECTION_FLAGS (SHF_WRITE & ! SHF_EXECINSTR) *(.data) SORT(*)(.ctors) }\n\
         }\n\
         VERSION {\n\
         \x20 VERS_1.0 { global: foo; bar*; local: *; };\n\
         \x20 VERS_2.0 {\n\
         \x20   global:\n\
         \x20     extern \"C++\" { ns::*; };\n\
         \x20 } VERS_1.0;\n\
         }\n\
         INPUT(a.o , \"b c.o\" -lm) GROUP(libc.a AS_NEEDED ( libm.so ))\n\
         REGION_ALIAS ( \"TEXT\" , RAM ) ; FORCE_COMMON_ALLOCATION\n\
         INCLUDE  other.ld\n",
        expect![[r#"
            PHDRS {
                text PT_LOAD FILEHDR PHDRS;
                data PT_LOAD FLAGS(6);
            }
            SECTIONS {
                OVERLAY 0x1000 : NOCROSSREFS AT(0x4000) {
                    .ov1 {
                        *(.ov1)
                    }
                    .ov2 {
                        *(.ov2)
                    } :text
                } >RAM
                .text 0x100 (READONLY(TYPE = SHT_PROGBITS)) : SUBALIGN(4) {
                    *(.text)
                } :text :data = 0x90,
                .data : {
                    INPUT_SECTION_FLAGS(SHF_WRITE & !SHF_EXECINSTR) *(.data)
                    SORT(*)(.ctors)
                }
            }
            VERSION {
                VERS_1.0 {
                    global:
                        foo;
                        bar*;
                    local:
                        *;
                };
                VERS_2.0 {
                    global:
                        extern "C++" {
                            ns::*;
                        };
                } VERS_1.0;
            }
            INPUT(a.o, "b c.o" -lm)
            GROUP(libc.a AS_NEEDED(libm.so))
            REGION_ALIAS("TEXT", RAM);
            FORCE_COMMON_ALLOCATION
            INCLUDE other.ld
        "#]],
    );
}

#[test]
fn format_expressions_and_attributes() {
    check(
        "MEMORY { R(rw!x) : org = 0, len = 1K, F ( ! r w ) : o = 1, l = 2 }\n\
         a=b*-c-~d<<1;b+=!(a)&&c||d;c = DEFINED ( a ) ? 1:2; d = ((a)) ;\n\
         SECTIONS { . = ASSERT ( . <= 0x100 , \"too big\" ) ; }\n",
        expect![[r#"
            MEMORY {
                R (rw!x) : org = 0, len = 1K,
                F (!r w) : o = 1, l = 2
            }
            a = b * -c - ~d << 1;
            b += !(a) && c || d;
            c = DEFINED(a) ? 1 : 2;
            d = ((a));
            SECTIONS {
                . = ASSERT(. <= 0x100, "too big");
            }
        "#]],
    );
}

#[test]
fn format_keeps_globs_apart_from_comments() {
    // `/*` written right after a name, `*`, `?` or `]` is part of a file
    // name pattern; after anything else it opens a comment.
    check(
        "SECTIONS {\n\
         \x20 .text : { foo.o/*c*/ *(.text) bar/*.o(.data) dir/*/x.o }\n\
         \x20 x = a/* c */;\n\
         \x20 y = (b)/*d*/;\n\
         }\n",
        expect![[r#"
            SECTIONS {
                .text : {
                    foo.o/*c*/
                    *(.text)
                    bar/*.o(.data)
                    dir/*/x.o
                }
                x = a /* c */;
                y = (b) /*d*/;
            }
        "#]],
    );
}

#[test]
fn format_blank_lines() {
    check(
        "\n\n  ENTRY(a)   \n\n\n\nSECTIONS {\n\n  .text : {}\n\n\n  .data : {}\n\n}\n\n\n",
        expect![[r#"
            ENTRY(a)

            SECTIONS {
                .text : {}

                .data : {}
            }
        "#]],
    );
}

#[test]
fn format_comments_around_braces() {
    check(
        "SECTIONS\n/* before the brace */\n{\n  .a : { /* only a comment */ }\n  .b : {\n    /* alone */\n  }\n  .c : /* between */ { } /* after */ >RAM\n}\n",
        expect![[r#"
            SECTIONS
                /* before the brace */
                {
                .a : { /* only a comment */
                }
                .b : {
                    /* alone */
                }
                .c : /* between */ {} /* after */ >RAM
            }
        "#]],
    );
}

#[test]
fn format_included_fragments() {
    let (mut an, main) = multi_fixture(
        "//- /main.ld\n\
         MEMORY { INCLUDE memory.ld }\n\
         SECTIONS { INCLUDE sections.ld .text : { INCLUDE body.ld } }\n\
         //- /memory.ld\n\
         RAM:ORIGIN=0,LENGTH=1K FLASH : ORIGIN = 1K, LENGTH = 1K\n\
         //- /sections.ld\n\
         .rodata : { *(.rodata) } . = ALIGN(4) ;\n\
         //- /body.ld\n\
         *(.text) KEEP(*(.init))\n",
    );
    let file = |name: &str| {
        an.file_for_path(&PathBuf::from(format!("/fixture/{name}")))
            .expect("loaded fixture file")
    };
    let (memory, sections, body) = (file("memory.ld"), file("sections.ld"), file("body.ld"));
    assert_eq!(
        format_checked(&mut an, memory),
        "RAM : ORIGIN = 0, LENGTH = 1K\nFLASH : ORIGIN = 1K, LENGTH = 1K\n"
    );
    assert_eq!(
        format_checked(&mut an, sections),
        ".rodata : {\n    *(.rodata)\n}\n. = ALIGN(4);\n"
    );
    assert_eq!(format_checked(&mut an, body), "*(.text)\nKEEP(*(.init))\n");
    assert_eq!(
        format_checked(&mut an, main),
        "MEMORY {\n    INCLUDE memory.ld\n}\nSECTIONS {\n    INCLUDE sections.ld\n    .text : {\n        INCLUDE body.ld\n    }\n}\n"
    );
}

#[test]
fn format_line_endings() {
    let crlf = "MEMORY\r\n{\r\n  RAM : ORIGIN = 0, LENGTH = 1K /* a\r\n  b */\r\n}\r\n";
    let (mut an, file, _) = fixture(crlf);
    assert_eq!(
        format_checked(&mut an, file),
        "MEMORY {\r\n    RAM : ORIGIN = 0, LENGTH = 1K /* a\r\n  b */\r\n}\r\n"
    );
    let mixed = "ENTRY(a)\r\nENTRY(b)\n";
    let (mut an, file, _) = fixture(mixed);
    assert_eq!(format_checked(&mut an, file), "ENTRY(a)\nENTRY(b)\n");
}

#[test]
fn format_empty_files() {
    for text in ["", "  \n\n\t"] {
        let (an, file, _) = fixture(text);
        assert_eq!(format(&an, file).as_deref(), Some(""), "{text:?}");
    }
    check("/* only */  ", expect!["/* only */\n"]);
}

#[test]
fn format_refuses_on_error() {
    for text in [
        "SECTIONS { .text : { *(.text) ",
        "ENTRY(main",
        "x = ;",
        "/* unterminated",
        "SECTIONS { } }",
    ] {
        let (an, file, _) = fixture(text);
        assert_eq!(format(&an, file), None, "{text:?}");
    }
}

#[test]
fn format_idempotent() {
    for (name, text) in corpus() {
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from(format!("/corpus/{name}")), text);
        let once = format(&an, file).unwrap_or_else(|| panic!("{name}: not formatted"));
        an.set_file(PathBuf::from(format!("/corpus/{name}")), once.clone());
        let twice = format(&an, file).unwrap_or_else(|| panic!("{name}: output not formatted"));
        assert_eq!(once, twice, "{name}: formatting is not idempotent");
    }
}

#[test]
fn format_semantics_preserved() {
    for (name, text) in corpus() {
        let mut an = Analysis::default();
        let file = an.set_file(PathBuf::from(format!("/corpus/{name}")), text.clone());
        let kind = an.fragment_kind(file);
        let out = format(&an, file).unwrap_or_else(|| panic!("{name}: not formatted"));
        assert_eq!(tokens(&text), tokens(&out), "{name}: tokens changed");
        assert_eq!(
            shape(&text, kind),
            shape(&out, kind),
            "{name}: tree changed"
        );
        assert!(out.ends_with('\n') && !out.ends_with("\n\n"), "{name}");
        assert!(!out.contains("\n\n\n"), "{name}: more than one blank line");
        for line in out.lines() {
            assert_eq!(line, line.trim_end(), "{name}: trailing whitespace");
            assert!(!line.contains('\t'), "{name}: tab in {line:?}");
        }
    }
}
