//! Expressions, parsed with a Pratt parser. Precedence follows C, as in GNU ld.

use crate::parser::{CompletedMarker, Parser};
use crate::SyntaxKind::{self, *};

/// Parses an expression, reporting "expected an expression" if none starts here.
pub(crate) fn expr(p: &mut Parser) {
    expr_bp(p, 0);
}

/// The target of an assignment: a symbol, which may be quoted, or `.` as
/// a `DOT_EXPR`. GNU ld reads it with the characters of file names, so
/// `a-b` and `y/2` are targets; see [`super::script_name`].
pub(crate) fn target(p: &mut Parser) {
    script_name_ref(p);
}

/// A quoted name, `.` alone as a `DOT_EXPR`, or a name read on through the
/// tokens of [`super::SCRIPT_NAME_TOKENS`], as a `NAME_REF`.
fn script_name_ref(p: &mut Parser) -> CompletedMarker {
    if p.at(STRING) || super::script_name_len(p, 0) == 1 {
        return name_ref(p);
    }
    let m = p.start();
    super::script_name(p);
    m.complete(p, NAME_REF)
}

/// Functions whose argument GNU ld reads as a name with the characters of
/// file names, so that `ORIGIN(RAM-2)` names the region `RAM-2`.
const SCRIPT_NAME_FUNCTIONS: &[&str] =
    &["ORIGIN", "LENGTH", "ADDR", "SIZEOF", "LOADADDR", "ALIGNOF"];

/// Whether a binary operator is the `n`-th token ahead.
pub(crate) fn infix_at(p: &Parser, n: usize) -> bool {
    infix_bp(p.nth(n)).is_some()
}

/// The message of `ASSERT(exp, message)`: a quoted one is a `LITERAL`,
/// as it names no symbol.
pub(crate) fn assert_message(p: &mut Parser) {
    if p.at(STRING) {
        let m = p.start();
        p.bump(STRING);
        m.complete(p, LITERAL);
    } else {
        expr(p);
    }
}

/// Binding power of a binary operator; higher binds tighter. All of them
/// are left-associative.
fn infix_bp(kind: SyntaxKind) -> Option<u8> {
    Some(match kind {
        PIPE2 => 1,
        AMP2 => 2,
        PIPE => 3,
        CARET => 4,
        AMP => 5,
        EQ2 | NEQ => 6,
        LT | LTEQ | GT | GTEQ => 7,
        SHL | SHR => 8,
        PLUS | MINUS => 9,
        STAR | SLASH | PERCENT => 10,
        _ => return None,
    })
}

/// Parses operators binding at least as tightly as `min_bp`. The ternary
/// operator has binding power 0 and associates to the right.
fn expr_bp(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    if !p.enter() {
        skip_too_deep(p);
        return None;
    }
    let lhs = expr_bp_inner(p, min_bp);
    p.leave();
    lhs
}

/// Past the nesting limit: skips the rest of the expression (or of the
/// nested section patterns), keeping brackets balanced, in one `ERROR_NODE`
/// (the error is already reported).
pub(super) fn skip_too_deep(p: &mut Parser) {
    let m = p.start();
    let mut depth = 0u32;
    loop {
        match p.current() {
            EOF | SEMICOLON | R_CURLY => break,
            _ if super::at_command_start(p) => break,
            L_PAREN => depth += 1,
            R_PAREN if depth == 0 => break,
            R_PAREN => depth -= 1,
            COMMA | COLON if depth == 0 => break,
            _ => {}
        }
        p.bump_any();
    }
    m.complete(p, ERROR_NODE);
}

fn expr_bp_inner(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    let mut lhs = binary(p, min_bp.max(1))?;
    if min_bp == 0 {
        // A right-associative `?:` chain is parsed in a loop, with the
        // enclosing ternaries completed last, so its length costs no stack.
        // Each link nests one level in the tree, so it counts as depth.
        let mut open = Vec::new();
        while p.at(QUESTION) {
            if !p.enter() {
                skip_too_deep(p);
                break;
            }
            let m = lhs.precede(p);
            p.bump(QUESTION);
            expr_bp(p, 0);
            let has_else = p.expect(COLON);
            open.push(m);
            if !has_else {
                break;
            }
            match binary(p, 1) {
                Some(next) => lhs = next,
                None => break,
            }
        }
        while let Some(m) = open.pop() {
            lhs = m.complete(p, TERNARY_EXPR);
            p.leave();
        }
    }
    Some(lhs)
}

/// Binary operators binding at least as tightly as `min_bp`. A run of
/// operators of one binding power, such as `a - b + c`, is one `BIN_EXPR`
/// holding all of their operands, applied from left to right: a long chain
/// costs neither stack nor depth in the tree. The loop takes each binding
/// power at most once, from the highest down, as an operator binding more
/// tightly than the run is taken by the operand before it.
fn binary(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    let mut lhs = operand(p)?;
    while let Some(bp) = infix_here(p).filter(|&bp| bp >= min_bp) {
        let m = lhs.precede(p);
        while infix_here(p) == Some(bp) {
            p.bump_any();
            expr_bp(p, bp + 1);
        }
        lhs = m.complete(p, BIN_EXPR);
    }
    Some(lhs)
}

/// The binding power of the binary operator here, if one is here. GNU ld
/// reads `/DISCARD/` as one token even in an expression, which it ends, as
/// in `=0x90 /DISCARD/ : { ... }` after the fill pattern of a section.
fn infix_here(p: &Parser) -> Option<u8> {
    let discard = p.at(SLASH)
        && p.nth(1) == IDENT
        && p.nth_text(1) == "DISCARD"
        && p.nth_joined(1)
        && p.nth(2) == SLASH
        && p.nth_joined(2);
    if discard {
        return None;
    }
    infix_bp(p.current())
}

/// Prefix operators and an atom; `None` after reporting a missing operand.
fn operand(p: &mut Parser) -> Option<CompletedMarker> {
    // Prefix operators are collected in a loop so that a long run of them
    // costs no stack.
    let mut prefixes = Vec::new();
    let mut too_deep = false;
    while p.at_any(&[MINUS, PLUS, BANG, TILDE]) {
        if !p.enter() {
            too_deep = true;
            skip_too_deep(p);
            break;
        }
        prefixes.push(p.start());
        p.bump_any();
    }
    let mut result = if too_deep { None } else { atom(p) };
    while let Some(m) = prefixes.pop() {
        result = Some(m.complete(p, PREFIX_EXPR));
        p.leave();
    }
    result
}

fn atom(p: &mut Parser) -> Option<CompletedMarker> {
    match p.current() {
        NUMBER => {
            let m = p.start();
            p.bump_any();
            Some(m.complete(p, LITERAL))
        }
        // GNU ld reads a quoted string in an expression as a name.
        STRING => Some(name_ref(p)),
        L_PAREN => {
            let m = p.start();
            p.bump(L_PAREN);
            expr(p);
            p.expect(R_PAREN);
            Some(m.complete(p, PAREN_EXPR))
        }
        // `ASSERT(expr, "msg")` is a function in expression position, as in
        // `. = ASSERT(...);`; a top-level `ASSERT` is a command instead.
        IDENT if p.current_text() == "ASSERT" && p.nth(1) == L_PAREN => Some(call_expr(p)),
        // A command keyword here means the expression was left unfinished.
        IDENT if !super::at_command_start_in_expression(p) => Some(
            if p.nth(1) == L_PAREN && !super::sections::section_type_follows(p) {
                call_expr(p)
            } else {
                name_ref(p)
            },
        ),
        _ => {
            p.err_recover("expected an expression", &[COMMA, COLON, R_PAREN]);
            None
        }
    }
}

/// `.` as a `DOT_EXPR`, any other name (an identifier or a quoted
/// string) as a `NAME_REF`.
fn name_ref(p: &mut Parser) -> CompletedMarker {
    let kind = if p.current_text() == "." {
        DOT_EXPR
    } else {
        NAME_REF
    };
    let m = p.start();
    p.bump_any();
    m.complete(p, kind)
}

/// `FUNC(arg, ...)`. Name arguments such as `.text` or `MAXPAGESIZE` come
/// out as `NAME_REF`s, the message of `ASSERT` as a `LITERAL`.
fn call_expr(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    let assert = p.current_text() == "ASSERT";
    let script_name_arg = SCRIPT_NAME_FUNCTIONS.contains(&p.current_text());
    p.bump(IDENT);
    let args = p.start();
    p.bump(L_PAREN);
    if !p.at(R_PAREN) {
        let mut index = 0;
        loop {
            if assert && index == 1 {
                assert_message(p);
            } else if script_name_arg && index == 0 && p.at(IDENT) {
                script_name_ref(p);
            } else {
                expr(p);
            }
            if !p.eat(COMMA) {
                break;
            }
            index += 1;
        }
    }
    p.expect(R_PAREN);
    args.complete(p, ARG_LIST);
    m.complete(p, CALL_EXPR)
}
