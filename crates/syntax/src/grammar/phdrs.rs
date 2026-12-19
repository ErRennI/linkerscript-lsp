//! `PHDRS { name type [FILEHDR] [PHDRS] [AT(expr)] [FLAGS(expr)] ; ... }`.

use super::{at_command_start, expr};
use crate::parser::Parser;
use crate::SyntaxKind::*;

/// The current token must be `{`.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    loop {
        match p.current() {
            R_CURLY | EOF => break,
            IDENT if !at_command_start(p) => phdr(p),
            IDENT => break,
            ERROR => p.err_and_bump("unexpected character"),
            _ => p.err_and_bump("expected a segment name"),
        }
    }
    p.expect(R_CURLY);
}

fn phdr(p: &mut Parser) {
    let m = p.start();
    let name = p.start();
    p.bump(IDENT);
    name.complete(p, NAME);
    if p.at_any(&[IDENT, NUMBER]) && !p.at_kw("FILEHDR") {
        p.bump_any();
    } else {
        p.error("expected a segment type");
    }
    loop {
        if p.at_kw("FILEHDR") || (p.at_kw("PHDRS") && p.nth(1) != L_CURLY) {
            p.bump(IDENT);
        } else if (p.at_kw("AT") || p.at_kw("FLAGS")) && p.nth(1) == L_PAREN {
            call(p);
        } else if p.at_any(&[SEMICOLON, R_CURLY, EOF]) || at_command_start(p) {
            break;
        } else {
            p.err_recover("unexpected token in segment definition", &[]);
            // Recovery stops before the closing brace or a `;`.
            break;
        }
    }
    p.expect(SEMICOLON);
    m.complete(p, PHDR);
}

/// `AT(expr)` or `FLAGS(expr)`.
fn call(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    let args = p.start();
    p.bump(L_PAREN);
    expr::expr(p);
    p.expect(R_PAREN);
    args.complete(p, ARG_LIST);
    m.complete(p, CALL_EXPR);
}
