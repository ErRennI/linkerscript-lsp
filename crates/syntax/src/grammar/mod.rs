//! Grammar of the script and its top-level commands.

mod expr;
mod memory;
mod phdrs;
mod sections;
mod version;

use crate::lexer::{
    next_token, script_skipped_len, starts_no_wild_token, wild_name_len, Before, LexMode,
};
use crate::parser::Parser;
use crate::FragmentKind;
use crate::SyntaxKind::{self, *};

pub(crate) use sections::{at_section_line, section_header_after};

/// How a top-level keyword is parsed.
#[derive(Clone, Copy)]
enum Cmd {
    /// `KEYWORD { ... }` as the given node kind.
    Block(SyntaxKind),
    /// `KEYWORD(args)` as a `COMMAND`.
    Paren,
    /// `KEYWORD` alone as a `COMMAND`.
    Bare,
    Include,
    Insert,
    RegionAlias,
    Assert,
    /// `PROVIDE(sym = expr)` and its `PROVIDE_HIDDEN` / `HIDDEN` variants.
    Provide,
}

const TOP_LEVEL: &[(&str, Cmd)] = &[
    ("MEMORY", Cmd::Block(MEMORY_CMD)),
    ("SECTIONS", Cmd::Block(SECTIONS_CMD)),
    ("PHDRS", Cmd::Block(PHDRS_CMD)),
    ("VERSION", Cmd::Block(VERSION_CMD)),
    ("ENTRY", Cmd::Paren),
    ("INPUT", Cmd::Paren),
    ("GROUP", Cmd::Paren),
    ("OUTPUT", Cmd::Paren),
    ("SEARCH_DIR", Cmd::Paren),
    ("STARTUP", Cmd::Paren),
    ("OUTPUT_FORMAT", Cmd::Paren),
    ("OUTPUT_ARCH", Cmd::Paren),
    ("TARGET", Cmd::Paren),
    ("EXTERN", Cmd::Paren),
    ("NOCROSSREFS", Cmd::Paren),
    ("NOCROSSREFS_TO", Cmd::Paren),
    ("LD_FEATURE", Cmd::Paren),
    ("FORCE_COMMON_ALLOCATION", Cmd::Bare),
    ("INHIBIT_COMMON_ALLOCATION", Cmd::Bare),
    ("FORCE_GROUP_ALLOCATION", Cmd::Bare),
    // Legacy commands, accepted without errors.
    ("MAP", Cmd::Paren),
    ("HLL", Cmd::Paren),
    ("SYSLIB", Cmd::Paren),
    ("FLOAT", Cmd::Bare),
    ("NOFLOAT", Cmd::Bare),
    ("INCLUDE", Cmd::Include),
    ("INSERT", Cmd::Insert),
    ("REGION_ALIAS", Cmd::RegionAlias),
    ("ASSERT", Cmd::Assert),
    ("PROVIDE", Cmd::Provide),
    ("PROVIDE_HIDDEN", Cmd::Provide),
    ("HIDDEN", Cmd::Provide),
];

/// The tokens of the assignment operators.
pub const ASSIGN_OPS: &[SyntaxKind] = &[
    EQ, PLUS_EQ, MINUS_EQ, STAR_EQ, SLASH_EQ, SHL_EQ, SHR_EQ, AMP_EQ, PIPE_EQ, CARET_EQ,
];

/// Tokens that form one unquoted name when written without spaces between
/// them, e.g. `-lc`, `/usr/lib/crt1.o`, `i386:x86-64`, `=/usr/lib`.
const NAME_TOKENS: &[SyntaxKind] = &[
    IDENT, NUMBER, MINUS, PLUS, SLASH, COLON, L_BRACK, R_BRACK, TILDE, EQ,
];

/// Like [`NAME_TOKENS`], for the files of `INPUT` and `GROUP`, which
/// [`LexMode::FileList`] lexes: there a comma written right after a name is
/// part of it, as in `a.o,`.
const FILE_NAME_TOKENS: &[SyntaxKind] = &[
    IDENT, NUMBER, MINUS, PLUS, SLASH, COLON, L_BRACK, R_BRACK, TILDE, EQ, COMMA,
];

/// Tokens that GNU ld reads on into a name where it reads names with the
/// characters of file names: memory region and segment names, the names
/// after `>`, `AT>` and `:`, assignment targets and the arguments of
/// `ORIGIN`, `LENGTH`, `ADDR`, `SIZEOF`, `LOADADDR` and `ALIGNOF`. Written
/// without spaces between them, they are one name, as in `RAM-2` or `y/2`.
/// (ld goes on through `:`, `,` and `=` too; see [`LD_SCRIPT_NAME_TOKENS`].)
pub(crate) const SCRIPT_NAME_TOKENS: &[SyntaxKind] =
    &[IDENT, NUMBER, MINUS, PLUS, SLASH, TILDE, L_BRACK, R_BRACK];

/// The tokens of a name of GNU ld's SCRIPT state (`FILENAMECHAR` in its
/// `ldlex.l`): those of [`SCRIPT_NAME_TOKENS`], `:`, `,` and `=`, and the
/// operators made of them. Written without spaces between them, they are
/// one name for ld, so that `x=1`, `.text:` and `R1:` are names where it
/// reads names in commands: assignment targets directly in a script or in
/// `SECTIONS`, output section, overlay section and memory region names, and
/// `ORIGIN` and `LENGTH`. Where the names after them are read with
/// [`SCRIPT_NAME_TOKENS`] only, the parser reports the error that ld
/// stops with, and reads the rest as meant.
pub(crate) const LD_SCRIPT_NAME_TOKENS: &[SyntaxKind] = &[
    IDENT, NUMBER, MINUS, PLUS, SLASH, TILDE, L_BRACK, R_BRACK, COLON, COMMA, EQ, EQ2, PLUS_EQ,
    MINUS_EQ, SLASH_EQ,
];

/// The assignment operators made of the characters of names of GNU ld's
/// SCRIPT state, which it reads as part of a name written right before
/// them: `x=1` and `x+=1` are names there.
const GLUED_ASSIGN_OPS: &[SyntaxKind] = &[EQ, PLUS_EQ, MINUS_EQ, SLASH_EQ];

/// The longest name, in tokens, that lookahead for one recognizes.
pub(crate) const NAME_LOOKAHEAD: usize = 32;

/// Consumes the current token and the tokens of [`SCRIPT_NAME_TOKENS`]
/// written right after it.
pub(crate) fn script_name(p: &mut Parser) {
    p.bump_any();
    while p.at_any(SCRIPT_NAME_TOKENS) && p.at_joined() {
        p.bump_any();
    }
}

/// How many tokens the name starting at the `n`-th token ahead takes, as
/// [`script_name`] reads it, up to [`NAME_LOOKAHEAD`].
pub(crate) fn script_name_len(p: &Parser, n: usize) -> usize {
    name_len(p, n, SCRIPT_NAME_TOKENS)
}

/// How many tokens the name of GNU ld's SCRIPT state starting at the `n`-th
/// token ahead takes (see [`LD_SCRIPT_NAME_TOKENS`]), up to
/// [`NAME_LOOKAHEAD`].
pub(crate) fn ld_script_name_len(p: &Parser, n: usize) -> usize {
    name_len(p, n, LD_SCRIPT_NAME_TOKENS)
}

/// How many tokens the name starting at the `n`-th token ahead takes: that
/// token and the tokens of `names` written right after it, up to
/// [`NAME_LOOKAHEAD`].
fn name_len(p: &Parser, n: usize, names: &[SyntaxKind]) -> usize {
    let mut len = 1;
    while len < NAME_LOOKAHEAD && names.contains(&p.nth(n + len)) && p.nth_joined(n + len) {
        len += 1;
    }
    len
}

/// The error for a name of the next `len` tokens that GNU ld reads on
/// through the characters of names right after its first `short` tokens,
/// as the name of `what`, which makes ld stop with a syntax error.
pub(crate) fn glued_name_error(p: &mut Parser, len: usize, short: usize, what: &str) {
    let name = p.next_text(len);
    let glued = p.nth_text(short).chars().next().unwrap_or(':');
    let advice = if glued == '=' {
        "write spaces around `=`".to_string()
    } else {
        format!("write a space before `{glued}`")
    };
    p.error_at_next(
        len,
        &format!("ld reads `{name}` as the name of {what} and stops with a syntax error; {advice}"),
    );
}

/// Skips what starts a token where commands are lexed ([`LexMode::Script`])
/// but none in GNU ld's SCRIPT state, which skips it with a warning
/// ("ignoring invalid character"), as it does `@`: `|`, `%` or `<` say
/// (see [`script_skipped_len`]). It is kept as `ERROR` trivia. Callers
/// call this where ld reads the next token in its SCRIPT state: at the
/// start of a command, of an item of `SECTIONS` or `OVERLAY` and of an
/// argument of most commands, right after the keyword of a command and
/// after the name that starts an assignment or an output section. Returns
/// whether there was anything to skip.
pub(crate) fn skip_what_script_skips(p: &mut Parser) -> bool {
    if p.lex_mode() != LexMode::Script {
        return false;
    }
    let mut skipped = false;
    loop {
        let len = script_skipped_len(p.nth_rest(0));
        if len == 0 {
            return skipped;
        }
        p.skip_as_invalid(len);
        skipped = true;
    }
}

/// Where characters that GNU ld's SCRIPT state skips start `rest` (see
/// [`script_skipped_len`]), the token after them and the whitespace and
/// comments around them, lexed where commands are, with its text: `=` in
/// `| = 1` and `<= 1`.
pub(crate) fn token_after_script_skipped(mut rest: &str) -> Option<(SyntaxKind, &str)> {
    let mut skipped = false;
    loop {
        let len = script_skipped_len(rest);
        if len > 0 {
            skipped = true;
            rest = &rest[len..];
            continue;
        }
        if !skipped || rest.is_empty() {
            return None;
        }
        let (kind, len) = next_token(rest, &mut Before::default(), LexMode::Script);
        if !kind.is_trivia() {
            return Some((kind, &rest[..len]));
        }
        rest = &rest[len..];
    }
}

/// The whole input, as a script or as the inside of the block it is
/// included in, in a `SCRIPT` node.
pub(crate) fn fragment(p: &mut Parser, kind: FragmentKind) {
    let m = p.start();
    while !p.at(EOF) {
        let before = p.progress();
        match kind {
            FragmentKind::Script => top_level_item(p),
            FragmentKind::MemoryBody => memory::items(p),
            FragmentKind::SectionsBody => sections::items(p),
            FragmentKind::OutputSectionBody => sections::body_items(p),
        }
        if kind != FragmentKind::Script && !p.at(EOF) {
            misplaced_in_fragment(p, kind);
        }
        p.ensure_progress(before);
    }
    m.complete(p, SCRIPT);
}

/// What ended the items of a block in a fragment of `kind`, where no `}`
/// closes them: a stray `}`, or something that cannot appear in the block.
/// The latter is reported and parsed as it would be outside of the block,
/// so that its contents are still seen.
fn misplaced_in_fragment(p: &mut Parser, kind: FragmentKind) {
    if p.at(R_CURLY) {
        p.err_and_bump("unmatched `}`");
        return;
    }
    let block = match kind {
        FragmentKind::MemoryBody => "MEMORY",
        FragmentKind::SectionsBody => "SECTIONS",
        _ => "output section body",
    };
    let message = format!(
        "`{}` is not allowed inside an INCLUDEd {block} fragment",
        p.current_text()
    );
    p.error_at_current(&message);
    // In a section body, this may be an output section or an `OVERLAY`,
    // which are parsed as directly in `SECTIONS`.
    if kind == FragmentKind::OutputSectionBody && sections::item(p) {
        return;
    }
    top_level_item(p);
}

/// Whether `word` is the keyword of a top-level command, such as
/// `SECTIONS`, `ENTRY` or `INCLUDE`.
pub(crate) fn is_top_level_keyword(word: &str) -> bool {
    TOP_LEVEL.iter().any(|&(kw, _)| kw == word)
}

fn top_level_cmd(p: &Parser) -> Option<Cmd> {
    if !p.at(IDENT) {
        return None;
    }
    top_level_cmd_named(p.current_text())
}

/// The top-level command of the keyword `word`, if it is one.
fn top_level_cmd_named(word: &str) -> Option<Cmd> {
    TOP_LEVEL
        .iter()
        .find(|&&(kw, _)| kw == word)
        .map(|&(_, cmd)| cmd)
}

/// Whether a top-level command starts here: its keyword, followed by `{` or
/// `(` if it takes one. Requiring the opener keeps names such as
/// `INPUT(TARGET)` from being mistaken for commands during recovery.
pub(crate) fn at_command_start(p: &Parser) -> bool {
    // `HIDDEN = 5;` is an assignment to a symbol that happens to be named
    // like a keyword.
    if ASSIGN_OPS.contains(&p.nth(1)) {
        return false;
    }
    match top_level_cmd(p) {
        None => false,
        Some(Cmd::Block(_)) => opener_follows(p, L_CURLY),
        // In a section body, GNU ld's WILD state reads `PROVIDE`,
        // `PROVIDE_HIDDEN` and `HIDDEN` as keywords wherever its name ends
        // with them, also with no `(` after them (a syntax error); the
        // names of other commands are names of files there.
        Some(Cmd::Provide) if p.in_section_body() => {
            wild_name_len(p.nth_rest(0)) == p.current_text().len()
        }
        Some(Cmd::Paren | Cmd::RegionAlias | Cmd::Provide) => opener_follows(p, L_PAREN),
        // ld reads the `(` of `ASSERT` in its EXPRESSION state.
        Some(Cmd::Assert) => p.nth(1) == L_PAREN,
        // Without an opener, a keyword in an argument list such as
        // `EXTERN(INCLUDE)` is only a name; it starts a command unless
        // the list ends or goes on right after it.
        Some(Cmd::Bare | Cmd::Include | Cmd::Insert) => !matches!(p.nth(1), R_PAREN | COMMA),
    }
}

/// Whether `opener` follows the keyword that is the current token, or
/// follows characters after it that GNU ld skips where it reads the
/// keyword. Where ld reads commands, in its SCRIPT state, those are the
/// characters of [`skip_what_script_skips`], as in `SECTIONS | {`. In a
/// section body, in its WILD state, they are `|`, `%`, `<` and `>`, as in
/// `KEEP|(`, and the keyword must end the name there: a name goes on
/// through `*`, `?`, `[` and a comment, so that `ENTRY*(.text)` is a file
/// pattern and `KEEP/**/(` no keyword.
pub(crate) fn opener_follows(p: &Parser, opener: SyntaxKind) -> bool {
    if p.in_section_body() {
        return wild_name_len(p.nth_rest(0)) == p.current_text().len()
            && (p.nth(1) == opener
                || matches!(token_after_wild_skipped(p.nth_rest(1)),
                    Some((kind, _)) if kind == opener));
    }
    p.nth(1) == opener
        || (p.lex_mode() == LexMode::Script
            && matches!(token_after_script_skipped(p.nth_rest(1)),
                Some((kind, _)) if kind == opener))
}

/// Like [`token_after_script_skipped`], for GNU ld's WILD state, which
/// skips what starts no token of [`LexMode::Wild`], such as `|`, `%`, `<`
/// and `>`: the token after them, lexed in that mode, with its text.
fn token_after_wild_skipped(mut rest: &str) -> Option<(SyntaxKind, &str)> {
    let mut skipped = false;
    loop {
        if starts_no_wild_token(rest) {
            skipped = true;
            let c = rest.chars().next().expect("a character starts no token");
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if !skipped || rest.is_empty() {
            return None;
        }
        let (kind, len) = next_token(rest, &mut Before::default(), LexMode::Wild);
        if !kind.is_trivia() {
            return Some((kind, &rest[..len]));
        }
        rest = &rest[len..];
    }
}

/// Skips what GNU ld skips in its state `state` before the next token:
/// what [`skip_what_script_skips`] skips in its SCRIPT state, and `|`, `%`,
/// `<` and `>` in its WILD state, where it reads section bodies. Returns
/// whether there was anything to skip.
pub(crate) fn skip_what_state_skips(p: &mut Parser, state: LexMode) -> bool {
    match state {
        LexMode::Script => skip_what_script_skips(p),
        LexMode::Wild => sections::skip_what_wild_skips(p),
        _ => false,
    }
}

/// An assignment that starts here, as GNU ld reads names in commands; see
/// [`assignment_at`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Assignment {
    /// Its target, of this many tokens, and the operator: a quoted string
    /// or a name of ld's SCRIPT state such as `a-b` or `x:y` (see
    /// [`LD_SCRIPT_NAME_TOKENS`]).
    Read(usize),
    /// Written with its operator right after its target, as in `x=1` or
    /// `x+= 1`, which ld reads as one name (and then stops with a syntax
    /// error): the number of tokens of the target, before the first
    /// operator in the name ld reads, and of that name.
    Glued { target: usize, name: usize },
}

/// The assignment that starts here, if any, as GNU ld reads it in
/// commands.
pub(crate) fn assignment_at(p: &Parser) -> Option<Assignment> {
    let name = match p.current() {
        STRING => 1,
        IDENT => ld_script_name_len(p, 0),
        _ => return None,
    };
    if ASSIGN_OPS.contains(&p.nth(name)) {
        return Some(Assignment::Read(name));
    }
    let target = (1..name).find(|&n| GLUED_ASSIGN_OPS.contains(&p.nth(n)))?;
    Some(Assignment::Glued { target, name })
}

/// Like [`assignment_at`], where GNU ld reads commands, in its SCRIPT
/// state: there it skips characters such as `|` and `<` between the target
/// and the operator (see [`skip_what_script_skips`]), so that `x | = 1;` and
/// `x <= 1;` assign 1 to `x`.
pub(crate) fn script_assignment_at(p: &Parser) -> Option<Assignment> {
    assignment_at(p).or_else(|| {
        let name = match p.current() {
            STRING => 1,
            IDENT => ld_script_name_len(p, 0),
            _ => return None,
        };
        token_after_script_skipped(p.nth_rest(name))
            .filter(|(kind, _)| ASSIGN_OPS.contains(kind))
            .map(|_| Assignment::Read(name))
    })
}

/// Like [`at_command_start`], in an expression, where GNU ld reads the
/// keywords of commands without arguments and `INSERT` as symbol names.
pub(crate) fn at_command_start_in_expression(p: &Parser) -> bool {
    at_command_start(p) && !matches!(top_level_cmd(p), Some(Cmd::Bare | Cmd::Insert))
}

fn top_level_item(p: &mut Parser) {
    if skip_what_script_skips(p) {
        return;
    }
    match p.current() {
        SEMICOLON => p.bump(SEMICOLON),
        R_CURLY => p.err_and_bump("unmatched `}`"),
        _ if script_assignment_at(p).is_some() => assignment_stmt(p, LexMode::Script),
        _ => match top_level_cmd(p) {
            Some(Cmd::Block(kind)) => block_command(p, kind),
            Some(Cmd::Paren) => paren_command(p, COMMAND),
            Some(Cmd::Bare) => bare_command(p),
            Some(Cmd::Include) => include_cmd(p, LexMode::Script),
            Some(Cmd::Insert) => insert_cmd(p),
            Some(Cmd::RegionAlias) => paren_command(p, REGION_ALIAS_CMD),
            Some(Cmd::Assert) => assert_cmd(p),
            Some(Cmd::Provide) => assignment_stmt(p, LexMode::Script),
            None => p.err_recover("expected a command or assignment", &[]),
        },
    }
}

fn bare_command(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    m.complete(p, COMMAND);
}

/// `KEYWORD(args)` as a node of `kind`.
fn paren_command(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    let files = matches!(p.current_text(), "INPUT" | "GROUP");
    // GNU ld reads the arguments of `EXTERN` in its EXPRESSION state, and
    // those of other commands in its SCRIPT state; it reads the `(` in its
    // SCRIPT state.
    let commands = p.current_text() != "EXTERN";
    p.bump(IDENT);
    skip_what_script_skips(p);
    if !p.at(L_PAREN) {
        p.error("expected `(`");
    } else if files {
        file_list(p);
    } else {
        arg_list(p, NAME_TOKENS, commands);
    }
    m.complete(p, kind);
}

/// The `( files )` of `INPUT` and `GROUP`, which GNU ld lexes in its
/// INPUTLIST state ([`LexMode::FileList`]) up to the `)` that closes it.
fn file_list(p: &mut Parser) {
    let m = p.start();
    p.bump(L_PAREN);
    let list = p.relex_until_close(LexMode::FileList);
    args(p, FILE_NAME_TOKENS, false);
    p.expect(R_PAREN);
    list.end(p);
    m.complete(p, ARG_LIST);
}

/// `( names )` as an `ARG_LIST`, where a name is made of the tokens of
/// `names` written without spaces between them; see [`args`] for
/// `commands`.
fn arg_list(p: &mut Parser, names: &[SyntaxKind], commands: bool) {
    let m = p.start();
    p.bump(L_PAREN);
    args(p, names, commands);
    p.expect(R_PAREN);
    m.complete(p, ARG_LIST);
}

/// The names in parentheses, up to `)`, where commas between them are
/// optional (as in `INPUT` and `GROUP`) and `AS_NEEDED(...)` nests as a
/// `COMMAND`. In a file list, `;`, `{` and `}` are taken in where a `)`
/// closes the list after them; see [`file_list_goes_on`]. Where GNU ld
/// reads the names in its SCRIPT state (`commands`), what it skips there
/// is skipped; see [`skip_what_script_skips`].
fn args(p: &mut Parser, names: &[SyntaxKind], commands: bool) {
    let files = p.lex_mode() == LexMode::FileList;
    loop {
        let before = p.progress();
        if commands && skip_what_script_skips(p) {
            p.ensure_progress(before);
            continue;
        }
        if p.at_kw("AS_NEEDED") && p.nth(1) == L_PAREN {
            if !p.enter() {
                expr::skip_too_deep(p);
                p.ensure_progress(before);
                continue;
            }
            let m = p.start();
            p.bump(IDENT);
            arg_list(p, names, commands);
            m.complete(p, COMMAND);
            p.leave();
        } else if at_name_start(p) {
            name(p, names);
        } else if p.at(COMMA) {
            p.bump(COMMA);
        } else if files && p.at_any(&[SEMICOLON, L_CURLY, R_CURLY]) && file_list_goes_on(p) {
            p.bump_any();
        } else if p.at_any(&[R_PAREN, EOF, SEMICOLON, L_CURLY, R_CURLY]) || at_command_start(p) {
            break;
        } else {
            p.err_and_bump("expected a name");
        }
        p.ensure_progress(before);
    }
}

/// How many tokens [`file_list_goes_on`] looks at.
const FILE_LIST_LOOKAHEAD: usize = 256;

/// Whether the file list goes on after the `;`, `{` or `}` here, which GNU
/// ld skips in its INPUTLIST state (printing it), as it skips `#`: whether
/// a `)` closes the list after it, before a `(` other than that of an
/// `AS_NEEDED`, a block command such as `SECTIONS {` or the end of the
/// input. Otherwise the list was left unclosed, and ends here, so that the
/// commands after it are parsed as such. Past [`FILE_LIST_LOOKAHEAD`]
/// tokens, the list is taken to go on, as it does for ld.
fn file_list_goes_on(p: &Parser) -> bool {
    let mut depth = 0u32;
    let mut n = 1;
    while n < FILE_LIST_LOOKAHEAD {
        match p.nth(n) {
            R_PAREN if depth == 0 => return true,
            R_PAREN => depth -= 1,
            IDENT if p.nth(n + 1) == L_PAREN && p.nth_text(n) == "AS_NEEDED" => {
                depth += 1;
                n += 1;
            }
            IDENT
                if p.nth(n + 1) == L_CURLY
                    && matches!(top_level_cmd_named(p.nth_text(n)), Some(Cmd::Block(_))) =>
            {
                return false
            }
            L_PAREN | EOF => return false,
            _ => {}
        }
        n += 1;
    }
    true
}

fn at_name_start(p: &Parser) -> bool {
    (p.at(STRING) || p.at_any(NAME_TOKENS)) && !at_command_start(p)
}

/// `NAME`: a quoted string, or tokens of `names` written without spaces
/// between them. Callers check [`at_name_start`] first.
fn name(p: &mut Parser, names: &[SyntaxKind]) {
    let m = p.start();
    if !p.eat(STRING) {
        p.bump_any();
        while p.at_any(names) && p.at_joined() {
            p.bump_any();
        }
    }
    m.complete(p, NAME);
}

/// `INCLUDE file`, where GNU ld reads `file` in `state` (see
/// [`skip_what_script_skips`]).
fn include_cmd(p: &mut Parser, state: LexMode) {
    let m = p.start();
    p.bump(IDENT);
    skip_what_state_skips(p, state);
    if at_name_start(p) {
        name(p, NAME_TOKENS);
    } else {
        p.error("expected a file name");
    }
    m.complete(p, INCLUDE_CMD);
}

/// `INSERT AFTER section` / `INSERT BEFORE section`.
fn insert_cmd(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    skip_what_script_skips(p);
    if p.at_kw("AFTER") || p.at_kw("BEFORE") {
        p.bump(IDENT);
        skip_what_script_skips(p);
        if at_name_start(p) {
            name(p, NAME_TOKENS);
        } else {
            p.error("expected an output section name");
        }
    } else {
        p.error("expected `AFTER` or `BEFORE`");
    }
    m.complete(p, INSERT_CMD);
}

/// `ASSERT(expr, message)`.
fn assert_cmd(p: &mut Parser) {
    let m = p.start();
    p.bump(IDENT);
    if p.at(L_PAREN) {
        let args = p.start();
        p.bump(L_PAREN);
        expr::expr(p);
        if p.expect(COMMA) {
            expr::assert_message(p);
        }
        p.expect(R_PAREN);
        args.complete(p, ARG_LIST);
    } else {
        p.error("expected `(`");
    }
    m.complete(p, ASSERT_CMD);
}

/// `sym op expr` as an `ASSIGNMENT`, or `PROVIDE(sym = expr)` (likewise
/// `PROVIDE_HIDDEN`, `HIDDEN`) as a `PROVIDE` around one; ended by `;` or `,`.
/// GNU ld reads the target in its state `target`: [`LexMode::Script`] in
/// commands and directly in `SECTIONS`, [`LexMode::Wild`] in section
/// bodies. The text is lexed in [`LexMode::Script`] before and after.
fn assignment_stmt(p: &mut Parser, target: LexMode) {
    let m = p.start();
    let kind = if matches!(top_level_cmd(p), Some(Cmd::Provide)) && !ASSIGN_OPS.contains(&p.nth(1))
    {
        p.bump(IDENT);
        skip_what_state_skips(p, target);
        if p.expect(L_PAREN) {
            if target == LexMode::Script {
                skip_what_script_skips(p);
            }
            let inner = p.start();
            assignment(p, true, target);
            inner.complete(p, ASSIGNMENT);
            p.expect(R_PAREN);
        }
        PROVIDE
    } else {
        assignment(p, false, target);
        ASSIGNMENT
    };
    if !p.eat(SEMICOLON) && !p.eat(COMMA) {
        p.error("expected `;`");
    }
    m.complete(p, kind);
}

/// `sym op expr`; with `only_eq` (inside `PROVIDE`), the operator must be
/// `=`. The target is read in GNU ld's state `target`; see
/// [`assignment_stmt`].
fn assignment(p: &mut Parser, only_eq: bool, target: LexMode) {
    // Most targets read the same in both states, and are read without
    // lexing the text again.
    let lexed = p.lex_mode();
    let wild =
        target == LexMode::Wild && (lexed == LexMode::Wild || !sections::reads_the_same_in_wild(p));
    let has_target = if wild {
        if lexed != LexMode::Wild {
            p.relex(LexMode::Wild);
        }
        sections::wild_target(p)
    } else {
        script_target(p)
    };
    // ld reads the operator in the state it reads the target in. In its
    // WILD state `<`, `>`, `|` and `%` are no tokens: it skips them with a
    // warning, so that `x >= 1` assigns 1 (where commands are lexed, `>=`
    // is one token). Where it reads no operator there, as after the name
    // `x` of `PROVIDE(x+=1)`, the operator is looked for as in commands.
    let op_in_wild = wild && p.at_any(ASSIGN_OPS);
    if wild && !op_in_wild {
        p.relex(LexMode::Script);
    }
    if target == LexMode::Script {
        skip_what_script_skips(p);
    }
    if !p.at_any(ASSIGN_OPS) {
        p.error(if has_target {
            "expected `=`"
        } else {
            "expected a symbol name"
        });
        return;
    }
    if !has_target {
        p.error("expected a symbol name");
    }
    if only_eq && !p.at(EQ) {
        p.err_and_bump("only `=` is allowed here");
    } else {
        p.bump_any();
    }
    if op_in_wild {
        p.relex(LexMode::Script);
    }
    expr::expr(p);
}

/// The target of an assignment as GNU ld reads it in commands, if one is
/// here: a quoted name, or a name of its SCRIPT state (see
/// [`LD_SCRIPT_NAME_TOKENS`]). Where that name takes in the operator, as in
/// `x=1`, ld stops with a syntax error; that is reported, and the target
/// is what comes before the operator.
fn script_target(p: &mut Parser) -> bool {
    match assignment_at(p) {
        Some(Assignment::Read(len)) => expr::target(p, len),
        Some(Assignment::Glued { target, name: len }) => {
            let name = p.next_text(len);
            let op = p.nth_text(target);
            p.error_at_next(
                len,
                &format!(
                    "ld reads `{name}` as one name, not as an assignment, and stops with a \
                     syntax error; write spaces around `{op}`"
                ),
            );
            expr::target(p, target);
        }
        None if p.at_any(&[IDENT, STRING]) => {
            let len = if p.at(STRING) {
                1
            } else {
                ld_script_name_len(p, 0)
            };
            expr::target(p, len);
        }
        None => return false,
    }
    true
}

/// `MEMORY`, `SECTIONS`, `PHDRS` or `VERSION` and its block.
fn block_command(p: &mut Parser, kind: SyntaxKind) {
    let m = p.start();
    p.bump(IDENT);
    skip_what_script_skips(p);
    if p.at(L_CURLY) {
        match kind {
            MEMORY_CMD => memory::block(p),
            PHDRS_CMD => phdrs::block(p),
            VERSION_CMD => version::block(p),
            _ => sections::block(p),
        }
    } else {
        p.error("expected `{`");
    }
    m.complete(p, kind);
}
