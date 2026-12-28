//! The expression evaluator.

use syntax::ast::{Assignment, AstNode};

use crate::test_utils::{fixture, multi_fixture};
use crate::{eval, parse_number, region_bounds};

const RAM: &str = "MEMORY { RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }\n";

/// Evaluates `expr` in a script made of `prelude` and `__r = expr;`.
fn ev(prelude: &str, expr: &str) -> Option<u64> {
    let (an, file, _) = fixture(&format!("{prelude}\n__r = {expr};\n"));
    let root = an.parse(file).syntax_node();
    let value = root
        .descendants()
        .filter_map(Assignment::cast)
        .filter(|a| a.target().is_some_and(|t| t.text() == "__r"))
        .find_map(|a| a.value())
        .expect("assignment value");
    eval(&an, file, &value)
}

#[test]
fn numbers() {
    assert_eq!(parse_number("0x10"), Some(16));
    assert_eq!(parse_number("0X10"), Some(16));
    assert_eq!(parse_number("010"), Some(8));
    assert_eq!(parse_number("1Fh"), Some(31));
    assert_eq!(parse_number("1fH"), Some(31));
    assert_eq!(parse_number("101b"), Some(5));
    assert_eq!(parse_number("17o"), Some(15));
    assert_eq!(parse_number("10d"), Some(10));
    // GNU ld 2.42 gives `1Fx` the value 0x1f and `12x` 0x12 (checked
    // with nm): `x` is a base suffix as `h` is.
    assert_eq!(parse_number("1Fx"), Some(0x1f));
    assert_eq!(parse_number("1FX"), Some(0x1f));
    assert_eq!(parse_number("12x"), Some(0x12));
    assert_eq!(parse_number("512K"), Some(524288));
    assert_eq!(parse_number("2M"), Some(2097152));
    assert_eq!(parse_number("0x10K"), Some(16384));
    assert_eq!(parse_number("0x0"), Some(0));
    assert_eq!(parse_number("0"), Some(0));
    assert_eq!(parse_number("00"), Some(0));
    assert_eq!(parse_number("123"), Some(123));
    // Forms GNU ld 2.42 reads as numbers in expressions (checked with nm).
    assert_eq!(parse_number("Fh"), Some(15));
    assert_eq!(parse_number("ABh"), Some(0xab));
    assert_eq!(parse_number("ABX"), Some(0xab));
    assert_eq!(parse_number("Dh"), Some(13));
    assert_eq!(parse_number("$1f"), Some(0x1f));
    assert_eq!(parse_number("$1fK"), Some(0x7c00));
    assert_eq!(parse_number("$AB"), Some(0xab));
}

#[test]
fn invalid_numbers() {
    for text in [
        "", "0x", "08", "09", "0b101", "1_000", "8o", "2b", "1Fhk", "K", "0xGG", "10hK", "-1",
        "1.5", "0x1h", "0x1x", "1FxK", "$", "$g", "$1fh", "bad", "Gh", "h",
    ] {
        assert_eq!(parse_number(text), None, "{text:?}");
    }
    // Overflow.
    assert_eq!(parse_number("0xFFFFFFFFFFFFFFFF"), Some(u64::MAX));
    assert_eq!(parse_number("0x10000000000000000"), None);
    assert_eq!(parse_number("18446744073709551615K"), None);
    assert_eq!(parse_number("99999999999999999999"), None);
}

#[test]
fn operator_chains_apply_from_left_to_right() {
    assert_eq!(ev("", "10 - 2 - 3"), Some(5));
    assert_eq!(ev("", "1 + 2 - 3 + 4"), Some(4));
    assert_eq!(ev("", "2 * 3 + 4 * 5 - 6 / 2"), Some(23));
    assert_eq!(ev("", "64 / 4 / 2"), Some(8));
    assert_eq!(ev("", "1 << 2 << 3"), Some(32));
    assert_eq!(ev("", "0 && x && y"), Some(0));
    assert_eq!(ev("", "1 || x || y"), Some(1));
    assert_eq!(ev("", "1 + x + 2"), None);
    assert_eq!(ev("", &format!("0{}", " + 1".repeat(20_000))), Some(20_000));
}

#[test]
fn unary_plus_is_the_value() {
    // As GNU ld 2.42 computes them (checked with nm).
    assert_eq!(ev("", "+1"), Some(1));
    assert_eq!(ev("", "+ + 2"), Some(2));
    assert_eq!(ev("", "3 + + 4"), Some(7));
    assert_eq!(ev("", "-+5"), Some(0xffff_ffff_ffff_fffb));
    assert_eq!(ev("", "+(1 + 2) * 3"), Some(9));
}

#[test]
fn comments_and_invalid_characters_are_skipped() {
    // As GNU ld 2.42 reads them (checked with nm).
    assert_eq!(ev("", "1 + # 2 junk ) (\n 3"), Some(4));
    assert_eq!(ev("", "1 @ + 2"), Some(3));
}

#[test]
fn quoted_symbols() {
    // GNU ld 2.42 gives `b` the value 2 (checked with nm).
    assert_eq!(ev("\"a\" = 1;", "a + \"a\""), Some(2));
    assert_eq!(
        ev("\"with a space\" = 0x10;", "\"with a space\" + 1"),
        Some(0x11)
    );
}

#[test]
fn glued_names_and_command_keywords() {
    // GNU ld 2.42 gives `__r` these values (checked with nm).
    let ram = "MEMORY { RAM-2 : ORIGIN = 0x1000, LENGTH = 0x100 }";
    assert_eq!(ev(ram, "ORIGIN(RAM-2) + LENGTH(RAM-2)"), Some(0x1100));
    assert_eq!(
        ev("\"FLOAT\" = 1; \"INSERT\" = 2;", "FLOAT + INSERT"),
        Some(3)
    );
}

#[test]
fn glued_slash_and_tilde_are_part_of_names() {
    // GNU ld 2.42 reads `y/2` and `a~b` as symbols: undefined, or with the
    // values nm lists for `__r` when they are defined.
    assert_eq!(ev("y = 8;", "y/2"), None);
    assert_eq!(ev("y = 8;", "y / 2"), Some(4));
    assert_eq!(ev("y = 8; \"y/2\" = 4;", "y/2"), Some(4));
    assert_eq!(ev("y/2 = 6;", "y/2 + 1"), Some(7));
    assert_eq!(ev("a = 1; b = 2; \"a~b\" = 5;", "a~b"), Some(5));
    assert_eq!(ev("\"./2\" = 3;", "./2"), Some(3));
}

#[test]
fn origin_plus_length() {
    assert_eq!(ev(RAM, "ORIGIN(RAM) + LENGTH(RAM)"), Some(0x2002_0000));
}

#[test]
fn quoted_region_names() {
    let src = "MEMORY { \"CC RAM\" : ORIGIN = 0x1000, LENGTH = 16 }\n";
    assert_eq!(ev(src, "ORIGIN(\"CC RAM\")"), Some(0x1000));
    assert_eq!(ev(src, "LENGTH(\"CC RAM\")"), Some(16));
}

#[test]
fn region_bounds_and_aliases() {
    let src = format!("{RAM}REGION_ALIAS(\"R\", RAM)\n");
    let (an, file, _) = fixture(&src);
    assert_eq!(
        region_bounds(&an, file, "RAM"),
        Some((0x2000_0000, 0x2_0000))
    );
    assert_eq!(region_bounds(&an, file, "R"), Some((0x2000_0000, 0x2_0000)));
    assert_eq!(region_bounds(&an, file, "NOPE"), None);
    assert_eq!(ev(&src, "ORIGIN(R)"), Some(0x2000_0000));
}

#[test]
fn region_bounds_need_both() {
    let (an, file, _) = fixture("MEMORY { A : ORIGIN = 1, LENGTH = foo }\n");
    assert_eq!(region_bounds(&an, file, "A"), None);
    let (an, file, _) = fixture("MEMORY { A : ORIGIN = 1 }\n");
    assert_eq!(region_bounds(&an, file, "A"), None);
}

#[test]
fn alias_cycle_is_none() {
    let (an, file, _) = fixture("REGION_ALIAS(A, B)\nREGION_ALIAS(B, A)\n");
    assert_eq!(region_bounds(&an, file, "A"), None);
}

#[test]
fn region_defined_twice_is_none() {
    let (an, file) = multi_fixture(
        "//- /a.ld\nINCLUDE b.ld\nINCLUDE c.ld\n//- /b.ld\nMEMORY { R : ORIGIN = 1, LENGTH = 2 }\n\
         //- /c.ld\nMEMORY { R : ORIGIN = 1, LENGTH = 2 }\n",
    );
    assert_eq!(region_bounds(&an, file, "R"), None);
}

#[test]
fn region_bounds_from_other_symbols() {
    let src = "STACK = 4K;\nMEMORY { A : ORIGIN = 0x100, LENGTH = STACK * 2 }\n";
    let (an, file, _) = fixture(src);
    assert_eq!(region_bounds(&an, file, "A"), Some((0x100, 0x2000)));
}

#[test]
fn eval_wraps_like_ld() {
    // The values GNU ld 2.42 assigns (checked with nm on a linked probe):
    // 64-bit arithmetic that wraps, shift counts masked to their low six
    // bits (the x86-64 `shl`/`shr` behaviour).
    let neg = |v: i64| Some(v as u64);
    assert_eq!(ev("", "-1 + 5"), Some(4));
    assert_eq!(ev("", "(0-1)/2"), Some(0));
    assert_eq!(ev("", "0 - 1"), Some(u64::MAX));
    assert_eq!(ev("", "3 - 5"), neg(-2));
    assert_eq!(ev("", "-7/2"), neg(-3));
    assert_eq!(ev("", "-7 % 3"), neg(-1));
    assert_eq!(ev("", "~0"), Some(u64::MAX));
    assert_eq!(ev("", "0xffffffffffffffff + 1"), Some(0));
    assert_eq!(ev("", "0x8000000000000000 * 2"), Some(0));
    assert_eq!(ev("", "0xFFFFFFFFFFFFFFFF * 2"), neg(-2));
    assert_eq!(ev("", "0x8000000000000000 << 1"), Some(0));
    assert_eq!(ev("", "3 << 62"), Some(0xc000_0000_0000_0000));
    assert_eq!(ev("", "1 << 64"), Some(1));
    assert_eq!(ev("", "1 << 65"), Some(2));
    assert_eq!(ev("", "1 << 100"), Some(1 << 36));
    assert_eq!(ev("", "1 << 0x100000000"), Some(1));
    assert_eq!(ev("", "0x8000000000000000 >> 63"), Some(1));
    assert_eq!(ev("", "0x8000000000000000 >> 64"), Some(1 << 63));
    assert_eq!(ev("", "0x8000000000000000 >> 65"), Some(1 << 62));
    assert_eq!(ev("", "1 >> 64"), Some(1));
    assert_eq!(ev("", "-1 >> 1"), Some(i64::MAX as u64));
    assert_eq!(
        ev("", "0x8000000000000000 / 2"),
        Some(0xc000_0000_0000_0000)
    );
    // Comparisons are unsigned.
    assert_eq!(ev("", "-1 > 0"), Some(1));
    assert_eq!(ev("", "-1 < 0"), Some(0));
    assert_eq!(ev("", "-1 >= 0"), Some(1));
    assert_eq!(ev("", "-1 <= 0"), Some(0));
    let src = "MEMORY { R : ORIGIN = 0xFFFFFFFFFFFFFFFF, LENGTH = 1 }\n";
    assert_eq!(ev(src, "ORIGIN(R) + LENGTH(R)"), Some(0));
}

#[test]
fn div_by_zero_is_none() {
    assert_eq!(ev("", "10 / 0"), None);
    assert_eq!(ev("", "10 % 0"), None);
    assert_eq!(ev("", "10 / 3"), Some(3));
    assert_eq!(ev("", "10 % 3"), Some(1));
}

#[test]
fn division_is_signed() {
    // The values GNU ld 2.42 gives these (checked with nm): `/` and `%`
    // are signed, comparisons and `>>` unsigned.
    let neg = |v: i64| Some(v as u64);
    assert_eq!(ev("", "-1 / 2"), Some(0));
    assert_eq!(ev("", "-7 / 2"), neg(-3));
    assert_eq!(ev("", "7 / -2"), neg(-3));
    assert_eq!(ev("", "-7 % 3"), neg(-1));
    assert_eq!(ev("", "7 % -3"), Some(1));
    assert_eq!(ev("", "-7 % -3"), neg(-1));
    assert_eq!(ev("", "-8 >> 1"), Some(0x7fff_ffff_ffff_fffc));
    assert_eq!(ev("", "-1 < 1"), Some(0));
    // ld itself crashes on these (SIGFPE); the wrapped values keep the
    // evaluator from panicking.
    assert_eq!(ev("", "-0x8000000000000000 / -1"), Some(1 << 63));
    assert_eq!(ev("", "-0x8000000000000000 % -1"), Some(0));
}

#[test]
fn symbol_cycle_is_none() {
    let (an, file, _) = fixture("a = b;\nb = a;\n");
    let model = an.model(file);
    assert_eq!(model.defs().len(), 2);
    assert_eq!(ev("a = b;\nb = a;\n", "a"), None);
    assert_eq!(ev("a = a + 1;\n", "a"), None);
}

#[test]
fn symbol_values() {
    assert_eq!(ev("a = 4K;\nb = a * 2;\n", "b + 1"), Some(8193));
    assert_eq!(ev("PROVIDE(a = 7);\n", "a"), Some(7));
    assert_eq!(ev("", "undefined_symbol"), None);
}

#[test]
fn multiply_defined_symbol_is_none() {
    assert_eq!(ev("a = 1;\na = 2;\n", "a"), None);
    assert_eq!(ev("a = 1;\na += 2;\n", "a"), None);
    assert_eq!(ev("a += 2;\n", "a"), None);
    assert_eq!(ev("a = 1;\nSECTIONS { a = 2; }\n", "a"), None);
}

#[test]
fn symbol_chain_depth_limit() {
    let mut src = String::from("s0 = 1;\n");
    for i in 1..=40 {
        src.push_str(&format!("s{i} = s{} + 1;\n", i - 1));
    }
    assert_eq!(ev(&src, "s20"), Some(21));
    assert_eq!(ev(&src, "s40"), None);
}

#[test]
fn diamond_dependencies_are_cheap() {
    let mut src = String::from("s0 = 1;\n");
    for i in 1..=30 {
        src.push_str(&format!("s{i} = s{} + s{};\n", i - 1, i - 1));
    }
    assert_eq!(ev(&src, "s30"), Some(1 << 30));
}

#[test]
fn ternary_and_compare() {
    assert_eq!(ev("", "(2 > 1) ? 10 : 20"), Some(10));
    assert_eq!(ev("", "2 < 1 ? 10 : 20"), Some(20));
    assert_eq!(ev("", "1 ? 5 : unknown"), Some(5));
    assert_eq!(ev("", "unknown ? 5 : 6"), None);
    assert_eq!(ev("", "3 == 3"), Some(1));
    assert_eq!(ev("", "3 != 3"), Some(0));
    assert_eq!(ev("", "3 <= 3"), Some(1));
    assert_eq!(ev("", "3 >= 4"), Some(0));
}

#[test]
fn logic_and_bits() {
    assert_eq!(ev("", "1 && 0"), Some(0));
    assert_eq!(ev("", "0 || 5"), Some(1));
    assert_eq!(ev("", "0 && unknown"), Some(0));
    assert_eq!(ev("", "1 || unknown"), Some(1));
    assert_eq!(ev("", "1 && unknown"), None);
    assert_eq!(ev("", "!0"), Some(1));
    assert_eq!(ev("", "!7"), Some(0));
    assert_eq!(ev("", "~0"), Some(u64::MAX));
    assert_eq!(ev("", "-1"), Some(u64::MAX));
    assert_eq!(ev("", "0xF0 & 0x3C"), Some(0x30));
    assert_eq!(ev("", "0xF0 | 0x0F"), Some(0xFF));
    assert_eq!(ev("", "0xFF ^ 0x0F"), Some(0xF0));
    assert_eq!(ev("", "1 << 4"), Some(16));
    assert_eq!(ev("", "256 >> 4"), Some(16));
    assert_eq!(ev("", "2 + 3 * 4"), Some(14));
    assert_eq!(ev("", "(2 + 3) * 4"), Some(20));
}

#[test]
fn functions() {
    assert_eq!(ev("", "MIN(3, 5)"), Some(3));
    assert_eq!(ev("", "MAX(3, 5)"), Some(5));
    assert_eq!(ev("", "MIN(3)"), None);
    assert_eq!(ev("", "LOG2CEIL(1)"), Some(0));
    assert_eq!(ev("", "LOG2CEIL(5)"), Some(3));
    assert_eq!(ev("", "LOG2CEIL(8)"), Some(3));
    assert_eq!(ev("", "LOG2CEIL(0)"), Some(0));
    assert_eq!(ev("", "ALIGN(0x1001, 0x1000)"), Some(0x2000));
    assert_eq!(ev("", "ALIGN(0x1000, 0x1000)"), Some(0x1000));
    // nm on ld 2.42: ALIGN(5, 0) is 5 and the sum wraps.
    assert_eq!(ev("", "ALIGN(5, 0)"), Some(5));
    assert_eq!(ev("", "ALIGN(0x1000)"), None);
    assert_eq!(ev("", "ALIGN(0xFFFFFFFFFFFFFFFF, 16)"), Some(0));
}

#[test]
fn unknown_things_are_none() {
    assert_eq!(ev("", "."), None);
    assert_eq!(ev("", "DEFINED(x)"), None);
    assert_eq!(ev("", "ADDR(.text)"), None);
    assert_eq!(ev("", "SIZEOF(.text)"), None);
    assert_eq!(ev("", "\"str\""), None);
    assert_eq!(ev("", "1 +"), None);
    assert_eq!(ev("", "SIZEOF_HEADERS"), None);
}

#[test]
fn absolute_function_evaluates_operand() {
    assert_eq!(ev("", "ABSOLUTE(0x1000)"), Some(0x1000));
    assert_eq!(ev("a = 4;\n", "ABSOLUTE(a + 2)"), Some(6));
    assert_eq!(ev("", "ABSOLUTE(.)"), None);
}

#[test]
fn deep_symbol_chain_respects_recursion_cap() {
    // 10 chained symbols each wrapping the previous in 1 000 parens (10 000
    // total AST descent frames) must hit MAX_RECURSION cleanly without
    // overflowing the stack.
    let mut src = format!("s0 = {}1{};\n", "(".repeat(1_000), ")".repeat(1_000));
    for i in 1..10 {
        src.push_str(&format!(
            "s{i} = {}s{}{};\n",
            "(".repeat(1_000),
            i - 1,
            ")".repeat(1_000)
        ));
    }
    let result = std::thread::Builder::new()
        .stack_size(crate::ANALYSIS_STACK_SIZE)
        .spawn(move || (ev(&src, "s3"), ev(&src, "s9")))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(result.0, Some(1));
    assert_eq!(result.1, None);
}
