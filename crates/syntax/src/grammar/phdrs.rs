//! `PHDRS { name type [FILEHDR] [PHDRS] [AT(expr)] [FLAGS(expr)] ; ... }`,
//! where a name may be quoted.

use super::{
    at_command_start, expr, keyword_as_name, script_name_start, skip_what_script_skips,
    SCRIPT_KEYWORDS,
};
use crate::parser::Parser;
use crate::SyntaxKind::*;

/// The current token must be `{`.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    loop {
        let before = p.progress();
        if skip_what_script_skips(p) {
            p.ensure_progress(before);
            continue;
        }
        match p.current() {
            R_CURLY | EOF => break,
            IDENT if !at_command_start(p) => phdr(p),
            IDENT => break,
            STRING | SLASH => phdr(p),
            TILDE if script_name_start(p).is_some() => phdr(p),
            _ => p.err_and_bump("expected a segment name"),
        }
        p.ensure_progress(before);
    }
    p.expect(R_CURLY);
}

/// A segment, named by a name or a quoted string, as GNU ld reads it.
fn phdr(p: &mut Parser) {
    let m = p.start();
    let name = p.start();
    keyword_as_name(p, |p| super::ld_script_name_len(p, 0), SCRIPT_KEYWORDS);
    if !p.eat(STRING) {
        // ld reads the name as in commands, on through the `/` of a
        // comment written right after it, and then stops at the `*`.
        let last = super::ld_script_name_len(p, 0).max(1) - 1;
        if p.nth_rest(last)[p.nth_text(last).len()..].starts_with("/*") {
            let message = format!(
                "ld reads `{}/` as the name of the segment and stops with a syntax error: right \
                 after a name, `/*` starts no comment for ld; write a space before `/*`",
                (0..=last).map(|n| p.nth_text(n)).collect::<String>()
            );
            p.error_at_current(&message);
        }
        // `text:x` and `a,b` are names too.
        for _ in 0..=last {
            p.bump_any();
        }
    }
    name.complete(p, NAME);
    segment_type(p);
    loop {
        if p.at(IDENT) && glued_comment_follows(p) {
            // ld reads `FLAGS/` as a name of its own, which ends the segment
            // with a syntax error.
            let message = format!(
                "ld reads `{}/` as one name here and stops with a syntax error: right after a \
                 name, `/*` starts no comment for ld; write a space before `/*`",
                p.current_text()
            );
            p.error_at_next(1, &message);
        }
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

/// The type of a segment: a keyword such as `PT_LOAD`, or an expression,
/// as GNU ld reads it, such as `0x60000000 + 1`.
fn segment_type(p: &mut Parser) {
    let starts_expr = p.at_any(&[IDENT, NUMBER, STRING, L_PAREN, MINUS, PLUS, TILDE, BANG]);
    if !starts_expr || p.at_kw("FILEHDR") {
        p.error("expected a segment type");
    } else if p.at(IDENT)
        && p.nth(1) != L_PAREN
        && !expr::infix_at(p, 1)
        && p.nth(1) != QUESTION
        && p.nth(1) != TILDE
        // ld reads the `/` of a comment glued to the name on with it.
        && !glued_comment_follows(p)
        // ld reads the type in its EXPRESSION state, where `ABh` and `ffx`
        // are numbers.
        && !crate::lexer::is_expression_number(p.nth_rest(0))
    {
        p.bump(IDENT);
    } else {
        expr::segment_type(p);
    }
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

/// Whether a comment is written right after the current token, which GNU
/// ld reads on with a name there: `PT_LOAD/` and `FLAGS/` are names.
fn glued_comment_follows(p: &Parser) -> bool {
    p.nth_rest(0)[p.current_text().len()..].starts_with("/*")
}
