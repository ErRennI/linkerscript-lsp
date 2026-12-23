//! `VERSION { [name] { global: patterns; local: ...; extern "C++" { ... }; } [dep]; ... }`.

use super::at_command_start;
use crate::lexer::LexMode;
use crate::parser::{Marker, Parser};
use crate::SyntaxKind::{self, *};

/// Tokens that can form (part of) a name or a symbol pattern.
const PATTERN_TOKENS: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, L_BRACK, R_BRACK, COLON, MINUS, PLUS, TILDE, BANG,
];

/// The current token must be `{`. GNU ld reads what follows it in the
/// states of version scripts ([`LexMode::Version`]), up to its `}`, and
/// commands after that.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    p.relex(LexMode::Version);
    let mut nodes = 0;
    loop {
        let before = p.progress();
        match p.current() {
            R_CURLY | EOF => break,
            _ if at_command_start(p) => break,
            IDENT | NUMBER | STRING | L_CURLY => {
                version_node(p);
                nodes += 1;
            }
            _ => p.err_and_bump("expected a version node"),
        }
        p.ensure_progress(before);
    }
    // GNU ld wants a node at least: `VERSION { }` is a syntax error.
    if nodes == 0 && p.at(R_CURLY) {
        p.error_at_current("`VERSION` takes at least one version node");
    }
    p.expect(R_CURLY);
    p.relex(LexMode::Script);
}

fn version_node(p: &mut Parser) {
    let m = p.start();
    if !p.at(L_CURLY) {
        let name = p.start();
        glue(p);
        name.complete(p, NAME);
    }
    if p.expect(L_CURLY) {
        scopes(p);
        p.expect(R_CURLY);
    }
    // A name right after `}` is the parent version, unless it starts the
    // next node.
    if p.at_any(&[IDENT, NUMBER, STRING]) && p.nth(1) != L_CURLY && !at_command_start(p) {
        let dep = p.start();
        glue(p);
        dep.complete(p, NAME_REF);
    }
    p.expect(SEMICOLON);
    m.complete(p, VERSION_NODE);
}

/// Consumes one token and the tokens glued to it.
fn glue(p: &mut Parser) {
    p.bump_any();
    while p.at_any(PATTERN_TOKENS) && p.at_joined() {
        p.bump_any();
    }
}

fn at_label(p: &Parser) -> bool {
    (p.at_kw("global") || p.at_kw("local")) && p.nth(1) == COLON && p.nth(2) != COLON
}

fn at_extern(p: &Parser) -> bool {
    p.at_kw("extern") && matches!(p.nth(1), STRING | L_CURLY)
}

/// The scopes of a version node or `extern` block, up to its `}`.
fn scopes(p: &mut Parser) {
    let mut scope: Option<Marker> = None;
    loop {
        if p.at_any(&[R_CURLY, EOF]) || at_command_start(p) {
            break;
        }
        let before = p.progress();
        if at_label(p) {
            if let Some(m) = scope.take() {
                m.complete(p, VERSION_SCOPE);
            }
            scope = Some(p.start());
            p.bump(IDENT);
            p.bump(COLON);
        } else if at_extern(p) || p.at_any(PATTERN_TOKENS) {
            if scope.is_none() {
                scope = Some(p.start());
            }
            if at_extern(p) {
                extern_block(p);
            } else {
                pattern(p);
            }
        } else if p.at(L_CURLY) {
            p.err_recover("expected a symbol pattern", &[]);
        } else {
            p.err_and_bump("expected a symbol pattern");
        }
        p.ensure_progress(before);
    }
    if let Some(m) = scope.take() {
        m.complete(p, VERSION_SCOPE);
    }
}

fn pattern(p: &mut Parser) {
    let m = p.start();
    glue(p);
    m.complete(p, VERSION_PATTERN);
    p.expect(SEMICOLON);
}

fn extern_block(p: &mut Parser) {
    if !p.enter() {
        // Too deep to recurse: skip the block iteratively (`enter` has
        // reported the error), with the `;` after it.
        p.skip_recover(&[]);
        p.eat(SEMICOLON);
        return;
    }
    let m = p.start();
    p.bump(IDENT);
    p.eat(STRING);
    if p.expect(L_CURLY) {
        scopes(p);
        p.expect(R_CURLY);
    }
    p.expect(SEMICOLON);
    m.complete(p, VERSION_EXTERN);
    p.leave();
}
