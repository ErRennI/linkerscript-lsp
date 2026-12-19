//! Expressions, parsed with a Pratt parser. Precedence follows C, as in GNU ld.

use crate::parser::{CompletedMarker, Parser};
use crate::SyntaxKind::{self, *};

/// Binding power of the unary operators `-`, `!` and `~`.
const PREFIX_BP: u8 = 11;

/// Parses an expression, reporting "expected an expression" if none starts here.
pub(crate) fn expr(p: &mut Parser) {
    expr_bp(p, 0);
}

/// The target of an assignment: a symbol, or `.` as a `DOT_EXPR`.
pub(crate) fn target(p: &mut Parser) {
    name_ref(p);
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
    let mut lhs = operand(p)?;
    loop {
        if min_bp == 0 && p.at(QUESTION) {
            let m = lhs.precede(p);
            p.bump(QUESTION);
            expr_bp(p, 0);
            if p.expect(COLON) {
                expr_bp(p, 0);
            }
            lhs = m.complete(p, TERNARY_EXPR);
            continue;
        }
        let Some(bp) = infix_bp(p.current()) else {
            break;
        };
        if bp < min_bp {
            break;
        }
        let m = lhs.precede(p);
        p.bump_any();
        expr_bp(p, bp + 1);
        lhs = m.complete(p, BIN_EXPR);
    }
    Some(lhs)
}

/// A prefix expression or an atom; `None` after reporting a missing operand.
fn operand(p: &mut Parser) -> Option<CompletedMarker> {
    match p.current() {
        MINUS | BANG | TILDE => {
            let m = p.start();
            p.bump_any();
            expr_bp(p, PREFIX_BP);
            Some(m.complete(p, PREFIX_EXPR))
        }
        NUMBER | STRING => {
            let m = p.start();
            p.bump_any();
            Some(m.complete(p, LITERAL))
        }
        L_PAREN => {
            let m = p.start();
            p.bump(L_PAREN);
            expr(p);
            p.expect(R_PAREN);
            Some(m.complete(p, PAREN_EXPR))
        }
        // A command keyword here means the expression was left unfinished.
        IDENT if !super::at_command_start(p) => Some(if p.nth(1) == L_PAREN {
            call_expr(p)
        } else {
            name_ref(p)
        }),
        _ => {
            p.err_recover("expected an expression", &[COMMA, COLON, R_PAREN]);
            None
        }
    }
}

/// `.` as a `DOT_EXPR`, any other name as a `NAME_REF`.
fn name_ref(p: &mut Parser) -> CompletedMarker {
    let kind = if p.current_text() == "." {
        DOT_EXPR
    } else {
        NAME_REF
    };
    let m = p.start();
    p.bump(IDENT);
    m.complete(p, kind)
}

/// `FUNC(arg, ...)`. Name arguments such as `.text` or `MAXPAGESIZE` come
/// out as `NAME_REF`s.
fn call_expr(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    p.bump(IDENT);
    let args = p.start();
    p.bump(L_PAREN);
    if !p.at(R_PAREN) {
        loop {
            expr(p);
            if !p.eat(COMMA) {
                break;
            }
        }
    }
    p.expect(R_PAREN);
    args.complete(p, ARG_LIST);
    m.complete(p, CALL_EXPR)
}
