use expect_test::expect_file;
use syntax::ast::{AstNode, Script};
use syntax::{parse, parse_fragment, FragmentKind, SyntaxKind, SyntaxNode, TextRange};

/// The CST in rowan's `{:#?}` format followed by one line per error.
fn debug_tree(text: &str) -> String {
    let parse = parse(text);
    let mut out = format!("{:#?}", parse.syntax_node());
    for error in parse.errors() {
        out.push_str(&format!("error {:?}: {}\n", error.range, error.message));
    }
    out
}

/// Compares `debug_tree(text)` with `tests/snapshots/<name>.txt`.
fn check(name: &str, text: &str) {
    expect_file![format!("snapshots/{name}.txt")].assert_eq(&debug_tree(text));
}

fn has_node(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    node.descendants().any(|n| n.kind() == kind)
}

fn assert_no_errors(text: &str) {
    let parse = parse(text);
    assert!(
        parse.errors().is_empty(),
        "{text:?}: {:?}\n{}",
        parse.errors(),
        debug_tree(text)
    );
}

const SAMPLES: &[&str] = &[
    "",
    "   \n\t",
    "ENTRY(Reset_Handler)",
    "/* lead */ ENTRY ( main ) /* trail */\n",
    "GROUP(libc.a AS_NEEDED(libm.so))",
    "REGION_ALIAS(\"REGION_TEXT\", ROM)",
    "INSERT AFTER .text",
    "INCLUDE ../common/memory.ld",
    "OUTPUT_ARCH(i386:x86-64) OUTPUT_FORMAT(\"elf64-x86-64\", \"elf64-x86-64\", \"elf64-x86-64\")",
    "x = 1; PROVIDE(y = x); ASSERT(x, \"msg\");",
    "MEMORY { FLASH (rx) : ORIGIN = 0, LENGTH = 1K } SECTIONS { .text : { *(.text*) } }",
    "@@@ ENTRY(main)",
    "ENTRY(a) /* x",
    "ENTRY(\"abc",
    "SECTIONS { .text : { *(.text",
    "} } ) ( ; , ENTRY",
    "é🙂\u{0} = ;",
    "x = 1 + 2 * 3 << 1 == 14 ? a : b;",
    "y = ALIGN(., 8) - ADDR(.text); z = -~!1; w = (a);",
    "a = ALIGN(",
    "a = b ? c",
    "HIDDEN = 5; EXTERN(INCLUDE)",
    "SECTIONS { .data 0x100 (NOLOAD) : AT(x) ALIGN(4) { . = 1; KEEP(*(.a)) } >RAM AT>ROM :p =0 }",
    "SECTIONS { .t : { *(SORT_BY_NAME(EXCLUDE_FILE(a.o) .b*)) libc.a:x.o(.c) LONG(1) } }",
    "SECTIONS { OVERLAY 0x1000 : AT (0x4000) { .a { o1/*.o(.text) } :p } /DISCARD/ : { * } }",
];

#[test]
fn snapshot_entry() {
    check("entry", "ENTRY(Reset_Handler)");
}

#[test]
fn snapshot_group() {
    check("group", "GROUP(libc.a AS_NEEDED(libm.so))");
}

#[test]
fn snapshot_region_alias() {
    check("region_alias", "REGION_ALIAS(\"REGION_TEXT\", ROM)");
}

#[test]
fn snapshot_insert() {
    check("insert", "INSERT AFTER .text");
}

#[test]
fn snapshot_assignments() {
    check(
        "assignments",
        "_estack = 0x20020000;\n\
         PROVIDE(_heap = _estack);\n\
         PROVIDE_HIDDEN(__start = 0);\n\
         HIDDEN(_hidden = .);\n\
         ASSERT(_estack, \"stack must be set\");\n",
    );
}

#[test]
fn snapshot_commands() {
    check(
        "commands",
        "INCLUDE ../common/memory.ld\n\
         INPUT(-lc crt0.o, /usr/lib/crt1.o)\n\
         OUTPUT(a.out)\n\
         SEARCH_DIR(/usr/lib)\n\
         STARTUP(crt0.o)\n\
         OUTPUT_FORMAT(\"elf32-littlearm\", \"elf32-bigarm\", \"elf32-littlearm\")\n\
         OUTPUT_ARCH(i386:x86-64)\n\
         TARGET(binary)\n\
         EXTERN(foo bar)\n\
         FORCE_COMMON_ALLOCATION\n\
         INHIBIT_COMMON_ALLOCATION\n\
         FORCE_GROUP_ALLOCATION\n\
         NOCROSSREFS(.text .data)\n\
         NOCROSSREFS_TO(.text .data)\n\
         LD_FEATURE(\"SANE_EXPR\")\n\
         INSERT BEFORE .data\n",
    );
}

#[test]
fn snapshot_recovery() {
    check(
        "recovery",
        "@@@ ENTRY(main\n\
         foo bar { x; } OUTPUT_ARCH(arm) }\n\
         PROVIDE(y += 1);\n\
         x = ;\n\
         MEMORY { RAM : o = 0 /* open",
    );
}

#[test]
fn lossless() {
    for s in SAMPLES {
        assert_eq!(parse(s).syntax_node().text().to_string(), *s);
    }
}

#[test]
fn every_prefix_is_lossless() {
    let script = SAMPLES.join("\n");
    for (end, _) in script.char_indices() {
        let prefix = &script[..end];
        assert_eq!(parse(prefix).syntax_node().text().to_string(), prefix);
    }
}

#[test]
fn garbage_recovers() {
    // GNU ld 2.42 links `@@@ ENTRY(main)`: it warns three times "ignoring
    // invalid character `@' in script" and exits with 0. The characters are
    // reported apart from the syntax errors.
    let p = parse("@@@ ENTRY(main)");
    assert_eq!(p.errors(), []);
    assert_eq!(p.invalid_chars(), [TextRange::new(0.into(), 3.into())]);
    assert!(debug_tree("@@@ ENTRY(main)").contains("COMMAND"));
}

#[test]
fn invalid_characters_are_skipped_like_whitespace() {
    for text in [
        "\u{feff}SECTIONS { .text : { *(.text) } }",
        "x = 1 @ + 2;",
        "SECTIONS { .text : { *(.te@xt) } } ` ' \u{e9}",
        "MEMORY { RAM (rx) : ORIGIN = 0, LENGTH = 1K } @",
        "PHDRS { text PT_LOAD @; } VERSION { V1 { global: @ foo; }; }",
    ] {
        assert_no_errors(text);
        assert!(!parse(text).invalid_chars().is_empty(), "{text:?}");
    }
    // As in ld, they separate the names around them.
    let root = parse("SECTIONS { .text : { *(.te@xt) } }").syntax_node();
    let patterns: Vec<String> = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::SECTION_PATTERN)
        .map(|n| n.text().to_string())
        .collect();
    assert_eq!(patterns, [".te", "xt"]);
}

/// The characters, and runs of them, that start an operator in
/// expressions but no token in GNU ld's SCRIPT state, which skips them
/// with a warning ("ignoring invalid character"), as it does `@`.
const SKIPPED_IN_COMMANDS: &[&str] = &[
    "*", "|", "%", "<", "&", "^", "?", "[", "]", "<<", "||", "&&", "**",
];

/// Where GNU ld 2.42 reads commands in its SCRIPT state, and the text that
/// a character it skips there (in place of `{c}`) is written in. ld links
/// each with every character of [`SKIPPED_IN_COMMANDS`] (probe
/// accept_skipped_in_commands, and the scripts the probe stands for).
const COMMAND_STATE_SHAPES: &[&str] = &[
    "{c} x = 1;",
    "x {c} = 1;",
    "x {c}= 1;",
    "PROVIDE(x {c} = 1);",
    "PROVIDE {c} (x = 1);",
    "PROVIDE({c} x = 1);",
    "ENTRY {c} (_start)",
    "ENTRY(_start {c})",
    "OUTPUT_FORMAT(elf64-x86-64 {c})",
    "NOCROSSREFS(.text {c} .data)",
    "NOCROSSREFS({c} .text .data)",
    "REGION_ALIAS({c} \"A\", RAM)",
    "INSERT {c} AFTER .text",
    "SECTIONS {c} { .text : { *(.text) } }",
    "SECTIONS { {c} .text : { *(.text) } }",
    "SECTIONS { .text : { *(.text) } {c} .data : { *(.data) } }",
    "SECTIONS { .text : { *(.text) } {c} }",
    "SECTIONS { x {c} = 1; .text : { *(.text) } }",
    "SECTIONS { .text {c} : { *(.text) } }",
    "SECTIONS { .text {c} 0x100 : { *(.text) } }",
    "SECTIONS { .text : { *(.text) } {c} >RAM }",
    "SECTIONS { .text : { *(.text) } >RAM {c} AT>RAM }",
    "SECTIONS { OVERLAY 0x2000 : { {c} .o1 { *(.a) } .o2 { *(.b) } } }",
    "SECTIONS { OVERLAY 0x2000 : { .o1 { *(.a) } {c} .o2 { *(.b) } } }",
    "MEMORY { {c} RAM : ORIGIN = 0x1000, LENGTH = 0x10000 }",
    "MEMORY { RAM {c} : ORIGIN = 0x1000, LENGTH = 0x10000 }",
    "MEMORY { RAM ({c} rwx) : ORIGIN = 0x1000, LENGTH = 0x10000 }",
    "PHDRS { {c} text PT_LOAD; }",
    "PHDRS { text PT_LOAD; {c} data PT_LOAD; }",
    "INPUT {c} (t.o)",
    "SEARCH_DIR({c} .)",
    "INCLUDE {c} inc.ld",
    "SECTIONS { .text : { *(.text) } ENTRY {c} (_start) }",
];

/// In section bodies GNU ld reads in its WILD state: a name goes on
/// through `*`, `?`, `[` and a comment, so that `ENTRY*(.text)` is a file
/// pattern there, and `|`, `%`, `<` and `>` are skipped with a warning,
/// also between a keyword and its `(`, as in `KEEP|(*(.text))`. ld 2.42
/// links each of these (probe accept_wild_keywords_in_bodies).
/// GNU ld's EXPRESSION state has no `[` or `]`: it skips them with a
/// warning ("ignoring invalid character `[' in expression"), so that ld
/// 2.42 links each of these (`1 + [ 2 ] * 3` is 7; probe
/// accept_brackets_in_expressions). The name of a section or region in
/// `SIZEOF`, `ADDR`, `ORIGIN` and the like it reads in its SCRIPT state,
/// where `[` and `]` go on with a name (but `[` starts none).
#[test]
fn brackets_in_expressions_are_invalid_characters() {
    const S: &str = "SECTIONS { .text : { *(.text) } }";
    for text in [
        format!("x = [1] + 2; {S}"),
        format!("x = 1 + [ 2 ] * 3; {S}"),
        format!("x = 1 ]; {S}"),
        format!("x = 1; y = x[]; {S}"),
        format!("ASSERT([1], \"m\") {S}"),
        format!("x = DEFINED([y]) ? 1 : 0; {S}"),
        "SECTIONS { .text : { *(.text) x = [1]; } }".to_string(),
        "SECTIONS { .text : { . = ALIGN([4]); *(.text) } }".to_string(),
        "SECTIONS { .text : { *(.text) FILL([0x90]) LONG([1]) } }".to_string(),
        "SECTIONS { .text ALIGN(4) [ : { *(.text) } }".to_string(),
        "SECTIONS { .text [0x100] : { *(.text) } }".to_string(),
        "SECTIONS { .text : AT([0x100]) { *(.text) } }".to_string(),
        "SECTIONS { .text : { *(.text) } =[0x90] }".to_string(),
        "PHDRS { text PT_LOAD FLAGS([5]); }".to_string(),
        "MEMORY { R : ORIGIN = [0x1000], LENGTH = 1M }".to_string(),
    ] {
        assert_no_errors(&text);
        assert!(!parse(&text).invalid_chars().is_empty(), "{text:?}");
    }
    for (text, name) in [
        ("x = SIZEOF(.t[1]);", ".t[1]"),
        ("x = ORIGIN(R[1]) + 1;", "R[1]"),
        ("x = ADDR( .t[1] );", ".t[1]"),
        ("x = SIZEOF([.text);", ".text"),
        ("x = ADDR([.text]);", ".text]"),
    ] {
        assert_no_errors(text);
        let names = node_texts(text, SyntaxKind::NAME_REF);
        assert!(names.iter().any(|n| n == name), "{text:?}: {names:?}");
    }
    // `y[0]` is `y` and `0` for ld, which cannot follow: a syntax error.
    assert!(!parse(&format!("x = 1; y = x[0]; {S}")).errors().is_empty());
    // In patterns, read in the WILD state, `[` and `]` are a character set.
    let text = "SECTIONS { .t : { *(.text[0-9]) } }";
    assert_no_errors(text);
    assert!(parse(text).invalid_chars().is_empty());
}

#[test]
fn keywords_in_section_bodies_are_read_in_the_wild_state() {
    let keywords = [
        "ENTRY",
        "EXTERN",
        "GROUP",
        "HIDDEN",
        "INPUT",
        "LD_FEATURE",
        "NOCROSSREFS",
        "OUTPUT",
        "OUTPUT_ARCH",
        "OUTPUT_FORMAT",
        "PROVIDE",
        "REGION_ALIAS",
        "SEARCH_DIR",
        "STARTUP",
        "TARGET",
    ];
    for keyword in keywords {
        for glued in ["*", "* ", "?", "[", "*?"] {
            let pattern = format!("{keyword}{glued}(.text)");
            for text in [
                format!("SECTIONS {{ .t : {{ {pattern} }} .d : {{ *(.data) }} }}"),
                format!("SECTIONS {{ OVERLAY 0 : {{ .o1 {{ {pattern} }} .o2 {{ *(.b) }} }} }}"),
            ] {
                assert_no_errors(&text);
                assert!(parse(&text).invalid_chars().is_empty(), "{text:?}");
                let sections = node_texts(&text, SyntaxKind::INPUT_SECTION);
                assert_eq!(sections[0], pattern, "{text:?}");
            }
        }
    }
    for skipped in ["|", "%", "<", ">", " | ", "||"] {
        for (item, kind) in [
            ("KEEP{c}(*(.data))", SyntaxKind::KEEP),
            ("PROVIDE{c}(x = 1);", SyntaxKind::PROVIDE),
            ("PROVIDE_HIDDEN{c}(x = 1);", SyntaxKind::PROVIDE),
            ("HIDDEN{c}(x = 1);", SyntaxKind::PROVIDE),
            ("LONG{c}(1)", SyntaxKind::DATA_CMD),
            ("FILL{c}(0x90)", SyntaxKind::FILL_CMD),
        ] {
            let text = format!(
                "SECTIONS {{ .t : {{ {} *(.text) }} }}",
                item.replace("{c}", skipped)
            );
            assert_no_errors(&text);
            assert!(!parse(&text).invalid_chars().is_empty(), "{text:?}");
            assert_eq!(
                count_nodes(&text, kind),
                1,
                "{text:?}\n{}",
                debug_tree(&text)
            );
        }
    }
    // A comment glued to a keyword goes on with the name: `LONG/**/(1)` is
    // a file pattern, and `KEEP/**/(*(.text))` a syntax error.
    let text = "SECTIONS { .t : { LONG/**/(1) *(.text) } }";
    assert_no_errors(text);
    assert_eq!(count_nodes(text, SyntaxKind::DATA_CMD), 0);
    // ld stops with a syntax error at these: `PROVIDE` and `HIDDEN` are
    // keywords there whatever follows.
    for text in [
        "SECTIONS { .t : { KEEP/**/(*(.text)) } }",
        "SECTIONS { .t : { PROVIDE/**/(x = 1); *(.text) } }",
        "SECTIONS { .t : { PROVIDE *(.text) } }",
        "SECTIONS { .t : { HIDDEN *(.text) } }",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

/// After `>`, `AT>` and `:` at the end of an output section, GNU ld reads
/// the name in its SCRIPT state, which skips `[`, `|`, `*` and the like
/// before it with a warning (probe accept_skipped_before_tail_names).
#[test]
fn characters_ld_skips_before_tail_names_are_invalid_characters() {
    for (tail, kind, name) in [
        ("> [RAM", SyntaxKind::REGION_REF, "RAM"),
        (">|RAM", SyntaxKind::REGION_REF, "RAM"),
        ("> %RAM", SyntaxKind::REGION_REF, "RAM"),
        ("> *RAM", SyntaxKind::REGION_REF, "RAM"),
        ("> ?RAM", SyntaxKind::REGION_REF, "RAM"),
        ("> [RAM]", SyntaxKind::REGION_REF, "RAM]"),
        (">RAM AT> [ROM", SyntaxKind::LMA_REGION_REF, "ROM"),
        (">RAM AT>|ROM", SyntaxKind::LMA_REGION_REF, "ROM"),
        (">RAM :[text", SyntaxKind::PHDR_REF, "text"),
        (">RAM : |text", SyntaxKind::PHDR_REF, "text"),
    ] {
        let text = format!("SECTIONS {{ .text : {{ *(.text) }} {tail} }}");
        assert_no_errors(&text);
        assert!(!parse(&text).invalid_chars().is_empty(), "{text:?}");
        let refs = node_texts(&text, kind);
        assert!(refs.iter().any(|r| r.ends_with(name)), "{text:?}: {refs:?}");
    }
}

/// GNU ld's grammar for the arguments of each command (probes
/// accept_command_arguments and reject_command_arguments*): `ENTRY` and
/// the like take one name, `OUTPUT_FORMAT` one or three with commas, the
/// others lists whose commas stand where the grammar says. A comma written
/// right after a name ld reads in its SCRIPT state is part of the name,
/// and a name starts there with a letter, `_`, `.`, `$`, `\`, `/` or `~`
/// (but a `~` alone is the complement operator); `EXTERN` reads its names
/// in the EXPRESSION state.
#[test]
fn command_arguments_are_read_as_ld_reads_them() {
    for text in [
        "ENTRY(_start)",
        "ENTRY(x,)",
        "ENTRY(x,y)",
        "ENTRY(x=)",
        "ENTRY(x:)",
        "ENTRY(x-)",
        "ENTRY(*x)",
        "ENTRY([x)",
        "ENTRY(x |)",
        "ENTRY(/**/x)",
        "ENTRY(x /**/)",
        "ENTRY(\"x\"/**/)",
        "ENTRY(/)",
        "ENTRY(~~)",
        "ENTRY($x)",
        "OUTPUT(o.out)",
        "OUTPUT_FORMAT(\"a\", \"b\", \"c\")",
        "OUTPUT_FORMAT(a ,b ,c)",
        "OUTPUT_FORMAT(a)",
        "NOCROSSREFS()",
        "NOCROSSREFS(.text ,)",
        "NOCROSSREFS(.text , .data ,)",
        "NOCROSSREFS(.text, .data)",
        "NOCROSSREFS(.text/*c*/ .data)",
        "NOCROSSREFS(.text / .data)",
        "NOCROSSREFS(~.text)",
        "HLL()",
        "HLL(x , y)",
        "SYSLIB()",
        "SYSLIB(,x)",
        "SYSLIB(x y)",
        "EXTERN(x y)",
        "EXTERN(x , y)",
        "EXTERN(a~b a/b a.b$c x/)",
        "EXTERN(/**/x)",
        "EXTERN(\"a-b\")",
        "EXTERN(a[b] a] [c)",
        "INPUT(a.o, b.o)",
        "INPUT(a.o,)",
        "GROUP(AS_NEEDED(a.o b.o) c.o)",
        "REGION_ALIAS(\"A\", RAM)",
        "REGION_ALIAS(A ,RAM)",
        "REGION_ALIAS(\"A\",\"RAM\")",
    ] {
        assert!(
            parse(text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
    for text in [
        "ENTRY()",
        "ENTRY(a b)",
        "ENTRY(_start ~)",
        "ENTRY(_start =)",
        "ENTRY(_start <=)",
        "ENTRY(,x)",
        "ENTRY(x ,)",
        "ENTRY(\"x\" y)",
        "ENTRY(\"x\",)",
        "ENTRY(x\"y\")",
        "ENTRY(=x)",
        "ENTRY(-x)",
        "ENTRY(:x)",
        "ENTRY(1x)",
        "ENTRY(~)",
        "ENTRY(x/**/)",
        "ENTRY(x/* c */y)",
        "TARGET(x/**/)",
        "OUTPUT()",
        "SEARCH_DIR(x y)",
        "OUTPUT_ARCH(a b)",
        "LD_FEATURE(a b)",
        "MAP()",
        "OUTPUT_FORMAT()",
        "OUTPUT_FORMAT(a b)",
        "OUTPUT_FORMAT(a, b)",
        "OUTPUT_FORMAT(\"a\" \"b\" \"c\")",
        "OUTPUT_FORMAT(\"a\",\"b\")",
        "OUTPUT_FORMAT(\"a\",\"b\",\"c\",\"d\")",
        "OUTPUT_FORMAT(\"a\",,\"b\",\"c\")",
        "NOCROSSREFS(.text + .data)",
        "NOCROSSREFS(.text - .data)",
        "NOCROSSREFS(.text , , .data)",
        "NOCROSSREFS(,.text)",
        "NOCROSSREFS(~)",
        "NOCROSSREFS(.text =)",
        "HLL(x ,)",
        "HLL(,x)",
        "HLL(~)",
        "SYSLIB(x ,)",
        "SYSLIB(x , , y)",
        "EXTERN()",
        "EXTERN(x,)",
        "EXTERN(,x)",
        "EXTERN(x,,y)",
        "EXTERN(=x)",
        "EXTERN(-x)",
        "EXTERN(a-b)",
        "EXTERN(a:b)",
        "EXTERN(ab=)",
        "EXTERN(~x)",
        "EXTERN(/x)",
        "EXTERN(1)",
        "EXTERN(x/**/)",
        // ld skips `[` there, and then reads the number `1`.
        "EXTERN(a[1])",
        "EXTERN(a[0x1])",
        "INPUT()",
        "GROUP()",
        "INPUT(,a.o)",
        "INPUT(a.o ,)",
        "INPUT(a.o , , b.o)",
        "INPUT(AS_NEEDED())",
        "INPUT(AS_NEEDED(,a.o))",
        "INPUT(AS_NEEDED(a.o ,))",
        "REGION_ALIAS(A, RAM)",
        "REGION_ALIAS(\"A\" RAM)",
        "REGION_ALIAS(\"A\",RAM ,)",
        "REGION_ALIAS(\"A\")",
        "REGION_ALIAS()",
        "REGION_ALIAS(\"A\",,RAM)",
        "REGION_ALIAS(,\"A\",RAM)",
        "REGION_ALIAS(\"A\",RAM x)",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
    // A name ld reads on through a comma is one name.
    assert_eq!(node_texts("ENTRY(x,y)", SyntaxKind::NAME), ["x,y"]);
    assert_eq!(
        node_texts("NOCROSSREFS(.a, .b)", SyntaxKind::NAME),
        [".a,", ".b"]
    );
}

/// GNU ld takes the parts of the tail of an output section in one order,
/// each once: `>region`, `AT>region`, `:phdr`s, `=fill` and a `,`; the
/// tail of a section of an `OVERLAY` has no regions (probes
/// accept_section_tails and reject_section_tail_*).
#[test]
fn section_tails_are_in_the_order_ld_takes() {
    let sections = |tail: &str| format!("SECTIONS {{ .t : {{ *(.text) }} {tail} .u : {{ }} }}");
    let overlay = |tail: &str| {
        format!("SECTIONS {{ OVERLAY : {{ .o1 {{ *(.text) }} {tail} .o2 {{ }} }} >RAM }}")
    };
    for tail in [
        ">RAM AT>ROM :text :data =0x90 ,",
        "> RAM AT > ROM : text = 0",
        "AT >ROM",
        ">RAM, AT>ROM",
        ":text :data",
    ] {
        assert_no_errors(&sections(tail));
    }
    for tail in [":text :data =0", "=0x90", ":text"] {
        assert_no_errors(&overlay(tail));
    }
    for tail in [
        ">RAM > AT>RAM",
        ">RAM >ROM",
        "AT>ROM >RAM",
        "AT>ROM AT>ROM",
        ":text >RAM",
        ":text AT>ROM",
        "=0 :text",
        "=0 AT>ROM",
        "=0 =1",
        ":text =0 :data",
    ] {
        assert!(!parse(&sections(tail)).errors().is_empty(), "{tail:?}");
    }
    for tail in [">RAM", "AT>ROM", ":text >RAM", "=0 :text"] {
        assert!(!parse(&overlay(tail)).errors().is_empty(), "{tail:?}");
    }
}

/// A word that GNU ld's lexer returns as a keyword in the state where it
/// reads a name is no name for it, but a syntax error (probes
/// reject_keyword_as_*): `AT` and `l` in commands, `NOLOAD` in
/// expressions, `KEEP` in section bodies. Glued to more of a name, or
/// quoted, the word is a name.
#[test]
fn keywords_of_lds_lexer_are_no_names() {
    let s = "SECTIONS { .text : { *(.text) } }";
    for text in [
        format!("AT = 1; {s}"),
        format!("l = 0x100; {s}"),
        format!("len = 0x100; {s}"),
        format!("TARGET = 1; {s}"),
        format!("PROVIDE(NEXT = 1); {s}"),
        format!("ENTRY(AT) {s}"),
        format!("ENTRY(SIZEOF_HEADERS) {s}"),
        format!("EXTERN(NOLOAD) {s}"),
        format!("EXTERN(SIZEOF_HEADERS) {s}"),
        format!("{s} x = AT;"),
        format!("{s} x = NOLOAD + 1;"),
        format!("{s} x = ALIGN;"),
        format!("{s} x = DEFINED(NEXT);"),
        format!("{s} x = DEFINED(SIZEOF_HEADERS);"),
        format!("{s} ASSERT(1, NEXT);"),
        format!("{s} ASSERT(1, CONSTANT);"),
        format!("{s} ASSERT(1, SIZEOF_HEADERS);"),
        "SECTIONS { .text : { *(.text) } x = SIZEOF(AT); }".to_string(),
        "SECTIONS { .text : { *(.text) } AT = 1; }".to_string(),
        "SECTIONS { .text : { *(.text) } AT : { *(.data) } }".to_string(),
        "SECTIONS { .text : { *(.text) KEEP = 1; } }".to_string(),
        "SECTIONS { .text : { *(.text) AT = 1; } }".to_string(),
        "SECTIONS { .text : { *(.text) } =NEXT }".to_string(),
        "MEMORY { l : ORIGIN = 0, LENGTH = 1M }".to_string(),
        "PHDRS { AT PT_LOAD; }".to_string(),
        "MEMORY { RAM : ORIGIN = 0, LENGTH = 1M } SECTIONS { .t : { } > AT }".to_string(),
        format!("{s} INSERT AFTER NEXT"),
    ] {
        assert!(!parse(&text).errors().is_empty(), "{text:?}");
    }
    for text in [
        format!("\"AT\" = 1; {s}"),
        format!("NOLOAD = 1; {s}"),
        format!("{s} x = AT/2;"),
        format!("{s} x = SIZEOF_HEADERS;"),
        format!("{s} x = NEXT(4) + BLOCK(4);"),
        format!("{s} x = \"AT\";"),
        format!("{s} ASSERT(1, AT/2);"),
        format!("EXTERN(\"NOLOAD\") {s}"),
        "SECTIONS { .text : { *(.text) l = 1; NEXT = 2; } }".to_string(),
        "SECTIONS { .text : { *(.text) } x = SIZEOF(NOLOAD); }".to_string(),
    ] {
        assert!(
            parse(&text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(&text).errors()
        );
    }
}

/// The first word of an output section's address is the lookahead of
/// GNU ld's parser after the name, read in its SCRIPT state: the keywords
/// of that state (`ENTRY`, `MEMORY`, `o`, `ALIGN` with no `(`, ...) are
/// syntax errors there, and the words that are keywords only in
/// expressions, `NOLOAD`, `COPY`, `DSECT`, `INFO`, `READONLY` and `TYPE`,
/// are names (probes accept_address_word_type_names,
/// reject_address_word_keyword; each word checked with ld 2.42).
#[test]
fn a_one_word_address_is_read_in_the_script_state() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for address in [
        "ENTRY",
        "AFTER",
        "BEFORE",
        "EXTERN",
        "INPUT",
        "MEMORY",
        "SECTIONS",
        "VERSION",
        "o",
        "org",
        "l",
        "len",
        "ALIGN",
        "NEXT",
        "AT",
        "SUBALIGN",
        "ONLY_IF_RW",
        "INCLUDE x",
        "ENTRY + 1",
        "FLOAT",
        "NOFLOAT",
        "INSERT",
        "FORCE_COMMON_ALLOCATION",
    ] {
        assert!(!parse(&section(address)).errors().is_empty(), "{address:?}");
    }
    for address in [
        "NOLOAD",
        "COPY",
        "DSECT",
        "INFO",
        "READONLY",
        "TYPE",
        "NOLOAD + 1",
        "COPY (NOLOAD)",
        "SIZEOF_HEADERS",
        "ALIGN(4)",
        "ALIGN (4)",
        "noload",
        "x",
    ] {
        let text = section(address);
        assert!(
            parse(&text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(&text).errors()
        );
    }
    let text = "SECTIONS { .text NOLOAD : AT(4) { *(.text) } }";
    assert!(
        parse(text).errors().is_empty(),
        "{:?}",
        parse(text).errors()
    );
}

/// Right after a name, `/*` opens no comment in GNU ld's SCRIPT state,
/// where it reads the first word of an output section's address: it reads
/// the `/` on with the name, and the `*` after it in its EXPRESSION state,
/// as a product. So `.text x/* 2 : {` is the address `x/ * 2` (`ld
/// --defsym 'x/=0x2000'` places `.text` at 0x4000; probe
/// accept_address_word_glued_comment, each shape checked with ld 2.42).
#[test]
fn a_comment_glued_to_the_first_word_of_an_address_is_a_product() {
    for (address, name, rest) in [
        ("x/* 2", "x/", "2"),
        ("x/* y", "x/", "y"),
        ("x/* (y)", "x/", "(y)"),
        ("x/*(y)", "x/", "(y)"),
        ("./* 2", "./", "2"),
        ("NOLOAD/* 2", "NOLOAD/", "2"),
        ("BLOCK/* (4)", "BLOCK/", "(4)"),
        ("LOADADDR/* (.a)", "LOADADDR/", "(.a)"),
        ("a-b/* 2", "a-b/", "2"),
        ("~x/* 2", "~x/", "2"),
        // A `:` goes on with the word too, so that `x:/* 2` is `x:/`
        // times 2 (probe accept_address_word_glued_comment).
        ("x:/* 2", "x:/", "2"),
        ("x:/*2", "x:/", "2"),
        ("/a:/* 2", "/a:/", "2"),
        ("x::/* 2", "x::/", "2"),
        ("x-1:/* 2", "x-1:/", "2"),
        ("~x:/* 2", "~x:/", "2"),
        ("x:/* 2 (NOLOAD)", "x:/", "2"),
    ] {
        let text = format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
        let parse = parse(&text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let address = parse
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::SECTION_ADDR)
            .and_then(|n| n.first_child())
            .unwrap();
        assert_eq!(address.kind(), SyntaxKind::BIN_EXPR, "{text:?}");
        let operands: Vec<_> = address.children().map(|n| n.to_string()).collect();
        assert_eq!(operands, [name, rest], "{text:?}");
    }
    // A comment that `*/` closes leaves an operator with nothing after it,
    // a syntax error for ld too.
    for text in [
        "SECTIONS { .text x/* c */ : { *(.text) } }",
        "SECTIONS { .text x:/* c */ : { *(.text) } }",
        // No `:` of the section after the address, or none but in it.
        "SECTIONS { .text x:/* 2 { *(.text) } }",
        "SECTIONS { .text x:/*: { *(.text) } }",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

/// GNU ld's functions are keywords that a `(` follows, which starts their
/// arguments: in an output section's address, `SIZEOF (NOLOAD)` is the
/// size of a section named `NOLOAD`, not `SIZEOF` and a section type
/// (probe accept_address_call_of_type_names, each shape checked with ld
/// 2.42). `NOLOAD` is a keyword where ld reads the argument of `ALIGN`
/// or `DEFINED`, a syntax error there.
#[test]
fn a_parenthesis_after_a_function_in_an_address_starts_its_arguments() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for address in [
        "ORIGIN (NOLOAD)",
        "LENGTH (NOLOAD)",
        "SIZEOF (NOLOAD)",
        "ALIGNOF (NOLOAD)",
        "ADDR (NOLOAD)",
        "LOADADDR (NOLOAD)",
        "SIZEOF (COPY)",
        "1 + SIZEOF (NOLOAD)",
        "SIZEOF (NOLOAD) (NOLOAD)",
    ] {
        let text = section(address);
        let parse = parse(&text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let node = parse.syntax_node();
        let call = node
            .descendants()
            .find(|n| n.kind() == SyntaxKind::CALL_EXPR)
            .unwrap();
        assert!(call.to_string().ends_with("(NOLOAD)") || call.to_string().ends_with("(COPY)"));
        let types = node
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::SECTION_TYPE)
            .count();
        assert_eq!(
            types,
            usize::from(address.ends_with(") (NOLOAD)")),
            "{text:?}"
        );
    }
    for address in ["ALIGN (NOLOAD)", "DEFINED (NOLOAD)", "ABSOLUTE (NOLOAD)"] {
        let text = section(address);
        assert!(!parse(&text).errors().is_empty(), "{text:?}");
    }
}

/// A name such as `.a:b` is that of an output section where a section
/// header follows it; `/*` right after the first word of the address opens
/// no comment for GNU ld 2.42, which links `.a:b x/* (A) : {` as it does
/// `.a:b x/*(A) : {`, which the formatter writes so (fuzz, fix round 4).
#[test]
fn a_comment_glued_to_an_address_hides_no_section_header() {
    for text in [
        "x = 2;\nSECTIONS { .a:b x/* (A) : { *(.text) } }",
        "x = 2;\nSECTIONS { .a:b x/*(A) : { *(.text) } }",
        "x = 2;\nSECTIONS { .a:b x/* 2 : { *(.text) } }",
    ] {
        // (The address `x:y/* (A)` below is a name with a `:` too.)
        let parse = parse(text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let name = parse
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::OUTPUT_SECTION)
            .and_then(|s| s.first_child())
            .unwrap();
        assert_eq!(name.to_string(), ".a:b", "{text:?}");
    }
    for text in [
        "SECTIONS { .text x:y/* (A) : { *(.text) } }",
        "SECTIONS { .text x:y/*(A)\n : { *(.text) } }",
    ] {
        let parse = parse(text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
    }
}

/// In its SCRIPT state, where GNU ld reads the first word of an output
/// section's address, `[` and `]` go on with a name, and `/` alone is a
/// name: `x[1]`, `x[`, `/[1]`, `x[1]/` and `/` are symbols there (probe
/// accept_address_bracket_and_slash_names, each shape checked with ld
/// 2.42), which `[` and `]` are not in an expression.
#[test]
fn brackets_and_a_lone_slash_are_names_in_the_first_word_of_an_address() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for (address, name) in [
        ("x[1]", "x[1]"),
        ("x[", "x["),
        ("x]", "x]"),
        ("a[b]c", "a[b]c"),
        ("/[1]", "/[1]"),
        ("~[", "~["),
        ("x[1] + 1", "x[1]"),
        ("x[1]-1 (NOLOAD)", "x[1]-1"),
        ("x[1]/* 2", "x[1]/"),
        ("/", "/"),
        ("/ (NOLOAD)", "/"),
        ("/ / 2", "/"),
        ("/ * 2", "/"),
    ] {
        let text = section(address);
        let parse = parse(&text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let node = parse.syntax_node();
        let first = node
            .descendants()
            .find(|n| n.kind() == SyntaxKind::NAME_REF)
            .unwrap();
        assert_eq!(first.to_string(), name, "{text:?}");
        let invalid = node
            .descendants_with_tokens()
            .filter(|t| t.kind() == SyntaxKind::ERROR)
            .count();
        assert_eq!(invalid, 0, "{text:?}");
    }
    // `/ 2` is a name and a number, and `[1]` no name: ld skips the `[`.
    assert!(!parse(&section("/ 2")).errors().is_empty());
    assert!(!parse(&section("~")).errors().is_empty());
}

/// Where GNU ld reads commands, in its SCRIPT state, a name starts with
/// `/`, alone too, or with `~` and more of the name: `/ = 1;`, `/a/b = 1;`
/// and `~x = 1;` assign those symbols, at the top level, in `SECTIONS`
/// and in `PROVIDE` (probe accept_slash_and_tilde_names, each shape
/// checked with ld 2.42). `~` alone is an operator there.
#[test]
fn names_that_start_with_a_slash_or_a_tilde_are_assigned() {
    for (text, target) in [
        ("/ = 0x5000;", "/"),
        ("/x = 1;", "/x"),
        ("/a/b = 1;", "/a/b"),
        ("/: = 1;", "/:"),
        ("/ | = 1;", "/"),
        ("~x = 1;", "~x"),
        ("SECTIONS { / = 1; }", "/"),
        ("SECTIONS { /x+1 = 2; }", "/x+1"),
        ("SECTIONS { ~x = 1; }", "~x"),
        ("SECTIONS { .text : { *(.text) } }\n/ = ADDR(.text);", "/"),
        ("PROVIDE(/x = 1);", "/x"),
        ("HIDDEN(/ = 1);", "/"),
        ("PROVIDE(~x = 1);", "~x"),
    ] {
        let parse = parse(text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let assignment = parse
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::ASSIGNMENT)
            .unwrap();
        assert_eq!(
            assignment.first_child().unwrap().to_string(),
            target,
            "{text:?}"
        );
    }
    for text in ["~ = 1;", "/x=1;", "~x=1;", "x = /;"] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

/// GNU ld 2.42 still reads the address of an output section in the
/// syntax of SunOS's linker, `BIND(addr)`, with `BLOCK(align)` after it,
/// whose expression it does not use, and a section type (probe
/// accept_address_bind, each shape checked with ld).
#[test]
fn a_bind_address_is_a_call_and_an_optional_block() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for (address, calls, typed) in [
        ("BIND(0x4000)", 1, false),
        ("BIND (0x4000)", 1, false),
        ("BIND(x)", 1, false),
        ("BIND(0x4000) BLOCK(16)", 2, false),
        ("BIND(0x4000)BLOCK(16)", 2, false),
        ("BIND ( 0x4000 ) BLOCK ( 16 )", 2, false),
        ("BIND(0x4000) (NOLOAD)", 1, true),
        ("BIND(0x4000) BLOCK(16) (NOLOAD)", 2, true),
        ("BIND(0x4000) ()", 1, true),
    ] {
        let text = section(address);
        let parse = parse(&text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let node = parse.syntax_node();
        let address_node = node
            .descendants()
            .find(|n| n.kind() == SyntaxKind::SECTION_ADDR)
            .unwrap();
        let kinds: Vec<_> = address_node.children().map(|n| n.kind()).collect();
        assert_eq!(kinds, vec![SyntaxKind::CALL_EXPR; calls], "{text:?}");
        let types = node
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::SECTION_TYPE)
            .count();
        assert_eq!(types, usize::from(typed), "{text:?}");
    }
    for address in [
        "BIND(0x4000) + 1",
        "BIND(0x4000) BLOCK(16) BLOCK(16)",
        "BIND(0x4000) ALIGN(16)",
        "BIND(0x4000) BLOCK(16) + 1",
    ] {
        let text = section(address);
        assert!(!parse(&text).errors().is_empty(), "{text:?}");
    }
}

/// In its SCRIPT state, where GNU ld reads the first word of an output
/// section's address, `o` and `org` are `ORIGIN`, and `l` and `len` are
/// `LENGTH`: with a `(` after them they are calls, as in `.text o(RAM) :`
/// and `.text org (NOLOAD) :` with a region `NOLOAD` (probe
/// accept_address_origin_abbreviations, each shape checked with ld
/// 2.42). In an expression they are names, which no `(` follows.
#[test]
fn origin_and_length_abbreviations_start_an_address_as_calls() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for (address, call) in [
        ("o(RAM)", "o(RAM)"),
        ("o (RAM)", "o (RAM)"),
        ("org(RAM)", "org(RAM)"),
        ("org (RAM)", "org (RAM)"),
        ("l(RAM)", "l(RAM)"),
        ("len (RAM)", "len (RAM)"),
        ("o (NOLOAD)", "o (NOLOAD)"),
        ("len (NOLOAD)", "len (NOLOAD)"),
        ("o(RAM-2)", "o(RAM-2)"),
        ("o(RAM) + 1", "o(RAM)"),
        ("org(RAM) ? 1 : 2", "org(RAM)"),
    ] {
        let text = section(address);
        let parse = parse(&text);
        assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
        let found = parse
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::CALL_EXPR)
            .unwrap();
        assert_eq!(found.to_string(), call, "{text:?}");
        // The region is a name, as in `ORIGIN(RAM-2)`.
        let arg = found
            .descendants()
            .find(|n| n.kind() == SyntaxKind::ARG_LIST)
            .and_then(|list| list.first_child())
            .unwrap();
        assert_eq!(arg.kind(), SyntaxKind::NAME_REF, "{text:?}");
        let types = parse
            .syntax_node()
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::SECTION_TYPE)
            .count();
        assert_eq!(types, 0, "{text:?}");
        let func = syntax::ast::CallExpr::cast(found).unwrap().func_name();
        let full = if address.starts_with('o') {
            "ORIGIN"
        } else {
            "LENGTH"
        };
        assert_eq!(func, full, "{text:?}");
    }
    assert!(!parse(&section("o")).errors().is_empty());
    // Elsewhere ld reads them as names, which no `(` follows: calls of
    // functions it does not know.
    for text in [
        section("1 + o(RAM)"),
        section("(o(RAM))"),
        section("o(RAM) + l(RAM)"),
        "x = o(RAM);".to_string(),
        "MEMORY { RAM : o = 0, l = 1 }\nSECTIONS { .text 1 : AT(o(RAM)) { *(.text) } }".to_string(),
    ] {
        let parse = parse(&text);
        let names: Vec<_> = parse
            .syntax_node()
            .descendants()
            .filter_map(syntax::ast::CallExpr::cast)
            .map(|call| call.func_name())
            .filter(|name| name != "ORIGIN")
            .collect();
        assert!(!names.is_empty(), "{text:?}");
        assert!(
            names.iter().all(|n| n == "o" || n == "l"),
            "{text:?}: {names:?}"
        );
    }
}

/// In its SCRIPT state, where GNU ld reads the first word of an output
/// section's address, a number is decimal digits, or hexadecimal ones
/// after `0x` or `$`, and a `K` or `M`: in `1fx`, `7o` or `1K2` a name or
/// a number follows it there, a syntax error (probes
/// reject_address_word_digits, accept_address_word_numbers). In
/// parentheses ld reads an expression, where `1fx` is 0x1f.
#[test]
fn a_number_as_the_first_word_of_an_address_is_read_in_the_script_state() {
    let section = |address: &str| format!("SECTIONS {{ .text {address} : {{ *(.text) }} }}");
    for address in [
        "1fx", "7o", "1h", "0b", "1x", "0ABh", "1K2", "0x10g", "1_000", "1fK",
    ] {
        assert!(!parse(&section(address)).errors().is_empty(), "{address:?}");
    }
    for address in [
        "(1fx)", "(7o)", "1+2", "10K", "0x10K", "$10K", "1 + 0ABh", "0x1f",
    ] {
        let text = section(address);
        assert!(
            parse(&text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(&text).errors()
        );
    }
}

/// GNU ld's grammar for input section descriptions (probes
/// accept_input_section_grammar and reject_input_section_*): `KEEP` takes
/// one description; a sorting keyword wraps one pattern, nested only as
/// ld's grammar has it; `EXCLUDE_FILE` takes names and goes before a
/// pattern, inside any sort; a wrapped file pattern needs its section
/// list.
#[test]
fn input_sections_follow_lds_grammar() {
    let body = |items: &str| format!("SECTIONS {{ .t : {{ {items} *(.text) }} }}");
    for items in [
        "KEEP(*(.a .b))",
        "KEEP(SORT(*)(.a))",
        "KEEP(SORT(*)(SORT(.a)))",
        "*(SORT(SORT(.a)))",
        "*(SORT_BY_ALIGNMENT(SORT_BY_NAME(.a)))",
        "*(SORT_BY_ALIGNMENT(SORT_BY_ALIGNMENT(.a)))",
        "*(SORT(EXCLUDE_FILE(a.o) .a))",
        "*(SORT(SORT(EXCLUDE_FILE(a.o) .a)))",
        "*(SORT(SORT(REVERSE(.a))))",
        "*(REVERSE(.a))",
        "*(SORT(REVERSE(.a)))",
        "*(REVERSE(SORT(.a)))",
        "*(REVERSE(SORT_BY_INIT_PRIORITY(.a)))",
        "*(SORT_NONE(REVERSE(.a)))",
        "*(SORT_BY_INIT_PRIORITY(REVERSE(.a)))",
        "*(REVERSE(EXCLUDE_FILE(a.o) .a))",
        "*(SORT(.a) SORT(.b))",
        "*(SORT(SORT(.a)) .b)",
        "*(EXCLUDE_FILE(a.o , b.o) .a)",
        "*(EXCLUDE_FILE(a.o) .a .b)",
        "*(.a , , .b)",
        "*(, .a)",
        "SORT(EXCLUDE_FILE(a.o) *)(.a)",
        "SORT(*)(SORT(.a))",
        "SORT(REVERSE(*))(.a)",
        "SORT_NONE(REVERSE(*))(.a)",
        "SORT_NONE(*)(.a)",
        "REVERSE(*)(.a)",
        "REVERSE(SORT(*))(.a)",
        "SORT(*) (.a)",
        "SORT(CONSTRUCTORS)",
        "SORT_BY_NAME(CONSTRUCTORS)",
        "foo.o",
    ] {
        let text = body(items);
        assert!(
            parse(&text).errors().is_empty(),
            "{items:?}: {:?}",
            parse(&text).errors()
        );
    }
    for items in [
        "KEEP()",
        "KEEP(*(.a) *(.b))",
        "KEEP(: *(foo))",
        "SORT(.a, .b)",
        "*(SORT(.a .b))",
        "*(SORT(.a , .b))",
        "*(SORT(.a ,))",
        "*(SORT(, .a))",
        "*(SORT())",
        "*(SORT(SORT(SORT(.a))))",
        "*(SORT_NONE(SORT(.a)))",
        "*(SORT_BY_INIT_PRIORITY(SORT(.a)))",
        "*(SORT_BY_NAME(SORT_NONE(.a)))",
        "*(SORT(EXCLUDE_FILE(a.o) .a .b))",
        "*(SORT(REVERSE(.a) .b))",
        "*(REVERSE(REVERSE(.a)))",
        "*(REVERSE(SORT(SORT(.a))))",
        "*(SORT(REVERSE(SORT(.a))))",
        "*(REVERSE(SORT_NONE(.a)))",
        "*(REVERSE(SORT_BY_ALIGNMENT(.a)))",
        "*(EXCLUDE_FILE(a.o) SORT(.a))",
        "*(EXCLUDE_FILE(a.o) EXCLUDE_FILE(b.o) .a)",
        "*(EXCLUDE_FILE() .a)",
        "*(EXCLUDE_FILE(a.o))",
        "*(SORT(CONSTRUCTORS))",
        "SORT(a.o b.o)(.text)",
        "SORT(SORT(*))(.a)",
        "SORT_BY_ALIGNMENT(*)(.a)",
        "SORT_BY_INIT_PRIORITY(*)(.a)",
        "EXCLUDE_FILE(a.o) SORT(*)(.a)",
        "EXCLUDE_FILE(a.o) EXCLUDE_FILE(b.o) *(.a)",
        "EXCLUDE_FILE(a.o) *",
        "SORT(*)",
        "REVERSE(*)",
        "SORT(CONSTRUCTORS *)",
        "SORT_NONE(CONSTRUCTORS)",
        "REVERSE(CONSTRUCTORS)",
    ] {
        assert!(!parse(&body(items)).errors().is_empty(), "{items:?}");
    }
}

/// A keyword of GNU ld's WILD state alone is no pattern for it, but a
/// syntax error (probe reject_keyword_as_pattern); glued to more of a
/// pattern, or quoted, it is a pattern.
#[test]
fn keywords_of_the_wild_state_are_no_patterns() {
    let body = |items: &str| format!("SECTIONS {{ .t : {{ {items} *(.text) }} }}");
    for items in [
        "*(KEEP)",
        "*(CONSTRUCTORS)",
        "*(.a FILL)",
        "*(LONG)",
        "*(SORT)",
        "*(INCLUDE)",
        "KEEP *(.a)",
        "EXCLUDE_FILE(KEEP) *(.a)",
        "*(SORT(KEEP))",
        "ASCIZ(\"a\")",
    ] {
        assert!(!parse(&body(items)).errors().is_empty(), "{items:?}");
    }
    for items in [
        "*(KEEP*)",
        "*(.KEEP)",
        "*(\"KEEP\")",
        "*(keep)",
        "*(NOLOAD)",
        "KEEP.o(.a)",
        // `LINKER_VERSION` and `ASCIZ text` are statements of ld 2.42.
        "LINKER_VERSION",
        "LINKER_VERSION;",
        "ASCIZ \"hello\"",
        "ASCIZ hello ;",
    ] {
        let text = body(items);
        assert!(
            parse(&text).errors().is_empty(),
            "{items:?}: {:?}",
            parse(&text).errors()
        );
    }
}

/// In the files of `INPUT`, `GROUP` and `AS_NEEDED`, GNU ld reads the word
/// `AS_NEEDED` alone as its keyword, which wants a `(`: `GROUP(AS_NEEDED)`
/// is a syntax error; glued to more, quoted or nested, it is fine (probes
/// reject_as_needed_alone, accept_as_needed_names).
#[test]
fn as_needed_alone_is_no_file_name() {
    for text in [
        "INPUT(AS_NEEDED(AS_NEEDED))",
        "GROUP(AS_NEEDED)",
        "INPUT(x.o AS_NEEDED)",
        "INPUT(AS_NEEDED x.o)",
        "INPUT(x.o, AS_NEEDED)",
    ] {
        assert_eq!(
            parse(text).errors().len(),
            1,
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
    for text in [
        "INPUT(AS_NEEDED(AS_NEEDED(x.o)))",
        "INPUT(\"AS_NEEDED\")",
        "INPUT(AS_NEEDED.o -lAS_NEEDED AS_NEEDED, x.o)",
    ] {
        assert!(
            parse(text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
}

/// GNU ld wants a section name pattern in the list of an input section
/// description: `*()` is a syntax error; `*(,)` reads the pattern `,`
/// (probes reject_empty_section_list, accept_comma_section_patterns).
#[test]
fn the_list_of_sections_of_a_file_pattern_is_not_empty() {
    let body = |items: &str| format!("SECTIONS {{ .t : {{ {items} }} }}");
    for items in ["*()", "a.o()", "*( )", "KEEP(*())", "SORT(*)()", "*(/**/)"] {
        assert_eq!(
            parse(&body(items)).errors().len(),
            1,
            "{items:?}: {:?}",
            parse(&body(items)).errors()
        );
    }
    for items in [
        "*(,)",
        "*( , .text)",
        "*(.text ,)",
        "*(EXCLUDE_FILE(a.o) .text)",
    ] {
        assert!(parse(&body(items)).errors().is_empty(), "{items:?}");
    }
}

/// Directly in `SECTIONS`, GNU ld takes a `;` only as the end of an
/// assignment: one on its own, after an output section, its tail,
/// `ENTRY(...)`, `ASSERT(...)` or `INCLUDE`, or a second one, is a syntax
/// error (probes reject_semicolon_in_sections, accept_semicolons). At the
/// top level and in section bodies it is not.
#[test]
fn a_semicolon_in_sections_ends_an_assignment_only() {
    for text in [
        "SECTIONS { ; }",
        "SECTIONS { .text : { *(.text) } ; }",
        "MEMORY { RAM : o = 0, l = 1K } SECTIONS { .text : { *(.text) } >RAM; .data : { } }",
        "SECTIONS { .text : { *(.text) } =0x90 ; }",
        "SECTIONS { x = 1;; }",
        "SECTIONS { ENTRY(a); }",
        "SECTIONS { ASSERT(1, \"m\"); }",
        "SECTIONS { INCLUDE e.ld; }",
        "SECTIONS { OVERLAY : { .a { *(.a) } } ; }",
    ] {
        assert_eq!(
            parse(text).errors().len(),
            1,
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
    for text in [
        "SECTIONS { x = 1; PROVIDE(y = 1); HIDDEN(z = 1); . = 4; }",
        "SECTIONS { x = 1, .text : { *(.text) } , }",
        "SECTIONS { .text : { ; *(.text) ; ; } }",
        "ENTRY(a); ; SECTIONS { .text : { *(.text) } } ;",
    ] {
        assert!(
            parse(text).errors().is_empty(),
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
}

/// GNU ld's WILD state reads the longest name it can: a keyword of it with
/// a character of patterns right after it, as `ASCIZ]`, `INCLUDE*e.ld` or
/// `CONSTRUCTORS]`, is a name there, of an input file (probes
/// accept_wild_keyword_glued_patterns, linkfail_wild_keyword_glued_file).
#[test]
fn a_keyword_of_the_wild_state_glued_to_a_pattern_is_a_name() {
    let body = |items: &str| format!("SECTIONS {{ .t : {{ {items} *(.text) }} }}");
    for (items, pattern) in [
        ("ASCIZ]\"x\"", "ASCIZ]"),
        ("INCLUDE*e.ld", "INCLUDE*e.ld"),
        ("INCLUDE?e.ld", "INCLUDE?e.ld"),
        ("CONSTRUCTORS]", "CONSTRUCTORS]"),
        ("LINKER_VERSION]", "LINKER_VERSION]"),
        ("CREATE_OBJECT_SYMBOLS]", "CREATE_OBJECT_SYMBOLS]"),
        ("CONSTRUCTORS+", "CONSTRUCTORS+"),
        ("ASCIZ+\"x\"", "ASCIZ+"),
        ("KEEP*(.a)", "KEEP*"),
    ] {
        let text = body(items);
        let tree = parse(&text);
        assert!(tree.errors().is_empty(), "{items:?}: {:?}", tree.errors());
        let first = tree
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::FILE_PATTERN)
            .map(|n| n.text().to_string());
        assert_eq!(first.as_deref(), Some(pattern), "{items:?}");
    }
}

/// GNU ld reads the text of `ASCIZ` in its WILD state, which skips `|`,
/// `%`, `<` and `>` with a warning ("ignoring invalid character"): it
/// places `x` for `ASCIZ|"x"` (probe accept_asciz_after_skipped_characters).
#[test]
fn the_text_of_asciz_comes_after_what_the_wild_state_skips() {
    let body = |items: &str| format!("SECTIONS {{ .t : {{ {items} *(.text) }} }}");
    for items in [
        "ASCIZ|\"x\"",
        "ASCIZ%\"x\"",
        "ASCIZ<\"x\"",
        "ASCIZ>\"x\"",
        "ASCIZ |\"x\"",
        "ASCIZ %\"x\"",
        "ASCIZ| \"x\"",
        "ASCIZ|\n\"x\"",
        "ASCIZ ||\"x\"",
        "ASCIZ| |x",
    ] {
        let text = body(items);
        assert!(
            parse(&text).errors().is_empty(),
            "{items:?}: {:?}",
            parse(&text).errors()
        );
    }
    // What comes after them must still be a text.
    for items in ["ASCIZ|", "ASCIZ| ;"] {
        let text = format!("SECTIONS {{ .t : {{ {items} }} }}");
        assert_eq!(
            parse(&text).errors().len(),
            1,
            "{items:?}: {:?}",
            parse(&text).errors()
        );
    }
}

/// In a section body GNU ld wants `;` or `,` after `ASSERT(...)`, as after
/// an assignment; elsewhere it does not (probes reject_assert_in_body_unended
/// and accept_assert_separators).
#[test]
fn an_assert_in_a_section_body_ends_with_a_separator() {
    for text in [
        "SECTIONS { .text : { *(.text) ASSERT(1, \"m\"); } }",
        "SECTIONS { .text : { *(.text) ASSERT(1, \"m\"), } }",
        "SECTIONS { ASSERT(1, \"m\") .text : { *(.text) } }",
        "SECTIONS { .text : { *(.text) } ASSERT(1, \"m\") }",
        "ASSERT(1, \"m\") SECTIONS { }",
    ] {
        assert_no_errors(text);
    }
    for text in [
        "SECTIONS { .text : { *(.text) ASSERT(1, \"m\") } }",
        "SECTIONS { .text : { ASSERT(1, \"m\") *(.text) } }",
        "SECTIONS { OVERLAY : { .o1 { *(.text) ASSERT(1, \"m\") } } }",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

/// GNU ld's grammar wants a name, not an expression, as the argument of
/// `DEFINED` and `CONSTANT`, read as it reads names in expressions, and of
/// `ADDR`, `ALIGNOF`, `LENGTH`, `LOADADDR`, `ORIGIN`, `SIZEOF` and the
/// first of `SEGMENT_START`, read as it reads names in commands, so that
/// `a,` is one name there (probes reject_name_argument_* and
/// accept_name_arguments).
#[test]
fn name_arguments_of_functions_are_names() {
    for call in [
        "DEFINED(a-b)",
        "DEFINED((a))",
        "DEFINED(1)",
        "DEFINED(~a)",
        "CONSTANT(a-b)",
        "CONSTANT(1)",
        "CONSTANT((MAXPAGESIZE))",
        "SEGMENT_START(1 , 0)",
        "SEGMENT_START((x), 0)",
        "SEGMENT_START(a, 0)",
        "SEGMENT_START( a, 0)",
        "SEGMENT_START(a,0)",
        "SEGMENT_START(.a=1,0)",
        "SEGMENT_START(MEMORY , 0)",
        "ADDR((.text))",
        "ADDR(1)",
        "ALIGNOF(1)",
        "ORIGIN((a))",
        "LENGTH(1)",
    ] {
        let text = format!("x = {call};");
        assert!(!parse(&text).errors().is_empty(), "{text:?}");
    }
    for call in [
        "DEFINED(\"a\")",
        "DEFINED(a/b)",
        "DEFINED( a )",
        "DEFINED(.)",
        "DEFINED(a~b)",
        "CONSTANT(MAXPAGESIZE)",
        "CONSTANT( \"MAXPAGESIZE\" )",
        "SEGMENT_START(text-segment , 0)",
        "SEGMENT_START(a/b , 0)",
        "SEGMENT_START(NOLOAD , 0)",
        "SEGMENT_START(\"a\", 0)",
        "SEGMENT_START(.a=1 , 0)",
        "SEGMENT_START(a:b , 0)",
        "SEGMENT_START(a ,0)",
        "SIZEOF(.text )",
        "SIZEOF(~a)",
        "ORIGIN(a-b)",
    ] {
        assert_no_errors(&format!("x = {call};"));
    }
}

/// GNU ld reads `$` and hexadecimal digits (and `K` or `M`) as a number
/// where it reads commands and expressions, and hexadecimal digits with a
/// base suffix (`ABh`, `bad`) as one in expressions, unless more of a name
/// follows: `$AB/2` and `ABh/2` are names (probes accept_hex_words,
/// reject_hex_word_*).
#[test]
fn hexadecimal_words_are_numbers_where_ld_reads_them_so() {
    let text = "x = ABh + $1f + $1fK + bad + Dh;";
    assert_no_errors(text);
    assert_eq!(
        node_texts(text, SyntaxKind::LITERAL),
        ["ABh", "$1f", "$1fK", "bad", "Dh"]
    );
    let text = "x = ABh/2 + $AB/2 + $ABx + fooh + $_1 + d + h;";
    assert_no_errors(text);
    assert_eq!(
        node_texts(text, SyntaxKind::NAME_REF),
        ["x", "ABh/2", "$AB/2", "$ABx", "fooh", "$_1", "d", "h"]
    );
    assert_eq!(
        node_texts("SECTIONS { .t $1000 : { } }", SyntaxKind::LITERAL),
        ["$1000"]
    );
    for text in [
        "ABh = 1;",
        "SECTIONS { .t : { $AB = 1; } }",
        "ENTRY(ABh)",
        "VERSION { v { $AB; }; }",
        "INPUT($AB)",
        "x = SIZEOF(bad);",
    ] {
        assert_no_errors(text);
    }
    for text in [
        "$AB = 1;",
        "ENTRY($AB)",
        "PROVIDE($AB = 1);",
        "MEMORY { $AB : ORIGIN = 0, LENGTH = 1 }",
        "SECTIONS { $AB : { } }",
        "EXTERN(ABh)",
        "ASSERT(1, ABh)",
        "x = DEFINED(bad);",
        "INSERT AFTER $AB",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
    // The name meant is read on.
    for text in [
        "MEMORY { $AB : ORIGIN = 0, LENGTH = 1M }",
        "ENTRY($AB)",
        "EXTERN(ABh)",
    ] {
        assert_eq!(parse(text).errors().len(), 1, "{text:?}");
    }
}

/// GNU ld reads the name of a segment as it reads names in commands, on
/// through `:`, `=` and `,` written right after it: `text:x` is one name
/// (probe accept_segment_names_glued).
#[test]
fn a_segment_name_is_read_as_in_commands() {
    for (text, names) in [
        ("PHDRS { text:x PT_LOAD; }", &["text:x"][..]),
        ("PHDRS { text=x PT_LOAD; a,b PT_NULL; }", &["text=x", "a,b"]),
        ("PHDRS { text: PT_LOAD; t-1+= 1; }", &["text:", "t-1+="]),
    ] {
        assert_eq!(parse(text).errors(), [], "{text:?}\n{}", debug_tree(text));
        let found: Vec<String> = parse(text)
            .syntax_node()
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::PHDR)
            .filter_map(|n| n.children().find(|c| c.kind() == SyntaxKind::NAME))
            .map(|n| n.text().to_string())
            .collect();
        assert_eq!(found, names, "{text:?}");
    }
}

/// GNU ld reads a segment type as an expression, where the `/` of a
/// comment written right after a name goes on with the name: `PT_LOAD/*
/// c */` is `PT_LOAD/ * c * /`, a syntax error; so is `FLAGS/` (probes
/// reject_segment_type_glued_comment, reject_segment_flags_glued_comment).
#[test]
fn a_comment_glued_to_a_segment_type_is_no_comment() {
    for text in [
        "PHDRS { p PT_LOAD/* c */; }",
        "PHDRS { p PT_LOAD FLAGS/**/(5); }",
        "PHDRS { p PT_LOAD FILEHDR/**/ PHDRS; }",
        // The name, read as in commands, takes in the `/` too (probe
        // reject_segment_name_glued_comment).
        "PHDRS { text/**/ PT_LOAD; }",
        "PHDRS { text/* c */ PT_LOAD; }",
    ] {
        assert_eq!(
            parse(text).errors().len(),
            1,
            "{text:?}: {:?}",
            parse(text).errors()
        );
    }
    for text in [
        "PHDRS { text /**/ PT_LOAD; \"data\"/**/ PT_LOAD; }",
        "PHDRS { p PT_LOAD /* c */; }",
        "PHDRS { p \"PT_LOAD\"/**/ FILEHDR /**/; }",
        "PHDRS { p (PT_LOAD)/**/ FLAGS(5)/**/; }",
    ] {
        assert_no_errors(text);
    }
}

/// GNU ld reads the first word of a section address as it reads names in
/// commands, on through `:`: in `.t x: {` the address is `x:` and the `:`
/// is missing, a syntax error (probes reject_section_address_glued_colon,
/// accept_section_address_colons), also where the word starts with `/`
/// (probes reject_address_slash_name_glued_colon,
/// accept_address_slash_names_before_the_colon).
/// Where no `:` of the section follows an address word that starts with
/// `/` and holds a `:`, as in `.t /a: {`, GNU ld reads that word as the
/// address and stops with a syntax error at the `{`, as for `.t x: {`
/// (probe reject_address_slash_name_glued_colon): one error, which says
/// so, and the rest reads as meant.
#[test]
fn a_slash_address_word_glued_to_its_colon_is_one_error() {
    for (text, word) in [
        ("SECTIONS { .t /a: { *(.text) } }", "/a:"),
        ("SECTIONS { .t /: { *(.text) } }", "/:"),
        ("SECTIONS { .t x: { *(.text) } }", "x:"),
    ] {
        let parse = parse(text);
        let messages: Vec<_> = parse.errors().iter().map(|e| e.message.as_str()).collect();
        let expected = format!(
            "ld reads `{word}` as one name, the start of the address, and stops with a \
             syntax error; write a space before `:`"
        );
        assert_eq!(
            messages,
            [expected.as_str()],
            "{text:?}\n{}",
            debug_tree(text)
        );
        let sections = node_texts(text, SyntaxKind::OUTPUT_SECTION);
        assert_eq!(sections.len(), 1, "{text:?}\n{}", debug_tree(text));
    }
}

#[test]
fn a_colon_glued_to_a_section_address_is_part_of_it() {
    for text in [
        "SECTIONS { .t x: { } }",
        "SECTIONS { .t x-1: { } }",
        "SECTIONS { .t x:{ } }",
        "SECTIONS { .t ~x: { } }",
        "SECTIONS { .t /a: { } }",
        "SECTIONS { .t /a:: { } }",
        "SECTIONS { .t /: { } }",
        "SECTIONS { .t /a:(4) : { } }",
        "SECTIONS { .t /a: ? 4 : 0 { } }",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
    for text in [
        "SECTIONS { .t x : { } }",
        "SECTIONS { .t 0x10: { } }",
        "SECTIONS { .t (x): { } }",
        "SECTIONS { .t ALIGN(4): { } }",
        "SECTIONS { .t x (NOLOAD): { } }",
        "SECTIONS { .t \"x\": { } }",
        // With the `:` of the section after it, the address is the symbol
        // `x:` (ld: "non constant or forward reference address
        // expression", unless an input defines `x:`).
        "SECTIONS { .t x: : { } }",
        "SECTIONS { .t x-1: (NOLOAD) : { } }",
        "SECTIONS { .t /a: (NOLOAD) : { } }",
        "SECTIONS { .t /a:\n : { } }",
        "SECTIONS { .t /a: + 4 : { } }",
        "SECTIONS { .t /a: ? 4 : 0 : { } }",
    ] {
        assert_no_errors(text);
    }
    for (text, name) in [
        ("SECTIONS { .t x: : { } }", "x:"),
        ("SECTIONS { .t /a: : { } }", "/a:"),
        ("SECTIONS { .t /a:: : { } }", "/a::"),
        ("SECTIONS { .t /a:b: : { } }", "/a:b:"),
        ("SECTIONS { .t /: : { } }", "/:"),
    ] {
        assert_no_errors(text);
        assert_eq!(
            node_texts(text, SyntaxKind::NAME_REF),
            [name],
            "{}",
            debug_tree(text)
        );
    }
}

#[test]
fn characters_ld_skips_in_commands_are_invalid_characters() {
    for shape in COMMAND_STATE_SHAPES {
        for skipped in SKIPPED_IN_COMMANDS {
            let text = shape.replace("{c}", skipped);
            let p = parse(&text);
            assert_eq!(p.errors(), [], "{text:?}\n{}", debug_tree(&text));
            // `x *= 1;` and `x <<= 1;` are assignments with operators.
            let operator = ["x *=", "x |=", "x &=", "x ^=", "x <<="]
                .iter()
                .any(|op| text.starts_with(op));
            assert_eq!(p.invalid_chars().is_empty(), operator, "{text:?}");
            assert_eq!(p.syntax_node().text().to_string(), text);
        }
    }
    // After the name of an overlay section, ld reads the `{` in its WILD
    // state, which skips `|`, `%`, `<` and `>`.
    for skipped in ["|", "%", "<", ">", "<<", "||"] {
        let text = format!("SECTIONS {{ OVERLAY 0x2000 : {{ .o1 {skipped} {{ *(.a) }} }} }}");
        let p = parse(&text);
        assert_eq!(p.errors(), [], "{text:?}\n{}", debug_tree(&text));
        assert!(!p.invalid_chars().is_empty(), "{text:?}");
    }
    // In its EXPRESSION state, ld reads them as operators: in `ASSERT`, in
    // `EXTERN` and after an expression, as between two memory regions,
    // they are syntax errors (probe reject_operator_in_extern), and so is
    // `*` after the name of an overlay section, where ld's WILD state
    // reads a name.
    for skipped in ["*", "|", "%", "<", "&", "^", "?"] {
        for shape in [
            "ASSERT {c} (1, m)",
            "EXTERN(a {c} b)",
            "MEMORY { R : ORIGIN = 0, LENGTH = 1 {c} S : ORIGIN = 2, LENGTH = 1 }",
            "SECTIONS { OVERLAY {c} 0x2000 : { .o1 { *(.a) } } }",
        ] {
            let text = shape.replace("{c}", skipped);
            assert!(!parse(&text).errors().is_empty(), "{text:?}");
        }
    }
    assert!(!parse("SECTIONS { OVERLAY 0 : { .o1 * { *(.a) } } }")
        .errors()
        .is_empty());
}

#[test]
fn hash_comments_run_to_the_end_of_the_line() {
    for text in [
        "# 1 \"link.ld.S\"\n# 1 \"<built-in>\"\nENTRY(main)",
        "x = 1 + # 2 junk ) (\n 3;",
        "SECTIONS # a comment\n{\n .text#x\n : { *(.te#xt\n) } # c\n}",
        "MEMORY { RAM (rx#w\n) : ORIGIN = 0, LENGTH = 1K }",
        "VERSION { # c\n V1 { global: foo#bar\n; local: *; }; }",
        "ENTRY(main) # no line break at the end",
    ] {
        assert_no_errors(text);
    }
}

#[test]
fn unterminated_comment_reports_once() {
    assert_eq!(parse("ENTRY(a) /* x").errors().len(), 1);
}

/// GNU ld reads a `"` that no `"` follows as a character that starts no
/// token: it skips it with "ignoring invalid character" and reads on
/// (probe accept_unclosed_quote).
#[test]
fn unclosed_quote_is_an_invalid_character() {
    let text = "abc = 1;\nx = \"abc;\nSECTIONS { .text : { *(.text) } }\n";
    let p = parse(text);
    assert_eq!(p.errors(), [], "{}", debug_tree(text));
    assert_eq!(p.invalid_chars().len(), 1);
    assert_eq!(&text[p.invalid_chars()[0]], "\"");
    assert_eq!(count_nodes(text, SyntaxKind::OUTPUT_SECTION), 1);
    // In every mode, and where a string goes on through lines, it is
    // closed by the next `"`.
    for text in [
        "SECTIONS { .t : { *(\"a) } }",
        "INPUT(\"a.o)",
        "VERSION { V { global: \"a; }; }",
    ] {
        let p = parse(text);
        assert_eq!(p.errors(), [], "{}", debug_tree(text));
        assert_eq!(p.invalid_chars().len(), 1, "{text:?}");
    }
    assert_no_errors("x = \"a\nb\"; ENTRY(_start)");
    // A `"` in a comment is part of it.
    assert!(parse("x = 1; /* \" */").invalid_chars().is_empty());
    // What follows is read as if the `"` were not there.
    let p = parse("x = \"abc");
    let messages: Vec<_> = p.errors().iter().map(|e| e.message.as_str()).collect();
    assert_eq!(messages, ["expected `;`"]);
    let p = parse("REGION_ALIAS(\"abc");
    let messages: Vec<_> = p.errors().iter().map(|e| e.message.as_str()).collect();
    assert_eq!(messages, ["expected `)`"]);
}

#[test]
fn never_panics_fuzz() {
    for s in [
        "(",
        ")",
        "{",
        "}",
        "=",
        "SECTIONS {",
        "MEMORY { A :",
        "\u{0}",
    ] {
        parse(s);
    }
}

/// The text of the `NAME` of each `OUTPUT_SECTION` of `text`, a script.
fn output_section_names(text: &str) -> Vec<String> {
    parse(text)
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::OUTPUT_SECTION)
        .filter_map(|n| n.children().find(|c| c.kind() == SyntaxKind::NAME))
        .map(|n| n.text().to_string())
        .collect()
}

#[test]
fn characters_before_a_section_line_in_a_body_are_reported() {
    // GNU ld 2.42 stops with a syntax error at the line of `t : {` in each
    // of these (probes reject_skipped_char_before_section_*): the next
    // output section cannot start in a section body. The `|`, `%`, `<` and
    // `>` before it are skipped with a warning "ignoring invalid
    // character", the others start names or operators. The parser used to
    // loop for ever on the ones ld skips, which start a token where
    // commands are read but none in a section body.
    let mut texts = vec![
        (FragmentKind::OutputSectionBody, "x\n|t:{".to_string()),
        (
            FragmentKind::Script,
            "SECTIONS { .a : {\n|t : { } } }".to_string(),
        ),
    ];
    for c in ["|", "&", "^", "<", ">", "!", "?", "%", "+", "-", "="] {
        for text in [
            format!("SECTIONS {{ .a : {{\n{c}t : {{ }} }} }}"),
            format!("SECTIONS {{ .a : {{ *(.a)\n{c}.t : {{ *(.b) }} }} }}"),
            format!("SECTIONS {{ .a : {{ *(.a)\n  {c} .t : {{ *(.b) }} }} }}"),
            format!("SECTIONS {{ .a : {{ *(.a)\n{c}\n.t : {{ *(.b) }} }}\n}}"),
        ] {
            texts.push((FragmentKind::Script, text));
        }
        texts.push((FragmentKind::OutputSectionBody, format!("x\n{c}t:{{")));
    }
    for (kind, text) in texts {
        let parse = parse_fragment(&text, kind);
        assert_eq!(parse.syntax_node().text().to_string(), text);
        assert!(!parse.errors().is_empty(), "{text:?}");
    }
    // Where ld skips the character, the line after it still starts the
    // next section, as where the character is one ld skips everywhere.
    for c in ["|", "%", "<", ">", "@"] {
        let text = format!("SECTIONS {{ .a : {{ *(.a)\n{c}.t : {{ *(.b) }} }} }}");
        assert_eq!(output_section_names(&text), [".a", ".t"], "{text:?}");
    }
}

#[test]
fn body_lines_lexed_apart_before_a_section_line_are_reported() {
    // Where commands and a section body lex a line apart, the next section
    // on a line of its own ends the body in both: around a `/*` that opens
    // a comment in one but goes on with a pattern in the other, as in
    // `b-/*:{`, or after names GNU ld reads as input files, as `_etext=.`
    // with no `;`. ld stops with a syntax error at each (probe
    // reject_file_names_before_section_line). The parser used to loop for
    // ever on these, which fuzzing found.
    for text in [
        "t\n//*:{",
        "t\nb-/*:{",
        "c\nb/* :{",
        ")\nb/* :{",
        "y=\n.:{",
        "0>\nb:{",
        "/\n>b:{",
    ] {
        let parse = parse_fragment(text, FragmentKind::OutputSectionBody);
        assert_eq!(parse.syntax_node().text().to_string(), text);
        assert!(!parse.errors().is_empty(), "{text:?}");
    }
    for text in [
        "SECTIONS { .a : { t\n//*:{ } } }",
        "SECTIONS { .a : { t\nb-/*:{ } } }",
        "SECTIONS { .a : { c\nb/* :{ } } }",
        "SECTIONS { .a : { y=\n.b : { } } }",
        "SECTIONS { .a : { *(.a)\n  lib-1/*.o\t?\r.b : { } } }",
        "SECTIONS {\n  .a : {\n    x =1\n  .b : { *(.b) }\n} }",
    ] {
        let parse = parse(text);
        assert_eq!(parse.syntax_node().text().to_string(), text);
        assert!(!parse.errors().is_empty(), "{text:?}");
    }
    let text = "SECTIONS {\n  .a : {\n    _etext=.\n  .b : { *(.b) }\n} }";
    assert!(!parse(text).errors().is_empty());
    assert_eq!(output_section_names(text), [".a", ".b"]);
}

#[test]
fn comment_glued_to_files_before_a_section_line() {
    // In a section body, GNU ld reads `x/*` as a file name pattern, and so
    // does the server: lexed as ld lexes section bodies, the line reads as
    // an output section, `x/*` and `.a`, with its `:` and `{`. Lexed as
    // commands, it reads as an assignment, `x = 5;`, behind a comment. The
    // body ends there, as at any section line, and the line is parsed
    // again where the body ended. ld 2.42 stops with a syntax error on
    // each of these (checked).
    let mut texts = vec!["SECTIONS { .t : {\nx/* .a : { */ = 5;\n} }\n".to_string()];
    for name in ["x", "lib", "t.o", "x.o"] {
        for comment in [
            " .a : { ",
            " .a 0 : { ",
            " a : { ",
            " .a : { *(.b ",
            " .a :{ ",
            " x : {} ",
        ] {
            for end in [";", ""] {
                texts.push(format!(
                    "SECTIONS {{ .text : {{ *(.text) }}\n .t : {{\n{name}/*{comment}*/ = 5{end}\n}} }}\n"
                ));
            }
        }
    }
    for text in texts {
        for kind in [FragmentKind::Script, FragmentKind::OutputSectionBody] {
            let p = parse_fragment(&text, kind);
            assert_eq!(p.syntax_node().text().to_string(), text, "{kind:?}");
            assert!(!p.errors().is_empty(), "{text:?}");
        }
    }
}

#[test]
fn characters_ld_skips_at_the_start_of_body_items() {
    // GNU ld 2.42 links each of these, warning "ignoring invalid character"
    // for the `|`, `%`, `<` and `>`, which start no token in a section body
    // (its WILD state), and reads what follows them as if they were not
    // there: `x` is defined in `|x = 1;` (probe
    // accept_body_item_skipped_operator_chars).
    for (text, kind) in [
        ("SECTIONS { .a : { | } }", None),
        ("SECTIONS { .a : { % } }", None),
        ("SECTIONS { .a : { < } }", None),
        ("SECTIONS { .a : { > } }", None),
        ("SECTIONS { .a : { || } }", None),
        ("SECTIONS { .a : { << } }", None),
        (
            "SECTIONS { .a : { %%%% *(.text) } }",
            Some(SyntaxKind::INPUT_SECTION),
        ),
        ("SECTIONS { .a : { |; } }", None),
        ("SECTIONS { .a : { |\n} }", None),
        ("SECTIONS { .a : { *(.text)\n  | } }", None),
        (
            "SECTIONS { .a : { |KEEP(*(.text)) } }",
            Some(SyntaxKind::KEEP),
        ),
        (
            "SECTIONS { .a : { >PROVIDE(y = 1); } }",
            Some(SyntaxKind::PROVIDE),
        ),
        (
            "SECTIONS { .a : { |x = 1; } }",
            Some(SyntaxKind::ASSIGNMENT),
        ),
        (
            "SECTIONS { .a : { <*(.text) } }",
            Some(SyntaxKind::INPUT_SECTION),
        ),
        ("SECTIONS { .a : { |LONG(1) } }", Some(SyntaxKind::DATA_CMD)),
    ] {
        assert_no_errors(text);
        let parse = parse(text);
        assert!(!parse.invalid_chars().is_empty(), "{text:?}");
        if let Some(kind) = kind {
            assert!(
                has_node(&parse.syntax_node(), kind),
                "{text:?}: no {kind:?}"
            );
        }
    }
    // Right after a name, a comment goes on with it in the WILD state, as
    // in `x/**/`, which ld reads as one name: nothing is skipped before
    // the `>` then, and the parser still gets on.
    for text in ["INCLUDE/**/>", "x/**/>", "x/*c*/|", "KEEP/**/%"] {
        let parse = parse_fragment(text, FragmentKind::OutputSectionBody);
        assert_eq!(parse.syntax_node().text().to_string(), text);
    }
    // ld stops with a syntax error where what follows is no item, as the
    // `=` of `<=` is not.
    for text in [
        "SECTIONS { .a : { <= } }",
        "SECTIONS { .a : { >= 1; } }",
        "SECTIONS { .a : { %= } }",
        "SECTIONS { .a : { |= } }",
        "SECTIONS { .a : { <<= } }",
        "SECTIONS { .a : { |.t : { } } }",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

/// Scripts and a section body of the shapes written in real scripts, and
/// the kinds of file to parse them as, for
/// [`punctuation_at_line_starts_never_stops_the_parser`].
const LINE_SHAPES: &[(&str, &[FragmentKind])] = &[
    (
        "MEMORY\n{\n  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K\n  \
         RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K\n}\n\
         SECTIONS\n{\n  .isr_vector : ALIGN(4)\n  {\n    KEEP(*(.isr_vector))\n  } >FLASH\n  \
         .text :\n  {\n    *(.text*)\n    . = ALIGN(4);\n    _etext = .;\n  } >FLASH\n  \
         .data : AT(_etext)\n  {\n    _sdata = .;\n    *(.data*)\n  } >RAM\n  \
         /DISCARD/ : { *(.comment) }\n}\n",
        SCRIPT_KINDS,
    ),
    (
        "SECTIONS\n{\n  \
         PROVIDE (__executable_start = SEGMENT_START(\"text-segment\", 0x400000));\n  \
         .init           :\n  {\n    KEEP (*(SORT_NONE(.init)))\n  }\n  \
         .ctors          :\n  {\n    KEEP (*crtbegin.o(.ctors))\n    \
         KEEP (*(EXCLUDE_FILE (*crtend.o *crtend?.o ) .ctors))\n  }\n  \
         .bss            :\n  {\n   *(COMMON)\n   . = ALIGN(. != 0 ? 64 / 8 : 1);\n  }\n}\n",
        SCRIPT_KINDS,
    ),
    (
        "PHDRS\n{\n  text PT_LOAD FILEHDR PHDRS;\n}\nSECTIONS\n{\n  \
         OVERLAY 0x1000 : AT(0x4000)\n  {\n    .a { a.o(.text) }\n  } >RAM :text\n  \
         .data : { *(.data) LONG(1) FILL(0x90) } :text =0\n}\n\
         VERSION\n{\n  V1 {\n    global: foo;\n    local: *;\n  };\n}\n",
        SCRIPT_KINDS,
    ),
    (
        "  *(.text)\n  . = ALIGN(4);\n  KEEP(*(.init))\n  x = 1;\n  \
         INPUT_SECTION_FLAGS(SHF_ALLOC) *(.a)\n  SORT_BY_NAME(*)(.b)\n  CONSTRUCTORS\n  \
         .t : { *(.t) }\n",
        &[
            FragmentKind::Script,
            FragmentKind::MemoryBody,
            FragmentKind::SectionsBody,
            FragmentKind::OutputSectionBody,
        ],
    ),
];

/// A whole script, and the same as included in a section body, where most
/// of it is reported and parsed as outside of it.
const SCRIPT_KINDS: &[FragmentKind] = &[FragmentKind::Script, FragmentKind::OutputSectionBody];

#[test]
fn punctuation_at_line_starts_never_stops_the_parser() {
    // Each ASCII punctuation character, and some operators made of two,
    // written at the start of each line and after its indentation. The
    // parser must end (in debug builds, a loop that goes on without
    // consuming anything panics) and keep the text.
    let mut inserts: Vec<String> = (b'!'..=b'~')
        .filter(u8::is_ascii_punctuation)
        .map(|b| char::from(b).to_string())
        .collect();
    inserts.extend(["||", "<<", ">>", "<=", ">=", "%="].map(String::from));
    for &(shape, kinds) in LINE_SHAPES {
        let mut starts = Vec::new();
        for line in shape.split_inclusive('\n') {
            let at = line.as_ptr() as usize - shape.as_ptr() as usize;
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            starts.push(at);
            if indent > 0 {
                starts.push(at + indent);
            }
        }
        for &at in &starts {
            for insert in &inserts {
                let text = format!("{}{insert}{}", &shape[..at], &shape[at..]);
                for &kind in kinds {
                    let parse = parse_fragment(&text, kind);
                    assert_eq!(parse.syntax_node().text().to_string(), text, "{kind:?}");
                }
            }
        }
    }
}

#[test]
fn comments_after_the_first_word_never_stop_the_parser() {
    // A comment written right after the first word of each line, which
    // GNU ld's WILD state reads on into in a section body: what it holds,
    // such as the start of an output section, is part of a name there, and
    // a comment elsewhere. The parser must end (in debug builds, a loop
    // that goes on without consuming anything panics) and keep the text.
    let comments = [
        "/**/",
        "/* c */",
        "/* .a : { */",
        "/*:{*/",
        "/* x : {} */",
        "/* .a : { *(.b */",
        "/*\n.a : {\n*/",
    ];
    let word_char = |c: char| c.is_ascii_alphanumeric() || "._$\\".contains(c);
    for &(shape, kinds) in LINE_SHAPES {
        for line in shape.split_inclusive('\n') {
            let start = line.as_ptr() as usize - shape.as_ptr() as usize;
            let word = line.trim_start_matches([' ', '\t']);
            let at = start
                + (line.len() - word.len())
                + (word.len() - word.trim_start_matches(word_char).len());
            for comment in comments {
                let text = format!("{}{comment}{}", &shape[..at], &shape[at..]);
                for &kind in kinds {
                    let parse = parse_fragment(&text, kind);
                    assert_eq!(parse.syntax_node().text().to_string(), text, "{kind:?}");
                }
            }
        }
    }
}

#[test]
fn every_top_level_command_parses_without_errors() {
    for s in [
        "ENTRY(main)",
        "INCLUDE memory.ld",
        "INCLUDE \"memory.ld\"",
        "INPUT(a.o b.o, -lc)",
        "GROUP(libc.a AS_NEEDED(libm.so, libdl.so))",
        "OUTPUT(firmware.elf)",
        // Unquoted, `=/usr/lib` is a syntax error for GNU ld 2.42.
        "SEARCH_DIR(\"=/usr/local/lib\"); SEARCH_DIR(/usr/lib)",
        "STARTUP(crt0.o)",
        "OUTPUT_FORMAT(elf32-littlearm)",
        "OUTPUT_FORMAT(\"elf32-littlearm\", \"elf32-bigarm\", \"elf32-littlearm\")",
        "OUTPUT_ARCH(arm) OUTPUT_ARCH(i386:x86-64)",
        "TARGET(binary)",
        "REGION_ALIAS(\"REGION_TEXT\", ROM)",
        "EXTERN(a b, c)",
        "FORCE_COMMON_ALLOCATION INHIBIT_COMMON_ALLOCATION FORCE_GROUP_ALLOCATION",
        "INSERT AFTER .text",
        "INSERT BEFORE .data;",
        "NOCROSSREFS(.text .data)",
        "NOCROSSREFS()",
        "NOCROSSREFS_TO(.text, .data)",
        "LD_FEATURE(\"SANE_EXPR\")",
        "ASSERT(_stack, \"no stack\")",
        "ASSERT(_stack, \"no stack\");",
        "a = 1; b += a, c <<= 2; d ^= 0x10;",
        "PROVIDE(a = 1); PROVIDE_HIDDEN(b = a); HIDDEN(c = 2);",
        ";;",
    ] {
        assert_no_errors(s);
    }
}

#[test]
fn assignment_and_assert_nodes() {
    let root = parse("x = 1; PROVIDE(y = x); ASSERT(x, \"m\")").syntax_node();
    assert!(has_node(&root, SyntaxKind::ASSIGNMENT));
    assert!(has_node(&root, SyntaxKind::PROVIDE));
    assert!(has_node(&root, SyntaxKind::ASSERT_CMD));
}

/// GNU ld reads the message of `ASSERT(exp, message)` as one name of its
/// EXPRESSION state, or a quoted string (`ASSERT '(' exp ',' NAME ')'`):
/// `a/2` and `a~b` are messages, `a-b` and `1` syntax errors (probes
/// accept_bare_assert_messages and reject_assert_message_expression).
#[test]
fn bare_assert_messages_are_one_name() {
    for (text, message) in [
        ("a = 1; ASSERT(1, a/2);", "a/2"),
        ("ASSERT(1, stack_overflow)", "stack_overflow"),
        ("x = ASSERT(1, a~b);", "a~b"),
        ("SECTIONS { .t : { . = ASSERT(1, $x.y); } }", "$x.y"),
        ("ASSERT(1, \"m\")", "\"m\""),
        // ld's EXPRESSION state reads `/DISCARD/` as a name too.
        ("ASSERT(1, /DISCARD/);", "/DISCARD/"),
        ("SECTIONS { .t : { ASSERT(1, /DISCARD/); } }", "/DISCARD/"),
    ] {
        assert_no_errors(text);
        assert_eq!(
            node_texts(text, SyntaxKind::LITERAL).last().unwrap(),
            message
        );
        assert!(
            !node_texts(text, SyntaxKind::NAME_REF).contains(&message.to_string()),
            "{text:?}"
        );
    }
    for text in [
        "ASSERT(1, 1);",
        "ASSERT(1, a-b);",
        "ASSERT(1, a - b);",
        "ASSERT(1, (a));",
        "ASSERT(1, -a);",
        "x = ASSERT(1, a+b);",
        // ld reads `a/` and stops at the `*`.
        "ASSERT(1, a/**/);",
        "ASSERT(1, /DISCARD/x);",
        "ASSERT(1, /DISCARD);",
        "ASSERT(1, /x);",
    ] {
        assert!(!parse(text).errors().is_empty(), "{text:?}");
    }
}

#[test]
fn block_commands_wrap_balanced_bodies() {
    for (text, kind) in [
        (
            "MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K }",
            SyntaxKind::MEMORY_CMD,
        ),
        (
            "SECTIONS { .text : { *(.text*) } > FLASH }",
            SyntaxKind::SECTIONS_CMD,
        ),
        (
            "PHDRS { text PT_LOAD FILEHDR PHDRS; }",
            SyntaxKind::PHDRS_CMD,
        ),
        (
            "VERSION { V1 { global: foo; local: *; }; }",
            SyntaxKind::VERSION_CMD,
        ),
    ] {
        assert_no_errors(text);
        assert!(has_node(&parse(text).syntax_node(), kind), "{text}");
    }
}

#[test]
fn unclosed_block_reports_once() {
    assert_eq!(parse("SECTIONS { .text : {").errors().len(), 1);
}

#[test]
fn unclosed_arg_list_recovers_at_next_command() {
    let text = "ENTRY(main\nOUTPUT_ARCH(arm)";
    let p = parse(text);
    assert_eq!(p.errors().len(), 1, "{}", debug_tree(text));
    let commands = p
        .syntax_node()
        .children()
        .filter(|n| n.kind() == SyntaxKind::COMMAND)
        .count();
    assert_eq!(commands, 2);
}

#[test]
fn garbage_run_is_one_error_node() {
    let text = "foo bar { baz; } ENTRY(main)";
    let p = parse(text);
    assert_eq!(p.errors().len(), 1, "{}", debug_tree(text));
    assert!(has_node(&p.syntax_node(), SyntaxKind::ERROR_NODE));
    assert!(has_node(&p.syntax_node(), SyntaxKind::COMMAND));
}

#[test]
fn stray_closing_brace_is_reported() {
    let p = parse("} ENTRY(main)");
    assert_eq!(p.errors().len(), 1);
    assert!(has_node(&p.syntax_node(), SyntaxKind::COMMAND));
}

#[test]
fn snapshot_expr_precedence() {
    check(
        "expr_precedence",
        "x = 1 + 2 * 3 << 1 == 14 ? a : b;\n\
         y = ALIGN(., 8) - ADDR(.text);\n\
         z = -~!1;\n\
         w = (a);\n\
         v = a ? b : c ? d : e;\n\
         u = CONSTANT(MAXPAGESIZE) | a & b ^ c || d && e;\n\
         . = SEGMENT_START(\"text\", 0x400000);\n",
    );
}

#[test]
fn binary_minus_in_expr() {
    assert!(debug_tree("a = b-c;").contains("BIN_EXPR"));
}

#[test]
fn missing_operand_recovers() {
    assert_eq!(parse("a = 1 + ;").errors().len(), 1);
}

#[test]
fn legacy_commands_parse() {
    for s in [
        "MAP(file.map) HLL() SYSLIB() FLOAT NOFLOAT",
        "MAP(a) FLOAT;",
    ] {
        assert_no_errors(s);
    }
}

#[test]
fn keyword_names_in_arg_lists_are_names() {
    for s in [
        "EXTERN(MEMORY)",
        "INPUT(INSERT)",
        "INPUT(a FORCE_COMMON_ALLOCATION, b)",
    ] {
        assert_no_errors(s);
        assert_eq!(
            parse(s).syntax_node().children().count(),
            1,
            "{}",
            debug_tree(s)
        );
    }
}

#[test]
fn keyword_named_symbol_assignment() {
    // ld 2.42 links these: none of the words is a keyword of its SCRIPT
    // state (`HIDDEN = 5;` and `ENTRY = 1;` are syntax errors).
    for s in ["NOLOAD = 5;", "FILEHDR = 1; KEEP = 2;", "SORT = 1;"] {
        assert_no_errors(s);
        assert!(
            has_node(&parse(s).syntax_node(), SyntaxKind::ASSIGNMENT),
            "{s}"
        );
    }
}

#[test]
fn quoted_assignment_targets() {
    // From the GNU ld manual; ld 2.42 links all of these.
    for s in [
        "\"SECTION\" = 9;",
        "\"with a space\" = \"also with a space\" + 10;",
        "PROVIDE(\"foo\" = 1); HIDDEN(\"h\" = 2); PROVIDE_HIDDEN(\"p h\" = 3);",
        "SECTIONS { \"foo\" = 1; .text : { \"bar\" = .; *(.text) \"baz\" += 2; } }",
    ] {
        assert_no_errors(s);
    }
    // The target is a quoted name, and so are quoted names in expressions.
    assert_eq!(
        node_texts("\"a b\" = \"c\" + 1;", SyntaxKind::NAME_REF),
        ["\"a b\"", "\"c\""]
    );
    assert_eq!(
        node_texts("SECTIONS { .t : { \"x\" = 1; } }", SyntaxKind::ASSIGNMENT),
        ["\"x\" = 1;"]
    );
}

#[test]
fn glued_names_where_ld_reads_file_names() {
    // Where GNU ld 2.42 reads names with the characters of file names, they
    // go on through `-`, `+`, `/`, `~`, `[` and `]`; ld links all of these.
    for (text, kind, names) in [
        (
            "MEMORY { RAM-2 (rwx) : ORIGIN = 0x1000, LENGTH = 0x10000 RAM+1 : o = 0, l = 1 }",
            SyntaxKind::NAME,
            &["RAM-2", "RAM+1"][..],
        ),
        (
            "SECTIONS { .text : { } >RAM-2 AT>RAM+1 :text-1 }",
            SyntaxKind::NAME_REF,
            &["RAM-2", "RAM+1", "text-1"],
        ),
        (
            "x = ORIGIN(RAM-2) + LENGTH(RAM-2) - SIZEOF(.x+y) + ADDR(.d+e) \
             + LOADADDR(.a/b) + ALIGNOF(.c~);",
            SyntaxKind::NAME_REF,
            &["x", "RAM-2", "RAM-2", ".x+y", ".d+e", ".a/b", ".c~"],
        ),
        (
            "SECTIONS { .x+y : { } .x[1] : { } .y~ : { } OVERLAY : { .o-1 { } .o+2 { } } }",
            SyntaxKind::NAME,
            &[".x+y", ".x[1]", ".y~", ".o-1", ".o+2"],
        ),
        ("PHDRS { text-1 PT_LOAD; }", SyntaxKind::NAME, &["text-1"]),
        (
            "y/2 = 4; a-b = 1; a.b+c += 1; SECTIONS { s-t = 2; .t : { u/v = 3; } }",
            SyntaxKind::NAME_REF,
            &["y/2", "a-b", "a.b+c", "s-t", "u/v"],
        ),
        (
            "SECTIONS { .text : { *(.te\\xt) *(.text~) ~*.o(.b) } }",
            SyntaxKind::SECTION_PATTERN,
            &[".te\\xt", ".text~", ".b"],
        ),
        (
            "SECTIONS { .text : { build/2/*.o(.text) out/1/2/*(.a) } }",
            SyntaxKind::FILE_PATTERN,
            &["build/2/*.o", "out/1/2/*"],
        ),
    ] {
        assert_no_errors(text);
        assert_eq!(node_texts(text, kind), names, "{text}");
    }
    // In expressions, `-` and `+` stay operators.
    assert_eq!(
        node_texts("x = a-b + RAM+1;", SyntaxKind::NAME_REF),
        ["x", "a", "b", "RAM"]
    );
    // A comment still starts after a number that follows no `/` of a path.
    assert_no_errors("x = 4/2/*c*/; y = a-2/*c*/;");
}

/// The texts of the targets of the assignments of `text`.
fn assignment_targets(text: &str) -> Vec<String> {
    parse(text)
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::ASSIGNMENT)
        .filter_map(|n| n.first_child())
        .map(|n| n.text().to_string())
        .collect()
}

#[test]
fn glued_top_level_assignment_is_an_error() {
    // In commands GNU ld 2.42 reads a name on through the characters of
    // file names, `=`, `+`, `-`, `/`, `:` and `,` among them, so `x=1` is
    // one name and each of these is a syntax error for ld (probes
    // reject_glued_assignment_*). The server reports one error on the name
    // ld reads, and reads the assignment that was meant.
    for (text, name) in [
        ("x=1;", "x=1"),
        ("x= 1;", "x="),
        ("x=1 ;", "x=1"),
        ("x+=1;", "x+=1"),
        ("x-=1;", "x-=1"),
        ("x/=1;", "x/=1"),
        ("x=1+2;", "x=1+2"),
        ("a-b=1;", "a-b=1"),
        (".=0x1000;", ".=0x1000"),
        ("SECTIONS { x=1; }", "x=1"),
        ("SECTIONS { .=.+1; }", ".=.+1"),
        ("PROVIDE(x=1);", "x=1"),
        ("HIDDEN(x=1);", "x=1"),
        ("PROVIDE_HIDDEN(x= 1);", "x="),
        ("SECTIONS { PROVIDE(x=1); }", "x=1"),
    ] {
        let parse = parse(text);
        let errors = parse.errors();
        assert_eq!(errors.len(), 1, "{text:?}: {errors:?}");
        assert_eq!(&text[errors[0].range], name, "{text:?}");
        assert!(
            errors[0].message.contains(&format!("`{name}`")),
            "{text:?}: {}",
            errors[0].message
        );
        assert!(
            has_node(&parse.syntax_node(), SyntaxKind::ASSIGNMENT),
            "{text}"
        );
    }
    assert_eq!(assignment_targets("x=1; a-b=1; .=1;"), ["x", "a-b", "."]);
    // ld links these (probes accept_spaced_assignments,
    // accept_glued_assignment_targets): an operator that is no character of
    // file names, a space before the operator or a quoted target ends the
    // name.
    for text in [
        "x =1;",
        "x = 1;",
        "x +=1;",
        "x*=1;",
        "x<<=1;",
        "x&=1;",
        "x^=1;",
        "\"x\"=1;",
        ". =0x1000;",
        "SECTIONS { x =1; . =0x1000; }",
        "PROVIDE(x =1);",
        "x= = 1;",
        "x:y = 1;",
        "x,y = 1;",
        "x: = 1;",
        "x+ = 1;",
    ] {
        assert_no_errors(text);
    }
    // Written before a spaced operator, `=`, `:` and `,` are part of the
    // target, as ld reads it.
    assert_eq!(
        assignment_targets("x= = 1; x:y = 2; x,y = 3; SECTIONS { x: = 4; }"),
        ["x=", "x:y", "x,y", "x:"]
    );
}

#[test]
fn glued_colons_in_section_and_region_names() {
    // GNU ld 2.42 reads output section, overlay and memory region names,
    // and `ORIGIN` and `LENGTH`, on through `:` and `=`; these are syntax
    // errors for ld (probes reject_glued_*). One error each, on the name
    // ld reads.
    for (text, name) in [
        ("SECTIONS { .t: { *(.t) } }", ".t:"),
        ("SECTIONS { .t:{ *(.t) } }", ".t:"),
        ("SECTIONS { .t:ALIGN(4) { *(.t) } }", ".t:ALIGN"),
        ("SECTIONS { .t: AT(0) { *(.t) } }", ".t:"),
        ("SECTIONS { /DISCARD/: { *(.c) } }", "/DISCARD/:"),
        ("SECTIONS { .a : { } .t:\n{ } }", ".t:"),
        ("SECTIONS { OVERLAY: { .o { } } }", "OVERLAY:"),
        ("MEMORY { R1: ORIGIN = 0, LENGTH = 1K }", "R1:"),
        (
            "MEMORY { R1(rx) : ORIGIN = 0, LENGTH = 1K R2: o = 0, l = 1 }",
            "R2:",
        ),
        ("MEMORY { RAM:o=0,l=1K }", "RAM:o=0,l=1K"),
        ("MEMORY { R1 : ORIGIN=0, LENGTH = 1K }", "ORIGIN=0,"),
        ("MEMORY { R1 : ORIGIN= 0, LENGTH = 1K }", "ORIGIN="),
        ("MEMORY { R1 : ORIGIN = 0, LENGTH=1K }", "LENGTH=1K"),
        ("MEMORY { R1 : o=0, l = 1K }", "o=0,"),
        ("MEMORY { R1 : org = 0, len=1K }", "len=1K"),
    ] {
        let parse = parse(text);
        let errors = parse.errors();
        assert_eq!(errors.len(), 1, "{text:?}: {errors:?}");
        assert_eq!(&text[errors[0].range], name, "{text:?}");
        assert!(
            errors[0].message.contains(&format!("`{name}`")),
            "{text:?}: {}",
            errors[0].message
        );
    }
    // The section and region are still read as meant.
    assert_eq!(
        node_texts(
            "SECTIONS { .t: { } } MEMORY { R1: o = 0, l = 1 }",
            SyntaxKind::NAME
        ),
        [".t", "R1"]
    );
    // ld links these (probe accept_glued_colon_names): a space, a number or
    // a `)` ends the name, and a name that ends in `:` is followed by the
    // `:` of the section or region.
    for (text, kind, names) in [
        (
            "SECTIONS { .a :{ } .b (NOLOAD): { } .c 0x1000: { } .d ALIGN(16): { } \"e\": { } }",
            SyntaxKind::NAME,
            &[".a", ".b", ".c", ".d", "\"e\""][..],
        ),
        (
            "SECTIONS { .t: : { } .u:v : { } }",
            SyntaxKind::NAME,
            &[".t:", ".u:v"],
        ),
        (
            "SECTIONS { OVERLAY : { .o1: { } .o2:{ } .o3 { } } }",
            SyntaxKind::NAME,
            &[".o1:", ".o2:", ".o3"],
        ),
        (
            "MEMORY { R1 :ORIGIN =0, LENGTH =1K R2(rx): o = 0, l = 1 R3: : o = 0, l = 1 \
             R4:x : o = 0, l = 1 }",
            SyntaxKind::NAME,
            &["R1", "R2", "R3:", "R4:x"],
        ),
    ] {
        assert_no_errors(text);
        assert_eq!(node_texts(text, kind), names, "{text}");
    }
}

#[test]
fn assignments_in_section_bodies_follow_the_wild_state_of_ld() {
    // GNU ld 2.42 reads a section body in its WILD state, where `=` and
    // the characters of patterns are part of names: an assignment written
    // without a space on both sides of its operator is read as input file
    // names (probe linkfail_assignment_as_file). They parse without errors,
    // as file names, and the parse notes where they read as an assignment
    // otherwise.
    for (body, files, noted) in [
        ("_etext=.;", &["_etext=."][..], "_etext=."),
        ("_etext=. ;", &["_etext=."], "_etext=."),
        ("x=1+2;", &["x=1+2"], "x=1+2"),
        ("x =1;", &["x", "=1"], "x =1"),
        ("x= 1;", &["x=", "1"], "x= 1"),
        ("x=\n1;", &["x=", "1"], "x=\n1"),
        (". =ALIGN(4);", &[".", "=ALIGN"], ". =ALIGN(4)"),
        (".=ALIGN(4);", &[".=ALIGN"], ".=ALIGN(4)"),
        ("x=1 + 2;", &["x=1", "+", "2"], "x=1 + 2"),
        ("x=a ? b : c;", &["x=a", "?", "b", ":", "c"], "x=a ? b : c"),
        ("x+=1;", &["x+=1"], "x+=1"),
        ("x +=1;", &["x", "+=1"], "x +=1"),
        ("x*=1;", &["x*=1"], "x*=1"),
        ("x*= 1;", &["x*=", "1"], "x*= 1"),
        ("\"x\"=1;", &["\"x\"", "=1"], "\"x\"=1"),
        ("*(.a) _etext=.;", &["*", "_etext=."], "_etext=."),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}");
        let parse = parse(&text);
        assert_no_errors(&text);
        assert!(
            !has_node(&parse.syntax_node(), SyntaxKind::ASSIGNMENT),
            "{text}"
        );
        assert_eq!(node_texts(&text, SyntaxKind::FILE_PATTERN), files, "{text}");
        let notes: Vec<&str> = parse
            .assignments_read_as_files()
            .iter()
            .map(|&range| &text[range])
            .collect();
        assert_eq!(notes, [noted], "{text}");
    }
    // A file name not followed by `;` reads as no assignment either.
    assert_no_errors("SECTIONS { .t : { x=1 } }");
    assert_no_errors("SECTIONS { .t : { x=; } }");
    // ld assigns these: the name it reads in its WILD state, followed by
    // an operator that is no part of a name (probe
    // accept_body_assignment_targets).
    for (body, target) in [
        ("_etext = .;", "_etext"),
        ("x =(1);", "x"),
        ("x += 1;", "x"),
        ("x <<=1;", "x"),
        ("\"x\" = 1;", "\"x\""),
        ("a:b = 1;", "a:b"),
        ("a*b = 1;", "a*b"),
        ("a,b = 1;", "a,b"),
        ("a=b = 1;", "a=b"),
        ("lib-1/*.o = 1; *(.a)", "lib-1/*.o"),
        ("build/2/*.o(.text)\n lib-1/*.o = 3;", "lib-1/*.o"),
        ("2/*.o = 1;", "2/*.o"),
        ("lib-1/*.o\n = 1;", "lib-1/*.o"),
        ("PROVIDE(lib-1/*.o = 1);", "lib-1/*.o"),
        ("PROVIDE( x = 1 );", "x"),
        ("HIDDEN(a:b = 1);", "a:b"),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}");
        assert_no_errors(&text);
        assert_eq!(assignment_targets(&text), [target], "{text}");
        assert!(
            parse(&text).assignments_read_as_files().is_empty(),
            "{text}"
        );
    }
    // ld skips `<`, `>`, `|` and `%` there with a warning ("ignoring
    // invalid character"), so that `x >= 1;` assigns 1 to `x`, also in
    // `PROVIDE` (probe accept_body_assignment_skipped_operator_chars).
    for (body, target, value) in [
        ("x >= 1;", "x", "1"),
        ("x > = 1;", "x", "1"),
        ("x <= 1 + 2;", "x", "1 + 2"),
        ("x>= 1;", "x", "1"),
        ("x >> = 1;", "x", "1"),
        ("x % = 1;", "x", "1"),
        ("x | = 1;", "x", "1"),
        ("x=a >= b;", "x=a", "b"),
        ("x > += 1;", "x", "1"),
        ("PROVIDE(x >= 1);", "x", "1"),
        ("PROVIDE_HIDDEN(x <= 1);", "x", "1"),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}");
        assert_no_errors(&text);
        assert_eq!(assignment_targets(&text), [target], "{text}");
        let assignment = parse(&text)
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::ASSIGNMENT)
            .unwrap();
        let value_text = assignment
            .children()
            .last()
            .map(|n| n.text().to_string())
            .unwrap();
        assert_eq!(value_text, value, "{text}");
        assert!(!parse(&text).invalid_chars().is_empty(), "{text}");
    }
    // `x` is a file there, and `=1` the symbol assigned (ld stops with
    // "cannot find x").
    let text = "SECTIONS { .t : { x =1 >= 2; } }";
    assert_no_errors(text);
    assert_eq!(assignment_targets(text), ["=1"]);
    assert_eq!(node_texts(text, SyntaxKind::FILE_PATTERN), ["x"]);
    assert_eq!(
        node_texts("SECTIONS { .t : { . = .; } }", SyntaxKind::DOT_EXPR),
        [".", "."]
    );
    // In `PROVIDE` and `HIDDEN` in a body ld reads the target in its WILD
    // state too, and then wants `=`: these are syntax errors for ld (probes
    // reject_glued_provide_in_body, reject_half_glued_provide_in_body).
    for (body, name) in [
        ("PROVIDE(x=1);", "x=1"),
        ("PROVIDE(x= 1);", "x="),
        ("PROVIDE_HIDDEN(x=1);", "x=1"),
        ("HIDDEN(x =1);", "=1"),
        ("PROVIDE(x =1);", "=1"),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {body} }} }}");
        let parse = parse(&text);
        let errors = parse.errors();
        assert_eq!(errors.len(), 1, "{text:?}: {errors:?}");
        assert_eq!(&text[errors[0].range], name, "{text:?}");
        assert_eq!(assignment_targets(&text), ["x"], "{text}");
    }
    // An `&` after such a name is a syntax error for ld.
    assert!(!parse("SECTIONS { .t : { x=a & b; } }").errors().is_empty());
}

/// The texts of the `NAME_REF`s in the values of the assignments of `text`
/// (not their targets).
fn value_name_refs(text: &str) -> Vec<String> {
    parse(text)
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::ASSIGNMENT)
        .flat_map(|a| a.children().skip(1).collect::<Vec<_>>())
        .flat_map(|value| value.descendants().collect::<Vec<_>>())
        .filter(|n| n.kind() == SyntaxKind::NAME_REF)
        .map(|n| n.text().to_string())
        .collect()
}

#[test]
fn expression_names_glue_slash_and_tilde() {
    // In its EXPRESSION state GNU ld 2.42 reads a name as `[_a-zA-Z.\\$]`
    // followed by `[_a-zA-Z0-9/.\\$~]*`: with `y = 8;` before it,
    // `x = y/2;` fails with "undefined symbol `y/2'", and so do `a~b` and
    // `./2`. `-` and `+` stay operators: `c-1` is a subtraction.
    let s = "x = y/2 + a~b - c-1;";
    assert_no_errors(s);
    assert_eq!(value_name_refs(s), ["y/2", "a~b", "c"]);
    assert_eq!(node_texts(s, SyntaxKind::NAME_REF)[0], "x");
    for (text, names) in [
        ("x = ./2;", &["./2"][..]),
        // ld reads `y/` times 2, `y/` minus 1 and `y/` alone.
        ("x = y/*2;", &["y/"]),
        ("x = y/-1;", &["y/"]),
        ("x = y/;", &["y/"]),
        ("x = a~;", &["a~"]),
        ("x = y/2/z~1;", &["y/2/z~1"]),
        // A number starts no name, nor does anything after a space or a
        // bracket: these are divisions.
        ("x = 16/y;", &["y"]),
        ("x = (y)/2;", &["y"]),
        ("x = y /2;", &["y"]),
        ("x = \"y\"/2;", &["\"y\""]),
        // `~` after an operator is the operator.
        ("x = a&~b;", &["a", "b"]),
        ("x = ~a;", &["a"]),
        // The same everywhere an expression is read.
        ("SECTIONS { .t : { x = y/2; } }", &["y/2"]),
        ("PROVIDE(x = y/2); x += a~b;", &["y/2", "a~b"]),
        (
            "x = DEFINED(y/2) ? MAX(1, (y/2)) : ALIGN(4, a~b);",
            &["y/2", "y/2", "a~b"],
        ),
    ] {
        assert_no_errors(text);
        assert_eq!(value_name_refs(text), names, "{text}");
    }
    assert_eq!(count_nodes("x = ./2;", SyntaxKind::DOT_EXPR), 0);
    assert_eq!(node_texts("x = y/*2;", SyntaxKind::BIN_EXPR), ["y/*2"]);
}

#[test]
fn expression_names_follow_ld_in_every_expression() {
    // Each of these places reads `y/2` as one symbol for GNU ld 2.42: with
    // `y` and `y/2` both defined, the address, load address, alignment or
    // origin is that of `y/2`; ld reports "undefined symbol `y/2'" in an
    // assertion, an alignment of `.` or a data command, and "unknown phdr
    // type `y/2'" for the type of a segment.
    for text in [
        "SECTIONS { .t y/2 : { } }",
        "SECTIONS { .t : AT(y/2) ALIGN(y/2) SUBALIGN(y/2) { } }",
        "SECTIONS { .t (TYPE = y/2) : { } }",
        "SECTIONS { .t : { BYTE(y/2) FILL(y/2) } =y/2 }",
        "SECTIONS { .t : { . = ALIGN(y/2); } }",
        "SECTIONS { OVERLAY y/2 : { .o { } } }",
        "MEMORY { R : ORIGIN = y/2, LENGTH = y/2 }",
        "ASSERT(y/2, \"m\"); SECTIONS { ASSERT(y/2, \"m\") .t : { ASSERT(y/2, \"m\"); } }",
        "PHDRS { t PT_LOAD AT(y/2) FLAGS(y/2); u y/2; }",
    ] {
        assert_no_errors(text);
        let names = node_texts(text, SyntaxKind::NAME_REF);
        assert!(!names.is_empty(), "{text}");
        assert!(names.iter().all(|n| n == "y/2"), "{text}: {names:?}");
    }
    // A fill pattern still ends before `/DISCARD/`.
    let s = "SECTIONS { .t : { } =0x90/DISCARD/ : { } .u : { } = 0x90 /DISCARD/ : { } }";
    assert_no_errors(s);
    assert_eq!(count_nodes(s, SyntaxKind::OUTPUT_SECTION), 4);
}

#[test]
fn names_ending_in_an_operator_before_no_operator_are_errors() {
    // GNU ld 2.42 reads a name on through `/` and `~`, so in each of these
    // a name such as `y/` is followed by something no expression goes on
    // with, and ld stops with a syntax error (probes reject_glued_*).
    for (s, name) in [
        ("x = y/ 2;", "y/"),
        ("x = y/(2);", "y/"),
        ("x = y/* c */;", "y/"),
        ("x = y/**/;", "y/"),
        ("x = a~ 1;", "a~"),
    ] {
        assert!(!parse(s).errors().is_empty(), "{}", debug_tree(s));
        assert_eq!(value_name_refs(s)[0], name, "{s}");
    }
}

#[test]
fn segment_type_may_be_an_expression() {
    // GNU ld reads the type of a segment as an expression.
    for s in [
        "PHDRS { text 0x60000000 + 1; data (0x1 + 0) FLAGS(6); note PT_NOTE; }",
        "PHDRS { text 1 FILEHDR PHDRS AT(0x100) FLAGS(5); }",
    ] {
        assert_no_errors(s);
    }
    assert_eq!(
        node_texts("PHDRS { text 0x60000000 + 1; }", SyntaxKind::BIN_EXPR),
        ["0x60000000 + 1"]
    );
}

#[test]
fn command_keywords_are_names_in_expressions() {
    // In an expression GNU ld reads these words as symbols (and fails only
    // if they are not defined); `INCLUDE` stays a keyword there.
    for s in [
        "x = FLOAT + NOFLOAT;",
        "x = INSERT * FORCE_COMMON_ALLOCATION + INHIBIT_COMMON_ALLOCATION;",
        "x = (FORCE_GROUP_ALLOCATION);",
        "SECTIONS { .text : { y = FLOAT; } }",
    ] {
        assert_no_errors(s);
    }
    assert!(!parse("x = INCLUDE;").errors().is_empty());
}

#[test]
fn assert_messages_are_literals() {
    // The message of `ASSERT` is text, not a symbol name.
    for s in ["ASSERT(x, \"msg\");", ". = ASSERT(x, \"msg\");"] {
        assert_no_errors(s);
        assert_eq!(node_texts(s, SyntaxKind::LITERAL), ["\"msg\""], "{s}");
        assert_eq!(node_texts(s, SyntaxKind::NAME_REF), ["x"], "{s}");
    }
}

#[test]
fn assignment_target_is_name_ref_or_dot() {
    let tree = debug_tree("a = 1; . = 2;");
    assert!(tree.contains("NAME_REF"));
    assert!(tree.contains("DOT_EXPR"));
}

#[test]
fn expression_samples_parse_without_errors() {
    for s in [
        "a = (1 + 2) * 3;",
        ". = ALIGN(. , CONSTANT(MAXPAGESIZE));",
        "a = DEFINED(x) ? x : 0;",
        "a = ~b & 0xff | -c;",
        "a = x >= 1 && y <= 2 || z != 3;",
        "a = LENGTH(RAM) % 4 / 2;",
        "a = \"s\";",
        "a = SIZEOF(.text) + SIZEOF_HEADERS;",
        "a += 1; b -= 1; c *= 2; d /= 2; e <<= 1; f >>= 1; g &= 1; h |= 1;",
    ] {
        assert_no_errors(s);
    }
}

#[test]
fn unfinished_expressions_recover() {
    for (s, n) in [
        ("a = (1 + 2;", 1),
        ("a = ALIGN(;", 2),
        ("a = b ? c;", 1),
        ("a = * 3;", 1),
    ] {
        assert_eq!(parse(s).errors().len(), n, "{}", debug_tree(s));
    }
}

/// The stack size of the thread the language server parses on,
/// `analysis::ANALYSIS_STACK_SIZE` (which this crate cannot depend on).
/// The parser recurses once per level of nesting, up to its limit of 5 000
/// levels, and dropping the tree as deep as the tree nests: too deep for
/// the 2 MiB stack of a test thread in a debug build.
const ANALYSIS_STACK_SIZE: usize = 256 * 1024 * 1024;

/// Runs `f` on a thread with an [`ANALYSIS_STACK_SIZE`] stack, passing its
/// panic on.
fn on_analysis_stack(f: impl FnOnce() + Send + 'static) {
    let result = std::thread::Builder::new()
        .stack_size(ANALYSIS_STACK_SIZE)
        .spawn(f)
        .unwrap()
        .join();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

/// Parses `text`, which has syntax errors, on a thread with the stack the
/// server parses on, and checks that the tree holds all of it.
fn parse_on_analysis_stack(text: String) {
    parse_fragment_on_analysis_stack(text, FragmentKind::Script);
}

/// Like [`parse_on_analysis_stack`], with `text` parsed as included in
/// `kind`.
fn parse_fragment_on_analysis_stack(text: String, kind: FragmentKind) {
    on_analysis_stack(move || {
        let p = parse_fragment(&text, kind);
        assert!(!p.errors().is_empty());
        assert_eq!(p.syntax_node().text().to_string(), text);
    });
}

#[test]
fn deep_parens_do_not_overflow() {
    parse_on_analysis_stack(format!("a = {}1;", "(".repeat(100_000)));
    parse_on_analysis_stack(format!(
        "a = {}1{};",
        "(".repeat(100_000),
        ")".repeat(100_000)
    ));
    parse_on_analysis_stack(format!("a = {}1;", "f(".repeat(100_000)));
}

#[test]
fn deep_prefix_operators_do_not_overflow() {
    parse_on_analysis_stack(format!("a = {}1;", "-".repeat(100_000)));
}

#[test]
fn deep_ternary_chain_does_not_overflow() {
    parse_on_analysis_stack(format!("a = {}c;", "b ? ".repeat(100_000)));
    parse_on_analysis_stack(format!("a = {}c;", "b ? (".repeat(100_000)));
}

#[test]
fn long_ternary_chain() {
    // A chain of `?:` is parsed in a loop, which costs no stack, but each
    // link nests one level deeper in the tree, and counts as a level of
    // nesting: past the limit, the rest of the chain is skipped flat, with
    // one error.
    for (links, errors, ternaries) in [(5_000, 0, 5_000), (100_000, 1, 5_000)] {
        on_analysis_stack(move || {
            let text = format!("a = {}0;", "c ? 1 : ".repeat(links));
            let p = parse(&text);
            let messages: Vec<&str> = p.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(messages, vec!["nesting is too deep"; errors]);
            let root = p.syntax_node();
            assert_eq!(root.text().to_string(), text);
            let count = root
                .descendants()
                .filter(|n| n.kind() == SyntaxKind::TERNARY_EXPR)
                .count();
            assert_eq!(count, ternaries);
        });
    }
}

#[test]
fn deep_as_needed_does_not_overflow() {
    parse_on_analysis_stack(format!("GROUP({}", "AS_NEEDED(".repeat(100_000)));
}

#[test]
fn long_left_assoc_chain_does_not_overflow() {
    parse_on_analysis_stack(format!("a = 1{}", "+1".repeat(100_000)));
}

#[test]
fn left_assoc_chains_are_one_node() {
    // GNU ld 2.42 links scripts with chains of 100 000 terms; a chain of
    // operators of the same precedence is one node, which costs no depth.
    let chain = format!("a = 1{};", " + 1".repeat(20_000));
    assert_no_errors(&chain);
    let root = parse(&chain).syntax_node();
    let bins = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::BIN_EXPR)
        .count();
    assert_eq!(bins, 1);
    assert_no_errors(&format!("a = 1{};", " - 2 * 3 + x / 4".repeat(20_000)));
    // Each precedence level is a node of its own.
    assert_eq!(
        node_texts("a = 1 + 2 * 3 * 4 - 5 << 6;", SyntaxKind::BIN_EXPR),
        ["1 + 2 * 3 * 4 - 5 << 6", "1 + 2 * 3 * 4 - 5", "2 * 3 * 4"]
    );
}

#[test]
fn unary_plus() {
    // In GNU ld's grammar; ld 2.42 links all of these.
    for s in [
        "x = +1;",
        "y = + + 2;",
        "z = 3 + + 4;",
        "w = -+5;",
        "v = +(1 + 2) * 3;",
        "SECTIONS { .text +0x10 : { *(.text) } =+0x90 }",
    ] {
        assert_no_errors(s);
    }
    assert_eq!(node_texts("x = +1;", SyntaxKind::PREFIX_EXPR), ["+1"]);
    assert_eq!(
        node_texts("SECTIONS { .text +0x10 : { } }", SyntaxKind::SECTION_ADDR),
        ["+0x10"]
    );
}

#[test]
fn fill_expression_ends_before_discard() {
    // GNU ld reads `/DISCARD/` as one token even in an expression, so a
    // fill expression ends before it; ld 2.42 links these.
    for s in [
        "SECTIONS { .text : { *(.text) } =0x90 /DISCARD/ : { *(.comment) } }",
        "SECTIONS { .text : { *(.text) } =0x90/DISCARD/ : { *(.comment) } }",
        "SECTIONS { .text : { } :text = 0x90 /DISCARD/ : { } }",
    ] {
        assert_no_errors(s);
        assert_eq!(
            node_texts(s, SyntaxKind::OUTPUT_SECTION).len(),
            2,
            "{}",
            debug_tree(s)
        );
    }
    assert_eq!(
        node_texts(
            "SECTIONS { .text : { } =0x90 /DISCARD/ : { } }",
            SyntaxKind::FILL_EXPR
        ),
        ["=0x90"]
    );
    // `x = 4 /DISCARD/ 2;` is a syntax error for ld too.
    assert!(!parse("x = 4 /DISCARD/ 2;").errors().is_empty());
    // Anything else is still a division here, and a name goes on through
    // the `/` after it: ld 2.42 rejects `a /DISCARDED/ 2`, where the
    // symbol `DISCARDED/` is followed by a number.
    assert_no_errors("y = 4 / DISCARD / 2;");
    assert!(!parse("x = a /DISCARDED/ 2;").errors().is_empty());
}

#[test]
fn moderate_nesting_is_fine() {
    let text = format!("a = {}1{};", "(".repeat(200), ")".repeat(200));
    assert_no_errors(&text);
    assert_no_errors(&format!("a = {}c;", "b ? c : ".repeat(200)));
    assert_no_errors(&format!("a = {}1;", "-".repeat(200)));
}

#[test]
fn deepest_nesting_is_fine() {
    on_analysis_stack(|| {
        let text = format!("a = {}1{};", "(".repeat(5_000), ")".repeat(5_000));
        assert_no_errors(&text);
        assert_no_errors(&format!(
            "VERSION {{ v {{ global: {}x;{} }}; }}",
            "extern \"C++\" { ".repeat(5_000),
            " };".repeat(5_000)
        ));
    });
}

#[test]
fn every_kind_of_nesting_has_the_same_limit() {
    // 5 000 levels of one kind parse, 5 001 give one error.
    // (Sorts nest two levels at most for GNU ld; see
    // `input_sections_follow_lds_grammar`.)
    let kinds: [fn(usize) -> String; 5] = [
        |n| format!("a = {}1{};", "(".repeat(n), ")".repeat(n)),
        |n| format!("a = {}0;", "c ? 1 : ".repeat(n)),
        |n| format!("a = {}c{};", "b ? ".repeat(n), " : c".repeat(n)),
        |n| {
            format!(
                "VERSION {{ v {{ global: {}x;{} }}; }}",
                "extern \"C++\" { ".repeat(n),
                " };".repeat(n)
            )
        },
        |n| format!("GROUP({}a.o{})", "AS_NEEDED(".repeat(n), ")".repeat(n)),
    ];
    on_analysis_stack(move || {
        for kind in kinds {
            assert_no_errors(&kind(5_000));
            let text = kind(5_001);
            let p = parse(&text);
            let messages: Vec<&str> = p.errors().iter().map(|e| e.message.as_str()).collect();
            assert_eq!(messages, ["nesting is too deep"], "{}", &text[..40]);
        }
    });
}

#[test]
fn long_glued_names_are_no_loop() {
    // A name of 30 000 tokens written without spaces, as a pattern in a
    // body, as a symbol in an expression, and as an output section name:
    // each is read in one pass, and the parser makes progress (in debug
    // builds, its check that it is not stuck counts each such scan as one
    // step).
    let pattern = "c?1:".repeat(10_000);
    assert_no_errors(&format!("SECTIONS {{ .t : {{ {pattern}(.t) }} }}"));
    let p = parse_fragment(&format!("{pattern}(.t)"), FragmentKind::OutputSectionBody);
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    let symbol = "a/".repeat(15_000);
    assert_no_errors(&format!("x = ({symbol}b);"));
    let section = "a-".repeat(5_000);
    assert_no_errors(&format!("SECTIONS {{ {section}a : {{ }} }}"));
}

#[test]
fn too_deep_nesting_reports_once() {
    on_analysis_stack(|| {
        let text = format!("a = {}1{};", "(".repeat(10_000), ")".repeat(10_000));
        let p = parse(&text);
        let n = p
            .errors()
            .iter()
            .filter(|e| e.message == "nesting is too deep")
            .count();
        assert_eq!(n, 1);
    });
}

#[test]
fn too_deep_version_nesting_reports_once() {
    on_analysis_stack(|| {
        let text = format!(
            "VERSION {{ v {{ global: {}x;{} }}; }}",
            "extern \"C++\" { ".repeat(10_000),
            " };".repeat(10_000)
        );
        let p = parse(&text);
        let n = p
            .errors()
            .iter()
            .filter(|e| e.message == "nesting is too deep")
            .count();
        assert_eq!(n, 1, "{:?}", p.errors());
    });
}

#[test]
fn assert_message_is_a_literal() {
    for s in ["ASSERT(. < 0x1000, \"msg\")", "ASSERT(a + 1, \"m\");"] {
        assert_no_errors(s);
        let root = parse(s).syntax_node();
        assert!(!has_node(&root, SyntaxKind::NAME), "{s}");
        assert!(has_node(&root, SyntaxKind::LITERAL), "{s}");
        assert!(has_node(&root, SyntaxKind::BIN_EXPR), "{s}");
    }
}

#[test]
fn snapshot_memory_stm32() {
    check(
        "memory_stm32",
        "MEMORY\n{\n  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K\n  RAM (xrw) : org = 0x20000000, len = 128K\n}\n",
    );
}

#[test]
fn snapshot_phdrs() {
    check(
        "phdrs",
        "PHDRS\n{\n  headers PT_PHDR PHDRS ;\n  text PT_LOAD FILEHDR PHDRS ;\n  dyn PT_DYNAMIC FLAGS(6);\n}\n",
    );
}

#[test]
fn snapshot_version() {
    check(
        "version",
        "VERSION\n{\n  VERS_1.1 { global: foo1; local: old*; };\n  VERS_2.0 { extern \"C++\" { ns::*; }; } VERS_1.1;\n}\n",
    );
}

#[test]
fn memory_missing_length() {
    assert_eq!(parse("MEMORY { R : ORIGIN = 0 }").errors().len(), 1);
}

#[test]
fn memory_malformed_region_keeps_neighbours() {
    let p = parse("MEMORY { A : ORIGIN = , LENGTH = 1K  B : ORIGIN = 0, LENGTH = 1K }");
    assert!(!p.errors().is_empty());
    let regions = p
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::MEMORY_REGION)
        .count();
    assert_eq!(regions, 2);
    assert!(p.syntax_node().text().to_string().ends_with("1K }"));
}

#[test]
fn memory_attrs_and_include() {
    assert_no_errors("MEMORY { INCLUDE regions.ld\n R (rw!x) : o = 0, l = 1 }");
    let n = parse("MEMORY { R (rw!x) : o = 0, l = 1 }").syntax_node();
    let attrs = n
        .descendants()
        .find(|n| n.kind() == SyntaxKind::MEMORY_ATTRS)
        .unwrap();
    assert_eq!(attrs.text().to_string(), "(rw!x)");
    assert!(has_node(
        &parse("MEMORY { INCLUDE a.ld }").syntax_node(),
        SyntaxKind::INCLUDE_CMD
    ));
    assert!(!parse("MEMORY { R (rz) : o = 0, l = 1 }")
        .errors()
        .is_empty());
}

#[test]
fn memory_regions_separated_by_commas() {
    // ld reads one optional comma between two memory specs.
    let text = "MEMORY { A : ORIGIN = 0, LENGTH = 1M, B : ORIGIN = 1, LENGTH = 2 }";
    assert_no_errors(text);
    let regions: Vec<_> = Script::cast(parse(text).syntax_node())
        .unwrap()
        .memory_regions()
        .map(|r| r.name().unwrap().text())
        .collect();
    assert_eq!(regions, ["A", "B"]);
    assert_no_errors("MEMORY { INCLUDE a.ld, B : o = 1, l = 2, INCLUDE b.ld }");

    let fragment = "A : ORIGIN = 0, LENGTH = 1M,\nB : ORIGIN = 1, LENGTH = 2\n";
    assert_eq!(
        fragment_children(fragment, FragmentKind::MemoryBody),
        [SyntaxKind::MEMORY_REGION, SyntaxKind::MEMORY_REGION]
    );

    // Only between specs: not before the first one, and only one.
    for text in [
        "MEMORY { , A : o = 0, l = 1 }",
        "MEMORY { A : o = 0, l = 1,, B : o = 1, l = 1 }",
    ] {
        let errors: Vec<_> = parse(text)
            .errors()
            .iter()
            .map(|e| (e.message.clone(), text[e.range].to_string()))
            .collect();
        assert_eq!(
            errors,
            [("expected a memory region".to_string(), ",".to_string())],
            "{text:?}"
        );
    }
}

#[test]
fn phdr_nodes() {
    assert_no_errors("PHDRS { t PT_LOAD FILEHDR PHDRS AT(0x1000) FLAGS(5); n 4; }");
    assert!(!parse("PHDRS { t ; }").errors().is_empty());
    let p = parse("PHDRS { t PT_LOAD FLAGS( ; u PT_NOTE; }");
    assert!(!p.errors().is_empty());
    assert_eq!(
        p.syntax_node()
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::PHDR)
            .count(),
        2
    );
}

#[test]
fn quoted_segment_names() {
    // GNU ld 2.42 reads a quoted segment name in `PHDRS`, as it does in
    // `:"p"` after a section.
    let s = "PHDRS { \"p\" PT_LOAD ; \"p q\" PT_NULL FILEHDR; } \
             SECTIONS { .t : { } :\"p\" :p }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::PHDR),
        ["\"p\" PT_LOAD ;", "\"p q\" PT_NULL FILEHDR;"]
    );
    assert_eq!(
        node_texts("PHDRS { \"p\" PT_LOAD ; }", SyntaxKind::NAME),
        ["\"p\""]
    );
}

#[test]
fn version_forms() {
    assert_no_errors("VERSION { { global: a; b*; local: *; }; }");
    assert_no_errors("VERSION { V1 { \"a b\"; ns::*; }; V2 { } V1; }");
    assert_no_errors("VERSION { V { extern \"C\" { extern \"C++\" { a; }; b; }; c; }; }");
    let p = parse("VERSION { V { global: a; local: b; }; }");
    let n = p.syntax_node();
    assert_eq!(
        n.descendants()
            .filter(|n| n.kind() == SyntaxKind::VERSION_SCOPE)
            .count(),
        2
    );
    assert_eq!(
        n.descendants()
            .filter(|n| n.kind() == SyntaxKind::VERSION_PATTERN)
            .count(),
        2
    );
    assert!(!parse("VERSION { V { a } ; }").errors().is_empty());
}

/// GNU ld reads no command in a `VERSION` block: there the words of
/// commands are names of version nodes and symbols (probe
/// accept_version_command_words). A command that is no node, as a block
/// with no scope in it, ends a block left unclosed.
#[test]
fn command_words_in_a_version_block_are_names() {
    for word in [
        "FLOAT",
        "NOFLOAT",
        "FORCE_COMMON_ALLOCATION",
        "INHIBIT_COMMON_ALLOCATION",
        "FORCE_GROUP_ALLOCATION",
        "INCLUDE",
        "INSERT",
        "MEMORY",
        "SECTIONS",
        "PHDRS",
        "VERSION",
    ] {
        for text in [
            format!("VERSION {{ {word} {{ global: x; }}; }}"),
            format!("VERSION {{ {word} {{ local: *; }}; }}"),
            format!("VERSION {{ V1 {{ global: {word}; }}; }}"),
            format!("VERSION {{ V1 {{ global: x; {word}; }}; V2 {{ }} V1; }}"),
        ] {
            assert_no_errors(&text);
        }
    }
    let text = "VERSION { V1 { global: x; }; \nMEMORY { R : o = 0, l = 1K }";
    assert_eq!(parse(text).errors().len(), 1, "{}", debug_tree(text));
    let kinds: Vec<_> = parse(text)
        .syntax_node()
        .children()
        .map(|n| n.kind())
        .collect();
    assert_eq!(kinds, [SyntaxKind::VERSION_CMD, SyntaxKind::MEMORY_CMD]);
}

/// GNU ld's version script names have no `/`: `/*` opens a comment right
/// after one, and `/` alone is skipped with "ignoring invalid character"
/// (probe accept_version_comments).
#[test]
fn version_names_end_before_slashes() {
    for (text, names, patterns) in [
        (
            "VERSION { V1 { global: foo/*c*/; local: *; }; }",
            &["V1"][..],
            &["foo", "*"][..],
        ),
        ("VERSION { V1/*c*/ { global: foo; }; }", &["V1"], &["foo"]),
        (
            "VERSION { V0 { }; V1 { global: foo; } V0/*c*/; }",
            &["V0", "V1"],
            &["foo"],
        ),
        (
            "VERSION { V1 { global: extern \"C++\" { ns::f/*c*/; }; }; }",
            &["V1"],
            &["ns::f"],
        ),
        ("VERSION { V1 { global: foo/; }; }", &["V1"], &["foo"]),
    ] {
        let p = parse(text);
        assert_eq!(p.errors(), [], "{text:?}\n{}", debug_tree(text));
        let version_names: Vec<String> = p
            .syntax_node()
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::VERSION_NODE)
            .filter_map(|n| n.children().find(|c| c.kind() == SyntaxKind::NAME))
            .map(|n| n.text().to_string())
            .collect();
        assert_eq!(version_names, names, "{text:?}");
        assert_eq!(node_texts(text, SyntaxKind::VERSION_PATTERN), patterns);
        // What follows the block is lexed as commands again.
        let after = format!("{text}\nSECTIONS {{ .t : {{ o1/*.o(.text) }} }}");
        assert_no_errors(&after);
        assert_eq!(node_texts(&after, SyntaxKind::FILE_PATTERN), ["o1/*.o"]);
    }
    // Between two names, `/` separates them: ld stops with a syntax error.
    assert!(!parse("VERSION { V1 { global: a/b; }; }")
        .errors()
        .is_empty());
}

#[test]
fn deep_version_extern_does_not_overflow() {
    parse_on_analysis_stack(format!(
        "VERSION {{ V {{ {}",
        "extern \"C\" {".repeat(100_000)
    ));
    parse_on_analysis_stack(format!("VERSION {{ V {{ {}", "extern {".repeat(100_000)));
}

/// Texts of the nodes of `kind` in `text`, in source order.
fn node_texts(text: &str, kind: SyntaxKind) -> Vec<String> {
    parse(text)
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == kind)
        .map(|n| n.text().to_string())
        .collect()
}

fn count_nodes(text: &str, kind: SyntaxKind) -> usize {
    node_texts(text, kind).len()
}

#[test]
fn snapshot_sections_cortexm() {
    check(
        "sections_cortexm",
        "SECTIONS\n\
         {\n\
         \x20 .isr_vector : { KEEP(*(.isr_vector)) } >FLASH\n\
         \x20 .text :\n\
         \x20 {\n\
         \x20   *(.text*)\n\
         \x20   . = ALIGN(4);\n\
         \x20   _etext = .;\n\
         \x20 } >FLASH\n\
         \x20 .data : AT(_sidata) { *(.data*) } >RAM AT> FLASH\n\
         \x20 .bss (NOLOAD) : { *(COMMON) } >RAM\n\
         \x20 /DISCARD/ : { libc.a ( * ) }\n\
         }\n",
    );
}

#[test]
fn snapshot_sections_sort() {
    check(
        "sections_sort",
        "SECTIONS\n\
         {\n\
         \x20 .text : { *(SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*))) }\n\
         \x20 .ctors : { *(EXCLUDE_FILE(*crtend.o *otherfile.o) .ctors) }\n\
         }\n",
    );
}

/// The `OVERLAY` example of the GNU ld manual.
#[test]
fn snapshot_overlay() {
    check(
        "overlay",
        "SECTIONS\n\
         {\n\
         \x20 OVERLAY 0x1000 : AT (0x4000)\n\
         \x20  {\n\
         \x20    .text0 { o1/*.o(.text) }\n\
         \x20    .text1 { o2/*.o(.text) }\n\
         \x20  }\n\
         }\n",
    );
}

#[test]
fn snapshot_phdr_fill() {
    check(
        "phdr_fill",
        "SECTIONS\n{\n  .text : { *(.text) } :text =0x90909090\n}\n",
    );
}

#[test]
fn file_pattern_with_dash() {
    assert!(debug_tree("SECTIONS { .t : { foo-bar.o(.text) } }").contains("FILE_PATTERN"));
}

#[test]
fn archive_member() {
    assert!(!debug_tree("SECTIONS { .t : { libc.a:printf.o(.text) } }").contains("ERROR"));
}

#[test]
fn unclosed_body_recovers() {
    let p = parse("SECTIONS { .text : { *(.text\n .data : { } }");
    assert!(!p.errors().is_empty());
    assert!(debug_tree("SECTIONS { .text : { *(.text\n .data : { } }").contains("OUTPUT_SECTION"));
}

#[test]
fn sections_forms_parse_without_errors() {
    for s in [
        "SECTIONS { }",
        "SECTIONS { . = 0x10000; .text : { *(.text) } _end = .; }",
        "SECTIONS { ENTRY(_start) ASSERT(1, \"m\") PROVIDE(x = .); PROVIDE_HIDDEN(y = .); \
         HIDDEN(z = .); INCLUDE extra.ld }",
        "SECTIONS { .a 0x1000 : { } .b ALIGN(4) : { } .c (0x2000) : { } .d 0x3000 (NOLOAD) : { } \
         .e ADDR(.a) + 4 : { } .f addr (NOLOAD) : { } .g . : { } }",
        "SECTIONS { .a (NOLOAD) : {} .b (DSECT) : {} .c (COPY) : {} .d (INFO) : {} \
         .e (OVERLAY) : {} .f (READONLY) : {} .g (TYPE = SHT_PROGBITS) : {} \
         .h (READONLY (TYPE = 7)) : {} .i () : {} }",
        "SECTIONS { .t : AT(0x100) ALIGN(16) ALIGN_WITH_INPUT SUBALIGN(4) ONLY_IF_RO { } \
         .d : ONLY_IF_RW { } .s : SPECIAL { } }",
        "SECTIONS { .data : { } >RAM AT>FLASH :data :rw =0xff, .bss : { } > RAM AT > FLASH }",
        "SECTIONS { \"quoted name\" : { } /DISCARD/ : { *(.comment) } .x :{ } }",
        "SECTIONS { .t : { KEEP(*(.init)) KEEP (*crtbegin.o(.ctors)) KEEP(*(SORT(.ctors.*))) \
         *(.text .text.*) *(.a, .b) *crt?.o(.ctors) /usr/lib/crt0.o(.text) foo.o; \
         SORT(*)(.text) SORT(CONSTRUCTORS) CONSTRUCTORS CREATE_OBJECT_SYMBOLS } }",
        "SECTIONS { .t : { BYTE(1) SHORT(2); LONG(ADDR(.t)) QUAD(4) SQUAD(-5) FILL(0x90) \
         ASSERT(. < 0x1000, \"too big\"); PROVIDE(x = .); HIDDEN(z = .); INCLUDE body.ld } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_MERGE & !SHF_WRITE) *(.rodata) \
         EXCLUDE_FILE(*crtend.o) *(.ctors) *(SORT_BY_INIT_PRIORITY(.init_array.*)) \
         *(SORT_NONE(.fini)) *(REVERSE(.x)) *(SORT_BY_NAME(EXCLUDE_FILE(a.o) .y)) } }",
        "SECTIONS { .t : { libc.a:(.text) :printf.o(.text) *libc.a:*printf.o(.text) \
         *(.text.[a-z]*) *(.text.[!0-9]*) o1/*.o(.text) *libstdc++.a(.text) } }",
        "SECTIONS { .t : { *(COMMON) *(.bss .bss.*) \"odd name.o\"(.data) } }",
        "SECTIONS { OVERLAY : NOCROSSREFS AT(0x4000) SUBALIGN(4) { .a { *(.a) } :ph =0 \
         .b { *(.b) }, } >RAM AT>FLASH :ph =0 }",
        "SECTIONS { OVERLAY 0x1000 : AT (0x4000) { .text0 { o1/*.o(.text) } } }",
        // Names that match top-level keywords are output sections here.
        "SECTIONS { KEEP (NOLOAD) : { } FILL : { } SORT : { } }",
    ] {
        assert_no_errors(s);
    }
}

/// After `>`, `AT>` and `:` at the end of an output section, GNU ld reads
/// a name on through `:`, `,` and `=` (probe accept_glued_tail_names):
/// `RAM:text` is one region, `text=0x90` one segment.
#[test]
fn names_after_section_bodies_go_on_as_ld_reads_them() {
    let s = "SECTIONS { .a : { } >RAM:text .b : { } >RAM AT>ROM:text :data \
             .c : { } :text=0x90 .d : { } >RAM, .e : { } :text, :data= }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::REGION_REF),
        [">RAM:text", ">RAM", ">RAM,"]
    );
    assert_eq!(node_texts(s, SyntaxKind::LMA_REGION_REF), ["AT>ROM:text"]);
    assert_eq!(
        node_texts(s, SyntaxKind::PHDR_REF),
        [":data", ":text=0x90", ":text,", ":data="]
    );
    assert_eq!(node_texts(s, SyntaxKind::FILL_EXPR), Vec::<String>::new());
    // With spaces, they are read apart.
    let s = "SECTIONS { .a : { } >RAM :text , .b : { } :text =0x90 }";
    assert_eq!(node_texts(s, SyntaxKind::REGION_REF), [">RAM"]);
    assert_eq!(node_texts(s, SyntaxKind::PHDR_REF), [":text", ":text"]);
    assert_eq!(node_texts(s, SyntaxKind::FILL_EXPR), ["=0x90"]);
}

/// A quoted symbol starts an address as a name does: GNU ld 2.42 places
/// `.text` at `base - 2` and `.t` at `start` (probe
/// accept_quoted_section_address).
#[test]
fn quoted_symbols_start_section_addresses() {
    for (s, addr) in [
        ("SECTIONS { .text \"base\"-2 : { *(.text) } }", "\"base\"-2"),
        ("SECTIONS { .t \"start\" : { } }", "\"start\""),
        ("SECTIONS { .t \"start\" (NOLOAD) : { } }", "\"start\""),
        (
            "SECTIONS { OVERLAY \"start\" : AT(0x8000) { .o { } } }",
            "\"start\"",
        ),
    ] {
        assert_no_errors(s);
        assert_eq!(node_texts(s, SyntaxKind::SECTION_ADDR), [addr], "{s}");
    }
}

#[test]
fn output_section_parts() {
    let s = "SECTIONS { .data 0x100 (NOLOAD) : AT(_sidata) ALIGN(4) SUBALIGN(2) { } \
             >RAM AT> FLASH :a :b =0 }";
    assert_no_errors(s);
    for (kind, text) in [
        (SyntaxKind::NAME, ".data"),
        (SyntaxKind::SECTION_ADDR, "0x100"),
        (SyntaxKind::SECTION_TYPE, "(NOLOAD)"),
        (SyntaxKind::AT_LMA, "AT(_sidata)"),
        (SyntaxKind::ALIGN_SPEC, "ALIGN(4)"),
        (SyntaxKind::SUBALIGN_SPEC, "SUBALIGN(2)"),
        (SyntaxKind::SECTION_BODY, "{ }"),
        (SyntaxKind::REGION_REF, ">RAM"),
        (SyntaxKind::LMA_REGION_REF, "AT> FLASH"),
        (SyntaxKind::FILL_EXPR, "=0"),
    ] {
        assert_eq!(node_texts(s, kind), [text], "{kind:?}");
    }
    assert_eq!(node_texts(s, SyntaxKind::PHDR_REF), [":a", ":b"]);
    // Regions and segments are referenced by name.
    assert_eq!(
        node_texts(s, SyntaxKind::NAME_REF),
        ["_sidata", "RAM", "FLASH", "a", "b"]
    );
    let s = "SECTIONS { .t : ALIGN_WITH_INPUT ONLY_IF_RO { } }";
    assert_eq!(
        node_texts(s, SyntaxKind::ALIGN_WITH_INPUT),
        ["ALIGN_WITH_INPUT"]
    );
    assert_eq!(
        node_texts(s, SyntaxKind::SECTION_CONSTRAINT),
        ["ONLY_IF_RO"]
    );
}

#[test]
fn call_with_type_keyword_argument_is_a_call() {
    // Without a `:` after it, `(NOLOAD)` is the argument list of a call.
    // (`NOLOAD` and `INFO` are keywords of ld's EXPRESSION state, no
    // symbols, which is the only error.)
    let s = "x = f(NOLOAD);\nSECTIONS { .a g(INFO) + 1 : {} }";
    let messages: Vec<String> = parse(s)
        .errors()
        .iter()
        .map(|e| e.message.clone())
        .collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages.iter().all(|m| m.contains("is a keyword")),
        "{messages:?}"
    );
    assert_eq!(
        node_texts(s, SyntaxKind::CALL_EXPR),
        ["f(NOLOAD)", "g(INFO)"]
    );
    assert_eq!(
        node_texts(s, SyntaxKind::SECTION_TYPE),
        Vec::<String>::new()
    );
}

#[test]
fn section_type_or_address() {
    for (s, ty, addr) in [
        ("SECTIONS { .a (NOLOAD) : {} }", Some("(NOLOAD)"), None),
        ("SECTIONS { .a (TYPE = 1) : {} }", Some("(TYPE = 1)"), None),
        ("SECTIONS { .a (0x1000) : {} }", None, Some("(0x1000)")),
        ("SECTIONS { .a ADDR(.b) : {} }", None, Some("ADDR(.b)")),
        ("SECTIONS { .a 0x1000 : {} }", None, Some("0x1000")),
        (
            "SECTIONS { .a sym (COPY) : {} }",
            Some("(COPY)"),
            Some("sym"),
        ),
        // The type follows an address expression ending in a name.
        (
            "SECTIONS { .a base + off (NOLOAD) : {} }",
            Some("(NOLOAD)"),
            Some("base + off"),
        ),
        (
            "SECTIONS { .a . + off (TYPE = SHT_NOBITS) : {} }",
            Some("(TYPE = SHT_NOBITS)"),
            Some(". + off"),
        ),
        (
            "SECTIONS { .a base + off (READONLY (TYPE = 1)) : {} }",
            Some("(READONLY (TYPE = 1))"),
            Some("base + off"),
        ),
        (
            "SECTIONS { .a base + off () : {} }",
            Some("()"),
            Some("base + off"),
        ),
        (
            "SECTIONS { .a ALIGN(base, 4) (NOLOAD) : {} }",
            Some("(NOLOAD)"),
            Some("ALIGN(base, 4)"),
        ),
    ] {
        assert_no_errors(s);
        assert_eq!(
            node_texts(s, SyntaxKind::SECTION_TYPE),
            Vec::from_iter(ty),
            "{s}"
        );
        assert_eq!(
            node_texts(s, SyntaxKind::SECTION_ADDR),
            Vec::from_iter(addr),
            "{s}"
        );
    }
}

#[test]
fn section_names() {
    let s = "SECTIONS { .text : {} /DISCARD/ : {} \"a b\" : {} .note.gnu.build-id : {} }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::NAME),
        [".text", "/DISCARD/", "\"a b\"", ".note.gnu.build-id"]
    );
    assert_eq!(count_nodes(s, SyntaxKind::OUTPUT_SECTION), 4);
    assert_eq!(count_nodes(s, SyntaxKind::SECTION_ADDR), 0);
    // With a space, `-1` is an address.
    let s = "SECTIONS { .text -1 : {} }";
    assert_eq!(node_texts(s, SyntaxKind::SECTION_ADDR), ["-1"]);
}

#[test]
fn patterns_glue_only_without_spaces() {
    let s = "SECTIONS { .t : { foo-bar.o(.text) a.o b.o *(.a .b.* *crt?.o) \
             libc.a:printf.o /usr/lib/crt0.o } }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::FILE_PATTERN),
        [
            "foo-bar.o",
            "a.o",
            "b.o",
            "*",
            "libc.a:printf.o",
            "/usr/lib/crt0.o"
        ]
    );
    assert_eq!(
        node_texts(s, SyntaxKind::SECTION_PATTERN),
        [".text", ".a", ".b.*", "*crt?.o"]
    );
    assert_eq!(count_nodes(s, SyntaxKind::INPUT_SECTION), 6);
}

#[test]
fn pattern_numbers_before_glob() {
    // GNU ld 2.42 reads input section descriptions in its WILD state, where
    // `/*` written right after a number or a `-` goes on with the pattern.
    let s = "SECTIONS { .text : { 2/*.o(.text) lib-1/*.o(.text) build/2/*.o(.text) } }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::FILE_PATTERN),
        ["2/*.o", "lib-1/*.o", "build/2/*.o"]
    );
}

#[test]
fn pattern_numbers_before_glob_end_no_body() {
    // In commands and expressions, `/*` right after a number opens a
    // comment, which here would run on to the `*/` before a `:`: what a
    // section body item is must not be decided on that, or `build/2` looks
    // like the name of the next output section. GNU ld 2.42 links each of
    // these (probe accept_pattern_number_glob_before_comment).
    for glob in ["build/2/*.o", "lib-1/*.o", "2/*.o", "*-1/*.o"] {
        for next in [".x /* c */ : { }", ".x (NOLOAD) /* c */ : { }"] {
            let s = format!(
                "SECTIONS {{ .t : {{ {glob}(.text) *(.text) }} .d : {{ *(.data) }} {next} }}"
            );
            assert_no_errors(&s);
            assert_eq!(
                node_texts(&s, SyntaxKind::FILE_PATTERN),
                [glob, "*", "*"],
                "{s}"
            );
            assert_eq!(count_nodes(&s, SyntaxKind::OUTPUT_SECTION), 3, "{s}");
        }
        // Nor does the comment make an assignment of the start of the
        // pattern.
        let s = format!("SECTIONS {{ .t : {{ {glob}(.text) }} .d : {{ y /* c */ = 1; }} }}");
        assert_no_errors(&s);
        assert_eq!(node_texts(&s, SyntaxKind::FILE_PATTERN), [glob], "{s}");
        assert_eq!(
            node_texts(&s, SyntaxKind::ASSIGNMENT),
            ["y /* c */ = 1;"],
            "{s}"
        );
    }
    // In a section body, ld reads `/*` right after a name as part of it:
    // `x/* c */ = 1;` is the file names `x/*` and `c` and an assignment of
    // the symbol `*/`, and `x/**/ = 2;` assigns `x/**/` (probe
    // accept_body_assignment_targets).
    let s = "SECTIONS { .t : { x/* c */ = 1; x/**/ = 2; } }";
    assert_no_errors(s);
    assert_eq!(assignment_targets(s), ["*/", "x/**/"]);
    assert_eq!(node_texts(s, SyntaxKind::FILE_PATTERN), ["x/*", "c"]);
    // Followed by an assignment operator, a pattern cut by a comment is the
    // target of an assignment for ld, of the symbol `x-1/*c*/`.
    let s = "SECTIONS { .t : { x-1/*c*/ = 1; y-2/*c*/ += 2; } }";
    assert_no_errors(s);
    assert_eq!(assignment_targets(s), ["x-1/*c*/", "y-2/*c*/"]);
}

#[test]
fn pattern_lists_follow_the_wild_state_of_ld() {
    // GNU ld 2.42 links each of these (probe accept_pattern_list_wild_chars).
    for (text, patterns) in [
        // A comma is part of the names around it, unless spaces separate
        // it from both: ld places only `.b` with the first list.
        ("SECTIONS { .t : { *(.a, .b) } }", &[".a,", ".b"][..]),
        (
            "SECTIONS { .t : { *(.a,.b) *(.c , .d) } }",
            &[".a,.b", ".c", ".d"],
        ),
        // `/*` right after a name goes on with it, whatever follows.
        ("SECTIONS { .t : { *(.text/* c ) } }", &[".text/*", "c"]),
        ("SECTIONS { .t : { *(.a/**/) } }", &[".a/**/"]),
        // `=` and `+=` are part of a name written without spaces.
        ("SECTIONS { .t : { *(.a=b .c+=d) } }", &[".a=b", ".c+=d"]),
    ] {
        assert_no_errors(text);
        assert_eq!(
            node_texts(text, SyntaxKind::SECTION_PATTERN),
            patterns,
            "{text}"
        );
    }
    // A pattern starts with any character of names of the WILD state
    // (probe accept_pattern_punctuation_starts), but `=`, `[` and `]`
    // alone, which are tokens of their own.
    for pattern in [
        "!foo", "+foo", "^foo", "]foo", "=foo", ":foo", "!", "+", "^", ":", "!=",
    ] {
        let text = format!("SECTIONS {{ .t : {{ *({pattern}) KEEP({pattern}*(.k)) }} }}");
        assert_no_errors(&text);
        assert_eq!(
            node_texts(&text, SyntaxKind::SECTION_PATTERN),
            [pattern, ".k"],
            "{text}"
        );
        assert_eq!(
            node_texts(&text, SyntaxKind::FILE_PATTERN),
            ["*", &format!("{pattern}*")],
            "{text}"
        );
    }
    // So does a `:` after a space, also where a name and the `:` look like
    // the start of an output section, which only a `{` after them (and any
    // attributes) makes it (probe accept_pattern_list_colon).
    for (text, patterns) in [
        ("SECTIONS { .t : { *(.a : .b) } }", &[".a", ":", ".b"][..]),
        ("SECTIONS { .t : { *(.a :foo) } }", &[".a", ":foo"]),
        ("SECTIONS { .t : { KEEP(*(.x : .y)) } }", &[".x", ":", ".y"]),
    ] {
        assert_no_errors(text);
        assert_eq!(
            node_texts(text, SyntaxKind::SECTION_PATTERN),
            patterns,
            "{text}"
        );
    }
    let text = "SECTIONS { .t : { *(EXCLUDE_FILE(: x.o) .c) } }";
    assert_no_errors(text);
    assert_eq!(
        node_texts(text, SyntaxKind::FILE_PATTERN),
        ["*", ":", "x.o"]
    );
    // A list left unclosed still ends before a section on its line (probe
    // reject_unclosed_list_before_section).
    let text = "SECTIONS { .t : { *(.text .d : { *(.data) } }";
    assert_eq!(
        count_nodes(text, SyntaxKind::OUTPUT_SECTION),
        2,
        "{}",
        debug_tree(text)
    );
    // A comma written right before a pattern starts it in `KEEP(...)`.
    let text = "SECTIONS { .t : { KEEP(,foo*(.k)) } }";
    assert_no_errors(text);
    assert_eq!(node_texts(text, SyntaxKind::FILE_PATTERN), [",foo*"]);
    let text = "SECTIONS { .t : { INPUT_SECTION_FLAGS/**/(!SHF_WRITE) *(.text) } }";
    assert_no_errors(text);
    assert_eq!(
        node_texts(text, SyntaxKind::FILE_PATTERN),
        ["INPUT_SECTION_FLAGS/**/", "*"]
    );
    // ld ignores characters such as `>`, `<`, `|` and `%` there, with a
    // warning.
    let text = "SECTIONS { .t : { *(.a >> .b | .c % .d < .e) } }";
    assert_no_errors(text);
    assert_eq!(parse(text).invalid_chars().len(), 4);
    assert_eq!(
        node_texts(text, SyntaxKind::SECTION_PATTERN),
        [".a", ".b", ".c", ".d", ".e"]
    );
    // The same in `KEEP(...)`, and an expression after a list is read as
    // before.
    let text = "SECTIONS { .t : { KEEP(2/*.o(.a,)) x = 2*3/4/*c*/; } }";
    assert_no_errors(text);
    assert_eq!(node_texts(text, SyntaxKind::FILE_PATTERN), ["2/*.o"]);
    assert_eq!(node_texts(text, SyntaxKind::SECTION_PATTERN), [".a,"]);
}

#[test]
fn input_list_hash_is_a_name() {
    // In `INPUT` and `GROUP` lists GNU ld 2.42 reads no comment after `#`:
    // it skips the `#` (printing it) and reads the names after it as files
    // (probe accept_input_hash).
    for (text, names) in [
        ("INPUT(e.o #)", &["e.o"][..]),
        ("GROUP(a.o # b.o)", &["a.o", "b.o"]),
        (
            "GROUP(a.o AS_NEEDED(b.o #) c.o#d.o\n)",
            &["a.o", "b.o", "c.o", "d.o"],
        ),
    ] {
        assert_no_errors(text);
        assert_eq!(node_texts(text, SyntaxKind::NAME), names, "{text}");
        let p = parse(text);
        let list = p
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::ARG_LIST)
            .unwrap();
        assert_eq!(
            list.last_token().map(|t| t.kind()),
            Some(SyntaxKind::R_PAREN),
            "{text}"
        );
        assert!(!p.invalid_chars().is_empty(), "{text}");
    }
}

#[test]
fn file_lists_follow_the_input_list_state_of_ld() {
    // A comma written right after a name is part of it (ld looks for the
    // file `a.o,`), one written before a name is not.
    for (text, names) in [
        ("INPUT(a.o, b.o)", &["a.o,", "b.o"][..]),
        ("INPUT(a.o,b.o -lc)", &["a.o,b.o", "-lc"]),
        (
            "GROUP(a.o ,b.o AS_NEEDED(c.o, d.o))",
            &["a.o", "b.o", "c.o,", "d.o"],
        ),
        // A name does not start with a digit, `*` or a lone `-`: ld skips
        // them (`INPUT(2.o)` looks for `.o`).
        ("INPUT(2.o *.a -x)", &[".o", ".a", "x"]),
        (
            "INPUT(=/usr/lib/a.o \"b c.o\")",
            &["=/usr/lib/a.o", "\"b c.o\""],
        ),
        // A `/*` that does not start a name opens a comment.
        ("INPUT(a.o /* b.o */ c.o)", &["a.o", "c.o"]),
    ] {
        assert_no_errors(text);
        assert_eq!(node_texts(text, SyntaxKind::NAME), names, "{text}");
    }
    // ld skips `;`, `{` and `}` in a file list, as it skips `#`, and reads
    // on (probe accept_input_list_skipped_punctuation): they end a list
    // only where no `)` closes it before the next command.
    for (text, names) in [
        ("INPUT(a.o ; b.o)", &["a.o", "b.o"][..]),
        ("INPUT(a.o;b.o)", &["a.o", "b.o"]),
        ("INPUT(a.o { b.o })", &["a.o", "b.o"]),
        ("GROUP(a.o } b.o {)", &["a.o", "b.o"]),
        ("INPUT(; a.o ;)", &["a.o"]),
        ("INPUT(a.o AS_NEEDED(b.o ;) c.o)", &["a.o", "b.o", "c.o"]),
    ] {
        assert_no_errors(text);
        assert_eq!(node_texts(text, SyntaxKind::NAME), names, "{text}");
    }
    // Past the names it looks at for the `)`, the list goes on, as for ld.
    assert_no_errors(&format!("INPUT(a.o ;{})", " b.o".repeat(300)));
    for text in [
        "INPUT(a.o ;\nSECTIONS { .t : { *(.t) } }",
        "INPUT(a.o ;\nENTRY(main)",
        "GROUP(a.o ;\nMEMORY { R : ORIGIN = 0, LENGTH = 1 }",
    ] {
        let p = parse(text);
        assert_eq!(p.errors().len(), 1, "{}", debug_tree(text));
        assert_eq!(node_texts(text, SyntaxKind::NAME)[0], "a.o", "{text}");
        assert_eq!(p.syntax_node().children().count(), 2, "{text}");
    }
    // `STARTUP` takes its file name as other commands do (ld's SCRIPT
    // state), where `#` starts a comment.
    assert_no_errors("STARTUP(crt0.o #\n)");
    // After the list, ld reads the script as before.
    assert_no_errors("INPUT(a.o #)\nx = 2*3/4/*c*/;");
}

#[test]
fn lexer_modes_survive_half_typed_lists() {
    assert_half_typed_survive(
        "SECTIONS { .t : { KEEP(*(.text .text.*)) lib-1/*.o(.data) } } \
         INPUT(a.o # b.o)",
    );
}

#[test]
fn lexer_modes_survive_half_typed_expressions() {
    assert_half_typed_survive(
        "x = y/2 + a~b - (./4) * ALIGN(4); PROVIDE(z = y/*2); \
         SECTIONS { . = ./2; .t y/2 : { } =y/2 }",
    );
}

/// Asserts that every prefix of `script` parses losslessly, with one error
/// at most, where the text stops.
#[track_caller]
fn assert_half_typed_survive(script: &str) {
    for end in script.char_indices().map(|(i, _)| i).chain([script.len()]) {
        let prefix = &script[..end];
        let p = parse(prefix);
        let root = p.syntax_node();
        assert_eq!(root.text().to_string(), prefix);
        // One error at most, where the text stops: at the end of its last
        // token that is not trivia.
        assert!(p.errors().len() <= 1, "{prefix:?}: {:?}", p.errors());
        let last = root
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .last();
        if let (Some(error), Some(last)) = (p.errors().first(), last) {
            assert_eq!(
                error.range.end(),
                last.text_range().end(),
                "{prefix:?}: {error:?}"
            );
        }
    }
}

/// A list stays closed when the parser goes back to lex again what follows
/// it: here after `GROUP(a`, left by `?` in a body, to lex the second
/// `GROUP` in the mode of a body statement.
#[test]
fn lists_stay_closed_when_lexed_again() {
    for (text, kind) in [
        ("GROUP(a ? GROUP(", FragmentKind::OutputSectionBody),
        ("KEEP(a ? KEEP(", FragmentKind::OutputSectionBody),
        ("GROUP(a ? GROUP(", FragmentKind::Script),
        (
            "SECTIONS { .t : { KEEP(*(a) ? INPUT(b # c) } }",
            FragmentKind::Script,
        ),
    ] {
        let p = parse_fragment(text, kind);
        assert_eq!(p.syntax_node().text().to_string(), text, "{kind:?}");
    }
}

#[test]
fn body_statements_reuse_top_level_nodes() {
    let s = "SECTIONS { .t : { . = ALIGN(4); _etext = .; PROVIDE(e = .); \
             ASSERT(1, \"m\"); INCLUDE x.ld } }";
    assert_no_errors(s);
    assert_eq!(
        node_texts(s, SyntaxKind::ASSIGNMENT),
        [". = ALIGN(4);", "_etext = .;", "e = .",]
    );
    assert_eq!(count_nodes(s, SyntaxKind::PROVIDE), 1);
    assert_eq!(count_nodes(s, SyntaxKind::ASSERT_CMD), 1);
    assert_eq!(count_nodes(s, SyntaxKind::INCLUDE_CMD), 1);
    assert_eq!(count_nodes(s, SyntaxKind::DOT_EXPR), 3);
}

#[test]
fn body_commands() {
    let s = "SECTIONS { .t : { KEEP(*(.init)) BYTE(1) SQUAD(2) FILL(0x90) \
             CREATE_OBJECT_SYMBOLS CONSTRUCTORS SORT(CONSTRUCTORS) \
             INPUT_SECTION_FLAGS(SHF_ALLOC & !SHF_WRITE) EXCLUDE_FILE(a.o) *(.c) } }";
    assert_no_errors(s);
    assert_eq!(node_texts(s, SyntaxKind::KEEP), ["KEEP(*(.init))"]);
    assert_eq!(node_texts(s, SyntaxKind::DATA_CMD), ["BYTE(1)", "SQUAD(2)"]);
    assert_eq!(node_texts(s, SyntaxKind::FILL_CMD), ["FILL(0x90)"]);
    assert_eq!(count_nodes(s, SyntaxKind::CREATE_OBJECT_SYMBOLS), 1);
    assert_eq!(count_nodes(s, SyntaxKind::CONSTRUCTORS), 2);
    assert_eq!(
        node_texts(s, SyntaxKind::INPUT_SECTION_FLAGS),
        ["INPUT_SECTION_FLAGS(SHF_ALLOC & !SHF_WRITE)"]
    );
    assert_eq!(
        node_texts(s, SyntaxKind::EXCLUDE_FILE),
        ["EXCLUDE_FILE(a.o)"]
    );
}

#[test]
fn sort_keywords_nest() {
    let s = "SECTIONS { .t : { *(SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*))) } }";
    assert_eq!(
        node_texts(s, SyntaxKind::SORT_SPEC),
        [
            "SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*))",
            "SORT_BY_ALIGNMENT(.text.*)"
        ]
    );
    assert_eq!(
        node_texts(s, SyntaxKind::SECTION_PATTERN_LIST),
        ["(SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*)))"]
    );
    assert_eq!(node_texts(s, SyntaxKind::SECTION_PATTERN), [".text.*"]);
}

#[test]
fn overlay_sections() {
    let s = "SECTIONS { OVERLAY 0x1000 : AT (0x4000) { .text0 { o1/*.o(.text) } :ph \
             .text1 { o2/*.o(.text) } } >RAM }";
    assert_no_errors(s);
    assert_eq!(count_nodes(s, SyntaxKind::OVERLAY_CMD), 1);
    assert_eq!(count_nodes(s, SyntaxKind::OVERLAY_SECTION), 2);
    assert_eq!(node_texts(s, SyntaxKind::NAME), [".text0", ".text1"]);
    assert_eq!(
        node_texts(s, SyntaxKind::FILE_PATTERN),
        ["o1/*.o", "o2/*.o"]
    );
    assert_eq!(node_texts(s, SyntaxKind::REGION_REF), [">RAM"]);
    assert_eq!(node_texts(s, SyntaxKind::PHDR_REF), [":ph"]);
}

#[test]
fn unclosed_body_at_eof_reports_once() {
    for s in [
        "SECTIONS { .text : { *(.text",
        "SECTIONS { .t : { KEEP(*(SORT(.a",
    ] {
        assert_eq!(parse(s).errors().len(), 1, "{}", debug_tree(s));
    }
}

/// Asserts that `text` has one error, on its first line.
#[track_caller]
fn assert_one_error_on_first_line(text: &str) {
    let p = parse(text);
    let first_line = TextRange::up_to((text.find('\n').unwrap() as u32).into());
    assert_eq!(p.errors().len(), 1, "{text:?}\n{}", debug_tree(text));
    assert!(
        first_line.contains_range(p.errors()[0].range),
        "{text:?}: {:?}",
        p.errors()
    );
}

/// A tail typed up to `>`, `AT>`, `:`, `=` or `AT(` at the end of a line
/// ends there when the next line starts an output section: that section
/// parses whole, and the only error is on the line of the tail.
#[test]
fn half_typed_tail_keeps_next_section() {
    for tail in [">", "AT>", ":", "=", "AT("] {
        let s = format!("SECTIONS {{ .a : {{ *(.a) }} {tail}\n .b : {{ *(.b) }} }}");
        assert_one_error_on_first_line(&s);
        let sections = node_texts(&s, SyntaxKind::OUTPUT_SECTION);
        assert!(sections[0].starts_with(".a : { *(.a) }"), "{sections:?}");
        assert_eq!(sections.last().unwrap(), ".b : { *(.b) }", "{tail}");
    }
    // `AT(` and an expression left unfinished in it, before the body.
    let s = "SECTIONS { .a : AT(\n .b : { *(.b) } }";
    assert_one_error_on_first_line(s);
    assert_eq!(
        node_texts(s, SyntaxKind::OUTPUT_SECTION),
        [".a : AT(", ".b : { *(.b) }"]
    );
    // An expression left unfinished after an operator, and the next
    // section with an address, a type or attributes.
    for (s, next) in [
        (
            "SECTIONS { .a : { *(.a) } = 0x90 +\n .b 0x100 (NOLOAD) : { *(.b) } }",
            ".b 0x100 (NOLOAD) : { *(.b) }",
        ),
        (
            "SECTIONS { .a : { *(.a) } =\n .b 0x100 : { *(.b) } }",
            ".b 0x100 : { *(.b) }",
        ),
        // In an expression, `/` divides: no operand ends before `DISCARD/`.
        (
            "SECTIONS { .a : { *(.a) } =\n /DISCARD/ : { *(.b) } }",
            "/DISCARD/ : { *(.b) }",
        ),
        (
            "SECTIONS { .a : { *(.a) } >\n .b : AT(ADDR(.a) + 4) ALIGN(4) { *(.b) } }",
            ".b : AT(ADDR(.a) + 4) ALIGN(4) { *(.b) }",
        ),
    ] {
        assert_one_error_on_first_line(s);
        assert_eq!(node_texts(s, SyntaxKind::OUTPUT_SECTION)[1], next, "{s:?}");
    }
    let s = "SECTIONS { _end =\n\n /DISCARD/ : { *(.b) } }";
    assert_one_error_on_first_line(s);
    assert_eq!(
        node_texts(s, SyntaxKind::OUTPUT_SECTION),
        ["/DISCARD/ : { *(.b) }"]
    );
    // A keyword names no section, so the region before it is no operand
    // followed by the next section (probe reject_region_before_keyword).
    for s in [
        "SECTIONS { .a : { *(.a) } > RAM AT>\n FLASH ALIGN(4) : { *(.b) } }",
        "SECTIONS { .a : { *(.a) } >\n RAM ALIGN(4) : { *(.b) } }",
        "SECTIONS { .a : { *(.a) } :\n text ALIGN(4) : { *(.b) } }",
    ] {
        assert_one_error_on_first_line(s);
    }
    // `AT(lma)` after a body is no section named `AT`, but skipped in the
    // tail (probe reject_lma_after_body).
    let s = "SECTIONS { .a : { *(.a) } AT(0x100) > RAM\n .b : { *(.b) } }";
    assert_one_error_on_first_line(s);
    assert_eq!(
        node_texts(s, SyntaxKind::OUTPUT_SECTION),
        [".a : { *(.a) } AT(0x100) > RAM", ".b : { *(.b) }"]
    );
    assert_eq!(node_texts(s, SyntaxKind::ERROR_NODE), ["AT(0x100)"]);
    assert_eq!(node_texts(s, SyntaxKind::REGION_REF), ["> RAM"]);
}

/// What GNU ld 2.42 reads on across a line break, the recovery from
/// half-typed lines leaves as it is: none of these is cut, though the next
/// line looks like the start of an output section, or a tail, an address
/// or a list goes on there.
#[test]
fn constructs_across_line_breaks_are_not_cut() {
    for s in [
        "SECTIONS { .a : { *(.a) } >\n RAM\n .b : { } }",
        "SECTIONS { .a : { *(.a) } AT>\n FLASH\n .b : { } }",
        "SECTIONS { .a : { *(.a) } =\n 0x90909090\n .b : { } }",
        "SECTIONS { .a : { *(.a) } :\n text\n .b : { } }",
        "SECTIONS { .a : { *(.a) } >\n RAM :\n text\n .b : { } }",
        "SECTIONS { .a :\n { *(.a) } }",
        "SECTIONS { .a 0x100\n : { *(.a) } }",
        "SECTIONS { .a : AT(\n ADDR(.x)\n ) { *(.a) } }",
        "SECTIONS { .a : AT(\n c ? a\n : b\n ) { *(.a) } }",
        "SECTIONS { .a : { *(.a\n .b) } }",
        "SECTIONS { .a : { KEEP(*(\n .x)) } }",
        // The address of a section goes on with what looks like the start
        // of the next one.
        "SECTIONS { .a\n base : { *(.a) } }",
        "SECTIONS { .a 0x1000 +\n SIZEOF(.x) : { *(.a) } }",
        "SECTIONS { OVERLAY 0x2000 +\n SIZEOF(.x) : { .o1 { *(.o1) } } }",
    ] {
        assert_no_errors(s);
    }
    assert_eq!(
        node_texts(
            "SECTIONS { .a 0x1000 +\n SIZEOF(.x) : { *(.a) } }",
            SyntaxKind::SECTION_ADDR
        ),
        ["0x1000 +\n SIZEOF(.x)"]
    );
    // A tail whose operand starts a line takes it, where the next section
    // starts after it on that line.
    for (tail, next) in [
        ("} >\n RAM", ".b : { *(.b) }"),
        ("} > RAM AT>\n FLASH", ".b : { *(.b) }"),
        ("} >\n \"RAM\"", ".b : { *(.b) }"),
        ("} >\n /* c */ RAM", ".b : { *(.b) }"),
        ("} :\n text", ".b : { *(.b) }"),
        ("} :text :\n data", ".b : { *(.b) }"),
        ("} :\n data", "/DISCARD/ : { *(.b) }"),
        ("} :\n text", "OVERLAY 0x2000 : { .o1 { *(.o1) } }"),
        ("} =\n CONSTANT(MAXPAGESIZE)", ".b : { *(.b) }"),
        ("} =\n ORIGIN(FLASH)", ".b : { *(.b) }"),
        ("} =\n MAX(1, 2)", ".b : { *(.b) }"),
        ("} =\n ABSOLUTE(0x90)", ".b : { *(.b) }"),
        ("} =\n LENGTH(RAM) + 1", ".b : { *(.b) }"),
        (
            "} =\n CONSTANT(MAXPAGESIZE)",
            ".b 0x100 : AT(0x6000) { *(.b) }",
        ),
        ("} } >\n RAM", ".b : { *(.b) }"),
        ("} } =\n LENGTH(RAM)", ".b : { *(.b) }"),
        // ld reads `/DISCARD/` as a name in expressions too.
        ("} =\n LENGTH(RAM)", "/DISCARD/ : { *(.b) }"),
    ] {
        let first = if tail.starts_with("} }") {
            "OVERLAY 0x2000 : { .o1 { *(.o1)"
        } else {
            ".a : { *(.a)"
        };
        let s = format!("SECTIONS {{ {first} {tail} {next} }}");
        assert_no_errors(&s);
        let kind = if next.starts_with("OVERLAY") {
            SyntaxKind::OVERLAY_CMD
        } else {
            SyntaxKind::OUTPUT_SECTION
        };
        let nodes = node_texts(&s, kind);
        assert_eq!(nodes.last().map(String::as_str), Some(next), "{s:?}");
    }
}

#[test]
fn unclosed_list_keeps_next_section() {
    let s = "SECTIONS { .text : { *(.text\n .data : { } }";
    assert_eq!(node_texts(s, SyntaxKind::NAME), [".text", ".data"]);
    assert_eq!(node_texts(s, SyntaxKind::SECTION_PATTERN), [".text"]);
    // Before a section with an address, too, from a list, a `KEEP` or a
    // body left unclosed.
    for s in [
        "SECTIONS { .a : { *(.a\n .b 0x100 : { *(.b) } }",
        "SECTIONS { .a : { KEEP(*(.a\n .b 0x100 : { *(.b) } }",
        "SECTIONS { .a : { *(.a)\n .b 0x100 : { *(.b) } }",
    ] {
        assert_one_error_on_first_line(s);
        let sections = node_texts(s, SyntaxKind::OUTPUT_SECTION);
        assert_eq!(sections.last().unwrap(), ".b 0x100 : { *(.b) }", "{s:?}");
        assert_eq!(sections.len(), 2, "{s:?}");
    }
    let s = "SECTIONS { .text : { *(.text)\n .bss (NOLOAD) : { } }";
    assert_eq!(node_texts(s, SyntaxKind::NAME), [".text", ".bss"]);
    let s = "SECTIONS { .text : { *(.text)\n .note.gnu.build-id : { } }";
    assert_eq!(
        node_texts(s, SyntaxKind::NAME),
        [".text", ".note.gnu.build-id"]
    );
}

#[test]
fn unclosed_sections_ends_at_next_command() {
    let s = "SECTIONS { .t : { *(.a)\nMEMORY { R : o = 0, l = 1 }";
    let kinds: Vec<_> = parse(s)
        .syntax_node()
        .children()
        .map(|n| n.kind())
        .collect();
    assert_eq!(
        kinds,
        [SyntaxKind::SECTIONS_CMD, SyntaxKind::MEMORY_CMD],
        "{}",
        debug_tree(s)
    );
}

/// GNU ld's WILD state, in which it reads section bodies, knows no command
/// but `ASSERT`, `INCLUDE` and the `PROVIDE`s: `ENTRY(.text)` there is the
/// file `ENTRY` with its sections, and `FLOAT` or `INSERT AFTER .x` are
/// files (ld 2.42: "cannot find ENTRY", which the inputs decide). A block
/// command with its `{` is a syntax error there, and ends the body.
#[test]
fn command_words_in_a_section_body_are_file_names() {
    for (items, patterns) in [
        ("ENTRY(.text)", &["ENTRY"][..]),
        (
            "INPUT(.text) OUTPUT_FORMAT(.data)",
            &["INPUT", "OUTPUT_FORMAT"],
        ),
        ("REGION_ALIAS(.a .b)", &["REGION_ALIAS"]),
        ("KEEP(ENTRY(.text))", &["ENTRY"]),
        ("FLOAT NOFLOAT", &["FLOAT", "NOFLOAT"]),
        ("INSERT AFTER .x", &["INSERT", "AFTER", ".x"]),
        ("FORCE_COMMON_ALLOCATION", &["FORCE_COMMON_ALLOCATION"]),
    ] {
        let text = format!("SECTIONS {{ .t : {{ {items} *(.t) }} }}");
        let tree = parse(&text);
        assert!(tree.errors().is_empty(), "{text:?}: {:?}", tree.errors());
        let found = node_texts(&text, SyntaxKind::FILE_PATTERN);
        assert_eq!(&found[..found.len() - 1], patterns, "{text:?}");
    }
    let s = "SECTIONS { .t : { *(.a)\nMEMORY { R : o = 0, l = 1 }";
    assert_eq!(parse(s).errors().len(), 1, "{}", debug_tree(s));
}

#[test]
fn keywords_valid_in_sections_do_not_end_it() {
    let s = "SECTIONS { .t : { KEEP(*(.a)) SORT(*)(.b) INPUT_SECTION_FLAGS(SHF_ALLOC) *(.c) \
             EXCLUDE_FILE(x.o) *(.d) PROVIDE(p = .); ASSERT(1, \"m\"); INCLUDE f.ld } \
             ENTRY(main) PROVIDE(q = .); }";
    assert_no_errors(s);
    assert_eq!(parse(s).syntax_node().children().count(), 1);
}

#[test]
fn section_garbage_recovers() {
    for (s, errors, sections) in [
        // In a section body GNU ld ignores `>` and `<` too, with a warning.
        ("SECTIONS { .t : { >> <> *(.a) } }", 0, 1),
        ("SECTIONS { .a { *(.a) } .b : { } }", 1, 2),
        ("SECTIONS { .a : .b : { } }", 1, 2),
        ("SECTIONS { 123 .a : { } }", 1, 1),
        // In a pattern list GNU ld ignores `>` (with a warning).
        ("SECTIONS { .t : { *(.a >> .b) } }", 0, 1),
        ("SECTIONS { .t : { *(.a = .b) } }", 1, 1),
    ] {
        let p = parse(s);
        assert_eq!(p.errors().len(), errors, "{}", debug_tree(s));
        assert_eq!(
            count_nodes(s, SyntaxKind::OUTPUT_SECTION),
            sections,
            "{}",
            debug_tree(s)
        );
    }
}

#[test]
fn deep_sort_does_not_overflow() {
    parse_on_analysis_stack(format!("SECTIONS {{ .t : {{ *({}", "SORT(".repeat(100_000)));
    parse_on_analysis_stack(format!(
        "SECTIONS {{ .t : {{ *({}.a{} }} }}",
        "SORT(".repeat(100_000),
        ")".repeat(100_000)
    ));
    parse_on_analysis_stack(format!("SECTIONS {{ .t : {{ {}*", "SORT(".repeat(100_000)));
    parse_on_analysis_stack(format!(
        "SECTIONS {{ .t : {{ *({}",
        "EXCLUDE_FILE(".repeat(100_000)
    ));
    parse_on_analysis_stack(format!("SECTIONS {{ .t : {{ {}", "KEEP(".repeat(100_000)));
    // Every level left open, as many as the nesting limit allows, looks
    // ahead at the next section's long name as it ends: that is no loop.
    parse_on_analysis_stack(format!(
        "SECTIONS {{ .t : {{ *({}.x\n{} : {{ }} }}",
        "SORT(".repeat(5_000),
        ["a"; 8].join("-")
    ));
}

#[test]
fn unclosed_blocks_before_a_command_report_once() {
    let s = "SECTIONS { .t : { *(.a)\nMEMORY { R : o = 0, l = 1 }";
    assert_eq!(parse(s).errors().len(), 1, "{}", debug_tree(s));
    let s = "SECTIONS { OVERLAY : { .a { *(.a)\nMEMORY { R : o = 0, l = 1 }";
    assert_eq!(parse(s).errors().len(), 1, "{}", debug_tree(s));
}

/// GNU ld reads the flags of `INPUT_SECTION_FLAGS` in its WILD state, as
/// names of patterns: `SHF_ALLOC/*c*/` is one flag, which ld does not know
/// (probe accept_glued_section_flag).
#[test]
fn section_flags_are_names_of_patterns() {
    for (s, flags) in [
        (
            "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC/*c*/) *(.text) } }",
            "INPUT_SECTION_FLAGS(SHF_ALLOC/*c*/)",
        ),
        (
            "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC/*c*/ & SHF_WRITE) *(.text) } }",
            "INPUT_SECTION_FLAGS(SHF_ALLOC/*c*/ & SHF_WRITE)",
        ),
        (
            "SECTIONS { .t : { KEEP(INPUT_SECTION_FLAGS(!SHF_WRITE/*c*/) *(.text)) } }",
            "INPUT_SECTION_FLAGS(!SHF_WRITE/*c*/)",
        ),
    ] {
        assert_no_errors(s);
        assert_eq!(node_texts(s, SyntaxKind::INPUT_SECTION_FLAGS), [flags]);
        assert_eq!(node_texts(s, SyntaxKind::SECTION_PATTERN), [".text"]);
    }
}

#[test]
fn unclosed_section_flags_keep_the_pattern() {
    let s = "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC *(.a) } }";
    assert_eq!(parse(s).errors().len(), 1, "{}", debug_tree(s));
    assert_eq!(node_texts(s, SyntaxKind::FILE_PATTERN), ["*"]);
    assert_eq!(node_texts(s, SyntaxKind::SECTION_PATTERN), [".a"]);
}

#[test]
fn junk_in_keep_is_skipped() {
    for s in [
        "SECTIONS { .t : { KEEP(*(.a), *(.b)) } }",
        "SECTIONS { .t : { KEEP(, ) } }",
    ] {
        let p = parse(s);
        assert_eq!(p.errors().len(), 1, "{}", debug_tree(s));
        assert_eq!(count_nodes(s, SyntaxKind::KEEP), 1, "{}", debug_tree(s));
    }
}

/// Words for random input: tokens, keywords and names, alone or glued.
const FUZZ_WORDS: &[&str] = &[
    "{",
    "}",
    "(",
    ")",
    ":",
    ";",
    ",",
    "=",
    ">",
    "AT",
    "AT>",
    ".text",
    "*",
    "?",
    "-",
    "/",
    "[",
    "]",
    "!",
    "&",
    "KEEP",
    "SORT",
    "EXCLUDE_FILE",
    "INPUT_SECTION_FLAGS",
    "NOLOAD",
    "TYPE",
    "READONLY",
    "OVERLAY",
    "NOCROSSREFS",
    "ALIGN",
    "ONLY_IF_RO",
    "BYTE",
    "FILL",
    "CONSTRUCTORS",
    "PROVIDE",
    "ASSERT",
    "INCLUDE",
    "ENTRY",
    "MEMORY",
    "/DISCARD/",
    "0x10",
    "\"s\"",
    ".",
    "a.o",
    "a.o,",
    "libc.a:x.o",
    "o1/*.o",
    "2/*.o",
    "lib-1/*",
    "INPUT",
    "GROUP",
    "AS_NEEDED",
    "-lc",
    "#",
    "# c\n",
    " ",
    "\n",
    "/* c */",
    "@",
    "=0",
    "~",
    "y/2",
    "a~",
    "y/",
    "BIND",
    "BLOCK",
    "PHDRS",
    "VERSION",
    "EXTERN",
    "SUBALIGN",
    "ASCIZ",
    "|",
];

/// A fixed xorshift sequence, which keeps random tests deterministic: each
/// call gives a number below its argument.
fn xorshift() -> impl FnMut(usize) -> usize {
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    move |bound| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % bound as u64) as usize
    }
}

/// Appends up to 11 random `words` to `text`, some followed by a space.
fn push_random_words(text: &mut String, words: &[&str], next: &mut impl FnMut(usize) -> usize) {
    for _ in 0..next(12) {
        text.push_str(words[next(words.len())]);
        if next(3) == 0 {
            text.push(' ');
        }
    }
}

/// Random token runs inside each kind of `SECTIONS` construct. In debug
/// builds this also catches loops that stop consuming tokens.
#[test]
fn random_section_input_never_panics() {
    let contexts = [
        "SECTIONS { ",
        "SECTIONS { .t : { ",
        "SECTIONS { .t : { KEEP(",
        "SECTIONS { .t : { *(",
        "SECTIONS { .t : { SORT(",
        "SECTIONS { .t : { EXCLUDE_FILE(",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(",
        "SECTIONS { OVERLAY : { ",
        "SECTIONS { OVERLAY : { .a { ",
        "SECTIONS { .t (",
        "SECTIONS { .t : ",
        "SECTIONS { .t : { } ",
        "INPUT(",
        "GROUP(AS_NEEDED(",
        "x = ",
        "MEMORY { R : ORIGIN = ",
        "SECTIONS { .t ",
    ];
    let mut next = xorshift();
    for i in 0..24_000 {
        let mut text = String::from(contexts[i % contexts.len()]);
        push_random_words(&mut text, FUZZ_WORDS, &mut next);
        assert_eq!(parse(&text).syntax_node().text().to_string(), text);
    }
}

// Fragments: files that are included in a block, parsed as its contents.

/// Kinds of the nodes directly under the root of `text` parsed in `kind`,
/// after checking that it parses without errors and losslessly.
fn fragment_children(text: &str, kind: FragmentKind) -> Vec<SyntaxKind> {
    let p = parse_fragment(text, kind);
    let root = p.syntax_node();
    assert!(
        p.errors().is_empty(),
        "{text:?}: {:?}\n{root:#?}",
        p.errors()
    );
    assert_eq!(root.text().to_string(), text);
    assert_eq!(root.kind(), SyntaxKind::SCRIPT);
    root.children().map(|n| n.kind()).collect()
}

/// Texts of the nodes of `kind` in `text` parsed in `fragment`.
fn fragment_node_texts(text: &str, fragment: FragmentKind, kind: SyntaxKind) -> Vec<String> {
    parse_fragment(text, fragment)
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == kind)
        .map(|n| n.text().to_string())
        .collect()
}

#[test]
fn script_fragment_is_a_whole_script() {
    for s in SAMPLES {
        let (whole, fragment) = (parse(s), parse_fragment(s, FragmentKind::Script));
        assert_eq!(
            format!("{:#?}", whole.syntax_node()),
            format!("{:#?}", fragment.syntax_node())
        );
        assert_eq!(whole.errors(), fragment.errors());
    }
}

#[test]
fn memory_body_fragment() {
    use SyntaxKind::*;
    let text = "/* regions */\n\
                FLASH (rx) : ORIGIN = 0, LENGTH = 1M\n\
                \"R A M\" (rw) : org = 0x20000000, l = 128K\n\
                INCLUDE more.ld\n";
    assert_eq!(
        fragment_children(text, FragmentKind::MemoryBody),
        [MEMORY_REGION, MEMORY_REGION, INCLUDE_CMD]
    );
    let root = parse_fragment(text, FragmentKind::MemoryBody).syntax_node();
    let names: Vec<_> = Script::cast(root)
        .unwrap()
        .memory_regions()
        .map(|r| r.name().unwrap().text())
        .collect();
    assert_eq!(names, ["FLASH", "R A M"]);
}

#[test]
fn sections_body_fragment() {
    use SyntaxKind::*;
    let text = ".text : { *(.text*) } > FLASH\n\
                _etext = .;\n\
                PROVIDE(_end = .);\n\
                ASSERT(_etext < 0x1000, \"too big\")\n\
                OVERLAY : { .a { *(.a) } }\n\
                ENTRY(main)\n\
                INCLUDE more.ld\n\
                /DISCARD/ : { *(.comment) }\n";
    assert_eq!(
        fragment_children(text, FragmentKind::SectionsBody),
        [
            OUTPUT_SECTION,
            ASSIGNMENT,
            PROVIDE,
            ASSERT_CMD,
            OVERLAY_CMD,
            COMMAND,
            INCLUDE_CMD,
            OUTPUT_SECTION
        ]
    );
    let root = parse_fragment(text, FragmentKind::SectionsBody).syntax_node();
    let names: Vec<_> = Script::cast(root)
        .unwrap()
        .output_sections()
        .map(|s| s.name().unwrap().text())
        .collect();
    assert_eq!(names, [".text", "/DISCARD/"]);
}

#[test]
fn output_section_body_fragment() {
    use SyntaxKind::*;
    let text = "*(.text .text.*)\n\
                KEEP(*(.isr_vector))\n\
                SORT(*)(.ctors)\n\
                LONG(0)\n\
                FILL(0xff)\n\
                . = ALIGN(4);\n\
                _etext = .;\n\
                PROVIDE(_x = .);\n\
                ASSERT(1, \"m\");\n\
                CONSTRUCTORS\n\
                INCLUDE more.ld\n";
    assert_eq!(
        fragment_children(text, FragmentKind::OutputSectionBody),
        [
            INPUT_SECTION,
            KEEP,
            INPUT_SECTION,
            DATA_CMD,
            FILL_CMD,
            ASSIGNMENT,
            ASSIGNMENT,
            PROVIDE,
            ASSERT_CMD,
            CONSTRUCTORS,
            INCLUDE_CMD
        ]
    );
}

#[test]
fn empty_fragments_have_no_errors() {
    for kind in [
        FragmentKind::MemoryBody,
        FragmentKind::SectionsBody,
        FragmentKind::OutputSectionBody,
    ] {
        assert_eq!(fragment_children("", kind), []);
        assert_eq!(fragment_children(" /* c */\n", kind), []);
    }
}

#[test]
fn stray_brace_in_fragment_is_one_error() {
    use FragmentKind::*;
    for (kind, text, item) in [
        (
            MemoryBody,
            "FLASH : ORIGIN = 0, LENGTH = 1M\n}\nRAM : ORIGIN = 1, LENGTH = 2\n",
            SyntaxKind::MEMORY_REGION,
        ),
        (
            SectionsBody,
            ".a : { *(.a) }\n}\n.b : { *(.b) }\n",
            SyntaxKind::OUTPUT_SECTION,
        ),
        (
            OutputSectionBody,
            "*(.a)\n}\n*(.b)\n",
            SyntaxKind::INPUT_SECTION,
        ),
    ] {
        let p = parse_fragment(text, kind);
        let root = p.syntax_node();
        assert_eq!(root.text().to_string(), text);
        let errors: Vec<_> = p
            .errors()
            .iter()
            .map(|e| (e.message.as_str(), &text[e.range]))
            .collect();
        assert_eq!(errors, [("unmatched `}`", "}")], "{root:#?}");
        assert_eq!(fragment_node_texts(text, kind, item).len(), 2, "{root:#?}");
    }
}

#[test]
fn misplaced_command_in_fragment_is_one_error() {
    use FragmentKind::*;
    use SyntaxKind::*;
    // What cannot appear in the block is reported and parsed as it would
    // be outside of it, so its contents are still seen.
    let text =
        "FLASH : ORIGIN = 0, LENGTH = 1\nSECTIONS { .t : {} }\nRAM : ORIGIN = 1, LENGTH = 2\n";
    let p = parse_fragment(text, MemoryBody);
    assert_eq!(p.errors().len(), 1, "{:#?}", p.syntax_node());
    assert_eq!(&text[p.errors()[0].range], "SECTIONS");
    assert_eq!(
        p.errors()[0].message,
        "`SECTIONS` is not allowed inside an INCLUDEd MEMORY fragment"
    );
    assert_eq!(
        fragment_node_texts(text, MemoryBody, OUTPUT_SECTION),
        [".t : {}"]
    );
    assert_eq!(
        fragment_node_texts(text, MemoryBody, MEMORY_REGION).len(),
        2
    );

    let text = ".a : {}\nMEMORY { R : o = 0, l = 1 }\n.b : {}\n";
    let p = parse_fragment(text, SectionsBody);
    assert_eq!(p.errors().len(), 1, "{:#?}", p.syntax_node());
    assert_eq!(&text[p.errors()[0].range], "MEMORY");
    assert_eq!(
        p.errors()[0].message,
        "`MEMORY` is not allowed inside an INCLUDEd SECTIONS fragment"
    );
    assert_eq!(
        fragment_node_texts(text, SectionsBody, MEMORY_REGION).len(),
        1
    );
    assert_eq!(
        fragment_node_texts(text, SectionsBody, OUTPUT_SECTION).len(),
        2
    );

    // An output section cannot be nested in another.
    let text = "*(.a)\n.t : { *(.b) }\n*(.c)\n";
    let p = parse_fragment(text, OutputSectionBody);
    assert_eq!(p.errors().len(), 1, "{:#?}", p.syntax_node());
    assert_eq!(&text[p.errors()[0].range], ".t");
    assert_eq!(
        p.errors()[0].message,
        "`.t` is not allowed inside an INCLUDEd output section body fragment"
    );
    assert_eq!(
        fragment_node_texts(text, OutputSectionBody, OUTPUT_SECTION),
        [".t : { *(.b) }"]
    );
    assert_eq!(
        fragment_node_texts(text, OutputSectionBody, INPUT_SECTION).len(),
        3
    );

    let text = "*(.a)\nMEMORY { R : o = 0, l = 1 }\n*(.b)\n";
    let p = parse_fragment(text, OutputSectionBody);
    assert_eq!(p.errors().len(), 1, "{:#?}", p.syntax_node());
    assert_eq!(
        p.errors()[0].message,
        "`MEMORY` is not allowed inside an INCLUDEd output section body fragment"
    );
    assert_eq!(
        fragment_node_texts(text, OutputSectionBody, MEMORY_REGION).len(),
        1
    );
    assert_eq!(
        fragment_node_texts(text, OutputSectionBody, INPUT_SECTION).len(),
        2
    );
}

#[test]
fn deep_nesting_in_fragments_does_not_overflow() {
    use FragmentKind::*;
    parse_fragment_on_analysis_stack(format!("*({}", "SORT(".repeat(100_000)), OutputSectionBody);
    parse_fragment_on_analysis_stack("SORT(".repeat(100_000), OutputSectionBody);
    parse_fragment_on_analysis_stack("KEEP(".repeat(100_000), OutputSectionBody);
    parse_fragment_on_analysis_stack(
        format!(".t : {{ *({}", "SORT(".repeat(100_000)),
        SectionsBody,
    );
    parse_fragment_on_analysis_stack(format!("R : ORIGIN = {}0", "(".repeat(100_000)), MemoryBody);
}

/// Random token runs in each kind of fragment, also after the start of a
/// construct. In debug builds this also catches loops that stop consuming
/// tokens.
#[test]
fn random_fragment_input_never_panics() {
    use FragmentKind::*;
    let contexts = [
        (MemoryBody, ""),
        (MemoryBody, "R "),
        (MemoryBody, "R (rx) : ORIGIN = 0, "),
        (SectionsBody, ""),
        (SectionsBody, ".t : "),
        (SectionsBody, "OVERLAY : { "),
        (OutputSectionBody, ""),
        (OutputSectionBody, "*("),
        (OutputSectionBody, "KEEP("),
        (OutputSectionBody, "GROUP("),
        (SectionsBody, ".t : { KEEP("),
    ];
    let memory_words = [
        "FLASH",
        "(rx)",
        "rwx",
        "ORIGIN",
        "LENGTH",
        "org",
        "l",
        "0x20000000",
        "128K",
    ];
    let words: Vec<&str> = FUZZ_WORDS.iter().chain(&memory_words).copied().collect();
    let mut next = xorshift();
    for i in 0..18_000 {
        let (kind, prefix) = contexts[i % contexts.len()];
        let mut text = String::from(prefix);
        push_random_words(&mut text, &words, &mut next);
        let p = parse_fragment(&text, kind);
        assert_eq!(p.syntax_node().kind(), SyntaxKind::SCRIPT);
        assert_eq!(p.syntax_node().text().to_string(), text, "{kind:?}");
    }
}

/// The scripts that [`mutated_scripts_never_stop_the_parser`] mutates: the
/// corpus and the ld probes of the analysis crate.
fn real_scripts() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    for dir in [
        root.join("tests/corpus"),
        root.join("../analysis/tests/ld_probes"),
        root.join("../analysis/tests/ld_probes/included"),
    ] {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_file() && path.extension().is_some_and(|e| e != "txt") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    paths
        .iter()
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect()
}

/// Words that [`mutate`] inserts: punctuation, comment and string ends,
/// keywords, and names glued to what ld reads on with them.
const MUTATION_WORDS: &[&str] = &[
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ";",
    ":",
    ",",
    "=",
    "+",
    "-",
    "*",
    "/",
    "~",
    "!",
    "|",
    "&",
    "<",
    ">",
    "?",
    "%",
    "^",
    "\"",
    "#",
    "\n",
    "\r\n",
    " ",
    "\t",
    "/*",
    "*/",
    " : {",
    "0x10",
    "1",
    "K",
    "SECTIONS",
    "MEMORY",
    "PHDRS",
    "VERSION",
    "KEEP",
    "AT",
    "AT>",
    ">",
    ":text",
    "INCLUDE",
    "INPUT",
    "GROUP",
    "AS_NEEDED",
    "PROVIDE",
    "ASSERT",
    "OVERLAY",
    "SORT",
    "EXCLUDE_FILE",
    "INPUT_SECTION_FLAGS",
    "NOCROSSREFS",
    "ALIGN",
    "DEFINED",
    "SIZEOF",
    "ORIGIN",
    "LENGTH",
    ".text",
    "*(",
    "RAM",
    "x=1;",
    "_etext=.;",
    "y/2",
    "a~b",
    ".a,",
    "x/*",
    "\u{e9}",
    "@",
    "\u{feff}",
    "/DISCARD/",
    "NOLOAD",
    " ? 1 : ",
    "((",
    "))",
    "$",
    "\\",
    "extern \"C++\"",
    "global:",
    "local:",
    "CONSTRUCTORS",
    "=0x90",
    "FILL",
    "BYTE",
];

/// `seed` with one to six random changes: a word of [`MUTATION_WORDS`]
/// inserted, a run deleted, a run copied elsewhere, a character replaced,
/// the text cut short, a space removed (gluing what it separated), or a
/// piece of one of `others` inserted.
fn mutate(seed: &str, others: &[String], next: &mut impl FnMut(usize) -> usize) -> String {
    let mut text: Vec<char> = seed.chars().collect();
    for _ in 0..=next(6) {
        let len = text.len();
        let at = next(len + 1);
        let end = |n: usize, next: &mut dyn FnMut(usize) -> usize| (at + 1 + next(n)).min(len);
        match next(8) {
            0 | 1 => {
                let word = MUTATION_WORDS[next(MUTATION_WORDS.len())];
                text.splice(at..at, word.chars());
            }
            2 if at < len => {
                let end = end(16, next);
                text.drain(at..end);
            }
            3 if at < len => {
                let piece = text[at..end(40, next)].to_vec();
                let to = next(len + 1);
                text.splice(to..to, piece);
            }
            4 if at < len => {
                let word = MUTATION_WORDS[next(MUTATION_WORDS.len())];
                text[at] = word.chars().next().unwrap_or(' ');
            }
            5 => text.truncate(at),
            6 if at < len && text[at].is_whitespace() => {
                text.remove(at);
            }
            _ => {
                let other: Vec<char> = others[next(others.len())].chars().collect();
                if !other.is_empty() {
                    let from = next(other.len());
                    let to = (from + 1 + next(80)).min(other.len());
                    text.splice(at..at, other[from..to].iter().copied());
                }
            }
        }
    }
    text.into_iter().collect()
}

/// Real scripts, mutated: as a whole script and as an included section
/// body, the parser ends and keeps the text. The tests run in a debug
/// build, where a parsing loop that does not get on fails an assertion
/// (see `Parser::ensure_progress`), as a lookahead that runs on without
/// end does: so this catches both, as fuzzing with these assertions on
/// first found a body item that consumed nothing.
#[test]
fn mutated_scripts_never_stop_the_parser() {
    let scripts = real_scripts();
    assert!(scripts.len() > 50, "{} scripts", scripts.len());
    let mut next = xorshift();
    for i in 0..3_000 {
        let text = mutate(&scripts[i % scripts.len()], &scripts, &mut next);
        for kind in [FragmentKind::Script, FragmentKind::OutputSectionBody] {
            let p = parse_fragment(&text, kind);
            assert_eq!(p.syntax_node().text().to_string(), text, "{kind:?}");
        }
    }
}

#[test]
fn version_takes_at_least_one_node() {
    // GNU ld 2.42: `VERSION { }` is a syntax error at `}`.
    for text in ["VERSION { }", "VERSION {\n/* none */\n}\n"] {
        let p = parse(text);
        let errors: Vec<(&str, &str)> = p
            .errors()
            .iter()
            .map(|e| (e.message.as_str(), &text[e.range]))
            .collect();
        assert_eq!(
            errors,
            [("`VERSION` takes at least one version node", "}")],
            "{text:?}"
        );
    }
    assert_no_errors("VERSION { V1 { }; }");
    assert_no_errors("VERSION { { global: *; }; }");
}

#[test]
fn bind_with_glued_comment_does_not_panic() {
    for text in [
        "SECTIONS { .text BIND/* c */(0x1000) : { } }",
        "SECTIONS { .text BIND/**/(0x1000) : { } }",
    ] {
        let p = parse(text);
        assert_eq!(p.syntax_node().text().to_string(), text);
        assert!(
            !p.errors().is_empty(),
            "{text:?} should report a syntax error"
        );
    }
    assert_no_errors("SECTIONS { .text BIND /* c */ (0x1000) : { } }");
}

#[test]
fn deep_parens_in_phdrs_segment_type_do_not_hit_step_limit() {
    on_analysis_stack(|| {
        let ok = format!(
            "PHDRS {{ a {}PT_LOAD{}; }}",
            "(".repeat(4_998),
            ")".repeat(4_998)
        );
        assert_no_errors(&ok);

        let too_deep = format!("PHDRS {{ a {}; }}", "(".repeat(10_000));
        let p = parse(&too_deep);
        assert_eq!(p.syntax_node().text().to_string(), too_deep);
        let depth_errors = p
            .errors()
            .iter()
            .filter(|e| e.message == "nesting is too deep")
            .count();
        assert_eq!(depth_errors, 1, "{:?}", p.errors());
    });
}

#[test]
fn output_section_and_overlay_attribute_order_and_uniqueness() {
    assert_no_errors(
        "SECTIONS { .t : AT(0) ALIGN(4) ALIGN_WITH_INPUT SUBALIGN(4) ONLY_IF_RO { } }",
    );
    assert_no_errors("SECTIONS { OVERLAY : NOCROSSREFS AT(0) SUBALIGN(4) { .a { } } }");

    for bad in [
        "SECTIONS { .t : ALIGN(4) AT(0) { } }",
        "SECTIONS { .t : SUBALIGN(4) ALIGN(4) { } }",
        "SECTIONS { .t : ALIGN_WITH_INPUT ALIGN(4) { } }",
        "SECTIONS { .t : ONLY_IF_RO SUBALIGN(4) { } }",
        "SECTIONS { .t : AT(0) AT(4) { } }",
        "SECTIONS { .t : ALIGN(4) ALIGN(8) { } }",
        "SECTIONS { .t : ALIGN_WITH_INPUT ALIGN_WITH_INPUT { } }",
        "SECTIONS { .t : ONLY_IF_RO ONLY_IF_RW { } }",
        "SECTIONS { OVERLAY : ALIGN(4) { .a { } } }",
        "SECTIONS { OVERLAY : ALIGN_WITH_INPUT { .a { } } }",
        "SECTIONS { OVERLAY : ONLY_IF_RO { .a { } } }",
        "SECTIONS { OVERLAY : SPECIAL { .a { } } }",
        "SECTIONS { OVERLAY : AT(0) NOCROSSREFS { .a { } } }",
        "SECTIONS { OVERLAY : SUBALIGN(4) AT(0) { .a { } } }",
        "SECTIONS { OVERLAY : NOCROSSREFS NOCROSSREFS { .a { } } }",
        "SECTIONS { OVERLAY : AT(0) AT(4) { .a { } } }",
    ] {
        let p = parse(bad);
        assert_eq!(p.errors().len(), 1, "{bad:?}: {:?}", p.errors());
    }
}

#[test]
fn input_section_flags_strict_grammar() {
    for good in [
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(!SHF_WRITE) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC & !SHF_WRITE) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC&SHF_EXECINSTR) *(.text) } }",
    ] {
        assert_no_errors(good);
    }

    for bad in [
        "SECTIONS { .t : { INPUT_SECTION_FLAGS() *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC SHF_EXECINSTR) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC &) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(& SHF_ALLOC) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(SHF_ALLOC & & SHF_WRITE) *(.text) } }",
        "SECTIONS { .t : { INPUT_SECTION_FLAGS(! SHF_WRITE) *(.text) } }",
    ] {
        let p = parse(bad);
        assert_eq!(p.errors().len(), 1, "{bad:?}: {:?}", p.errors());
    }
}

#[test]
fn slash_and_tilde_names_and_extern_discard() {
    for good in [
        "MEMORY { / : o = 0, l = 1K, /ram : o = 1K, l = 1K, ~ram : o = 2K, l = 1K }",
        "PHDRS { / PT_LOAD; /seg PT_LOAD; ~seg PT_LOAD; }",
        "SECTIONS { / : { } >/ AT>/ :/ }",
        "SECTIONS { ~sec : { } >~ram AT>~ram :~seg }",
        "SECTIONS { OVERLAY : { / { } ~ov { } } >/ram AT>/ram :/seg }",
        "EXTERN(/DISCARD/)",
        "EXTERN(/DISCARD/x)",
        "EXTERN(/DISCARD/, foo)",
    ] {
        assert_no_errors(good);
    }

    for bad in [
        "MEMORY { ~ : o = 0, l = 1K }",
        "PHDRS { ~ PT_LOAD; }",
        "SECTIONS { ~ : { } }",
        "SECTIONS { OVERLAY : { ~ { } } }",
        "SECTIONS { .t : { } >~ }",
        "SECTIONS { .t : { } AT>~ }",
        "SECTIONS { .t : { } :~ }",
        "EXTERN(/foo)",
        "EXTERN(~foo)",
    ] {
        let p = parse(bad);
        assert!(!p.errors().is_empty(), "{bad:?} should error");
    }
}

#[test]
fn phdrs_segment_type_ternary_and_tilde() {
    assert_no_errors("PHDRS { a x ? 1 : 2; }");
    assert_no_errors("PHDRS { a x~y; }");
    assert!(!parse("PHDRS { a x ~y; }").errors().is_empty());
}

#[test]
fn memory_trailing_comma_bang_attrs_and_provide_body_comma() {
    let p = parse("MEMORY { R : o = 0, l = 1K, }");
    assert_eq!(p.errors().len(), 1, "{:?}", p.errors());

    let frag = parse_fragment("R : o = 0, l = 1K,", FragmentKind::MemoryBody);
    assert!(frag.errors().is_empty(), "{:?}", frag.errors());

    for good in [
        "MEMORY { R (!r) : o = 0, l = 1K }",
        "MEMORY { R (! r) : o = 0, l = 1K }",
        "MEMORY { R (!r!x) : o = 0, l = 1K }",
        "MEMORY { R (r!w!x) : o = 0, l = 1K }",
    ] {
        assert_no_errors(good);
    }

    for bad in [
        "MEMORY { R (!) : o = 0, l = 1K }",
        "MEMORY { R (r!) : o = 0, l = 1K }",
        "MEMORY { R (r!!x) : o = 0, l = 1K }",
    ] {
        let p = parse(bad);
        assert_eq!(p.errors().len(), 1, "{bad:?}: {:?}", p.errors());
    }

    for bad in [
        "SECTIONS { .t : { PROVIDE(x = 1), } }",
        "SECTIONS { .t : { PROVIDE_HIDDEN(x = 1), } }",
        "SECTIONS { .t : { HIDDEN(x = 1), } }",
    ] {
        let p = parse(bad);
        assert!(!p.errors().is_empty(), "{bad:?} should error");
    }

    for good in [
        "PROVIDE(x = 1),",
        "SECTIONS { PROVIDE(x = 1), }",
        "SECTIONS { .t : { x = 1, } }",
        "SECTIONS { .t : { PROVIDE(x = 1); } }",
    ] {
        assert_no_errors(good);
    }
}

#[test]
fn version_grammar_fidelity() {
    for good in [
        "VERSION { V1 { global: a::b; a::::b; a::; *::a; \"a+b\"; }; }",
        "VERSION { V1 { global::a; local::b; extern; }; }",
        "VERSION { V1 { extern \"C++\" { extern \"C\" { a; }; }; }; }",
        "VERSION { V1 { global: a+; b~; }; }",
    ] {
        assert_no_errors(good);
    }

    for bad in [
        "VERSION { V1 { extern { a; }; }; }",
        "VERSION { V1 { extern \"C++\" { global: a; }; }; }",
        "VERSION { V1 { extern \"C++\" { local: a; }; }; }",
        "VERSION { V1 { extern \"C++\" { }; }; }",
        "VERSION { V1 { global: }; }",
        "VERSION { V1 { local: }; }",
        "VERSION { V1 { global: local: a; }; }",
        "VERSION { { global: *; } V1; }",
        "VERSION { V1 { global: a:b; }; }",
        "VERSION { V1 { global: a:::b; }; }",
        "VERSION { V1 { global: ::a; }; }",
        "VERSION { V1 { global: a:; }; }",
        "VERSION { V1 { global: a+b; }; }",
        "VERSION { V1 { global: a~b; }; }",
        "VERSION { \"V1\"foo { global: a; }; }",
        "VERSION { V1 { global: \"a\"b; }; }",
    ] {
        let p = parse(bad);
        assert!(!p.errors().is_empty(), "{bad:?} should error");
    }
}

#[test]
fn exported_keyword_helpers() {
    assert!(syntax::is_script_keyword("SECTIONS"));
    assert!(syntax::is_script_keyword("org"));
    assert!(!syntax::is_script_keyword("NOLOAD"));
    assert!(!syntax::is_script_keyword("foo"));

    assert!(syntax::is_expression_keyword("NOLOAD"));
    assert!(syntax::is_expression_keyword("ALIGN"));
    assert!(!syntax::is_expression_keyword("SECTIONS"));
    assert!(!syntax::is_expression_keyword("foo"));

    assert!(syntax::is_wild_keyword("KEEP"));
    assert!(syntax::is_wild_keyword("SORT_BY_NAME"));
    assert!(!syntax::is_wild_keyword("SECTIONS"));
    assert!(!syntax::is_wild_keyword("foo"));
}
