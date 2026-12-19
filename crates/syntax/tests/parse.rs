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
    "x = 1 + 2 * 3 << 1 == 14 ? a : b;",
    "y = ALIGN(., 8) - ADDR(.text); z = -~!1; w = (a);",
    "a = ALIGN(",
    "a = b ? c",
    "HIDDEN = 5; EXTERN(INCLUDE)",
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
        "EXTERN(INCLUDE)",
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
    for s in ["HIDDEN = 5;", "ENTRY = 1; INSERT += 2;", "FLOAT = 1;"] {
        assert_no_errors(s);
        assert!(
            has_node(&parse(s).syntax_node(), SyntaxKind::ASSIGNMENT),
            "{s}"
        );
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

/// Parses `text` on a thread with the default test stack size, 2 MB.
fn parse_on_small_stack(text: String) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let p = parse(&text);
            assert!(!p.errors().is_empty());
            assert_eq!(p.syntax_node().text().to_string(), text);
        })
        .unwrap()
        .join()
        .expect("parser overflowed the stack");
}

#[test]
fn deep_parens_do_not_overflow() {
    parse_on_small_stack(format!("a = {}1;", "(".repeat(100_000)));
    parse_on_small_stack(format!(
        "a = {}1{};",
        "(".repeat(100_000),
        ")".repeat(100_000)
    ));
    parse_on_small_stack(format!("a = {}1;", "f(".repeat(100_000)));
}

#[test]
fn deep_prefix_operators_do_not_overflow() {
    parse_on_small_stack(format!("a = {}1;", "-".repeat(100_000)));
}

#[test]
fn deep_ternary_chain_does_not_overflow() {
    parse_on_small_stack(format!("a = {}c;", "b ? c : ".repeat(100_000)));
    parse_on_small_stack(format!("a = {}c;", "b ? ".repeat(100_000)));
    parse_on_small_stack(format!("a = {}c;", "b ? (".repeat(100_000)));
}

#[test]
fn deep_as_needed_does_not_overflow() {
    parse_on_small_stack(format!("GROUP({}", "AS_NEEDED(".repeat(100_000)));
}

#[test]
fn long_left_assoc_chain_does_not_overflow() {
    parse_on_small_stack(format!("a = 1{}", "+1".repeat(100_000)));
}

#[test]
fn moderate_nesting_is_fine() {
    let text = format!("a = {}1{};", "(".repeat(200), ")".repeat(200));
    assert_no_errors(&text);
    assert_no_errors(&format!("a = {}c;", "b ? c : ".repeat(200)));
    assert_no_errors(&format!("a = {}1;", "-".repeat(200)));
}

#[test]
fn too_deep_nesting_reports_once() {
    let text = format!("a = {}1{};", "(".repeat(1000), ")".repeat(1000));
    let p = parse(&text);
    let n = p
        .errors()
        .iter()
        .filter(|e| e.message == "nesting is too deep")
        .count();
    assert_eq!(n, 1);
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

#[test]
fn deep_version_extern_does_not_overflow() {
    parse_on_small_stack(format!(
        "VERSION {{ V {{ {}",
        "extern \"C\" {".repeat(100_000)
    ));
    parse_on_small_stack(format!("VERSION {{ V {{ {}", "extern {".repeat(100_000)));
}
