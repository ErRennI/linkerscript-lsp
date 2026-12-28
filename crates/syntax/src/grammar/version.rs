//! `VERSION { [name] { global: patterns; local: ...; extern "C++" { ... }; } [dep]; ... }`.

use super::{at_command_start, top_level_cmd_named, Cmd};
use crate::lexer::LexMode;
use crate::parser::{Marker, Parser};
use crate::SyntaxKind::{self, *};

/// Tokens that can form (part of) an unquoted symbol pattern. Paired `::`
/// is also allowed inside a pattern (handled in [`glue`]).
const PATTERN_TOKENS: &[SyntaxKind] =
    &[IDENT, NUMBER, STAR, QUESTION, L_BRACK, R_BRACK, MINUS, BANG];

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
            _ if at_command_after_version(p) => break,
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
    let named = !p.at(L_CURLY);
    if named {
        let name = p.start();
        glue(p, false);
        name.complete(p, NAME);
    }
    if p.expect(L_CURLY) {
        scopes(p, false);
        p.expect(R_CURLY);
    }
    // A name right after `}` is the parent version, unless it starts the
    // next node. Anonymous nodes cannot inherit from another version.
    if p.at_any(&[IDENT, NUMBER, STRING]) && p.nth(1) != L_CURLY && !at_command_after_version(p) {
        if !named {
            p.error_at_current("an anonymous version node cannot inherit from another version");
        }
        let dep = p.start();
        glue(p, false);
        dep.complete(p, NAME_REF);
    }
    p.expect(SEMICOLON);
    m.complete(p, VERSION_NODE);
}

/// Consumes a quoted string alone, or one token and the unquoted pattern
/// tokens glued to it (plus paired `::` when `allow_double_colon`).
fn glue(p: &mut Parser, allow_double_colon: bool) {
    if p.eat(STRING) {
        return;
    }
    p.bump_any();
    loop {
        if !p.at_joined() {
            break;
        }
        if allow_double_colon && p.at(COLON) && p.nth(1) == COLON && p.nth_joined(1) {
            p.bump(COLON);
            p.bump(COLON);
        } else if p.at_any(PATTERN_TOKENS) {
            p.bump_any();
        } else {
            break;
        }
    }
}

/// Whether a command starts here that ends a `VERSION` block left
/// unclosed. GNU ld reads no commands in the block: the word of one is
/// the name of a version node there before a `{` (but for a block command
/// whose `{` no scope follows, as `MEMORY { R : ...`), and a symbol before
/// a `;`, `,` or `}`, as in `global: INSERT;`.
fn at_command_after_version(p: &Parser) -> bool {
    if !at_command_start(p) {
        return false;
    }
    match p.nth(1) {
        SEMICOLON | COMMA | R_CURLY => false,
        L_CURLY => {
            let block = matches!(top_level_cmd_named(p.current_text()), Some(Cmd::Block(_)));
            let label = matches!(p.nth_text(2), "global" | "local") && p.nth(3) == COLON;
            let scope = label || p.nth_text(2) == "extern" || p.nth(2) == R_CURLY;
            block && !scope
        }
        _ => true,
    }
}

fn at_label(p: &Parser) -> bool {
    (p.at_kw("global") || p.at_kw("local"))
        && p.nth(1) == COLON
        && !(p.nth(2) == COLON && p.nth_joined(2))
}

fn at_extern(p: &Parser) -> bool {
    p.at_kw("extern") && matches!(p.nth(1), STRING | L_CURLY)
}

/// The scopes of a version node or `extern` block, up to its `}`.
fn scopes(p: &mut Parser, in_extern: bool) {
    let mut scope: Option<Marker> = None;
    let mut has_label = false;
    let mut scope_items = 0usize;
    let mut total_items = 0usize;
    loop {
        if p.at_any(&[R_CURLY, EOF]) || at_command_after_version(p) {
            break;
        }
        let before = p.progress();
        if at_label(p) {
            if in_extern {
                let err = p.start();
                p.error_at_next(2, "`global:` and `local:` are not allowed inside `extern`");
                p.bump(IDENT);
                p.bump(COLON);
                err.complete(p, ERROR_NODE);
            } else {
                if let Some(m) = scope.take() {
                    if has_label && scope_items == 0 {
                        p.error("expected a symbol pattern");
                    }
                    m.complete(p, VERSION_SCOPE);
                }
                scope = Some(p.start());
                has_label = true;
                scope_items = 0;
                p.bump(IDENT);
                p.bump(COLON);
            }
        } else if at_extern(p) || p.at(STRING) || p.at_any(PATTERN_TOKENS) {
            if scope.is_none() {
                scope = Some(p.start());
            }
            if at_extern(p) {
                extern_block(p);
            } else {
                pattern(p);
            }
            scope_items += 1;
            total_items += 1;
        } else if p.at(L_CURLY) {
            p.err_recover("expected a symbol pattern", &[]);
        } else {
            p.err_and_bump("expected a symbol pattern");
        }
        p.ensure_progress(before);
    }
    if let Some(m) = scope.take() {
        if has_label && scope_items == 0 && p.at(R_CURLY) {
            p.error_at_current("expected a symbol pattern");
        }
        m.complete(p, VERSION_SCOPE);
    }
    if in_extern && total_items == 0 && p.at(R_CURLY) {
        p.error_at_current("`extern` takes at least one symbol pattern");
    }
}

fn pattern(p: &mut Parser) {
    let m = p.start();
    glue(p, true);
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
    p.expect(STRING);
    if p.expect(L_CURLY) {
        scopes(p, true);
        p.expect(R_CURLY);
    }
    p.expect(SEMICOLON);
    m.complete(p, VERSION_EXTERN);
    p.leave();
}
