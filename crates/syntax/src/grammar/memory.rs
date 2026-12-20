//! `MEMORY { name (attrs) : ORIGIN = expr, LENGTH = expr ... }`.

use super::{at_command_start, expr, include_cmd};
use crate::parser::Parser;
use crate::SyntaxKind::{self, *};

const ORIGIN_KW: &[&str] = &["ORIGIN", "org", "o"];
const LENGTH_KW: &[&str] = &["LENGTH", "len", "l"];

/// Letters allowed in memory attributes.
const ATTR_LETTERS: &str = "rwxailRWXAIL";

/// The current token must be `{`.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    items(p);
    p.expect(R_CURLY);
}

/// The regions and `INCLUDE`s inside `MEMORY { }`, up to `}`, the end of
/// the input or a command that cannot appear there. As in GNU ld, one comma
/// may follow each of them.
pub(super) fn items(p: &mut Parser) {
    let mut after_item = false;
    loop {
        after_item = match p.current() {
            R_CURLY | EOF => break,
            COMMA if after_item => {
                p.bump(COMMA);
                false
            }
            IDENT if p.at_kw("INCLUDE") && !matches!(p.nth(1), COLON | L_PAREN) => {
                include_cmd(p);
                true
            }
            IDENT if p.nth(1) == COLON || !at_command_start(p) => {
                region(p);
                true
            }
            STRING => {
                region(p);
                true
            }
            IDENT => break,
            ERROR => {
                p.err_and_bump("unexpected character");
                false
            }
            _ => {
                p.err_and_bump("expected a memory region");
                false
            }
        };
    }
}

fn region(p: &mut Parser) {
    let m = p.start();
    let name = p.start();
    p.bump_any(); // an identifier, or a quoted string
    name.complete(p, NAME);
    if p.at(L_PAREN) {
        attrs(p);
    }
    p.expect(COLON);
    spec(p, ORIGIN_KW, LENGTH_KW, ORIGIN_SPEC, "`ORIGIN`");
    p.eat(COMMA);
    spec(p, LENGTH_KW, ORIGIN_KW, LENGTH_SPEC, "`LENGTH`");
    m.complete(p, MEMORY_REGION);
}

/// `(rwx!...)`: the letters may lex as identifiers and `!` tokens.
fn attrs(p: &mut Parser) {
    let m = p.start();
    p.bump(L_PAREN);
    let mut any = false;
    loop {
        match p.current() {
            R_PAREN | EOF | R_CURLY | L_CURLY | SEMICOLON | COLON => break,
            BANG => p.bump(BANG),
            IDENT if p.current_text().chars().all(|c| ATTR_LETTERS.contains(c)) => {
                p.bump(IDENT);
            }
            _ => p.err_and_bump("invalid memory attribute"),
        }
        any = true;
    }
    if !any {
        p.error("expected memory attributes");
    }
    p.expect(R_PAREN);
    m.complete(p, MEMORY_ATTRS);
}

/// `keyword = expr`, where the keyword is one of `names`. A missing keyword
/// is reported; a wrong one (not in `other`) is consumed with an error when
/// an `=` follows.
fn spec(p: &mut Parser, names: &[&str], other: &[&str], kind: SyntaxKind, what: &str) {
    let is_kw = |p: &Parser, names: &[&str]| p.at(IDENT) && names.contains(&p.current_text());
    if !is_kw(p, names) && (is_kw(p, other) || p.nth(1) != EQ || !p.at(IDENT)) {
        p.error(&format!("expected {what}"));
        return;
    }
    let m = p.start();
    if is_kw(p, names) {
        p.bump(IDENT);
    } else {
        p.err_and_bump(&format!("expected {what}"));
    }
    if p.expect(EQ) {
        expr::expr(p);
    }
    m.complete(p, kind);
}
