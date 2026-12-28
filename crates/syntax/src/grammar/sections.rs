//! `SECTIONS { ... }`: output section descriptions with their input section
//! descriptions, `OVERLAY`, and the statements allowed among them.

use super::{
    assert_cmd, assignment_at, assignment_stmt, at_command_start, expr, glued_name_error,
    include_cmd, keyword_as_name, ld_script_name_len, paren_command, script_assignment_at,
    script_name_start, skip_what_script_skips, token_after_script_skipped, top_level_cmd,
    Assignment, Cmd, ASSIGN_OPS, LD_SCRIPT_NAME_TOKENS, SCRIPT_KEYWORDS, WILD_KEYWORDS,
};
use crate::lexer::{is_wild_char, starts_no_wild_token, wild_name_len, LexMode};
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
/// follows it without spaces, as in `:printf.o`. In a list, a pattern may
/// start with other characters of patterns too; see [`at_wild_name`].
const PATTERN_START: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, SLASH, L_BRACK, TILDE,
];

/// Where skipping bad tokens in a pattern list stops. Like every stop set
/// here, it holds only tokens that its loop consumes or ends at, since
/// [`Parser::err_recover`] does not move from a stop token.
const PATTERN_LIST_RECOVERY: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, PLUS, SLASH, L_BRACK, BANG, CARET, COLON, TILDE,
    R_PAREN, COMMA,
];

/// Where skipping bad tokens in `KEEP(...)` stops.
const KEEP_RECOVERY: &[SyntaxKind] = &[
    IDENT, NUMBER, STRING, STAR, QUESTION, MINUS, PLUS, SLASH, L_BRACK, BANG, CARET, COLON, TILDE,
    R_PAREN,
];

/// Tokens that unconditionally start an output section name (used as a
/// recovery stop set; `~` also starts a section name when glued to more
/// tokens — see [`at_section_name_start`]).
const SECTION_NAME_START: &[SyntaxKind] = &[IDENT, STRING, SLASH];

/// Whether an output or overlay section name can start here: an identifier,
/// a string, `/`, or `~` glued to more of the name (`~` alone is an operator
/// in GNU ld's SCRIPT state).
fn at_section_name_start(p: &Parser) -> bool {
    match p.current() {
        IDENT | STRING | SLASH => true,
        TILDE => p.nth_joined(1) && LD_SCRIPT_NAME_TOKENS.contains(&p.nth(1)),
        _ => false,
    }
}

/// Tokens that continue an output section name written without spaces, as
/// in `.note.gnu.build-id`, `/DISCARD/` and `.x+y`, which GNU ld reads as
/// one name.
const SECTION_NAME_TOKENS: &[SyntaxKind] =
    &[IDENT, NUMBER, SLASH, MINUS, PLUS, TILDE, L_BRACK, R_BRACK];

/// The longest name, in tokens, that [`at_output_section_start`] recognizes.
const NAME_LOOKAHEAD: usize = 16;

/// How many tokens [`section_header_follows`] looks at.
const HEADER_LOOKAHEAD: usize = 64;

/// The current token must be `{`.
pub(super) fn block(p: &mut Parser) {
    p.bump(L_CURLY);
    items(p);
    p.expect(R_CURLY);
}

/// The items inside `SECTIONS { }`, up to `}`, the end of the input or a
/// command that cannot appear there.
///
/// GNU ld takes a `;` there only at the end of an assignment, which is
/// part of it: one on its own is a syntax error, as after an output
/// section or `ENTRY(...)`.
pub(super) fn items(p: &mut Parser) {
    item_list(p, item, false);
}

/// Items parsed by `item`, up to `}`, the end of the input or an item that
/// `item` declines, with `;`s between them if `semicolons`, or else each
/// reported.
fn item_list(p: &mut Parser, item: fn(&mut Parser) -> bool, semicolons: bool) {
    loop {
        match p.current() {
            R_CURLY | EOF => break,
            SEMICOLON if semicolons => p.bump(SEMICOLON),
            SEMICOLON => {
                p.err_and_bump("GNU ld takes a `;` in `SECTIONS` only at the end of an assignment")
            }
            _ => {
                let before = p.progress();
                if !item(p) {
                    break;
                }
                p.ensure_progress(before);
            }
        }
    }
}

/// One item directly inside `SECTIONS`. Returns `false`, consuming nothing,
/// at a command that cannot appear there, which means the block was left
/// unclosed.
pub(super) fn item(p: &mut Parser) -> bool {
    if skip_what_script_skips(p) {
        return true;
    }
    if p.at_kw("OVERLAY") && !ASSIGN_OPS.contains(&p.nth(1)) {
        // `OVERLAY-1 : { }` is an output section for GNU ld, and so is
        // `OVERLAY: : { }`; `OVERLAY: {` is a syntax error.
        let len = ld_script_name_len(p, 0);
        if len == 1 || !section_header_follows(p, len) {
            if len > 1 {
                glued_name_error(p, len, 1, "an output section");
            }
            overlay(p);
            return true;
        }
    }
    // Before commands, so that `INPUT (NOLOAD) : {}` is a section.
    if at_output_section_start(p) {
        output_section(p);
        return true;
    }
    if statement(p, LexMode::Script) {
        return true;
    }
    if p.at_kw("ENTRY") && at_command_start(p) {
        paren_command(p, COMMAND);
        return true;
    }
    if at_command_start(p) {
        return false;
    }
    if at_section_name_start(p) {
        output_section(p);
    } else {
        p.err_recover(
            "expected an output section or statement",
            SECTION_NAME_START,
        );
    }
    true
}

/// `AT(lma)` after the body of a section, where it does not go, skipped as
/// an `ERROR_NODE` with one error: GNU ld reads `AT` as a keyword there,
/// which names no section, and stops with a syntax error. The skipping
/// ends after the `)` that closes the `(`, or before a `;`, a `{`, a `}`
/// or the next section on a line of its own (see [`at_section_line`]), as
/// where `AT(` is left at the end of a line.
fn misplaced_lma(p: &mut Parser) {
    let m = p.start();
    p.error_at_next(1, "`AT(...)` cannot follow the body of a section");
    p.bump(IDENT);
    p.bump(L_PAREN);
    let mut depth = 0u32;
    while !p.at_any(&[EOF, SEMICOLON, L_CURLY, R_CURLY]) && !at_section_line(p) {
        match p.current() {
            L_PAREN => depth += 1,
            R_PAREN if depth == 0 => {
                p.bump(R_PAREN);
                break;
            }
            R_PAREN => depth -= 1,
            _ => {}
        }
        p.bump_any();
    }
    m.complete(p, ERROR_NODE);
}

/// Assignments, `PROVIDE`, `PROVIDE_HIDDEN`, `HIDDEN`, `ASSERT` and
/// `INCLUDE`, parsed as at the top level. They may appear both directly in
/// `SECTIONS`, where GNU ld reads names in its SCRIPT state (`state` is
/// [`LexMode::Script`]), and in section bodies, where it reads them in its
/// WILD state ([`LexMode::Wild`]) and [`body_item`] reads assignments.
/// Returns `false` if none starts here.
fn statement(p: &mut Parser, state: LexMode) -> bool {
    if state == LexMode::Script {
        // `x=1;` is one name for ld, unless it names a section, as in
        // `x=1 : { }`.
        let assignment = match script_assignment_at(p) {
            Some(Assignment::Read(_)) => true,
            Some(Assignment::Glued { name, .. }) => !section_header_follows(p, name),
            None => false,
        };
        if assignment {
            assignment_stmt(p, state);
            return true;
        }
    }
    if !at_command_start(p) {
        return false;
    }
    match top_level_cmd(p) {
        Some(Cmd::Provide) => assignment_stmt(p, state),
        Some(Cmd::Assert) => {
            assert_cmd(p);
            // In a section body ld wants a separator after it, as after an
            // assignment.
            if state == LexMode::Wild && !p.at_any(&[SEMICOLON, COMMA]) {
                p.error("expected `;`");
            }
        }
        Some(Cmd::Include) => include_cmd(p, state),
        _ => return false,
    }
    true
}

/// Whether an output section seems to start here: a name followed by `:`
/// or by `(TYPE) :`. This ends a body or pattern list left unclosed before
/// the next section. In `archive:member` patterns the `:` is written
/// without spaces, and they do not match.
fn at_output_section_start(p: &Parser) -> bool {
    let n = match p.current() {
        STRING => 1,
        IDENT | SLASH => section_name_len(p, 0),
        TILDE => {
            let len = section_name_len(p, 0);
            if len > 1 {
                len
            } else {
                return false;
            }
        }
        _ => return false,
    };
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

/// Whether the next output section seems to start here, on a line of its
/// own: this token starts a line, and a section header follows on that
/// line (see [`section_header_at`]), as in `.data 0x100 (NOLOAD) : {`.
/// Where a construct is left unfinished at the end of the line before, as
/// in `} >`, `} =`, `AT(` or `*(.text`, it ends here, so that the next
/// section is parsed whole: GNU ld would read on into it, and stop with an
/// error at its `{`, which follows none of these. (An address goes on
/// through a line break into what may look like this; see
/// [`Parser::section_address`]. The operand of a tail, as `RAM` in
/// `} >` and `RAM .b : {` on the next line, is taken where the header
/// starts after it; see [`section_header_after`].)
pub(crate) fn at_section_line(p: &Parser) -> bool {
    p.nth_on_new_line(0) && section_header_at(p, 0)
}

/// Whether the header of an output section starts at the `start`-th token
/// ahead and goes on on its line, up to its `{`: a section name (not a
/// keyword; see [`at_keyword`]), an optional address and type, `:`, and
/// any attributes such as `AT(lma)`.
fn section_header_at(p: &Parser, start: usize) -> bool {
    if at_keyword(p, start) {
        return false;
    }
    let end = start + HEADER_LOOKAHEAD;
    let mut n = start
        + match p.nth(start) {
            STRING => 1,
            IDENT | SLASH => section_name_len(p, start),
            TILDE => {
                let len = section_name_len(p, start);
                if len > 1 {
                    len
                } else {
                    return false;
                }
            }
            _ => return false,
        };
    // The address and type, up to `:`.
    let mut depth = 0u32;
    loop {
        if n >= end || p.nth_on_new_line(n) {
            return false;
        }
        match p.nth(n) {
            COLON if depth == 0 => break,
            L_PAREN => depth += 1,
            R_PAREN if depth == 0 => return false,
            R_PAREN => depth -= 1,
            EOF | SEMICOLON | L_CURLY | R_CURLY => return false,
            kind if depth == 0 && ASSIGN_OPS.contains(&kind) => return false,
            _ => {}
        }
        n += 1;
    }
    n += 1;
    // The attributes, then `{`.
    loop {
        if n >= end || p.nth_on_new_line(n) {
            return false;
        }
        match p.nth(n) {
            L_CURLY => return true,
            IDENT if ATTRIBUTE_KWS.contains(&p.nth_text(n)) && p.nth(n + 1) == L_PAREN => {
                n = match closing_paren(p, n + 1) {
                    Some(close) => close + 1,
                    None => return false,
                };
            }
            IDENT if ATTRIBUTE_WORDS.contains(&p.nth_text(n)) => n += 1,
            _ => return false,
        }
    }
}

/// Whether the header of an output section starts later on this line, from
/// the `from`-th token ahead on: outside parentheses, right after a token
/// that can end an operand, or at that token after a name. GNU ld takes
/// what comes before it, and starts the section there: the name of a
/// region or segment, as `RAM` in `RAM .b : {` or in `RAM AT> FLASH .b : {`,
/// or an expression (`in_expr`), as `fill` in `fill .b : {`. In an
/// expression, a header that starts with `/` divides, unless it is
/// `/DISCARD/`, which ld reads as a name there too.
pub(crate) fn section_header_after(p: &Parser, from: usize, in_expr: bool) -> bool {
    let mut depth = 0u32;
    for n in from..from + HEADER_LOOKAHEAD {
        if p.nth_on_new_line(n) {
            return false;
        }
        match p.nth(n) {
            L_PAREN => depth += 1,
            R_PAREN if depth == 0 => return false,
            R_PAREN => depth -= 1,
            EOF | SEMICOLON | L_CURLY | R_CURLY => return false,
            kind if depth == 0
                && (kind == IDENT
                    || kind == STRING
                    || (kind == SLASH && (!in_expr || at_discard(p, n)))
                    || (kind == TILDE && !in_expr && section_name_len(p, n) > 1))
                && ((n == from && !in_expr) || OPERAND_ENDS.contains(&p.nth(n - 1)))
                && section_header_at(p, n) =>
            {
                return true
            }
            _ => {}
        }
    }
    false
}

/// Whether `/DISCARD/` is written at the `n`-th token ahead.
fn at_discard(p: &Parser, n: usize) -> bool {
    p.nth(n) == SLASH
        && p.nth(n + 1) == IDENT
        && p.nth_text(n + 1) == "DISCARD"
        && p.nth_joined(n + 1)
        && p.nth(n + 2) == SLASH
        && p.nth_joined(n + 2)
}

/// The tokens that can end an operand of an expression.
const OPERAND_ENDS: &[SyntaxKind] = &[IDENT, NUMBER, STRING, R_PAREN];

/// Whether the name at the `n`-th token ahead is one of [`KEYWORDS`], which
/// names no output section: in `} > RAM AT>` and `FLASH ALIGN(4) : {` on the
/// next line, no section starts at `ALIGN`, and GNU ld stops there; in
/// `} =` and `ALIGN(4) : {` on the next line, `ALIGN(4)` is the fill.
fn at_keyword(p: &Parser, n: usize) -> bool {
    p.nth(n) == IDENT && section_name_len(p, n) == 1 && KEYWORDS.contains(&p.nth_text(n))
}

/// The words that GNU ld (2.42) reads as keywords both where it reads
/// commands and in expressions (its SCRIPT and EXPRESSION states), but
/// `OVERLAY`, which starts an overlay.
const KEYWORDS: &[&str] = &[
    "ABSOLUTE",
    "ADDR",
    "ALIGN",
    "ALIGNOF",
    "ALIGN_WITH_INPUT",
    "ASSERT",
    "AT",
    "BIND",
    "BLOCK",
    "CONSTANT",
    "DATA_SEGMENT_ALIGN",
    "DATA_SEGMENT_END",
    "DATA_SEGMENT_RELRO_END",
    "DEFINED",
    "HIDDEN",
    "INCLUDE",
    "LENGTH",
    "LOADADDR",
    "LOG2CEIL",
    "MAX",
    "MIN",
    "NEXT",
    "NOCROSSREFS",
    "NOCROSSREFS_TO",
    "ONLY_IF_RO",
    "ONLY_IF_RW",
    "ORIGIN",
    "PROVIDE",
    "PROVIDE_HIDDEN",
    "SEGMENT_START",
    "SIZEOF",
    "SIZEOF_HEADERS",
    "SPECIAL",
    "SUBALIGN",
];

/// The section attributes written with an expression in parentheses after
/// the `:`, as in `AT(lma)`.
const ATTRIBUTE_KWS: &[&str] = &["AT", "ALIGN", "SUBALIGN"];

/// The section attributes written as one word after the `:`.
const ATTRIBUTE_WORDS: &[&str] = &["ALIGN_WITH_INPUT", "ONLY_IF_RO", "ONLY_IF_RW", "SPECIAL"];

/// How many tokens the output section name that starts at the `start`-th
/// token ahead takes, as [`at_output_section_start`] reads it.
fn section_name_len(p: &Parser, start: usize) -> usize {
    let mut n = 1;
    while n < NAME_LOOKAHEAD
        && SECTION_NAME_TOKENS.contains(&p.nth(start + n))
        && p.nth_joined(start + n)
    {
        n += 1;
    }
    n
}

/// The `)` that closes the `(` that is the `open`-th token ahead, if it
/// does on the line of that `(`, within [`HEADER_LOOKAHEAD`] tokens.
fn closing_paren(p: &Parser, open: usize) -> Option<usize> {
    let mut depth = 0u32;
    for n in open..open + HEADER_LOOKAHEAD {
        if n > open && p.nth_on_new_line(n) {
            return None;
        }
        match p.nth(n) {
            L_PAREN => depth += 1,
            R_PAREN if depth == 1 => return Some(n),
            R_PAREN => depth -= 1,
            EOF | SEMICOLON | L_CURLY | R_CURLY => return None,
            _ => {}
        }
    }
    None
}

/// Whether what follows a name of `n` tokens makes it the name of an
/// output section for GNU ld: an address and a type, if any, and `:`, before
/// a `{`. Past [`HEADER_LOOKAHEAD`] tokens, it is taken to.
fn section_header_follows(p: &Parser, n: usize) -> bool {
    let mut depth = 0u32;
    for i in n..n + HEADER_LOOKAHEAD {
        if i >= n.max(1)
            && matches!(p.nth(i - 1), IDENT | NUMBER)
            && p.nth_rest(i - 1)[p.nth_text(i - 1).len()..].starts_with("/*")
        {
            // Right after a word, `/*` opens no comment for ld, as in
            // `.a:b x/* 2 : {` and `.t x:y/* 2 : {`, where commands are
            // lexed: what follows is not lexed as ld reads it, and the
            // name is taken to be followed by a section header, as past
            // the lookahead.
            return true;
        }
        match p.nth(i) {
            EOF => return false,
            COLON if depth == 0 => return true,
            L_CURLY | R_CURLY | SEMICOLON if depth == 0 => return false,
            L_PAREN => depth += 1,
            R_PAREN => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// `name [addr] [(type)] : [attributes] { body } [>region] [AT>region]
/// [:phdr...] [=fill] [,]`.
fn output_section(p: &mut Parser) {
    let m = p.start();
    section_name(p, false);
    // GNU ld reads the token after the name in its SCRIPT state, and the
    // address in its EXPRESSION state.
    skip_what_script_skips(p);
    if p.at_kw("BIND") && p.nth(1) == L_PAREN && !p.nth_rest(0)[4..].starts_with("/*") {
        bind_address(p);
    } else if !at_section_type(p, 0) && !p.at(COLON) && (at_expr_start(p) || at_slash_name(p)) {
        address_glued_to_colon(p);
        first_word_of_address(p);
        address(p);
    }
    if at_section_type(p, 0) {
        section_type(p);
    }
    let has_colon = p.expect(COLON);
    section_attributes(p, false);
    if p.at(L_CURLY) {
        body(p);
    } else if has_colon {
        p.error("expected `{`");
    }
    section_tail(p, false);
    m.complete(p, OUTPUT_SECTION);
}

/// An output or `overlay` section name as a `NAME`: a quoted string, or a
/// name such as `.text` or `/DISCARD/` written without spaces. GNU ld reads
/// it on through `:` and `=` (see [`super::LD_SCRIPT_NAME_TOKENS`]), so
/// that `.t: : { }` is the section `.t:`; where that is no section, as in
/// `.text: {`, it stops with a syntax error, which is reported, and the
/// name is read as meant.
fn section_name(p: &mut Parser, overlay: bool) {
    let m = p.start();
    keyword_as_name(p, |p| ld_script_name_len(p, 0), SCRIPT_KEYWORDS);
    if !p.eat(STRING) {
        let short = 1 + p.joined_run(1, SECTION_NAME_TOKENS);
        let ld = ld_script_name_len(p, 0).max(short);
        let len = if ld > short && !overlay && !section_header_follows(p, ld) {
            glued_name_error(p, ld, short, "the output section");
            short
        } else {
            ld
        };
        for _ in 0..len {
            p.bump_any();
        }
    }
    m.complete(p, NAME);
}

/// Whether an expression starts here, as the address of an output section
/// or `OVERLAY`: a quoted name is a symbol there, as in `.t "start" : {`.
fn at_expr_start(p: &Parser) -> bool {
    p.at_any(&[IDENT, NUMBER, STRING, L_PAREN, MINUS, PLUS, BANG, TILDE])
}

/// Whether a name of GNU ld's SCRIPT state that starts with `/`, as
/// `/b-2`, `/a:` or `/` alone, is next, after the name of an output
/// section: it is the first word of the address (see
/// [`first_word_of_address`]). One with a `:` in it is the address where
/// the `:` of the section follows it, as in `.t /a: : {`, and an error
/// where none does (see [`address_glued_to_colon`]).
fn at_slash_name(p: &Parser) -> bool {
    p.at(SLASH)
}

/// Reports an address whose first word GNU ld reads on through the `:`
/// after it: it reads that word as it reads names in commands (it is the
/// lookahead of its parser), so that in `.t x: {` and `.t /a: {` the
/// address is `x:` or `/a:` and no `:` follows, a syntax error.
fn address_glued_to_colon(p: &mut Parser) {
    let starts_name =
        p.at_any(&[IDENT, SLASH]) || (p.at(TILDE) && p.nth(1) == IDENT && p.nth_joined(1));
    if !starts_name {
        return;
    }
    let ld = ld_script_name_len(p, 0);
    let Some(colon) = (1..ld).find(|&n| p.nth(n) == COLON) else {
        return;
    };
    // Right after the word, `/*` opens no comment for ld, which reads the
    // `/` on with it: `x:/* 2 :` is `x:/` times 2 (see
    // `first_word_of_address`).
    let glued_comment = p.nth_rest(ld - 1)[p.nth_text(ld - 1).len()..].starts_with("/*");
    if glued_comment || section_header_follows(p, ld) {
        return;
    }
    let message = format!(
        "ld reads `{}` as one name, the start of the address, and stops with a syntax error; \
         write a space before `:`",
        p.next_text(ld)
    );
    p.error_at_next(colon + 1, &message);
}

/// Makes the parser read the first word of an output section's address
/// as GNU ld does where it goes on past a name of expressions: ld reads
/// that word as it reads names in commands, so that `base+0x10` and `.+4`
/// are symbols there, and `~0` too (it takes a name in its SCRIPT state
/// to start with a letter, `_`, `.`, `$`, `/`, `\` or `~`; a number is a
/// number, but for `$1000-2`, a name longer than the number `$1000`). A
/// word with a `:` in it is an error, and stays as it is (see
/// [`address_glued_to_colon`]), unless the `:` of the section follows it.
fn first_word_of_address(p: &mut Parser) {
    if p.at(NUMBER) && p.current_text().starts_with(|c: char| c.is_ascii_digit()) {
        number_as_first_word(p);
        return;
    }
    let starts_name = match p.current() {
        IDENT => !p.current_text().starts_with(|c: char| c.is_ascii_digit()),
        NUMBER => p.current_text().starts_with('$'),
        TILDE | SLASH => true,
        _ => false,
    };
    if !starts_name {
        return;
    }
    let ld = ld_script_name_len(p, 0);
    let last = ld - 1;
    if p.nth_rest(last)[p.nth_text(last).len()..].starts_with("/*") {
        // Right after a name, `/*` opens no comment for ld: it reads the
        // `/` on with the word, and the `*` after it in its EXPRESSION
        // state, so that `x/* 2` is `x/` times 2.
        p.script_name_at(ld, true);
        return;
    }
    if ld == 1 {
        one_word_address(p);
        return;
    }
    if let Some(colon) = (1..ld).find(|&n| p.nth(n) == COLON) {
        // With the `:` of the section after it, as in `.t x: : {`, the word
        // is the address; without, an error (see `address_glued_to_colon`),
        // and the rest reads as meant: in `.t /a: {`, the `:` after `/a`.
        if section_header_follows(p, ld) {
            p.script_name_at(ld, false);
        } else if p.at(SLASH) {
            p.script_name_at(colon, false);
        }
        return;
    }
    if p.nth(ld) == L_PAREN && !at_section_type(p, ld) {
        // `base+ADDR(.a)`: ld reads `base+ADDR`, and then `(`, a syntax
        // error. The rest reads as meant.
        let message = format!(
            "ld reads `{}` as one name, the start of the address, and stops with a syntax \
             error at the `(` after it; write spaces around the operators",
            p.next_text(ld)
        );
        p.error_at_nth(ld, &message);
        return;
    }
    p.script_name_at(ld, false);
}

/// A first word of an address that starts with a digit: in GNU ld's
/// SCRIPT state, where it reads that word, a number is decimal digits, or
/// hexadecimal ones after `0x`, and a `K` or `M`, so that in `1fx` or
/// `7o` a name follows the number, a syntax error.
fn number_as_first_word(p: &mut Parser) {
    let word = p.current_text();
    let number = crate::lexer::script_number_len(word);
    if number < word.len() {
        let message = format!(
            "ld reads the first word of an address as in commands, where `{word}` is the \
             number `{}` and then `{}`, a syntax error; in parentheses, ld reads an expression",
            &word[..number],
            &word[number..]
        );
        p.error_at_current(&message);
    }
}

/// A first word of an address that is one token, as `NOLOAD` or `ENTRY`:
/// GNU ld reads it in its SCRIPT state, where `NOLOAD`, `COPY`, `TYPE` and
/// the other words that are keywords only in expressions are names, and
/// the keywords of that state are syntax errors, but for `SIZEOF_HEADERS`,
/// which is an expression there too, and the functions, which a `(`
/// follows. There `o` and `org` are `ORIGIN`, and `l` and `len` are
/// `LENGTH`, calls with a `(` after them.
fn one_word_address(p: &mut Parser) {
    // `/` alone is a name in ld's SCRIPT state, where it is no operator.
    if p.at(SLASH) {
        p.script_name_at(1, false);
        return;
    }
    if p.nth(1) == L_PAREN && super::is_script_function_alias(p.current_text()) {
        p.script_call_at();
        return;
    }
    let call = p.nth(1) == L_PAREN && !section_type_follows(p);
    // A command with its opener, as `INCLUDE f.ld`, is left to the
    // expression, which ends before it.
    let command = super::at_command_start_in_expression(p);
    if !p.at(IDENT) || call || command || p.at_kw("SIZEOF_HEADERS") {
        return;
    }
    keyword_as_name(p, |_| 1, SCRIPT_KEYWORDS);
    p.script_name_at(1, false);
}

/// `BIND(addr)`, with `BLOCK(align)` after it or not, as a `SECTION_ADDR`
/// of their calls: the address of an output section in the syntax of
/// SunOS's linker, which GNU ld 2.42 still reads there, and nowhere else.
/// ld takes no other expression with it (`BIND(addr) + 1` is a syntax
/// error) and does not use the expression of `BLOCK`.
fn bind_address(p: &mut Parser) {
    let m = p.start();
    p.section_address(expr::bind_calls);
    m.complete(p, SECTION_ADDR);
}

/// The address before the `:` as a `SECTION_ADDR`. In `.data addr
/// (NOLOAD) :`, `addr (NOLOAD)` is no call; see [`section_type_follows`].
fn address(p: &mut Parser) {
    let m = p.start();
    p.section_address(expr::expr);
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
/// type of a single keyword, or `()`, must be followed by the `:`. After
/// a function, a `(` starts its arguments for GNU ld: `SIZEOF (NOLOAD)`
/// is the size of the section `NOLOAD`.
pub(super) fn section_type_follows(p: &Parser) -> bool {
    if !at_section_type(p, 1) || super::is_function_keyword(p.current_text()) {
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

/// Attributes after `:` on an output section or `OVERLAY`.
///
/// For an output section, GNU ld takes `AT(lma)`, `ALIGN(n)`,
/// `ALIGN_WITH_INPUT`, `SUBALIGN(n)` and a constraint (`ONLY_IF_RO`,
/// `ONLY_IF_RW` or `SPECIAL`) in this order, each at most once. For an
/// `OVERLAY`, it takes `NOCROSSREFS`, `AT(lma)` and `SUBALIGN(n)` in this
/// order, each at most once. Out-of-order, repeated or disallowed
/// attributes are reported and still parsed for recovery.
fn section_attributes(p: &mut Parser, overlay: bool) {
    enum Attr {
        NoCrossRefs,
        Paren(SyntaxKind, u8, &'static str, bool),
        Word(SyntaxKind, u8, &'static str, bool),
    }
    let mut stage = 0u8;
    let mut reported = false;
    loop {
        if !p.at(IDENT) {
            break;
        }
        let kw = p.current_text();
        let attr = match kw {
            "NOCROSSREFS" if overlay => Attr::NoCrossRefs,
            "AT" if p.nth(1) == L_PAREN => Attr::Paren(AT_LMA, 2, "`AT(...)`", true),
            "ALIGN" if p.nth(1) == L_PAREN => Attr::Paren(ALIGN_SPEC, 3, "`ALIGN(...)`", false),
            "ALIGN_WITH_INPUT" => Attr::Word(ALIGN_WITH_INPUT, 4, "`ALIGN_WITH_INPUT`", false),
            "SUBALIGN" if p.nth(1) == L_PAREN => {
                Attr::Paren(SUBALIGN_SPEC, 5, "`SUBALIGN(...)`", true)
            }
            _ if CONSTRAINTS.contains(&kw) => {
                Attr::Word(SECTION_CONSTRAINT, 6, "a section constraint", false)
            }
            _ => break,
        };
        let (this_stage, what, allowed) = match attr {
            Attr::NoCrossRefs => (1, "`NOCROSSREFS`", true),
            Attr::Paren(_, s, w, a) | Attr::Word(_, s, w, a) => (s, w, a),
        };
        if overlay && !allowed {
            if !reported {
                reported = true;
                p.error_at_current(&format!("{what} is not allowed on an `OVERLAY`"));
            }
        } else if this_stage <= stage && !reported {
            reported = true;
            let message = if overlay {
                format!(
                    "{what} is out of place: GNU ld takes `NOCROSSREFS`, `AT(lma)` and \
                     `SUBALIGN(n)` in this order, each at most once"
                )
            } else {
                format!(
                    "{what} is out of place: GNU ld takes `AT(lma)`, `ALIGN(n)`, \
                     `ALIGN_WITH_INPUT`, `SUBALIGN(n)` and a constraint in this order, \
                     each at most once"
                )
            };
            p.error_at_current(&message);
        }
        if !overlay || allowed {
            stage = stage.max(this_stage);
        }
        match attr {
            Attr::NoCrossRefs => p.bump(IDENT),
            Attr::Paren(kind, ..) => keyword_expr(p, kind),
            Attr::Word(kind, ..) => keyword(p, kind),
        }
    }
}

/// `KEYWORD(expr)` as a node of `kind`. The current token must be the
/// keyword, followed by `(`.
fn keyword_expr(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    p.bump(IDENT);
    skip_what_wild_skips(p);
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
/// then an optional `,`. GNU ld takes them in this order, each once but
/// the `:phdr`s, and after a section of an `OVERLAY` (a `member`) no
/// regions; a part out of place is reported, and read all the same. An
/// `AT(lma)` among them is reported and skipped (see [`misplaced_lma`]).
fn section_tail(p: &mut Parser, member: bool) {
    // The parts read so far: 1 after `>region`, 2 after `AT>region`, 3
    // after a `:phdr`, 4 after `=fill`.
    let mut part = 0;
    let mut reported = false;
    let mut place = |p: &mut Parser, this: u8, what: &str| {
        let fits = (!member || this >= 3) && (this > part || (this == 3 && part == 3));
        if !fits && !reported {
            reported = true;
            let message = if member && this < 3 {
                format!("{what} cannot follow a section of an `OVERLAY`")
            } else {
                format!(
                    "{what} is out of place: GNU ld takes `>region`, `AT>region`, `:phdr`s \
                     and `=fill` in this order, each once but the `:phdr`s"
                )
            };
            p.error_at_current(&message);
        }
        part = part.max(this);
    };
    loop {
        // What GNU ld skips in its SCRIPT state is skipped here before
        // the next part of the tail, and before the next item otherwise
        // (see `item`): in a fragment of a section body, that of a section
        // where none goes is followed by input section descriptions.
        if matches!(
            token_after_script_skipped(p.nth_rest(0)),
            Some((GT | COLON | EQ | COMMA, _) | (IDENT, "AT"))
        ) && skip_what_script_skips(p)
        {
            continue;
        }
        if p.at_kw("AT") && p.nth(1) == L_PAREN {
            misplaced_lma(p);
        } else if p.at(GT) {
            place(p, 1, "`>region`");
            name_ref_after(p, 1, REGION_REF, "expected a memory region name");
        } else if p.at_kw("AT") && p.nth(1) == GT {
            place(p, 2, "`AT>region`");
            name_ref_after(p, 2, LMA_REGION_REF, "expected a memory region name");
        } else if p.at(COLON) {
            place(p, 3, "`:phdr`");
            name_ref_after(p, 1, PHDR_REF, "expected a segment name");
        } else if p.at(EQ) {
            place(p, 4, "`=fill`");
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
/// GNU ld reads the name in its SCRIPT state, on through `:`, `,` and `=`
/// (see [`LD_SCRIPT_NAME_TOKENS`]): `RAM:text` in `>RAM:text` is one
/// region. A name is missing where the next output section starts on a
/// line of its own (see [`at_section_line`]), unless that section starts
/// after it. What the SCRIPT state skips before the name is skipped, as
/// the `[` of `> [RAM`.
fn name_ref_after(p: &mut Parser, prefix: usize, kind: SyntaxKind, missing: &str) {
    let m = p.start();
    for _ in 0..prefix {
        p.bump_any();
    }
    skip_what_script_skips(p);
    let len = if at_command_start(p) {
        None
    } else {
        script_name_start(p)
    };
    if let Some(len) = len.filter(|&len| !at_section_line(p) || section_header_after(p, len, false))
    {
        keyword_as_name(p, |_| len, SCRIPT_KEYWORDS);
        let name = p.start();
        if !p.eat(STRING) {
            p.bump_any();
            while p.at_any(LD_SCRIPT_NAME_TOKENS) && p.at_joined() {
                p.bump_any();
            }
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
    p.section_body(|p| item_list(p, body_item, true));
}

/// One statement or input section description in a section body. Returns
/// `false`, consuming nothing, where the body seems to have been left
/// unclosed: at a command that cannot appear in it or at the next section.
fn body_item(p: &mut Parser) -> bool {
    // GNU ld reads section bodies in its WILD state, where a name goes on
    // through `=` and the characters of patterns. What the item is, is
    // decided on the tokens of commands and expressions, as they read the
    // same, except for assignments: an assignment is one where ld's name
    // is followed by its operator, and what reads as an assignment
    // otherwise is input file names for ld. Characters that start no token
    // in the WILD state are skipped first, as ld skips them. A pattern cut
    // by a comment, where the tokens after that comment tell nothing, is
    // read whole, as ld reads it.
    if skip_what_wild_skips(p) {
        return true;
    }
    if !at_pattern_cut_by_comment(p) {
        if let Some(assignment) = assignment_at(p) {
            if matches!(assignment, Assignment::Read(target)
                if target_reads_the_same_in_wild(p, target))
            {
                assignment_stmt(p, LexMode::Script);
                return true;
            }
            p.relex(LexMode::Wild);
            if at_wild_assignment(p) {
                assignment_stmt(p, LexMode::Wild);
                return true;
            }
            return assignment_read_as_files(p);
        }
        if let Some(item) = statement_item(p) {
            return item;
        }
    }
    p.relex(LexMode::Wild);
    if at_section_line(p) {
        // The next section on a line of its own ends the body, as where
        // commands are lexed (see `statement_item`), which may lex the
        // line apart, as `b-/*:{`, where `/*` opens a comment.
        p.relex(LexMode::Script);
        return false;
    }
    if at_wild_assignment(p) {
        assignment_stmt(p, LexMode::Wild);
        return true;
    }
    if at_wild_name(p) {
        input_section(p);
        p.relex(LexMode::Script);
        return true;
    }
    p.relex(LexMode::Script);
    let message = "expected an input section description or statement";
    if at_pattern_start(p) {
        // Lexed anew, the text no longer starts a pattern (as when what
        // looked like a pattern opens a comment). It is skipped as it was
        // lexed before, which consumes it.
        p.err_and_bump(message);
    } else {
        p.err_recover(message, PATTERN_START);
    }
    true
}

/// Skips what starts a token where commands are lexed, but none in GNU
/// ld's WILD state, in which ld reads section bodies: there ld skips `|`,
/// `%`, `<` and `>` with a warning ("ignoring invalid character"), as it
/// does with `@` anywhere, and reads the item after them (it stops with a
/// syntax error if what follows cannot go there, as the next section
/// cannot). They are kept as `ERROR` trivia, lexed in [`LexMode::Wild`],
/// and the rest is lexed again in [`LexMode::Script`]. Returns whether
/// there was anything to skip: not where the WILD state goes on with the
/// name before, through a comment that commands read as one, as in
/// `x/**/>`.
pub(super) fn skip_what_wild_skips(p: &mut Parser) -> bool {
    let rest = p.nth_rest(0);
    if !starts_no_wild_token(rest) {
        return false;
    }
    p.relex(LexMode::Wild);
    if p.nth_rest(0).len() >= rest.len() {
        p.relex(LexMode::Script);
        return false;
    }
    p.relex_after_trivia(LexMode::Script);
    true
}

/// Whether the assignment that starts here, lexed as commands are, reads
/// the same in GNU ld's WILD state, as most do, such as `. = ALIGN(4);`;
/// then the text need not be lexed again. See
/// [`target_reads_the_same_in_wild`].
pub(super) fn reads_the_same_in_wild(p: &Parser) -> bool {
    matches!(assignment_at(p), Some(Assignment::Read(target))
        if target_reads_the_same_in_wild(p, target))
}

/// Whether the target of `target` tokens of an assignment that starts here,
/// lexed as commands are, and its operator read the same in GNU ld's WILD
/// state, where a name goes on through the characters of patterns: no name
/// goes on past the target, as one does with the `*` of `x*= 1` or the `/*`
/// of a comment right after it, nor through the operator, as in `x =1`.
fn target_reads_the_same_in_wild(p: &Parser, target: usize) -> bool {
    // `+=` is two tokens of names in the WILD state.
    let compound = (1..target).any(|n| matches!(p.nth(n), PLUS_EQ | MINUS_EQ | SLASH_EQ | EQ2));
    // Whether a name of the WILD state that takes in the `n`-th token ahead
    // ends with it: the tokens of a target are made of characters of
    // patterns, unless quoted, and so is an operator that ends with one
    // (or is taken to be, as `<<=`, which then is lexed again).
    let name_ends = |n: usize| {
        let len = p.nth_text(n).len();
        let text = p.nth_rest(n).as_bytes();
        let wild = |i: usize| text.get(i).is_some_and(|&b| is_wild_char(char::from(b)));
        !(len > 0 && wild(len - 1) && wild(len))
    };
    !compound && name_ends(target - 1) && name_ends(target)
}

/// What reads as an assignment in commands but not in GNU ld's WILD state,
/// as `_etext=.;`, `x =1;` or `x*=1;` in a section body: ld reads input file
/// names (`_etext=.`; `x` and `=1`; the pattern `x*=1`). They are read as
/// such, and the place is noted: up to the `;` that ends them, or else up
/// to the end of the name that holds the value after the operator, as in
/// `x=. *(.data)`, where `*(.data)` is an input section description as
/// written. The text must be lexed in [`LexMode::Wild`]; it is lexed in
/// [`LexMode::Script`] after.
/// Returns `false`, consuming nothing, where the line reads as the next
/// output section in the WILD state, as `x/* .a : { */ = 5;` does, which
/// ends the body (see [`body_item`]).
fn assignment_read_as_files(p: &mut Parser) -> bool {
    let start = p.position();
    // The first name is the target of the assignment as it reads, also
    // where it reads as a keyword, as `INCLUDE~=` does; a name or a quoted
    // string there starts a name of the WILD state too. ld goes on reading
    // file names (even `b`, `:` and `c` in `x=a ? b : c;`) up to a command
    // or a name it assigns, as `*/` in `x/* c */ = 1;`. The next section on
    // a line of its own ends them too, as where `;` is left out after
    // `_etext=.` (ld stops with a syntax error there).
    // Where the names that read as the assignment end: with the first one
    // that holds text after the `=` of its operator, or after one alone.
    let mut assignment_end = None;
    let mut operator_seen = false;
    while at_wild_name(p) && !at_section_line(p) {
        let before = p.progress();
        let item = p.position();
        input_section(p);
        p.ensure_progress(before);
        if assignment_end.is_none() {
            if let Some(range) = p.range_since(item) {
                let text = p.text_at(range);
                let after = text.find('=').map(|at| &text[at + 1..]);
                if operator_seen || after.is_some_and(|rest| !rest.is_empty()) {
                    assignment_end = Some(range.end());
                }
                operator_seen |= after.is_some();
            }
        }
        if at_command_start(p) || at_wild_assignment(p) {
            break;
        }
    }
    let names = p.range_since(start);
    p.relex(LexMode::Script);
    if let Some(range) = names {
        if p.at(SEMICOLON) {
            p.note_assignment_read_as_files(range);
        } else if let Some(end) = assignment_end {
            p.note_assignment_read_as_files(rowan::TextRange::new(range.start(), end));
        }
    }
    names.is_some()
}

/// Whether an assignment starts here, as GNU ld reads it in a section body
/// (lexed in [`LexMode::Wild`]): a quoted name or a name of its WILD state,
/// such as `x`, `a:b` or `lib-1/*.o`, and an operator.
fn at_wild_assignment(p: &Parser) -> bool {
    let len = match p.current() {
        STRING => 1,
        _ if at_wild_name(p) => pattern_len(p),
        _ => return false,
    };
    wild_assign_op_at(p, len)
}

/// Whether the `n`-th token ahead, lexed in [`LexMode::Wild`] right after a
/// name, is an assignment operator for GNU ld, and does not start a name,
/// as the `=` of `=1` does.
fn wild_assign_op_at(p: &Parser, n: usize) -> bool {
    match p.nth(n) {
        EQ => !(p.nth_joined(n + 1) && PATTERN_TOKENS.contains(&p.nth(n + 1))),
        kind => ASSIGN_OPS.contains(&kind),
    }
}

/// The target of an assignment in a section body, as GNU ld reads it in
/// its WILD state, if one is here (lexed in [`LexMode::Wild`]): a quoted
/// name or a name of patterns, such as `lib-1/*.o`. In `PROVIDE(...)` and
/// the like, ld then wants `=`, and stops with a syntax error where the
/// name takes it in, as in `x=1`, or where a name follows, as `=1` in
/// `x =1`; that is reported, and the target is read as meant.
pub(super) fn wild_target(p: &mut Parser) -> bool {
    let len = match p.current() {
        STRING => 1,
        _ if at_wild_name(p) => pattern_len(p),
        _ => return false,
    };
    if wild_assign_op_at(p, len) {
        expr::target(p, len);
        return true;
    }
    if let Some(eq) = (1..len).find(|&n| p.nth(n) == EQ) {
        let op = match p.nth(eq - 1) {
            PLUS | MINUS | STAR | SLASH | CARET if eq > 1 => eq - 1,
            _ => eq,
        };
        let name = p.next_text(len);
        let op_text = format!("{}=", if op < eq { p.nth_text(op) } else { "" });
        p.error_at_next(
            len,
            &format!(
                "ld reads `{name}` in a section body as one name, not as an assignment, and \
                 stops with a syntax error; write spaces around `{op_text}`"
            ),
        );
        expr::target(p, op);
        return true;
    }
    expr::target(p, len);
    if p.at(EQ) && at_wild_name(p) {
        let len = pattern_len(p);
        let name = p.next_text(len);
        p.error_at_next(
            len,
            &format!(
                "ld reads `{name}` in a section body as one name, not as `=` and a value, and \
                 stops with a syntax error; write a space after `=`"
            ),
        );
    }
    true
}

/// A body item other than an input section description, as for
/// [`body_item`], or `None` where none starts: the item is then read in GNU
/// ld's WILD state.
fn statement_item(p: &mut Parser) -> Option<bool> {
    if wild_keyword_glued(p) {
        return None;
    }
    if statement(p, LexMode::Wild) {
        return Some(true);
    }
    if p.at(IDENT) && super::opener_follows(p, L_PAREN) {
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
    if p.at_kw("LINKER_VERSION") {
        keyword(p, LINKER_VERSION);
        return Some(true);
    }
    if p.at_kw("ASCIZ") {
        asciz(p);
        return Some(true);
    }
    if at_command_start(p) || at_output_section_start(p) || at_section_line(p) {
        return Some(false);
    }
    None
}

/// Whether a keyword of GNU ld's WILD state is here with a character of
/// patterns right after it, as `ASCIZ]` or `INCLUDE*e.ld`: ld reads the
/// longest name it can, which is then the name of an input file. A `/*`
/// after it is taken for a comment, as for other names (see
/// [`at_pattern_cut_by_comment`]).
fn wild_keyword_glued(p: &Parser) -> bool {
    if !p.at(IDENT) {
        return false;
    }
    let word = p.current_text();
    let after = &p.nth_rest(0)[word.len()..];
    after.starts_with(is_wild_char)
        && !after.starts_with("/*")
        && WILD_KEYWORDS.binary_search(&word).is_ok()
}

/// `ASCIZ text`, which places the text, quoted or a name of GNU ld's WILD
/// state, as a string ended by a zero byte. What that state skips before
/// the text is skipped, as `|` in `ASCIZ|"x"`.
fn asciz(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    while skip_what_wild_skips(p) {}
    let text = p.start();
    if p.at(STRING) {
        p.bump(STRING);
    } else if at_wild_name(p) && !at_list_end(p) {
        p.bump_any();
        while p.at_any(PATTERN_TOKENS) && p.at_joined() {
            p.bump_any();
        }
    } else {
        p.error("expected the text of `ASCIZ`");
    }
    text.complete(p, LITERAL);
    m.complete(p, ASCIZ_CMD);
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
    skip_what_wild_skips(p);
    p.bump(L_PAREN);
    let list = p.relex_until_close(LexMode::Wild);
    // GNU ld takes one input section description in `KEEP`.
    let mut descriptions = 0;
    loop {
        if at_list_end(p) {
            break;
        }
        let before = p.progress();
        // A comma starts a pattern there only when written right before
        // more of it, as in `,foo*`.
        let lone_comma = p.at(COMMA) && !(p.nth_joined(1) && PATTERN_TOKENS.contains(&p.nth(1)));
        if at_wild_name(p) && !lone_comma {
            if descriptions == 1 {
                p.error_at_current("`KEEP` takes one input section description");
            }
            descriptions += 1;
            input_section(p);
        } else {
            descriptions += 1;
            p.err_recover("expected an input section description", KEEP_RECOVERY);
        }
        p.ensure_progress(before);
    }
    if descriptions == 0 && p.at(R_PAREN) {
        p.error_at_current("expected an input section description");
    }
    p.expect(R_PAREN);
    list.end(p);
    m.complete(p, KEEP);
}

/// Whether a parenthesized list ends here, closed or not. In GNU ld's
/// WILD state, in which lists of patterns are read, `:` is a character of
/// names, so that in `*(.a : .b)` the `:` is a pattern: a name and a `:`
/// end the list before an output section only where the rest of its
/// header follows on the line, up to its `{` (see [`section_header_at`]),
/// as where a list is left unclosed in `*(.text .data : {` (ld stops at the
/// `{`). So does the next section on a line of its own.
fn at_list_end(p: &Parser) -> bool {
    p.at_any(&[R_PAREN, EOF, SEMICOLON, L_CURLY, R_CURLY])
        || at_command_start(p)
        || (at_output_section_start(p) && section_header_at(p, 0))
        || at_section_line(p)
}

fn at_pattern_start(p: &Parser) -> bool {
    p.at_any(PATTERN_START)
        || (p.at(COLON) && p.nth_joined(1) && PATTERN_TOKENS.contains(&p.nth(1)))
}

/// Whether a name of GNU ld's WILD state starts here, in text lexed in
/// [`LexMode::Wild`]: a pattern (see [`at_pattern_start`]), or a name that
/// starts with another character of patterns, as `+`, `,`, `:` or `=1` do.
/// `=` and `]` alone are tokens of their own for ld, no names.
fn at_wild_name(p: &Parser) -> bool {
    at_pattern_start(p)
        || match p.current() {
            EQ | R_BRACK => p.nth_joined(1) && PATTERN_TOKENS.contains(&p.nth(1)),
            kind => PATTERN_TOKENS.contains(&kind),
        }
}

fn at_sort(p: &Parser) -> bool {
    p.at(IDENT) && SORT_KWS.contains(&p.current_text()) && p.nth(1) == L_PAREN
}

/// `[INPUT_SECTION_FLAGS(...)] [EXCLUDE_FILE(...)] file [(sections)]`, where
/// the file pattern may be wrapped in a sorting keyword, as in
/// `SORT(*)(.text)`. Callers check [`at_wild_name`] first.
fn input_section(p: &mut Parser) {
    let m = p.start();
    if p.at_kw("INPUT_SECTION_FLAGS") && p.nth(1) == L_PAREN {
        section_flags(p);
    }
    // A file pattern that GNU ld reads alone is the name of a file; one in
    // `EXCLUDE_FILE(...)` or a sort, `SORT(CONSTRUCTORS)` aside, needs the
    // list of its sections.
    let wrapped = if p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN {
        excluded_pattern(p, FILE_PATTERN);
        true
    } else if at_sort(p) {
        let constructors = p.nth_text(2) == "CONSTRUCTORS";
        sort_spec(p, FILE_PATTERN, &mut Vec::new());
        !constructors
    } else if at_wild_name(p) && !at_section_line(p) {
        pattern(p, FILE_PATTERN);
        false
    } else {
        p.error("expected a file name pattern");
        false
    };
    if wrapped && !p.at(L_PAREN) {
        p.error("expected `(` and the sections of the file pattern");
    }
    if p.at(L_PAREN) {
        let list = p.start();
        p.bump(L_PAREN);
        // GNU ld wants a pattern there (`,` is one for it).
        if p.at(R_PAREN) {
            p.error("expected a section name pattern");
        }
        patterns(p, SECTION_PATTERN);
        p.expect(R_PAREN);
        list.complete(p, SECTION_PATTERN_LIST);
    }
    m.complete(p, INPUT_SECTION);
}

/// `INPUT_SECTION_FLAGS(flag & !flag ...)`, where GNU ld reads each flag in
/// its WILD state, as a name of patterns. Requires at least one flag, `&`
/// strictly between flags, and `!` glued directly to a flag name.
fn section_flags(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    p.bump(L_PAREN);
    let mut expect_flag = true;
    let mut any = false;
    let mut errored = false;
    let mut trailing_amp = false;
    loop {
        // A pattern such as `*(.a)` means the list was left unclosed.
        let at_pattern = at_pattern_start(p) && !p.at_any(&[IDENT, NUMBER]);
        if at_pattern || at_list_end(p) {
            break;
        }
        let before = p.progress();
        let at_flag = p.at_any(&[IDENT, NUMBER])
            || (p.at(BANG) && p.nth_joined(1) && PATTERN_TOKENS.contains(&p.nth(1)));
        if expect_flag {
            if at_flag {
                // A flag is a name of ld's WILD state, as `SHF_ALLOC/*c*/`.
                p.bump_any();
                while p.at_any(PATTERN_TOKENS) && p.at_joined() {
                    p.bump_any();
                }
                any = true;
                expect_flag = false;
                trailing_amp = false;
            } else if p.at(BANG) {
                p.err_and_bump("`!` must be written right before a section flag");
                errored = true;
                trailing_amp = false;
            } else {
                p.err_and_bump("expected a section flag");
                errored = true;
                trailing_amp = false;
            }
        } else if p.at(AMP) {
            p.bump(AMP);
            expect_flag = true;
            trailing_amp = true;
        } else if at_flag {
            p.error_at_current("expected `&` between section flags");
            p.bump_any();
            while p.at_any(PATTERN_TOKENS) && p.at_joined() {
                p.bump_any();
            }
            errored = true;
        } else if p.at(BANG) {
            p.err_and_bump("expected `&` between section flags");
            errored = true;
        } else {
            p.err_and_bump("expected `&` or `)`");
            errored = true;
        }
        p.ensure_progress(before);
    }
    if (!any && !errored) || trailing_amp {
        p.error("expected a section flag");
    }
    p.expect(R_PAREN);
    m.complete(p, INPUT_SECTION_FLAGS);
}

/// Patterns of `kind` (`FILE_PATTERN` or `SECTION_PATTERN`) up to `)`,
/// optionally separated by commas. `EXCLUDE_FILE(...)` may precede one, and
/// sorting keywords may wrap them. A pattern is a name of GNU ld's WILD
/// state, which may start with any character of patterns, as `!foo`, `+`
/// and `:` do (see [`at_wild_name`]). A comma is read as a separator here,
/// also where ld reads it as the start of a pattern, as in `,foo`.
fn patterns(p: &mut Parser, kind: SyntaxKind) {
    loop {
        if at_list_end(p) {
            break;
        }
        let before = p.progress();
        if p.at(COMMA) {
            p.bump(COMMA);
        } else if at_sort(p) {
            sort_spec(p, kind, &mut Vec::new());
        } else if p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN {
            excluded_pattern(p, kind);
        } else if at_wild_name(p) {
            pattern(p, kind);
        } else if kind == FILE_PATTERN {
            p.err_recover("expected a file name pattern", PATTERN_LIST_RECOVERY);
        } else {
            p.err_recover("expected a section name pattern", PATTERN_LIST_RECOVERY);
        }
        p.ensure_progress(before);
    }
}

/// `SORT_BY_NAME(pattern)` or another sorting keyword (or `REVERSE`)
/// around one pattern of `kind`, in the sorts `outer` around it. These
/// nest as GNU ld's grammar has them (see [`sorts_nest`]), and a pattern
/// in them may follow `EXCLUDE_FILE(...)`. `SORT(CONSTRUCTORS)` sorts the
/// constructors.
fn sort_spec(p: &mut Parser, kind: SyntaxKind, outer: &mut Vec<&'static str>) {
    if !p.enter() {
        expr::skip_too_deep(p);
        return;
    }
    let m = p.start();
    let word = SORT_KWS
        .iter()
        .copied()
        .find(|&k| k == p.current_text())
        .unwrap_or("SORT");
    // An error is reported at the first sort that does not nest, where ld
    // stops.
    let nested = sorts_nest(kind, outer);
    outer.push(word);
    if nested && !sorts_nest(kind, outer) {
        let message = match outer.as_slice() {
            [_] => format!("GNU ld does not sort file names with `{word}`"),
            [.., around, _] => format!("GNU ld does not take `{word}` in `{around}`"),
            [] => unreachable!("the sort was pushed"),
        };
        p.error_at_current(&message);
    }
    p.bump(IDENT);
    p.bump(L_PAREN);
    let mut items = 0;
    if p.at_kw("CONSTRUCTORS") {
        // Only `SORT` and `SORT_BY_NAME` sort the constructors, around
        // no other sort.
        if kind != FILE_PATTERN || !matches!(outer.as_slice(), ["SORT" | "SORT_BY_NAME"]) {
            p.error_at_current("GNU ld does not sort `CONSTRUCTORS` here");
        }
        keyword(p, CONSTRUCTORS);
        items += 1;
    }
    loop {
        if at_list_end(p) {
            break;
        }
        let before = p.progress();
        if items == 1 {
            items += 1;
            p.error_at_current(&format!("`{word}` takes one pattern"));
        }
        if p.at(COMMA) {
            p.bump(COMMA);
            items = items.max(1);
        } else if at_sort(p) {
            sort_spec(p, kind, outer);
            items = items.max(1);
        } else if p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN {
            excluded_pattern(p, kind);
            items = items.max(1);
        } else if at_wild_name(p) {
            pattern(p, kind);
            items = items.max(1);
        } else if kind == FILE_PATTERN {
            p.err_recover("expected a file name pattern", PATTERN_LIST_RECOVERY);
        } else {
            p.err_recover("expected a section name pattern", PATTERN_LIST_RECOVERY);
        }
        p.ensure_progress(before);
    }
    if items == 0 && p.at(R_PAREN) {
        p.error_at_current("expected a pattern");
    }
    p.expect(R_PAREN);
    m.complete(p, SORT_SPEC);
    outer.pop();
    p.leave();
}

/// Whether GNU ld's grammar takes the sorts `chain`, from the outermost,
/// around a pattern of `kind` (or around more of them): `SORT_BY_NAME`,
/// `SORT_BY_ALIGNMENT`, `SORT_NONE` and `SORT_BY_INIT_PRIORITY` around a
/// section pattern, one of the first two in another of them, and
/// `REVERSE` innermost or just around `SORT_BY_NAME` or
/// `SORT_BY_INIT_PRIORITY`; around a file pattern `SORT_BY_NAME` and
/// `SORT_NONE`, with `REVERSE` inside them or around `SORT_BY_NAME`.
fn sorts_nest(kind: SyntaxKind, chain: &[&str]) -> bool {
    let name = |k: &str| matches!(k, "SORT" | "SORT_BY_NAME");
    let by = |k: &str| name(k) || k == "SORT_BY_ALIGNMENT";
    let any = |k: &str| by(k) || matches!(k, "SORT_NONE" | "SORT_BY_INIT_PRIORITY");
    let file = kind == FILE_PATTERN;
    let outer = |k: &str| {
        if file {
            name(k) || k == "SORT_NONE"
        } else {
            any(k)
        }
    };
    match chain {
        [] | ["REVERSE"] => true,
        ["REVERSE", inner] => name(inner) || (!file && *inner == "SORT_BY_INIT_PRIORITY"),
        [a] => outer(a),
        [a, "REVERSE"] => outer(a),
        [a, b] => !file && by(a) && by(b),
        [a, b, "REVERSE"] => !file && by(a) && by(b),
        _ => false,
    }
}

/// `EXCLUDE_FILE(file patterns)` and the pattern of `kind` that it applies
/// to, which GNU ld wants right after it: no sort and no other
/// `EXCLUDE_FILE`.
fn excluded_pattern(p: &mut Parser, kind: SyntaxKind) {
    exclude_file(p);
    if at_sort(p) || (p.at_kw("EXCLUDE_FILE") && p.nth(1) == L_PAREN) {
        p.error_at_current("GNU ld wants a pattern right after `EXCLUDE_FILE(...)`");
    } else if at_wild_name(p) && !at_list_end(p) {
        pattern(p, kind);
    } else {
        p.error("expected the pattern that `EXCLUDE_FILE(...)` applies to");
    }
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
    if p.at(R_PAREN) {
        p.error_at_current("expected a file name pattern");
    }
    patterns(p, FILE_PATTERN);
    p.expect(R_PAREN);
    m.complete(p, EXCLUDE_FILE);
    p.leave();
}

/// The number of tokens of the pattern that starts here, as [`pattern`]
/// reads it (which a string is not).
fn pattern_len(p: &Parser) -> usize {
    1 + p.joined_run(1, PATTERN_TOKENS)
}

/// A pattern as a node of `kind`: a quoted string, or pattern tokens written
/// without spaces between them. Callers check [`at_wild_name`] first.
fn pattern(p: &mut Parser, kind: SyntaxKind) {
    // A keyword the text ends in, as `KEEP` being typed, has its error at
    // the end.
    if p.nth(1) != EOF {
        keyword_as_name(p, pattern_len, WILD_KEYWORDS);
    }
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
    section_attributes(p, true);
    if p.at(L_CURLY) {
        overlay_sections(p);
    } else if has_colon {
        p.error("expected `{`");
    }
    section_tail(p, false);
    m.complete(p, OVERLAY_CMD);
}

/// `{ name { body } [:phdr...] [=fill] ... }` of an `OVERLAY`. The current
/// token must be `{`.
fn overlay_sections(p: &mut Parser) {
    p.bump(L_CURLY);
    loop {
        let before = p.progress();
        if skip_what_script_skips(p) {
            p.ensure_progress(before);
            continue;
        }
        match p.current() {
            R_CURLY | EOF => break,
            SEMICOLON => p.err_and_bump("expected an overlay section"),
            _ if at_command_start(p) => break,
            _ if at_section_name_start(p) => overlay_section(p),
            _ => p.err_recover("expected an overlay section", SECTION_NAME_START),
        }
        p.ensure_progress(before);
    }
    p.expect(R_CURLY);
}

fn overlay_section(p: &mut Parser) {
    let m = p.start();
    section_name(p, true);
    // GNU ld reads the `{` after the name in its WILD state.
    skip_what_wild_skips(p);
    if p.at(L_CURLY) {
        body(p);
    } else {
        p.error("expected `{`");
    }
    section_tail(p, true);
    m.complete(p, OVERLAY_SECTION);
}
