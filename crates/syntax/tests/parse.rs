use expect_test::expect_file;
use syntax::{parse, SyntaxKind, SyntaxNode};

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
         SEARCH_DIR(=/usr/lib)\n\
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
    let p = parse("@@@ ENTRY(main)");
    assert_eq!(p.errors().len(), 1);
    assert!(debug_tree("@@@ ENTRY(main)").contains("COMMAND"));
}

#[test]
fn unterminated_comment_reports_once() {
    assert_eq!(parse("ENTRY(a) /* x").errors().len(), 1);
}

#[test]
fn unterminated_string_reports_once() {
    let p = parse("x = \"abc");
    let unterminated = p
        .errors()
        .iter()
        .filter(|e| e.message == "unterminated string")
        .count();
    assert_eq!(unterminated, 1, "{}", debug_tree("x = \"abc"));
    let p = parse("REGION_ALIAS(\"abc");
    let messages: Vec<_> = p.errors().iter().map(|e| e.message.as_str()).collect();
    assert_eq!(messages, ["unterminated string", "expected `)`"]);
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

#[test]
fn every_top_level_command_parses_without_errors() {
    for s in [
        "ENTRY(main)",
        "INCLUDE memory.ld",
        "INCLUDE \"memory.ld\"",
        "INPUT(a.o b.o, -lc)",
        "GROUP(libc.a AS_NEEDED(libm.so, libdl.so))",
        "OUTPUT(firmware.elf)",
        "SEARCH_DIR(\"=/usr/local/lib\"); SEARCH_DIR(=/usr/lib)",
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
