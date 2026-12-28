use syntax::ast::{AstNode, Expr, Item, Script};
use syntax::{parse, SyntaxKind};

fn script(text: &str) -> Script {
    let parse = parse(text);
    assert!(parse.errors().is_empty(), "{text:?}: {:?}", parse.errors());
    Script::cast(parse.syntax_node()).unwrap()
}

#[test]
fn ast_memory_region() {
    let s = script("MEMORY { RAM (xrw) : ORIGIN = 0x20000000, LENGTH = 128K }");
    let r = s.memory_regions().next().unwrap();
    assert_eq!(r.name().unwrap().text(), "RAM");
    assert_eq!(r.attrs().as_deref(), Some("xrw"));
    assert!(matches!(r.origin(), Some(Expr::Literal(_))));
    assert!(matches!(r.length(), Some(Expr::Literal(_))));
}

#[test]
fn ast_memory_region_without_attrs() {
    let s = script("MEMORY { ROM : o = 0, l = 1K }");
    let r = s.memory_regions().next().unwrap();
    assert_eq!(r.name().unwrap().text(), "ROM");
    assert_eq!(r.attrs(), None);
}

#[test]
fn quoted_names_in_memory_and_references() {
    let s = script(
        "MEMORY { \"My Ram\" (rw) : ORIGIN = 0, LENGTH = 1K }\nSECTIONS { .d : {} >\"My Ram\" AT> \"My Ram\" :\"seg\" }",
    );
    let r = s.memory_regions().next().unwrap();
    assert_eq!(r.name().unwrap().text(), "My Ram");
    assert_eq!(r.attrs().as_deref(), Some("rw"));
    let sec = s.output_sections().next().unwrap();
    assert_eq!(sec.region().unwrap().text(), "My Ram");
    assert_eq!(sec.lma_region().unwrap().text(), "My Ram");
    assert_eq!(sec.phdrs().next().unwrap().text(), "seg");
}

#[test]
fn dot_target_does_not_expose_rhs_as_target() {
    let s = script(". = foo; x = y;");
    let mut it = s.items();
    let Some(Item::Assignment(dot)) = it.next() else {
        panic!()
    };
    assert!(dot.target().is_none() && dot.target_is_dot());
    let Some(Expr::NameRef(v)) = dot.value() else {
        panic!()
    };
    assert_eq!(v.text(), "foo");
    let Some(Item::Assignment(x)) = it.next() else {
        panic!()
    };
    assert_eq!(x.target().unwrap().text(), "x");
    assert!(!x.target_is_dot());
    let Some(Expr::NameRef(v)) = x.value() else {
        panic!()
    };
    assert_eq!(v.text(), "y");
}

#[test]
fn missing_lhs_does_not_shift_operands() {
    // Broken code (parse errors expected): the assignment has no target.
    let p = parse("PROVIDE(= 5);");
    let assigns: Vec<_> = p
        .syntax_node()
        .descendants()
        .filter_map(syntax::ast::Assignment::cast)
        .collect();
    assert_eq!(assigns.len(), 1);
    assert!(assigns[0].target().is_none());
    assert!(!assigns[0].target_is_dot());
    let Some(Expr::Literal(v)) = assigns[0].value() else {
        panic!("value shifted or missing")
    };
    assert_eq!(v.text(), "5");

    // A missing right operand stays missing. (No input produces a BIN_EXPR
    // with a missing left operand: the parser wraps such text in ERROR_NODE.)
    let p = parse("x = a + ;");
    let bin = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::BinExpr::cast)
        .unwrap();
    assert!(matches!(bin.lhs(), Some(Expr::NameRef(_))));
    assert!(bin.rhs().is_none());
}

#[test]
fn ast_output_section_regions() {
    let s = script("SECTIONS { .data : {} >RAM AT> FLASH :text :data }");
    let sec = s.output_sections().next().unwrap();
    assert_eq!(sec.name().unwrap().text(), ".data");
    assert_eq!(sec.region().unwrap().text(), "RAM");
    assert_eq!(sec.lma_region().unwrap().text(), "FLASH");
    let phdrs: Vec<_> = sec.phdrs().map(|p| p.text()).collect();
    assert_eq!(phdrs, ["text", "data"]);
    assert!(sec.body().is_some());
}

#[test]
fn ast_overlay_sections_are_not_output_sections() {
    let s = script("SECTIONS { .a : {} OVERLAY 0x1000 : { .o1 { *(.x) } .o2 { *(.y) } } }");
    let names: Vec<_> = s
        .output_sections()
        .map(|o| o.name().unwrap().text())
        .collect();
    assert_eq!(names, [".a"]);
    let overlay = s
        .syntax()
        .descendants()
        .find_map(syntax::ast::Overlay::cast)
        .unwrap();
    let o: Vec<_> = overlay
        .sections()
        .map(|o| o.name().unwrap().text())
        .collect();
    assert_eq!(o, [".o1", ".o2"]);
}

#[test]
fn ast_assignments() {
    let s = script("a = 1; PROVIDE(b = a + 2); HIDDEN(c = b); d += 1; . = 4;");
    let items: Vec<_> = s.items().collect();
    assert_eq!(items.len(), 5);
    let Item::Assignment(a) = &items[0] else {
        panic!()
    };
    assert_eq!(a.target().unwrap().text(), "a");
    assert_eq!(a.op().unwrap().kind(), SyntaxKind::EQ);
    assert!(matches!(a.value(), Some(Expr::Literal(_))));
    assert!(!a.is_provide() && !a.is_hidden());
    let Item::Provide(p) = &items[1] else {
        panic!()
    };
    let b = p.assignment().unwrap();
    assert!(b.is_provide() && !b.is_hidden());
    assert!(matches!(b.value(), Some(Expr::Bin(_))));
    let Item::Provide(p) = &items[2] else {
        panic!()
    };
    assert!(p.assignment().unwrap().is_hidden());
    let Item::Assignment(d) = &items[3] else {
        panic!()
    };
    assert_eq!(d.op().unwrap().kind(), SyntaxKind::PLUS_EQ);
    let Item::Assignment(dot) = &items[4] else {
        panic!()
    };
    assert!(dot.target().is_none());
    assert!(dot.target_is_dot());
}

#[test]
fn ast_exprs() {
    let s = script("x = a ? f(1, b) : -(2 * 3);");
    let Item::Assignment(a) = s.items().next().unwrap() else {
        panic!()
    };
    let Some(Expr::Ternary(t)) = a.value() else {
        panic!()
    };
    assert!(matches!(t.condition(), Some(Expr::NameRef(_))));
    let Some(Expr::Call(c)) = t.then_branch() else {
        panic!()
    };
    assert_eq!(c.func_name(), "f");
    assert_eq!(c.args().count(), 2);
    let Some(Expr::Prefix(p)) = t.else_branch() else {
        panic!()
    };
    assert_eq!(p.op().unwrap().kind(), SyntaxKind::MINUS);
    let Some(Expr::Paren(paren)) = p.operand() else {
        panic!()
    };
    let Some(Expr::Bin(bin)) = paren.inner() else {
        panic!()
    };
    assert_eq!(bin.op().unwrap().kind(), SyntaxKind::STAR);
    assert!(matches!(bin.lhs(), Some(Expr::Literal(_))));
    assert!(matches!(bin.rhs(), Some(Expr::Literal(_))));
}

#[test]
fn ast_operator_chains() {
    let s = script("x = a - b + c;");
    let Item::Assignment(a) = s.items().next().unwrap() else {
        panic!()
    };
    let Some(Expr::Bin(bin)) = a.value() else {
        panic!()
    };
    let Some(Expr::NameRef(first)) = bin.lhs() else {
        panic!()
    };
    assert_eq!(first.text(), "a");
    let ops: Vec<(SyntaxKind, String)> = bin
        .ops()
        .into_iter()
        .map(|(op, operand)| (op.kind(), operand.unwrap().syntax().text().to_string()))
        .collect();
    assert_eq!(
        ops,
        [
            (SyntaxKind::MINUS, "b".to_string()),
            (SyntaxKind::PLUS, "c".to_string())
        ]
    );
    // A missing operand is `None`.
    let bin = parse("x = a + b - ;")
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::BinExpr::cast)
        .unwrap();
    let missing: Vec<bool> = bin.ops().iter().map(|(_, e)| e.is_none()).collect();
    assert_eq!(missing, [false, true]);
}

#[test]
fn ast_include_and_region_alias() {
    let s = script("INCLUDE ../x/mem.ld\nINCLUDE \"quoted.ld\"\nREGION_ALIAS(\"TEXT\", ROM)");
    let items: Vec<_> = s.items().collect();
    let Item::Include(i) = &items[0] else {
        panic!()
    };
    assert_eq!(i.path().as_deref(), Some("../x/mem.ld"));
    let Item::Include(i) = &items[1] else {
        panic!()
    };
    assert_eq!(i.path().as_deref(), Some("quoted.ld"));
    let Item::RegionAlias(r) = &items[2] else {
        panic!()
    };
    assert_eq!(r.alias().unwrap().text(), "TEXT");
    assert_eq!(r.region().unwrap().text(), "ROM");
}

#[test]
fn ast_phdr_and_version() {
    let s = script("PHDRS { text PT_LOAD ; } VERSION { V2 { global: a; } V1; }");
    assert_eq!(s.phdrs().next().unwrap().name().unwrap().text(), "text");
    let v = s.version_nodes().next().unwrap();
    assert_eq!(v.name().unwrap().text(), "V2");
    assert_eq!(v.dependency().unwrap().text(), "V1");
}

#[test]
fn assert_as_expression() {
    for text in [
        "SECTIONS { . = ASSERT(. <= 0x1000, \"too big\"); }",
        "x = ASSERT(1, \"m\");",
        "SECTIONS { .a : { x = 1 + ASSERT(1, \"m\"); } }",
    ] {
        let s = script(text);
        let call = s
            .syntax()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::CALL_EXPR)
            .unwrap_or_else(|| panic!("no CALL_EXPR in {text}"));
        let call = syntax::ast::CallExpr::cast(call).unwrap();
        assert_eq!(call.func_name(), "ASSERT");
        assert_eq!(call.args().count(), 2);
    }
}

#[test]
fn top_level_assert_is_still_a_command() {
    let s = script("ASSERT(1, \"m\");");
    assert!(s
        .syntax()
        .descendants()
        .any(|n| n.kind() == SyntaxKind::ASSERT_CMD));
}

#[test]
fn glob_section_patterns() {
    let s = script(
        "SECTIONS { .text : { *(.text .text.*) KEEP(*(.init_array.*)) *(.text.[ab]*) } .rodata : { *(.rodata .rodata.*) } }",
    );
    let pats: Vec<String> = s
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::SECTION_PATTERN)
        .map(|n| n.text().to_string())
        .collect();
    assert_eq!(
        pats,
        [
            ".text",
            ".text.*",
            ".init_array.*",
            ".text.[ab]*",
            ".rodata",
            ".rodata.*"
        ]
    );
}

#[test]
fn ternary_missing_branch_does_not_shift_operands() {
    let p = parse("x = 1 ? : 1 / 0;");
    let t = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::TernaryExpr::cast)
        .unwrap();
    assert!(matches!(t.condition(), Some(Expr::Literal(ref l)) if l.text() == "1"));
    assert!(t.then_branch().is_none());
    assert!(matches!(t.else_branch(), Some(Expr::Bin(_))));

    let p = parse("x = 1 ? 2 : ;");
    let t = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::TernaryExpr::cast)
        .unwrap();
    assert!(matches!(t.condition(), Some(Expr::Literal(ref l)) if l.text() == "1"));
    assert!(matches!(t.then_branch(), Some(Expr::Literal(ref l)) if l.text() == "2"));
    assert!(t.else_branch().is_none());

    let p = parse("x = 1 ? 2;");
    let t = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::TernaryExpr::cast)
        .unwrap();
    assert!(matches!(t.condition(), Some(Expr::Literal(ref l)) if l.text() == "1"));
    assert!(matches!(t.then_branch(), Some(Expr::Literal(ref l)) if l.text() == "2"));
    assert!(t.else_branch().is_none());
}

#[test]
fn region_alias_missing_arg_does_not_shift() {
    let p = parse("REGION_ALIAS(, ROM)");
    let r = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::RegionAlias::cast)
        .unwrap();
    assert!(r.alias().is_none());
    assert_eq!(r.region().unwrap().text(), "ROM");

    let p = parse("REGION_ALIAS(TEXT , )");
    let r = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::RegionAlias::cast)
        .unwrap();
    assert_eq!(r.alias().unwrap().text(), "TEXT");
    assert!(r.region().is_none());

    let p = parse("REGION_ALIAS(\"TEXT\", )");
    let r = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::RegionAlias::cast)
        .unwrap();
    assert_eq!(r.alias().unwrap().text(), "TEXT");
    assert!(r.region().is_none());

    let p = parse("REGION_ALIAS(TEXT)");
    let r = p
        .syntax_node()
        .descendants()
        .find_map(syntax::ast::RegionAlias::cast)
        .unwrap();
    assert_eq!(r.alias().unwrap().text(), "TEXT");
    assert!(r.region().is_none());
}

#[test]
fn hidden_is_not_provide() {
    let s = script("PROVIDE(a = 1); PROVIDE_HIDDEN(b = 2); HIDDEN(c = 3); d = 4;");
    let items: Vec<_> = s.items().collect();
    let Item::Provide(p) = &items[0] else {
        panic!()
    };
    let a = p.assignment().unwrap();
    assert!(a.is_provide() && !a.is_hidden());

    let Item::Provide(p) = &items[1] else {
        panic!()
    };
    let b = p.assignment().unwrap();
    assert!(b.is_provide() && b.is_hidden());

    let Item::Provide(p) = &items[2] else {
        panic!()
    };
    let c = p.assignment().unwrap();
    assert!(!c.is_provide() && c.is_hidden());

    let Item::Assignment(d) = &items[3] else {
        panic!()
    };
    assert!(!d.is_provide() && !d.is_hidden());
}

#[test]
fn script_block_accessors_cover_scripts_and_fragments() {
    let mem = syntax::parse_fragment(
        "FLASH (rx) : o = 0, l = 1K\nRAM (rw) : o = 1K, l = 1K\n",
        syntax::FragmentKind::MemoryBody,
    );
    let s = Script::cast(mem.syntax_node()).unwrap();
    let names: Vec<_> = s
        .memory_regions()
        .map(|r| r.name().unwrap().text())
        .collect();
    assert_eq!(names, ["FLASH", "RAM"]);

    let secs = syntax::parse_fragment(
        ".text : { *(.text) }\n.data : { *(.data) }\n",
        syntax::FragmentKind::SectionsBody,
    );
    let s = Script::cast(secs.syntax_node()).unwrap();
    let names: Vec<_> = s
        .output_sections()
        .map(|o| o.name().unwrap().text())
        .collect();
    assert_eq!(names, [".text", ".data"]);
}
