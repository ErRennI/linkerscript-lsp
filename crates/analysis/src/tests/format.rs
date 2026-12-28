//! Formatting.

use std::path::PathBuf;

use expect_test::{expect, Expect};
use syntax::{lex, parse_fragment, FragmentKind, NodeOrToken, SyntaxKind, WalkEvent};

use crate::test_utils::{corpus, fixture, multi_fixture, Ld};
use crate::{format, Analysis, FileId};

/// The object that scripts are linked with, where GNU ld runs.
const OBJECT: &str = ".text\n.globl _start\n_start: nop\n.data\n.long 1\n";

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
         \x20 FLASH(rx) : ORIGIN =0x08000000,LENGTH =512K\n\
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
         \x20 _etext = . ;   \n\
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
fn format_keeps_hash_comments_ending_their_lines() {
    check(
        "# 1 \"link.ld.S\"\n\
         x = 1 + # two\n\
         3;\n\
         SECTIONS # sections\n\
         { .text : { *(.te#xt\n) } # end\n\
         }",
        expect![[r#"
            # 1 "link.ld.S"
            x = 1 + # two
                3;
            SECTIONS # sections
                {
                    .text : {
                        *(.te #xt
                            )
                    } # end
                }
        "#]],
    );
}

#[test]
fn format_unary_plus_and_operator_chains() {
    check(
        "x = + 1;y = 3+ +4;z = -+5;v = + (1+2)*3;w = 1+2-3*4*5+6;\n\
         SECTIONS{.text +0x10:{*(.text)}=+0x90 /DISCARD/ : { *(.comment) }}",
        expect![[r#"
            x = +1;
            y = 3 + +4;
            z = -+5;
            v = +(1 + 2) * 3;
            w = 1 + 2 - 3 * 4 * 5 + 6;
            SECTIONS {
                .text +0x10 : {
                    *(.text)
                } = +0x90
                /DISCARD/ : {
                    *(.comment)
                }
            }
        "#]],
    );
}

#[test]
fn format_keeps_a_byte_order_mark() {
    let (mut an, file, _) = fixture("\u{feff}ENTRY(main)   x = 1;");
    assert_eq!(
        format_checked(&mut an, file),
        "\u{feff}ENTRY(main)\nx = 1;\n"
    );
}

#[test]
fn format_refuses_invalid_characters() {
    // They are trivia, which formatting would move or drop.
    for text in ["x = 1 @ + 2;", "ENTRY(main) \u{feff}"] {
        let (an, file, _) = fixture(text);
        assert_eq!(format(&an, file), None, "{text:?}");
    }
}

#[test]
fn format_every_block_kind() {
    check(
        "PHDRS { text PT_LOAD FILEHDR PHDRS ; data PT_LOAD FLAGS ( 6 ) ; }\n\
         SECTIONS {\n\
         \x20 OVERLAY 0x1000 : NOCROSSREFS AT ( 0x4000 ) { .ov1 { *(.ov1) } .ov2 { *(.ov2) } :text } >RAM\n\
         \x20 .text 0x100 (READONLY ( TYPE = SHT_PROGBITS )) : SUBALIGN(4) { *(.text) } :text :data = 0x90,\n\
         \x20 .data : { INPUT_SECTION_FLAGS (SHF_WRITE & !SHF_EXECINSTR) *(.data) SORT(*)(.ctors) }\n\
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
            INPUT(a.o , "b c.o" -lm)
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
         a = b*-c-~d<<1;b += !(a)&&c||d;c = DEFINED ( a ) ? 1:2; d = ((a)) ;\n\
         SECTIONS { . = ASSERT ( . <= 0x100 , \"too big\" ) ; }\n",
        expect![[r#"
            MEMORY {
                R (rw!x) : org = 0, len = 1K,
                F (! r w) : o = 1, l = 2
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
    // name pattern; in an expression, after a number or a bracket, it opens
    // a comment. (Right after a name in an expression, GNU ld 2.42 reads
    // the `/` as part of the name and rejects `x = a/* c */;`.)
    check(
        "SECTIONS {\n\
         \x20 .text : { foo.o/*c*/ *(.text) bar/*.o(.data) dir/*/x.o }\n\
         \x20 x = 2/* c */;\n\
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
                x = 2 /* c */;
                y = (b) /*d*/;
            }
        "#]],
    );
}

/// Scripts with a comment written right after a name, formatted, and
/// symbols whose values GNU ld 2.42 must give alike. ld reads the `/` of
/// such a `/*` as part of the name: in a section body (its WILD state)
/// the comment too, so that `x-1/*c*/` is a symbol there, and elsewhere a
/// name ending in `/` and the invalid character `*`, a syntax error. With
/// a space before the comment, ld reads a comment and links `x-1`; so the
/// comment stays glued to the name, and so does a name after it.
const COMMENTS_GLUED_TO_NAMES: &[(&str, &str, &[&str])] = &[
    (
        "SECTIONS { .t : { x-1/*c*/ = 1; *(.text) } }",
        "SECTIONS {\n    .t : {\n        x-1/*c*/ = 1;\n        *(.text)\n    }\n}\n",
        &["x-1/*c*/", "x-1"],
    ),
    (
        "SECTIONS { .t : { x-1/*c*/y = 1; *(.text) } }",
        "SECTIONS {\n    .t : {\n        x-1/*c*/y = 1;\n        *(.text)\n    }\n}\n",
        &["x-1/*c*/y", "y"],
    ),
    ("x-1/*c*/ = 1;", "x-1/*c*/ = 1;\n", &["x-1"]),
    (
        "PROVIDE(x-1/*c*/ = 1);",
        "PROVIDE(x-1/*c*/ = 1);\n",
        &["x-1"],
    ),
    (
        "SECTIONS { .text : { *(.text) } .data : { *(.data) } }\nNOCROSSREFS(.text/**/ .data)",
        "SECTIONS {\n    .text : {\n        *(.text)\n    }\n    .data : {\n        *(.data)\n    }\n}\nNOCROSSREFS(.text/**/ .data)\n",
        &[],
    ),
    (
        "MEMORY { RAM-1/*c*/ : ORIGIN = 0x1000, LENGTH = 1M }",
        "MEMORY {\n    RAM-1/*c*/ : ORIGIN = 0x1000, LENGTH = 1M\n}\n",
        &[],
    ),
    (
        "MEMORY { R1 (rwx/**/) : ORIGIN = 0x1000, LENGTH = 1M }",
        "MEMORY {\n    R1 (rwx/**/) : ORIGIN = 0x1000, LENGTH = 1M\n}\n",
        &[],
    ),
    (
        "MEMORY { R1 : ORIGIN/**/=0x1000, LENGTH = 1M }",
        "MEMORY {\n    R1 : ORIGIN/**/=0x1000, LENGTH = 1M\n}\n",
        &[],
    ),
    (
        "SECTIONS { .te-1/*c*/ : { *(.text) } }",
        "SECTIONS {\n    .te-1/*c*/ : {\n        *(.text)\n    }\n}\n",
        &[],
    ),
    (
        "SECTIONS { .te-1/*c*/x : { *(.text) } }",
        "SECTIONS {\n    .te-1/*c*/x : {\n        *(.text)\n    }\n}\n",
        &[],
    ),
    (
        "SECTIONS { /DISCARD//*c*/ : { *(.data) } }",
        "SECTIONS {\n    /DISCARD//*c*/ : {\n        *(.data)\n    }\n}\n",
        &[],
    ),
    (
        "SECTIONS { .t : AT/**/(0x100) { *(.text) } }",
        "SECTIONS {\n    .t : AT/**/ (0x100) {\n        *(.text)\n    }\n}\n",
        &[],
    ),
    // In a section body the comment goes on with the name: `LONG/**/` is
    // a file pattern there, not the keyword (and `KEEP/**/(*(.text))` a
    // syntax error).
    (
        "SECTIONS { .t : { LONG/**/(1) *(.text) } }",
        "SECTIONS {\n    .t : {\n        LONG/**/(1)\n        *(.text)\n    }\n}\n",
        &[],
    ),
    // (`PT_LOAD/**/` and `FLAGS/**/(5)` are syntax errors for ld; after a
    // quoted name or a `)` a comment opens.)
    (
        "PHDRS { text \"PT_LOAD\"/**/; }",
        "PHDRS {\n    text \"PT_LOAD\" /**/;\n}\n",
        &[],
    ),
    (
        "PHDRS { text (PT_LOAD)/**/ FLAGS(5)/**/; }",
        "PHDRS {\n    text (PT_LOAD) /**/ FLAGS(5) /**/;\n}\n",
        &[],
    ),
    // After an expression's number or `)`, and after a section's `)`,
    // ld reads a comment.
    ("x = 1/*c*/;", "x = 1 /*c*/;\n", &["x"]),
    (
        "SECTIONS { .t : { *(.text)/*c*/ } } x = ADDR(.t)/*c*/;",
        "SECTIONS {\n    .t : {\n        *(.text) /*c*/\n    }\n}\nx = ADDR(.t) /*c*/;\n",
        &["x"],
    ),
];

/// Formats each of `scripts` (the script, its formatted text, symbols),
/// checking the formatted text, and links both with GNU ld where it runs:
/// ld must reject both, or link both and give the symbols the same values.
fn check_ld_reads_alike(test: &str, scripts: &[(&str, &str, &[&str])]) {
    let ld = Ld::new(test, OBJECT);
    for &(text, formatted, symbols) in scripts {
        let (mut an, file, _) = fixture(text);
        assert_eq!(format_checked(&mut an, file), formatted, "{text:?}");
        let Some(ld) = &ld else { continue };
        let script = |text: &str| [("s.ld".to_string(), text.to_string())];
        match (ld.link(&script(text)), ld.link(&script(formatted))) {
            (Ok(before), Ok(after)) => {
                for &name in symbols {
                    assert_eq!(
                        before.symbol(name),
                        after.symbol(name),
                        "{text:?}: `{name}`"
                    );
                }
            }
            (Err(_), Err(_)) => {}
            (before, after) => panic!(
                "{text:?}: ld links {} as written, {} formatted",
                if before.is_ok() { "it" } else { "nothing" },
                if after.is_ok() { "it" } else { "nothing" },
            ),
        }
    }
}

#[test]
fn format_keeps_comments_glued_to_names() {
    check_ld_reads_alike("format-glued-comments", COMMENTS_GLUED_TO_NAMES);
}

#[test]
fn format_keeps_spacing_ld_reads_in_section_addresses() {
    // GNU ld reads the first word of the address of an output section
    // before the rest, which it reads as an expression (as the lookahead
    // of its parser), with the rules of names: `base-2`, `~b-2` and
    // `$1000-2` are symbols there (and `base:` is a name, after which `:`
    // is missing: a syntax error, which is reported, and no file with one is
    // formatted). The address and `:` of `.t`, as written and formatted:
    let addresses = [
        ("base-2 :", "base-2 :"),
        ("base+2 :", "base+2 :"),
        ("~b-2 :", "~b-2 :"),
        ("$1000-2 :", "$1000-2 :"),
        ("base -2 :", "base - 2 :"),
        // A number or an operator first is read alike either way.
        ("0x1000-2 :", "0x1000 - 2 :"),
        ("!base-2 :", "!base - 2 :"),
        ("+0x10:", "+0x10 :"),
    ];
    const SYMBOLS: &str =
        "\"base-2\" = 0x1000;\n\"base+2\" = 0x2000;\n\"~b-2\" = 0x2800;\nbase = 0x3000;\n";
    let scripts: Vec<(String, String)> = addresses
        .iter()
        .map(|(address, formatted)| {
            (
                format!("{SYMBOLS}SECTIONS {{ .t {address} {{ s = .; }} }}"),
                format!(
                    "{SYMBOLS}SECTIONS {{\n    .t {formatted} {{\n        s = .;\n    }}\n}}\n"
                ),
            )
        })
        .collect();
    let scripts: Vec<(&str, &str, &[&str])> = scripts
        .iter()
        .map(|(text, formatted)| (text.as_str(), formatted.as_str(), &["s"][..]))
        .collect();
    check_ld_reads_alike("format-section-addresses", &scripts);
}

#[test]
fn format_keeps_what_follows_a_pattern_ending_in_slash_star() {
    // A `/*` that ends a pattern opens no comment, as in `CONSTRUCTORS/*`,
    // which GNU ld reads as a pattern before the `#` comment. With a space
    // or a line break after it, `/*` would open a comment.
    check(
        "SECTIONS { .t : { *(.t) CONSTRUCTORS/*#c\nc*/ } }",
        expect![[r#"
            SECTIONS {
                .t : {
                    *(.t)
                    CONSTRUCTORS/*#c
                    c*/
                }
            }
        "#]],
    );
}

#[test]
fn format_keeps_quoted_names_glued_to_colons() {
    // In a section body, GNU ld reads `"q":KEEP` as the file `q` and the
    // pattern `:KEEP`, and `*(.a "q":x)` as the sections `.a`, `q` and
    // `:x`, with or without a space or a line break before the `:`
    // (checked with ld 2.42: the same map). A quoted name followed by a
    // `:` that is not glued to it starts the next output section where a
    // body or a list was left unclosed, so the `:` stays glued to the name.
    check(
        "SECTIONS {\n\
         \x20 .t : { *(.text) \"q\":KEEP \"q\": \"r\":*(.k) *(.a \"q\":x) }\n\
         \x20 OVERLAY : { .o { \"q\":KEEP } }\n\
         \x20 \"s\": { *(.s) }\n\
         }\n",
        expect![[r#"
            SECTIONS {
                .t : {
                    *(.text)
                    "q":KEEP
                    "q":
                    "r":*(.k)
                    *(.a "q":x)
                }
                OVERLAY : {
                    .o {
                        "q":KEEP
                    }
                }
                "s": {
                    *(.s)
                }
            }
        "#]],
    );
}

// Outside expressions, GNU ld reads a name as far as name characters go:
// letters, digits and `_ . / \ $ ~ - + : [ ] , = & ! < > * ? ^`. So
// `.text,` is a name, while `.text ,` is a name and a comma; in
// expressions, `x/y` is one symbol and `x / y` a division. Where a name
// character follows such a name, the formatter keeps the space or its
// absence as written. Each case below was checked with GNU ld 2.42.

#[test]
fn format_keeps_spacing_ld_reads_in_section_patterns() {
    check(
        "SECTIONS {\n\
         \x20 .a : {\n\
         \x20   *(.text , .rodata)\n\
         \x20   *(.text,.rodata)\n\
         \x20   KEEP(*(.k , .l))\n\
         \x20   *(EXCLUDE_FILE(bb.o , c.o) .text)\n\
         \x20   *(EXCLUDE_FILE(bb.o,c.o) .text)\n\
         \x20   EXCLUDE_FILE(bb.o , c.o) *(.data)\n\
         \x20   *(SORT_BY_NAME(.a) , .c)\n\
         \x20   SORT(*.o)(.text , .b)\n\
         \x20   *( .x , .y )\n\
         \x20 }\n\
         }\n",
        expect![[r#"
            SECTIONS {
                .a : {
                    *(.text , .rodata)
                    *(.text,.rodata)
                    KEEP(*(.k , .l))
                    *(EXCLUDE_FILE(bb.o , c.o) .text)
                    *(EXCLUDE_FILE(bb.o,c.o) .text)
                    EXCLUDE_FILE(bb.o , c.o) *(.data)
                    *(SORT_BY_NAME(.a), .c)
                    SORT(*.o)(.text , .b)
                    *(.x , .y)
                }
            }
        "#]],
    );
}

/// GNU ld reads the segment name of `SEGMENT_START` as it reads names in
/// commands, where `text,` is one name: the space before its `,` stays.
/// So it does after `.`, which is a name there too: ld links
/// `SEGMENT_START(. , 0)` and stops with a syntax error at
/// `SEGMENT_START(., 0)` (fuzz, fix round 5; checked with ld 2.42).
#[test]
fn format_keeps_the_space_after_a_segment_name() {
    check(
        "x = SEGMENT_START(text-segment , 0) + SEGMENT_START( \"a\" , 1);\n\
         y = SEGMENT_START(b:c ,2) + SIZEOF( .text );\n\
         z = SEGMENT_START(. , 0) + SEGMENT_START( . ,1);\n",
        expect![[r#"
            x = SEGMENT_START(text-segment , 0) + SEGMENT_START("a", 1);
            y = SEGMENT_START(b:c , 2) + SIZEOF(.text);
            z = SEGMENT_START(. , 0) + SEGMENT_START(. , 1);
        "#]],
    );
}

#[test]
fn format_keeps_spacing_ld_reads_in_command_arguments() {
    check(
        "INPUT(b.o , c.o)\n\
         INPUT(b.o,c.o)\n\
         GROUP(b.o , b.o)\n\
         INPUT(AS_NEEDED(b.o , b.o))\n\
         REGION_ALIAS(R2 , R1)\n\
         REGION_ALIAS(R2 ,R1)\n\
         OUTPUT_FORMAT(elf64-x86-64 , elf64-x86-64 ,elf64-x86-64)\n\
         OUTPUT_ARCH(i386:x86-64 )\n\
         NOCROSSREFS(.a , .b)\n\
         NOCROSSREFS(.a, .b)\n\
         ENTRY( main )\n\
         OUTPUT_FORMAT( \"a\" ,\"b\",\"c\" )\n",
        expect![[r#"
            INPUT(b.o , c.o)
            INPUT(b.o,c.o)
            GROUP(b.o , b.o)
            INPUT(AS_NEEDED(b.o , b.o))
            REGION_ALIAS(R2 , R1)
            REGION_ALIAS(R2 ,R1)
            OUTPUT_FORMAT(elf64-x86-64 , elf64-x86-64 ,elf64-x86-64)
            OUTPUT_ARCH(i386:x86-64)
            NOCROSSREFS(.a , .b)
            NOCROSSREFS(.a, .b)
            ENTRY(main)
            OUTPUT_FORMAT("a", "b", "c")
        "#]],
    );
}

#[test]
fn format_keeps_spacing_ld_reads_in_section_headers_and_tails() {
    // `>`, `AT>`, `:` before a segment and `=` before a fill pattern read
    // the same with or without spaces; the names after them do not.
    check(
        "MEMORY { R1 : ORIGIN = 0, LENGTH = 4K }\n\
         PHDRS { text PT_LOAD ; }\n\
         SECTIONS {\n\
         \x20 .a: : { *(.a) }\n\
         \x20 .b :{ *(.b) } >R1:text\n\
         \x20 .c : { *(.c) } > R1 AT > R1 : text = 0x90\n\
         \x20 .d : { *(.d) } >R1 :text=0x90\n\
         \x20 .e : { *(.e) } :text ,\n\
         }\n",
        expect![[r#"
            MEMORY {
                R1 : ORIGIN = 0, LENGTH = 4K
            }
            PHDRS {
                text PT_LOAD;
            }
            SECTIONS {
                .a: : {
                    *(.a)
                }
                .b : {
                    *(.b)
                } >R1:text
                .c : {
                    *(.c)
                } >R1 AT>R1 :text = 0x90
                .d : {
                    *(.d)
                } >R1 :text=0x90
                .e : {
                    *(.e)
                } :text ,
            }
        "#]],
    );
}

#[test]
fn format_keeps_spacing_ld_reads_in_memory() {
    // `=` before a value and `,` after one read the same either way; the
    // `:` of `R1:` is part of the name.
    check(
        "MEMORY {\n\
         \x20 R1: : ORIGIN = 0, LENGTH = 1K\n\
         \x20 R2 : ORIGIN =0, LENGTH =1K\n\
         \x20 R3 (rw !x) : ORIGIN =0x1000,LENGTH =1K,R4 (rw!x) : ORIGIN = 0, LENGTH = 1K\n\
         }\n",
        expect![[r#"
            MEMORY {
                R1: : ORIGIN = 0, LENGTH = 1K
                R2 : ORIGIN = 0, LENGTH = 1K
                R3 (rw !x) : ORIGIN = 0x1000, LENGTH = 1K,
                R4 (rw!x) : ORIGIN = 0, LENGTH = 1K
            }
        "#]],
    );
}

#[test]
fn format_keeps_spacing_ld_reads_in_assignments() {
    // An assignment's target and operator are read as names, so that
    // `x= = 1` assigns `x=`, and in a section body `z=.` and `z =.` are
    // file names for ld; its value is an expression, where `x-1` and `8/2`
    // are operations but `x/y` and `./2` are symbols, and `x/-y` is the
    // symbol `x/` minus `y`.
    check(
        "x =1;\n\
         x= = 1;\n\
         x+ = 1;\n\
         y:z = 2;\n\
         PROVIDE(y =2);\n\
         SECTIONS {\n\
         \x20 . =0x1000;\n\
         \x20 .text : { z=.; z =.; *(.text) }\n\
         }\n\
         a = 1 ;\n\
         b = x/y;\n\
         c = x/-y;\n\
         d = x /y;\n\
         e = 8/2;\n\
         f = x-1;\n\
         g = MAX(x , y);\n\
         h = ./2;\n",
        expect![[r#"
            x =1;
            x= = 1;
            x+ = 1;
            y:z = 2;
            PROVIDE(y =2);
            SECTIONS {
                . =0x1000;
                .text : {
                    z=.;
                    z =.;
                    *(.text)
                }
            }
            a = 1;
            b = x/y;
            c = x/ - y;
            d = x / y;
            e = 8 / 2;
            f = x - 1;
            g = MAX(x, y);
            h = ./2;
        "#]],
    );
}

#[test]
fn format_keeps_spacing_ld_reads_in_input_section_flags() {
    // GNU ld 2.42 rejects a space after `!` in `INPUT_SECTION_FLAGS` with a
    // syntax error, so the formatter leaves such files unformatted.
    let (an, file, _) =
        fixture("SECTIONS { .a : { INPUT_SECTION_FLAGS(SHF_ALLOC & ! SHF_WRITE) *(.a) } }\n");
    assert_eq!(format(&an, file), None);

    check(
        "SECTIONS {\n\
         \x20 .a : {\n\
         \x20   INPUT_SECTION_FLAGS (SHF_ALLOC&SHF_EXECINSTR) *(.b)\n\
         \x20   INPUT_SECTION_FLAGS( SHF_ALLOC & !SHF_WRITE ) *(.c)\n\
         \x20 }\n\
         }\n",
        expect![[r#"
            SECTIONS {
                .a : {
                    INPUT_SECTION_FLAGS(SHF_ALLOC&SHF_EXECINSTR) *(.b)
                    INPUT_SECTION_FLAGS(SHF_ALLOC & !SHF_WRITE) *(.c)
                }
            }
        "#]],
    );
}

#[test]
fn format_version_labels_read_the_same_with_or_without_spaces() {
    // ld reads `global :` like `global:`, and a pattern ends at `;`.
    check(
        "VERSION {\n  V1 { global : foo ; bar*;local :*; } ;\n}\n",
        expect![[r#"
            VERSION {
                V1 {
                    global:
                        foo;
                        bar*;
                    local:
                        *;
                };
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
         RAM : ORIGIN =0,LENGTH = 1K FLASH : ORIGIN = 1K, LENGTH = 1K\n\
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
}

/// How many line breaks between the tokens of `text` (not in comments or
/// strings) are `\r\n`, and how many a lone `\n`.
fn line_endings_between_tokens(text: &str) -> (usize, usize) {
    let mut offset = 0;
    let (mut crlf, mut lf) = (0, 0);
    for token in lex(text) {
        let start = offset;
        offset += usize::from(token.len);
        if token.kind == SyntaxKind::WHITESPACE {
            let space = &text[start..offset];
            let both = space.matches("\r\n").count();
            crlf += both;
            lf += space.matches('\n').count() - both;
        }
    }
    (crlf, lf)
}

#[test]
fn format_uses_dominant_line_ending() {
    for (text, formatted) in [
        // Two CRLF lines and one LF line give CRLF throughout, the final
        // line break included.
        (
            "ENTRY(a)\r\nENTRY(b)\r\nENTRY(c)\n",
            "ENTRY(a)\r\nENTRY(b)\r\nENTRY(c)\r\n",
        ),
        (
            "ENTRY(a)\nENTRY(b)\r\nENTRY(c)\n",
            "ENTRY(a)\nENTRY(b)\nENTRY(c)\n",
        ),
        // A tie goes to the first line ending of the file.
        ("ENTRY(a)\r\nENTRY(b)\n", "ENTRY(a)\r\nENTRY(b)\r\n"),
        ("ENTRY(a)\nENTRY(b)\r\n", "ENTRY(a)\nENTRY(b)\n"),
        // A file with none gets `\n`.
        ("ENTRY(a) ENTRY(b)", "ENTRY(a)\nENTRY(b)\n"),
        // A `\r` alone ends no line, for GNU ld as for the lexer.
        ("ENTRY(a)\rENTRY(b)\r\n", "ENTRY(a)\r\nENTRY(b)\r\n"),
        ("ENTRY(a)\r\rENTRY(b)\r", "ENTRY(a)\nENTRY(b)\n"),
        // The separators between items and inside blocks.
        (
            "SECTIONS {\r\n.text : { *(.text) }\r\n\r\n\r\n.data : { *(.data) } }",
            "SECTIONS {\r\n    .text : {\r\n        *(.text)\r\n    }\r\n\r\n    \
             .data : {\r\n        *(.data)\r\n    }\r\n}\r\n",
        ),
    ] {
        let (mut an, file, _) = fixture(text);
        assert_eq!(format_checked(&mut an, file), formatted, "{text:?}");
    }
}

#[test]
fn format_keeps_comment_line_endings() {
    // A comment keeps its own line endings, whatever the file's are.
    check(
        "/* a\nb */\r\nENTRY(a)\r\nx = 1 + /* c\n d */ 2;\r\n",
        expect!["/* a\nb */\r\nENTRY(a)\r\nx = 1 + /* c\n d */ 2;\r\n"],
    );
    check(
        "MEMORY\n{\n  RAM : ORIGIN = 0, LENGTH = 1K /* a\r\n  b */\n}\n",
        expect!["MEMORY {\n    RAM : ORIGIN = 0, LENGTH = 1K /* a\r\n  b */\n}\n"],
    );
    // Only line breaks between tokens count: those in comments are the
    // comments' own, and would make the output's dominant line ending
    // differ from the input's where blank lines are dropped.
    check(
        "/* a\r\nb\r\nc\r\n*/\n\n\n\nENTRY(a)\n",
        expect!["/* a\r\nb\r\nc\r\n*/\n\nENTRY(a)\n"],
    );
    // The text of a `#` comment is kept, up to the end of its line.
    check(
        "# 1 \"a.ld\"\r\n#\tb \r\nENTRY(a) # c\nENTRY(b)\r\n",
        expect!["# 1 \"a.ld\"\r\n#\tb \r\nENTRY(a) # c\r\nENTRY(b)\r\n"],
    );
}

#[test]
fn format_mixed_endings_idempotent() {
    for text in [
        "ENTRY(a)\r\nENTRY(b)\nENTRY(c)\r\n",
        "ENTRY(a)\nENTRY(b)\r\nENTRY(c)\n\r\n",
        "/*\r\n\r\n\r\n*/\n\n\n\n\nENTRY(a)\n",
        "/* a\r\nb */",
        "/* a\nb */\r\n\r\n\r\nENTRY(a)\n",
        "SECTIONS {\r\n  .text : {\n    *(.text) /* a\nb */\r\n  }\n}\r\n",
        "MEMORY\r\n/* a\nb */\n{\r\n  RAM : ORIGIN = 0, LENGTH = 1K\n}\r\n",
        "ENTRY(a)\rENTRY(b)\n\r\n",
        "ENTRY(a) /* \r */\r\r\nENTRY(b)\r\n",
        // `\r`s that end a `#` comment, before the line's `\r\n` or `\n`.
        "# a\r\r\nENTRY(a)\n",
        "# a\r\r\r\nENTRY(a)\nENTRY(b)\n\n\n\n",
        "ENTRY(a) # a\r",
        "x = 1 + # a\r\r\n 2;\n",
    ] {
        let (mut an, file, _) = fixture(text);
        let formatted = format_checked(&mut an, file);
        let (crlf, lf) = line_endings_between_tokens(&formatted);
        assert!(crlf == 0 || lf == 0, "{text:?}: {formatted:?}");
        assert!(
            formatted.ends_with(if crlf > 0 { "\r\n" } else { "\n" }),
            "{text:?}: {formatted:?}"
        );
    }
}

#[test]
fn format_indents_after_comment_before_brace() {
    // Where a comment on a line of its own puts `{` on a line of its own,
    // the items go one level deeper than that `{`, and `}` under it.
    check(
        ".t :\n/* c */\n{\n*(.t)\n}",
        expect![[r#"
            .t :
                /* c */
                {
                    *(.t)
                }
        "#]],
    );
    check(
        "SECTIONS\n/* c */\n{\n.t : { *(.t) }\n}\n\
         MEMORY\n# c\n{\nRAM : ORIGIN = 0, LENGTH = 1K\n}\n\
         SECTIONS {\n\
         .u : /* a */\n/* b */\n{\n*(.u)\n} >RAM\n\
         .v :\n/* c */ {\n*(.v)\n/* d */\n}\n\
         .w : /* e */\n{\n.x = 1; /* f */\n}\n\
         .y :\n/* g */\n{}\n\
         OVERLAY : # h\n{\n.o1 /* i */\n{\n*(.o1)\n}\n}\n\
         }\n",
        expect![[r#"
            SECTIONS
                /* c */
                {
                    .t : {
                        *(.t)
                    }
                }
            MEMORY
                # c
                {
                    RAM : ORIGIN = 0, LENGTH = 1K
                }
            SECTIONS {
                .u : /* a */
                    /* b */
                    {
                        *(.u)
                    } >RAM
                .v :
                    /* c */ {
                        *(.v)
                        /* d */
                    }
                .w : /* e */
                    {
                        .x = 1; /* f */
                    }
                .y :
                    /* g */
                    {}
                OVERLAY : # h
                    {
                        .o1 /* i */
                            {
                                *(.o1)
                            }
                    }
            }
        "#]],
    );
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

#[test]
fn format_keeps_assert_messages_as_written() {
    // GNU ld reads `/DISCARD/` and `a/2` as one name where it wants the
    // message of `ASSERT`; `/ DISCARD/` is a syntax error for it.
    check_ld_reads_alike(
        "format-assert-messages",
        &[
            (
                "ASSERT(1, /DISCARD/);\nSECTIONS { .t : { s = .; ASSERT(1, /DISCARD/); } }",
                "ASSERT(1, /DISCARD/);\nSECTIONS {\n    .t : {\n        s = .;\n        ASSERT(1, /DISCARD/);\n    }\n}\n",
                &["s"],
            ),
            (
                "ASSERT(1, a/2);\nSECTIONS { .t : { s = .; } }",
                "ASSERT(1, a/2);\nSECTIONS {\n    .t : {\n        s = .;\n    }\n}\n",
                &["s"],
            ),
        ],
    );
}

#[test]
fn format_keeps_asciz_glued_comment() {
    // GNU ld reads `ASCIZ 123/*c*/` as one unquoted string in WILD mode;
    // adding a space before `/*c*/` would shorten the embedded bytes and
    // shift symbols defined after it.
    check_ld_reads_alike(
        "format-asciz-glued-comment",
        &[
            (
                "SECTIONS { .t : { *(.text) ASCIZ 123/*c*/ s = .; } }",
                "SECTIONS {\n    .t : {\n        *(.text)\n        ASCIZ 123/*c*/\n        s = .;\n    }\n}\n",
                &["s"],
            ),
            (
                "SECTIONS { .t : { *(.text) ASCIZ \"hi\"/*c*/ s = .; } }",
                "SECTIONS {\n    .t : {\n        *(.text)\n        ASCIZ \"hi\" /*c*/\n        s = .;\n    }\n}\n",
                &["s"],
            ),
        ],
    );
}

#[test]
fn format_spaces_after_block_colons() {
    check(
        "MEMORY { RAM :ORIGIN = 0, LENGTH = 1K }\n\
         SECTIONS {\n\
         \x20 .text :AT(0) { *(.text) } >RAM\n\
         \x20 OVERLAY 0x1000 :NOCROSSREFS { .a { *(.a) } }\n\
         }\n",
        expect![[r#"
            MEMORY {
                RAM : ORIGIN = 0, LENGTH = 1K
            }
            SECTIONS {
                .text : AT(0) {
                    *(.text)
                } >RAM
                OVERLAY 0x1000 : NOCROSSREFS {
                    .a {
                        *(.a)
                    }
                }
            }
        "#]],
    );
}

#[test]
fn format_idempotent_on_valid_scripts_corpus() {
    let scripts = [
        "MEMORY { RAM (rwx) :ORIGIN = 0x20000000, LENGTH = 128K }",
        "PHDRS { text PT_LOAD FILEHDR PHDRS FLAGS(5); data PT_LOAD AT(0x1000); }",
        "SECTIONS { .text :AT(0) ALIGN(4) { *(.text) ASCIZ \"ok\" ASCIZ 123/*c*/ LINKER_VERSION } >RAM }",
        "SECTIONS { OVERLAY 0x1000 :NOCROSSREFS AT(0x2000) { .a { *(.a) } .b { *(.b) } } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC & !SHF_WRITE) *(.t) KEEP(*(.k)) } }",
        "SECTIONS { .t : { _a=.; _b =1; *(.t) } }",
        "SECTIONS { .t (a ? 0x1000 : 0x2000) (NOLOAD) : SUBALIGN(8) ONLY_IF_RO { *(.t) } = 0x90 }",
        "VERSION { V1 { global: foo*; local: *; }; V2 { global: extern \"C++\" { ns::*; }; } V1; }",
        "ENTRY(_start) EXTERN(a b) NOCROSSREFS(.a .b) INSERT AFTER .text",
        "x = (1 + 2) * -3 + ~4 + (a ? b : c); PROVIDE_HIDDEN(end = ALIGN(16));",
    ];
    for text in scripts {
        let (mut an, file, _) = fixture(text);
        let once = format_checked(&mut an, file);
        let (an2, file2, _) = fixture(&once);
        assert_eq!(
            format(&an2, file2).as_deref(),
            Some(once.as_str()),
            "{text:?}"
        );
    }
}
