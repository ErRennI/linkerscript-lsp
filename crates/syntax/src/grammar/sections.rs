//! `SECTIONS { ... }`: output section descriptions with their input section
//! descriptions, `OVERLAY`, and the statements allowed among them.

use super::{
    assert_cmd, assignment_stmt, at_assignment, at_command_start, expr, include_cmd, paren_command,
    script_name, top_level_cmd, Cmd, ASSIGN_OPS,
};
use crate::lexer::{wild_name_len, LexMode};
use crate::parser::Parser;
use crate::SyntaxKind::{self, *};

/// Section types written alone in parentheses, e.g. `(NOLOAD)`.
const SECTION_TYPES: &[&str] = &["NOLOAD", "DSECT", "COPY", "INFO", "OVERLAY", "READONLY"];

const CONSTRAINTS: &[&str] = &["ONLY_IF_RO", "ONLY_IF_RW", "SPECIAL"];

const DATA_KWS: &[&str] = &["BYTE", "SHORT", "LONG", "QUAD", "SQUAD"];

/// Keywords that sort the patterns in their parentheses.
const SORT_KWS: &[&str] = &[
    "SORT",
    "SORT_BY_NAME",
    "SORT_BY_ALIGNMENT",
    "SORT_BY_INIT_PRIORITY",
    "SORT_NONE",
    "REVERSE",
];

/// Tokens that continue a file or section name pattern when written without
/// spaces, e.g. `foo-bar.o`, `*crt?.o`, `.text.[!a-z]*`, `libc.a:printf.o`,
/// `o1/*.o`, `libstdc++.a`, `.text,`. Patterns are lexed in
/// [`LexMode::Wild`], whose names are made of these tokens only, so a
/// pattern is one name of GNU ld's WILD state.
const PATTERN_TOKENS: &[SyntaxKind] = &[
    IDENT, NUMBER, STAR, QUESTION, MINUS, PLUS, SLASH, L_BRACK, R_BRACK, BANG, CARET, COLON, TILDE,
    COMMA, EQ,
];

/// Tokens that start a pattern. A `:` starts one only when a member name
/// follows it without spaces, as in `:printf.o`.
const PATTERN_START: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, SLASH, L_BRACK, TILDE,
];

/// Where skipping bad tokens in a pattern list stops. Like every stop set
/// here, it holds only tokens that its loop consumes or ends at, since
/// [`Parser::err_recover`] does not move from a stop token.
const PATTERN_LIST_RECOVERY: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, SLASH, L_BRACK, TILDE, R_PAREN, COMMA,
];

/// Where skipping bad tokens in `KEEP(...)` stops.
const KEEP_RECOVERY: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, SLASH, L_BRACK, TILDE, R_PAREN,
];

/// Tokens that start an output section name.
const SECTION_NAME_START: &[SyntaxKind] = &[IDENT, STRING, SLASH];

/// Tokens that continue an output section name written without spaces, as
/// in `.note.gnu.build-id`, `/DISCARD/` and `.x+y`, which GNU ld reads as
/// one name.
const SECTION_NAME_TOKENS: &[SyntaxKind] =
    &[IDENT, NUMBER, SLASH, MINUS, PLUS, TILDE, L_BRACK, R_BRACK];

/// The longest name, in tokens, that [`at_output_section_start`] recognizes.
const NAME_LOOKAHEAD: usize = 16;

/// The current token must be `{`.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    items(p);
    p.expect(R_CURLY);
}

/// The items inside `SECTIONS { }`, up to `}`, the end of the input or a
/// command that cannot appear there.
pub(super) fn items(p: &mut Parser) {
    item_list(p, item);
}

/// Items parsed by `item`, with `;`s allowed between them, up to `}`, the
/// end of the input or an item that `item` declines.
fn item_list(p: &mut Parser, item: fn(&mut Parser) -> bool) {
    loop {
        match p.current() {
            R_CURLY | EOF => break,
            SEMICOLON => p.bump(SEMICOLON),
            _ => {
                if !item(p) {
                    break;
                }
            }
        }
    }
}

/// One item directly inside `SECTIONS`. Returns `false`, consuming nothing,
/// at a command that cannot appear there, which means the block was left
/// unclosed.
pub(super) fn item(p: &mut Parser) -> bool {
    if p.at_kw("OVERLAY") && !ASSIGN_OPS.contains(&p.nth(1)) {
        overlay(p);
        return true;
    }
    // Before commands, so that `INPUT (NOLOAD) : {}` is a section.
    if at_output_section_start(p) {
        output_section(p);
        return true;
    }
    if statement(p) {
        return true;
    }
    if p.at_kw("ENTRY") && at_command_start(p) {
        paren_command(p, COMMAND);
        return true;
    }
    if at_command_start(p) {
        return false;
    }
    if p.at_any(SECTION_NAME_START) {
        output_section(p);
    } else {
        p.err_recover(
            "expected an output section or statement",
            SECTION_NAME_START,
        );
    }
    true
}

/// Assignments, `PROVIDE`, `PROVIDE_HIDDEN`, `HIDDEN`, `ASSERT` and
/// `INCLUDE`, parsed as at the top level. They may appear both directly in
/// `SECTIONS` and in section bodies. Returns `false` if none starts here.
fn statement(p: &mut Parser) -> bool {
    if at_assignment(p) {
        assignment_stmt(p);
        return true;
    }
    if !at_command_start(p) {
        return false;
    }
    match top_level_cmd(p) {
        Some(Cmd::Provide) => assignment_stmt(p),
        Some(Cmd::Assert) => assert_cmd(p),
        Some(Cmd::Include) => include_cmd(p),
        _ => return false,
    }
    true
}

/// Whether an output section seems to start here: a name followed by `:`
/// or by `(TYPE) :`. This ends a body or pattern list left unclosed before
/// the next section. In `archive:member` patterns the `:` is written
/// without spaces, and they do not match.
fn at_output_section_start(p: &Parser) -> bool {
    let mut n = 1;
    match p.current() {
        STRING => {}
        IDENT | SLASH => {
            while n < NAME_LOOKAHEAD && SECTION_NAME_TOKENS.contains(&p.nth(n)) && p.nth_joined(n) {
                n += 1;
            }
        }
        _ => return false,
    }
    match p.nth(n) {
        COLON => !p.nth_joined(n) || p.nth(n + 1) == L_CURLY,
        L_PAREN => {
            p.nth(n + 1) == IDENT
                && SECTION_TYPES.contains(&p.nth_text(n + 1))
                && p.nth(n + 2) == R_PAREN
                && p.nth(n + 3) == COLON
        }
        _ => false,
    }
}

/// `name [addr] [(type)] : [attributes] { body } [>region] [AT>region]
/// [:phdr...] [=fill] [,]`.
fn output_section(p: &mut Parser) {
    let m = p.start();
    section_name(p);
    if !at_section_type(p, 0) && !p.at(COLON) && at_expr_start(p) {
        address(p);
    }
    if at_section_type(p, 0) {
        section_type(p);
    }
    let has_colon = p.expect(COLON);
    while section_attribute(p) {}
    if p.at(L_CURLY) {
        body(p);
    } else if has_colon {
        p.error("expected `{`");
    }
    section_tail(p);
    m.complete(p, OUTPUT_SECTION);
}

/// An output section name as a `NAME`: a quoted string, or a name such as
/// `.text` or `/DISCARD/` written without spaces.
fn section_name(p: &mut Parser) {
    let m = p.start();
    if !p.eat(STRING) {
        p.bump_any();
        while p.at_any(SECTION_NAME_TOKENS) && p.at_joined() {
            p.bump_any();
        }
    }
    m.complete(p, NAME);
}

fn at_expr_start(p: &Parser) -> bool {
    p.at_any(&[IDENT, NUMBER, L_PAREN, MINUS, PLUS, BANG, TILDE])
}

/// The address before the `:` as a `SECTION_ADDR`. In `.data addr
/// (NOLOAD) :`, `addr (NOLOAD)` is no call; see [`section_type_follows`].
fn address(p: &mut Parser) {
    let m = p.start();
    expr::expr(p);
    m.complete(p, SECTION_ADDR);
}

/// Whether a section type such as `(NOLOAD)`, `(TYPE = 1)` or `()` starts
/// at the `n`-th token ahead, as opposed to an address in parentheses.
fn at_section_type(p: &Parser, n: usize) -> bool {
    if p.nth(n) != L_PAREN {
        return false;
    }
    match p.nth(n + 1) {
        R_PAREN => true,
        IDENT => {
            let kw = p.nth_text(n + 1);
            match p.nth(n + 2) {
                R_PAREN => SECTION_TYPES.contains(&kw),
                EQ => kw == "TYPE",
                L_PAREN => kw == "READONLY",
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether the `(` after the current name starts the section type of an
/// output section whose address expression ends in this name, as in
/// `.data base + off (NOLOAD) :`, rather than the arguments of a call. A
/// type of a single keyword, or `()`, must be followed by the `:`.
pub(super) fn section_type_follows(p: &Parser) -> bool {
    if !at_section_type(p, 1) {
        return false;
    }
    match p.nth(2) {
        R_PAREN => p.nth(3) == COLON,
        IDENT if p.nth(3) == R_PAREN => p.nth(4) == COLON,
        // `(TYPE = expr)` or `(READONLY (...))`, never arguments.
        _ => true,
    }
}

/// `(NOLOAD)`, `(TYPE = expr)`, `(READONLY (TYPE = expr))` and the like;
/// see [`at_section_type`].
fn section_type(p: &mut Parser) {
    let m = p.start();
    p.bump(L_PAREN);
    if p.at_kw("READONLY") && p.nth(1) == L_PAREN {
        p.bump(IDENT);
        p.bump(L_PAREN);
        type_assignment(p);
        p.expect(R_PAREN);
    } else if p.at_kw("TYPE") {
        type_assignment(p);
    } else if p.at(IDENT) {
        p.bump(IDENT);
    }
    p.expect(R_PAREN);
    m.complete(p, SECTION_TYPE);
}

/// `TYPE = expr`.
fn type_assignment(p: &mut Parser) {
    if !p.at_kw("TYPE") {
        p.error("expected `TYPE`");
        return;
    }
    p.bump(IDENT);
    if p.expect(EQ) {
        expr::expr(p);
    }
}

/// `AT(lma)`, `ALIGN(n)`, `ALIGN_WITH_INPUT`, `SUBALIGN(n)` or a constraint
/// such as `ONLY_IF_RO` after an output section's `:`. Returns `false` if
/// none is here.
fn section_attribute(p: &mut Parser) -> bool {
    if !p.at(IDENT) {
        return false;
    }
    let paren_kind = match p.current_text() {
        "AT" => Some(AT_LMA),
        "ALIGN" => Some(ALIGN_SPEC),
        "SUBALIGN" => Some(SUBALIGN_SPEC),
        _ => None,
    };
    match paren_kind {
        Some(kind) if p.nth(1) == L_PAREN => keyword_expr(p, kind),
        _ if p.at_kw("ALIGN_WITH_INPUT") => keyword(p, ALIGN_WITH_INPUT),
        _ if CONSTRAINTS.contains(&p.current_text()) => keyword(p, SECTION_CONSTRAINT),
        _ => return false,
    }
    true
}

/// `KEYWORD(expr)` as a node of `kind`. The current token must be the
/// keyword, followed by `(`.
fn keyword_expr(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    expr::expr(p);
    p.expect(R_PAREN);
    m.complete(p, kind);
}

/// The current keyword alone as a node of `kind`.
fn keyword(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    p.bump(IDENT);
    m.complete(p, kind);
}

/// `>region`, `AT>region`, `:phdr`s and `=fill` after a section's body,
/// then an optional `,`.
fn section_tail(p: &mut Parser) {
    loop {
        if p.at(GT) {
            name_ref_after(p, 1, REGION_REF, "expected a memory region name");
        } else if p.at_kw("AT") && p.nth(1) == GT {
            name_ref_after(p, 2, LMA_REGION_REF, "expected a memory region name");
        } else if p.at(COLON) {
            name_ref_after(p, 1, PHDR_REF, "expected a segment name");
        } else if p.at(EQ) {
            let m = p.start();
            p.bump(EQ);
            expr::expr(p);
            m.complete(p, FILL_EXPR);
        } else {
            break;
        }
    }
    p.eat(COMMA);
}

/// `prefix` tokens and a name as a `NAME_REF`, together as a node of `kind`.
fn name_ref_after(p: &mut Parser, prefix: usize, kind: SyntaxKind, missing: &str) {
    let m = p.start();
    for _ in 0..prefix {
        p.bump_any();
    }
    if p.at(STRING) || (p.at(IDENT) && !at_command_start(p)) {
        let name = p.start();
        if !p.eat(STRING) {
            script_name(p);
        }
        name.complete(p, NAME_REF);
    } else {
        p.error(missing);
    }
    m.complete(p, kind);
}

/// `{ ... }` of an output or overlay section, as a `SECTION_BODY`. The
/// current token must be `{`.
fn body(p: &mut Parser) {
    let m = p.start();
    p.bump(L_CURLY);
    body_items(p);
    p.expect(R_CURLY);
    m.complete(p, SECTION_BODY);
}

/// The items of a section body, up to `}`, the end of the input, a command
/// that cannot appear there or the next output section.
pub(super) fn body_items(p: &mut Parser) {
    item_list(p, body_item);
}

/// One statement or input section description in a section body. Returns
/// `false`, consuming nothing, where the body seems to have been left
/// unclosed: at a command that cannot appear in it or at the next section.
fn body_item(p: &mut Parser) -> bool {
    // What the item is, is decided on the tokens of commands and
    // expressions, unless they cut a pattern with a comment: then the
    // tokens after that comment tell nothing, and the pattern does, as GNU
    // ld reads it (in its WILD state).
    let whole_pattern = at_pattern_cut_by_comment(p) && {
        p.relex(LexMode::Wild);
        // Assigned, it is the name of a symbol for ld. The server reads
        // the assignment as it does without the comment.
        let assigned = ASSIGN_OPS.contains(&p.nth(pattern_len(p)));
        if assigned {
            p.relex(LexMode::Script);
        }
        !assigned
    };
    if !whole_pattern {
        if let Some(item) = statement_item(p) {
            return item;
        }
        // GNU ld reads input section descriptions in its WILD state.
        p.relex(LexMode::Wild);
    }
    if at_pattern_start(p) {
        input_section(p);
        p.relex(LexMode::Script);
    } else {
        // Lexed anew, the text no longer starts a pattern (as when what
        // looked like a pattern opens a comment). It is skipped as it was
        // lexed before, which consumes it.
        p.relex(LexMode::Script);
        p.err_and_bump("expected an input section description or statement");
    }
    true
}

/// A body item other than an input section description, as for
/// [`body_item`], or `None` where an input section description starts.
fn statement_item(p: &mut Parser) -> Option<bool> {
    if statement(p) {
        return Some(true);
    }
    if p.at(IDENT) && p.nth(1) == L_PAREN {
        let kw = p.current_text();
        if kw == "KEEP" {
            keep(p);
            return Some(true);
        }
        if DATA_KWS.contains(&kw) {
            keyword_expr(p, DATA_CMD);
            return Some(true);
        }
        if kw == "FILL" {
            keyword_expr(p, FILL_CMD);
            return Some(true);
        }
    }
    if p.at_kw("CREATE_OBJECT_SYMBOLS") {
        keyword(p, CREATE_OBJECT_SYMBOLS);
        return Some(true);
    }
    if p.at_kw("CONSTRUCTORS") {
        keyword(p, CONSTRUCTORS);
        return Some(true);
    }
    if at_command_start(p) || at_output_section_start(p) {
        return Some(false);
    }
    if !at_pattern_start(p) {
        p.err_recover(
            "expected an input section description or statement",
            PATTERN_START,
        );
        return Some(true);
    }
    None
}

/// Whether a pattern starts here that GNU ld reads on through a `/*`
/// where commands and expressions are lexed ([`LexMode::Script`]) open a
/// comment there: one with a slash and a star right after a number or
/// punctuation, as in `build/2/*.o` or `lib-1/*.o`. That comment runs on
/// to the next `*/`, so what comes after it may be anything, such as the
/// `:` of an output section further on, which would make `build/2` look
/// like its name. A comment that ld would not go on with the pattern
/// after either, as in `x/* c */` and `x/**/`, does not count: a name then
/// ends there for the server, also in an assignment.
fn at_pattern_cut_by_comment(p: &Parser) -> bool {
    let rest = p.nth_rest(0);
    let name = wild_name_len(rest);
    let mut lexed = p.nth_text(0).len();
    let mut n = 1;
    while lexed < name && p.nth_joined(n) {
        lexed += p.nth_text(n).len();
        n += 1;
    }
    // Within a name of the WILD state, only a comment can come between
    // two tokens that are not joined.
    lexed + 2 < name
        && rest.get(lexed..).is_some_and(|cut| cut.starts_with("/*"))
        && rest.as_bytes()[lexed + 2] != b'*'
}

/// `KEEP(input section descriptions)`, lexed in GNU ld's WILD state up to
/// its `)`.
fn keep(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    let list = p.relex_until_close(LexMode::Wild);
    loop {
        if at_list_end(p) {
            break;
        }
        if at_pattern_start(p) {
            input_section(p);
        } else {
            p.err_recover("expected an input section description", KEEP_RECOVERY);
        }
    }
    p.expect(R_PAREN);
    list.end(p);
    m.complete(p, KEEP);
}

/// Whether a parenthesized list ends here, closed or not.
fn at_list_end(p: &Parser) -> bool {
    p.at_any(&[R_PAREN, EOF, SEMICOLON, L_CURLY, R_CURLY])
        || at_command_start(p)
        || at_output_section_start(p)
}

fn at_pattern_start(p: &Parser) -> bool {
    p.at_any(PATTERN_START)
        || (p.at(COLON) && p.nth_joined(1) && PATTERN_TOKENS.contains(&p.nth(1)))
}

fn at_sort(p: &Parser) -> bool {
    p.at(IDENT) && SORT_KWS.contains(&p.current_text()) && p.nth(1) == L_PAREN
}

/// `[INPUT_SECTION_FLAGS(...)] [EXCLUDE_FILE(...)] file [(sections)]`, where
/// the file pattern may be wrapped in a sorting keyword, as in
/// `SORT(*)(.text)`. Callers check [`at_pattern_start`] first.
fn input_section(p: &mut Parser) {
    let m = p.start();
    if p.at_kw("INPUT_SECTION_FLAGS") && p.nth(1) == L_PAREN {
        section_flags(p);
    }
    if p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN {
        exclude_file(p);
    }
    if at_sort(p) {
        sort_spec(p, FILE_PATTERN);
    } else if at_pattern_start(p) {
        pattern(p, FILE_PATTERN);
    } else {
        p.error("expected a file name pattern");
    }
    if p.at(L_PAREN) {
        let list = p.start();
        p.bump(L_PAREN);
        patterns(p, SECTION_PATTERN);
        p.expect(R_PAREN);
        list.complete(p, SECTION_PATTERN_LIST);
    }
    m.complete(p, INPUT_SECTION);
}

/// `INPUT_SECTION_FLAGS(flag & !flag ...)`.
fn section_flags(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    loop {
        // A pattern such as `*(.a)` means the list was left unclosed.
        let at_pattern = at_pattern_start(p) && !p.at_any(&[IDENT, NUMBER]);
        if at_pattern || at_list_end(p) {
            break;
        }
        if p.at_any(&[IDENT, NUMBER, AMP, BANG]) {
            p.bump_any();
        } else {
            p.err_and_bump("expected a section flag");
        }
    }
    p.expect(R_PAREN);
    m.complete(p, INPUT_SECTION_FLAGS);
}

/// Patterns of `kind` (`FILE_PATTERN` or `SECTION_PATTERN`) up to `)`,
/// optionally separated by commas. `EXCLUDE_FILE(...)` may precede one, and
/// sorting keywords may wrap them.
fn patterns(p: &mut Parser, kind: SyntaxKind) {
    loop {
        if at_list_end(p) {
            break;
        }
        if p.at(COMMA) {
            p.bump(COMMA);
        } else if at_sort(p) {
            sort_spec(p, kind);
        } else if p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN {
            exclude_file(p);
        } else if at_pattern_start(p) {
            pattern(p, kind);
        } else if kind == FILE_PATTERN {
            p.err_recover("expected a file name pattern", PATTERN_LIST_RECOVERY);
        } else {
            p.err_recover("expected a section name pattern", PATTERN_LIST_RECOVERY);
        }
    }
}

/// `SORT_BY_NAME(patterns)` or another sorting keyword around patterns of
/// `kind`; these nest. `SORT(CONSTRUCTORS)` sorts the constructors.
fn sort_spec(p: &mut Parser, kind: SyntaxKind) {
    if !p.enter() {
        expr::skip_too_deep(p);
        return;
    }
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    if kind == FILE_PATTERN && p.at_kw("CONSTRUCTORS") {
        keyword(p, CONSTRUCTORS);
    }
    patterns(p, kind);
    p.expect(R_PAREN);
    m.complete(p, SORT_SPEC);
    p.leave();
}

/// `EXCLUDE_FILE(file patterns)`, which applies to the pattern after it.
fn exclude_file(p: &mut Parser) {
    if !p.enter() {
        expr::skip_too_deep(p);
        return;
    }
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    patterns(p, FILE_PATTERN);
    p.expect(R_PAREN);
    m.complete(p, EXCLUDE_FILE);
    p.leave();
}

/// The number of tokens of the pattern that starts here, as [`pattern`]
/// reads it (which a string is not).
fn pattern_len(p: &Parser) -> usize {
    let mut n = 1;
    while PATTERN_TOKENS.contains(&p.nth(n)) && p.nth_joined(n) {
        n += 1;
    }
    n
}

/// A pattern as a node of `kind`: a quoted string, or pattern tokens written
/// without spaces between them. Callers check [`at_pattern_start`] first.
fn pattern(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    if !p.eat(STRING) {
        p.bump_any();
        while p.at_any(PATTERN_TOKENS) && p.at_joined() {
            p.bump_any();
        }
    }
    m.complete(p, kind);
}

/// `OVERLAY [start] : [NOCROSSREFS] [AT(lma)] [SUBALIGN(n)] { sections }
/// [>region] [AT>region] [:phdr...] [=fill] [,]`.
fn overlay(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    if !p.at(COLON) && at_expr_start(p) {
        address(p);
    }
    let has_colon = p.expect(COLON);
    loop {
        if p.at_kw("NOCROSSREFS") {
            p.bump(IDENT);
        } else if !section_attribute(p) {
            break;
        }
    }
    if p.at(L_CURLY) {
        overlay_sections(p);
    } else if has_colon {
        p.error("expected `{`");
    }
    section_tail(p);
    m.complete(p, OVERLAY_CMD);
}

/// `{ name { body } [:phdr...] [=fill] ... }` of an `OVERLAY`. The current
/// token must be `{`.
fn overlay_sections(p: &mut Parser) {
    p.bump(L_CURLY);
    loop {
        match p.current() {
            R_CURLY | EOF => break,
            SEMICOLON => p.err_and_bump("expected an overlay section"),
            _ if at_command_start(p) => break,
            IDENT | STRING | SLASH => overlay_section(p),
            _ => p.err_recover("expected an overlay section", SECTION_NAME_START),
        }
    }
    p.expect(R_CURLY);
}

fn overlay_section(p: &mut Parser) {
    let m = p.start();
    section_name(p);
    if p.at(L_CURLY) {
        body(p);
    } else {
        p.error("expected `{`");
    }
    section_tail(p);
    m.complete(p, OVERLAY_SECTION);
}
