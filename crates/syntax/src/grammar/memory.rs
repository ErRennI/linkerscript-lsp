//! `MEMORY { name (attrs) : ORIGIN = expr, LENGTH = expr ... }`.

use super::{
    at_command_start, expr, glued_name_error, include_cmd, keyword_as_name, ld_script_name_len,
    number_as_name, script_name, script_name_len, script_name_start, skip_what_script_skips,
    SCRIPT_KEYWORDS,
};
use crate::lexer::LexMode;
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
/// may separate two of them (a trailing comma before `}` is a syntax error;
/// at `EOF`, as in an `INCLUDE`d fragment, it is allowed).
pub(super) fn items(p: &mut Parser) {
    let mut after_item = false;
    let mut trailing_comma = None;
    loop {
        let before = p.progress();
        if skip_what_script_skips(p) {
            p.ensure_progress(before);
            continue;
        }
        after_item = match p.current() {
            R_CURLY => {
                if let Some(range) = trailing_comma {
                    p.error_at_range("expected a memory region", range);
                }
                break;
            }
            EOF => break,
            COMMA if after_item => {
                let start = p.position();
                p.bump(COMMA);
                trailing_comma = p.range_since(start);
                false
            }
            IDENT if p.at_kw("INCLUDE") && !matches!(p.nth(1), COLON | L_PAREN) => {
                trailing_comma = None;
                include_cmd(p, LexMode::Script);
                true
            }
            IDENT if p.nth(1) == COLON || !at_command_start(p) => {
                trailing_comma = None;
                region(p);
                true
            }
            STRING | SLASH => {
                trailing_comma = None;
                region(p);
                true
            }
            TILDE if script_name_start(p).is_some() => {
                trailing_comma = None;
                region(p);
                true
            }
            NUMBER if number_as_name(p) => {
                trailing_comma = None;
                region(p);
                true
            }
            IDENT => break,
            _ => {
                trailing_comma = None;
                p.err_and_bump("expected a memory region");
                false
            }
        };
        p.ensure_progress(before);
    }
}

/// `name [(attrs)] : ORIGIN = expr [,] LENGTH = expr`. GNU ld reads the
/// name on through `:` and `=` (see [`super::LD_SCRIPT_NAME_TOKENS`]), so
/// that `R1: : ...` is the region `R1:`; where no `:` or attributes follow
/// that name, as in `R1: ORIGIN = 0`, it stops with a syntax error, which
/// is reported, and the region is read as meant.
fn region(p: &mut Parser) {
    let m = p.start();
    let name = p.start();
    let mut glued = false;
    keyword_as_name(p, |p| ld_script_name_len(p, 0), SCRIPT_KEYWORDS);
    if !p.eat(STRING) {
        let ld = ld_script_name_len(p, 0);
        let short = script_name_len(p, 0);
        if ld > short && !matches!(p.nth(ld), COLON | L_PAREN) {
            glued_name_error(p, ld, short, "a memory region");
            glued = true;
            script_name(p);
        } else {
            for _ in 0..ld {
                p.bump_any();
            }
        }
    }
    name.complete(p, NAME);
    skip_what_script_skips(p);
    if p.at(L_PAREN) {
        attrs(p);
        skip_what_script_skips(p);
    }
    p.expect(COLON);
    // The specs are part of the name ld read in `R1:o=0,l=1`: one error.
    spec(p, ORIGIN_KW, LENGTH_KW, ORIGIN_SPEC, "`ORIGIN`", !glued);
    p.eat(COMMA);
    spec(p, LENGTH_KW, ORIGIN_KW, LENGTH_SPEC, "`LENGTH`", !glued);
    m.complete(p, MEMORY_REGION);
}

/// `(rwx!...)`: the letters may lex as identifiers and `!` tokens. Each `!`
/// must precede at least one attribute letter (`(!)`, `(r!)`, `(r!!x)` are
/// syntax errors in GNU ld).
fn attrs(p: &mut Parser) {
    let m = p.start();
    p.bump(L_PAREN);
    let mut any = false;
    let mut after_bang = false;
    loop {
        if skip_what_script_skips(p) {
            continue;
        }
        match p.current() {
            R_PAREN | EOF | R_CURLY | L_CURLY | SEMICOLON | COLON => break,
            BANG => {
                if after_bang {
                    p.err_and_bump("expected a memory attribute after `!`");
                } else {
                    p.bump(BANG);
                    after_bang = true;
                }
            }
            IDENT if p.current_text().chars().all(|c| ATTR_LETTERS.contains(c)) => {
                p.bump(IDENT);
                after_bang = false;
            }
            _ => {
                p.err_and_bump("invalid memory attribute");
                after_bang = false;
            }
        }
        any = true;
    }
    if !any {
        p.error("expected memory attributes");
    } else if after_bang {
        p.error("expected a memory attribute after `!`");
    }
    p.expect(R_PAREN);
    m.complete(p, MEMORY_ATTRS);
}

/// `keyword = expr`, where the keyword is one of `names`. A missing keyword
/// is reported; a wrong one (not in `other`) is consumed with an error when
/// an `=` follows. GNU ld reads `ORIGIN=0` as one name and stops with a
/// syntax error; that is reported if `glued_errors`.
fn spec(
    p: &mut Parser,
    names: &[&str],
    other: &[&str],
    kind: SyntaxKind,
    what: &str,
    glued_errors: bool,
) {
    let is_kw = |p: &Parser, names: &[&str]| p.at(IDENT) && names.contains(&p.current_text());
    if !is_kw(p, names) && (is_kw(p, other) || p.nth(1) != EQ || !p.at(IDENT)) {
        p.error(&format!("expected {what}"));
        return;
    }
    if glued_errors && p.nth(1) == EQ && p.nth_joined(1) {
        let len = ld_script_name_len(p, 0);
        let name = p.next_text(len);
        let keyword = p.current_text();
        p.error_at_next(
            len,
            &format!(
                "ld reads `{name}` as one name, not as `{keyword} =`, and stops with a syntax \
                 error; write spaces around `=`"
            ),
        );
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
