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

/// The words that GNU ld 2.42's lexer returns as keywords in its SCRIPT
/// state, where it reads commands and the names in them, so that none of
/// them is a name there: `AT = 1;`, `l = 0x100;` and `ENTRY(NEXT)` are
/// syntax errors for ld. (Each was probed as `WORD = 1;`.)
/// Sorted, for [`keyword_as_name`].
pub(crate) const SCRIPT_KEYWORDS: &[&str] = &[
    "ABSOLUTE",
    "ADDR",
    "AFTER",
    "ALIGN",
    "ALIGNOF",
    "ALIGN_WITH_INPUT",
    "ASSERT",
    "AT",
    "BEFORE",
    "BIND",
    "BLOCK",
    "CONSTANT",
    "DATA_SEGMENT_ALIGN",
    "DATA_SEGMENT_END",
    "DATA_SEGMENT_RELRO_END",
    "DEFINED",
    "ENTRY",
    "EXTERN",
    "FLOAT",
    "FORCE_COMMON_ALLOCATION",
    "FORCE_GROUP_ALLOCATION",
    "GROUP",
    "HIDDEN",
    "HLL",
    "INCLUDE",
    "INHIBIT_COMMON_ALLOCATION",
    "INPUT",
    "INSERT",
    "LD_FEATURE",
    "LENGTH",
    "LOADADDR",
    "LOG2CEIL",
    "MAP",
    "MAX",
    "MEMORY",
    "MIN",
    "NEXT",
    "NOCROSSREFS",
    "NOCROSSREFS_TO",
    "NOFLOAT",
    "ONLY_IF_RO",
    "ONLY_IF_RW",
    "ORIGIN",
    "OUTPUT",
    "OUTPUT_ARCH",
    "OUTPUT_FORMAT",
    "OVERLAY",
    "PHDRS",
    "PROVIDE",
    "PROVIDE_HIDDEN",
    "REGION_ALIAS",
    "SEARCH_DIR",
    "SECTIONS",
    "SEGMENT_START",
    "SIZEOF",
    "SIZEOF_HEADERS",
    "SPECIAL",
    "STARTUP",
    "SUBALIGN",
    "SYSLIB",
    "TARGET",
    "VERSION",
    "l",
    "len",
    "o",
    "org",
];

/// The words that ld's lexer returns as keywords in its EXPRESSION state,
/// so that none of them is a symbol there: `x = AT;` and `x = NOLOAD;` are
/// syntax errors for ld. (Each was probed as `x = WORD;`.) Where ld wants
/// a name there, as the message of `ASSERT` and the names of `EXTERN`,
/// `SIZEOF_HEADERS` is none either.
/// Sorted, for [`keyword_as_name`].
pub(crate) const EXPRESSION_KEYWORDS: &[&str] = &[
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
    "COPY",
    "DATA_SEGMENT_ALIGN",
    "DATA_SEGMENT_END",
    "DATA_SEGMENT_RELRO_END",
    "DEFINED",
    "DSECT",
    "HIDDEN",
    "INCLUDE",
    "INFO",
    "LENGTH",
    "LOADADDR",
    "LOG2CEIL",
    "MAX",
    "MIN",
    "NEXT",
    "NOCROSSREFS",
    "NOCROSSREFS_TO",
    "NOLOAD",
    "ONLY_IF_RO",
    "ONLY_IF_RW",
    "ORIGIN",
    "OVERLAY",
    "PROVIDE",
    "PROVIDE_HIDDEN",
    "READONLY",
    "SEGMENT_START",
    "SIZEOF",
    "SPECIAL",
    "SUBALIGN",
    "TYPE",
];

/// The functions of GNU ld's expressions, keywords of its lexer that a `(`
/// follows in its grammar, which starts their arguments. Sorted, for
/// [`is_function_keyword`].
const FUNCTION_KEYWORDS: &[&str] = &[
    "ABSOLUTE",
    "ADDR",
    "ALIGN",
    "ALIGNOF",
    "ASSERT",
    "BLOCK",
    "CONSTANT",
    "DATA_SEGMENT_ALIGN",
    "DATA_SEGMENT_END",
    "DATA_SEGMENT_RELRO_END",
    "DEFINED",
    "LENGTH",
    "LOADADDR",
    "LOG2CEIL",
    "MAX",
    "MIN",
    "NEXT",
    "ORIGIN",
    "SEGMENT_START",
    "SIZEOF",
];

/// Whether `word` is one of GNU ld's functions (see [`FUNCTION_KEYWORDS`]).
pub(crate) fn is_function_keyword(word: &str) -> bool {
    FUNCTION_KEYWORDS.binary_search(&word).is_ok()
}

/// Whether `word` is one of the words that GNU ld's lexer reads as
/// `ORIGIN` (`o` and `org`) or `LENGTH` (`l` and `len`) in its SCRIPT
/// state, where they are no names; see [`crate::ast::CallExpr::func_name`].
pub(crate) fn is_script_function_alias(word: &str) -> bool {
    matches!(word, "o" | "org" | "l" | "len")
}

/// The words that ld's lexer returns as keywords in its WILD state, where
/// it reads section bodies: `KEEP = 1;` there is a syntax error for ld.
/// (Each was probed as `WORD = 1;` in a body.)
/// Sorted, for [`keyword_as_name`].
pub(crate) const WILD_KEYWORDS: &[&str] = &[
    "ASCIZ",
    "ASSERT",
    "AT",
    "BYTE",
    "CONSTRUCTORS",
    "CREATE_OBJECT_SYMBOLS",
    "EXCLUDE_FILE",
    "FILL",
    "HIDDEN",
    "INCLUDE",
    "INPUT_SECTION_FLAGS",
    "KEEP",
    "LINKER_VERSION",
    "LONG",
    "PROVIDE",
    "PROVIDE_HIDDEN",
    "QUAD",
    "REVERSE",
    "SHORT",
    "SORT",
    "SORT_BY_ALIGNMENT",
    "SORT_BY_INIT_PRIORITY",
    "SORT_BY_NAME",
    "SORT_NONE",
    "SQUAD",
];

/// Reports a name of the next `len(p)` tokens that is a word of `keywords`
/// alone, which GNU ld reads as that keyword, where it wants a name. The
/// length is worked out only for a keyword. `keywords` is sorted, as the
/// lists of keywords here are (see the test `keyword_lists_are_sorted`).
pub(crate) fn keyword_as_name(
    p: &mut Parser,
    len: impl FnOnce(&Parser) -> usize,
    keywords: &[&str],
) {
    // Every keyword starts with a letter; most names, such as `_end` or
    // `.text`, do not, and need no search of the list.
    let keyword = p.at(IDENT) && {
        let text = p.current_text();
        text.starts_with(|c: char| c.is_ascii_alphabetic()) && keywords.binary_search(&text).is_ok()
    };
    if keyword && len(p) == 1 {
        let word = p.current_text();
        p.error_at_current(&format!(
            "`{word}` is a keyword for GNU ld here, not a name; quote it to use it as a name"
        ));
    }
}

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

/// Whether `word` is a keyword in GNU ld's `SCRIPT` lexer state.
pub(crate) fn is_script_keyword(word: &str) -> bool {
    SCRIPT_KEYWORDS.binary_search(&word).is_ok()
}

/// Whether `word` is a keyword in GNU ld's `EXPRESSION` lexer state.
pub(crate) fn is_expression_keyword(word: &str) -> bool {
    EXPRESSION_KEYWORDS.binary_search(&word).is_ok()
}

/// Whether `word` is a keyword in GNU ld's `WILD` lexer state.
pub(crate) fn is_wild_keyword(word: &str) -> bool {
    WILD_KEYWORDS.binary_search(&word).is_ok()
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
    // Most words are no keyword, and need no look at the next token.
    let Some(cmd) = top_level_cmd(p) else {
        return false;
    };
    // `HIDDEN = 5;` is an assignment to a symbol that happens to be named
    // like a keyword.
    if ASSIGN_OPS.contains(&p.nth(1)) {
        return false;
    }
    // GNU ld's WILD state, in which it reads section bodies, has no other
    // commands than `ASSERT`, `INCLUDE` and the `PROVIDE`s: the names of
    // the others are names of files there, as in `ENTRY(.text)`. A block
    // command with its `{` is a syntax error there, which ends the body.
    if p.in_section_body()
        && !matches!(
            cmd,
            Cmd::Block(_) | Cmd::Provide | Cmd::Assert | Cmd::Include
        )
    {
        return false;
    }
    match cmd {
        Cmd::Block(_) => opener_follows(p, L_CURLY),
        // In a section body, GNU ld's WILD state reads `PROVIDE`,
        // `PROVIDE_HIDDEN` and `HIDDEN` as keywords wherever its name ends
        // with them, also with no `(` after them (a syntax error); the
        // names of other commands are names of files there.
        Cmd::Provide if p.in_section_body() => {
            wild_name_len(p.nth_rest(0)) == p.current_text().len()
        }
        Cmd::Paren | Cmd::RegionAlias | Cmd::Provide => opener_follows(p, L_PAREN),
        // ld reads the `(` of `ASSERT` in its EXPRESSION state.
        Cmd::Assert => p.nth(1) == L_PAREN,
        // Without an opener, a keyword in an argument list such as
        // `EXTERN(INCLUDE)` is only a name; it starts a command unless
        // the list ends or goes on right after it.
        Cmd::Bare | Cmd::Include | Cmd::Insert => !matches!(p.nth(1), R_PAREN | COMMA),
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

/// The tokens of the name of GNU ld's SCRIPT state that starts here, if
/// one does: a quoted name, or a name that starts with a letter, `_`, `.`,
/// `$` or `\` (an identifier), with `/` (alone too), or with `~` with more
/// of the name after it (`~` alone is an operator there). So `/ = 1;` and
/// `~x = 1;` are assignments for ld.
pub(crate) fn script_name_start(p: &Parser) -> Option<usize> {
    match p.current() {
        STRING => Some(1),
        IDENT | SLASH => Some(ld_script_name_len(p, 0)),
        TILDE => Some(ld_script_name_len(p, 0)).filter(|&len| len > 1),
        _ => None,
    }
}

/// The assignment that starts here, if any, as GNU ld reads it in
/// commands.
pub(crate) fn assignment_at(p: &Parser) -> Option<Assignment> {
    let name = script_name_start(p)?;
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
        let name = script_name_start(p)?;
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
    let keyword = p.current_text();
    // GNU ld reads the arguments of `EXTERN` in its EXPRESSION state, and
    // those of other commands in its SCRIPT state (`INPUT` and `GROUP` in
    // its INPUTLIST state); it reads the `(` in its SCRIPT state.
    let state = match keyword {
        "INPUT" | "GROUP" => LexMode::FileList,
        "EXTERN" => LexMode::Expression,
        _ => LexMode::Script,
    };
    p.bump(IDENT);
    skip_what_script_skips(p);
    if !p.at(L_PAREN) {
        p.error("expected `(`");
    } else if state == LexMode::FileList {
        file_list(p, keyword);
    } else {
        arg_list(p, keyword, state);
    }
    m.complete(p, kind);
}

/// What GNU ld's grammar takes in the parentheses of a command: how many
/// names, and where a comma may stand between them. (A comma written
/// right after a name that ld reads in its SCRIPT or INPUTLIST state, as
/// in `x,`, is part of the name.)
#[derive(Clone, Copy, PartialEq)]
enum ArgGrammar {
    /// One name, as in `ENTRY(_start)`.
    One,
    /// One name, or three with a comma between each, as in `OUTPUT_FORMAT`.
    Format,
    /// Two names with a comma between them, as in `REGION_ALIAS`.
    Pair,
    /// Names, each followed by a comma or not, as in `NOCROSSREFS`.
    CommaAfter,
    /// Names, each after a comma or not, as in `SYSLIB`.
    CommaBefore,
    /// Names with a comma between two or not, as in `HLL`; at least one
    /// unless `empty`, as in `EXTERN`, `INPUT` and `AS_NEEDED`.
    CommaBetween { empty: bool },
}

impl ArgGrammar {
    fn of(keyword: &str) -> ArgGrammar {
        match keyword {
            "OUTPUT_FORMAT" => ArgGrammar::Format,
            "REGION_ALIAS" => ArgGrammar::Pair,
            "NOCROSSREFS" | "NOCROSSREFS_TO" => ArgGrammar::CommaAfter,
            "SYSLIB" => ArgGrammar::CommaBefore,
            "HLL" => ArgGrammar::CommaBetween { empty: true },
            "EXTERN" | "INPUT" | "GROUP" | "AS_NEEDED" => ArgGrammar::CommaBetween { empty: false },
            _ => ArgGrammar::One,
        }
    }
}

/// What came last in an argument list, for [`ArgCheck`].
#[derive(Clone, Copy, PartialEq)]
enum ArgLast {
    Open,
    Name,
    Comma,
}

/// The names and commas of the argument list of `keyword` read so far,
/// checked against its [`ArgGrammar`]. The first error is reported, as ld
/// stops with a syntax error there.
struct ArgCheck<'k> {
    keyword: &'k str,
    grammar: ArgGrammar,
    names: usize,
    last: ArgLast,
    failed: bool,
}

impl<'k> ArgCheck<'k> {
    fn new(keyword: &'k str) -> ArgCheck<'k> {
        ArgCheck {
            keyword,
            grammar: ArgGrammar::of(keyword),
            names: 0,
            last: ArgLast::Open,
            failed: false,
        }
    }

    /// Before a name, the current token.
    fn name(&mut self, p: &mut Parser) {
        let fits = match self.grammar {
            ArgGrammar::One => self.names == 0,
            ArgGrammar::Format => {
                self.names == 0 || (self.names < 3 && self.last == ArgLast::Comma)
            }
            ArgGrammar::Pair => self.names == 0 || (self.names == 1 && self.last == ArgLast::Comma),
            _ => true,
        };
        if !fits {
            let message = self.takes();
            self.fail(p, &message);
        }
        self.names += 1;
        self.last = ArgLast::Name;
    }

    /// Before a comma, the current token.
    fn comma(&mut self, p: &mut Parser) {
        let fits = match self.grammar {
            ArgGrammar::One => false,
            ArgGrammar::Format => self.last == ArgLast::Name && self.names < 3,
            ArgGrammar::Pair => self.last == ArgLast::Name && self.names == 1,
            ArgGrammar::CommaAfter | ArgGrammar::CommaBetween { .. } => self.last == ArgLast::Name,
            ArgGrammar::CommaBefore => self.last != ArgLast::Comma,
        };
        if !fits {
            self.fail(p, "unexpected `,`");
        }
        self.last = ArgLast::Comma;
    }

    /// At the end of the list, the current token. A list left unclosed at
    /// the end of the file misses its `)` first.
    fn end(&mut self, p: &mut Parser) {
        if p.at(EOF) {
            return;
        }
        let fits = match self.grammar {
            ArgGrammar::One => self.names == 1,
            ArgGrammar::Format => matches!(self.names, 1 | 3) && self.last == ArgLast::Name,
            ArgGrammar::Pair => self.names == 2 && self.last == ArgLast::Name,
            ArgGrammar::CommaAfter => true,
            ArgGrammar::CommaBefore => self.last != ArgLast::Comma,
            ArgGrammar::CommaBetween { empty } => {
                self.last == ArgLast::Name || (empty && self.last == ArgLast::Open)
            }
        };
        if !fits {
            let message = if self.last == ArgLast::Comma {
                "expected a name after `,`".to_string()
            } else {
                self.takes()
            };
            self.fail(p, &message);
        }
    }

    /// Reports `message` at the current token, unless an error came first.
    fn fail(&mut self, p: &mut Parser, message: &str) {
        if !self.failed {
            self.failed = true;
            p.error_at_current(message);
        }
    }

    fn takes(&self) -> String {
        let keyword = self.keyword;
        match self.grammar {
            ArgGrammar::One => format!("`{keyword}` takes one name"),
            ArgGrammar::Format => {
                format!("`{keyword}` takes one name, or three with commas between them")
            }
            ArgGrammar::Pair => format!("`{keyword}` takes two names with a comma between them"),
            _ => format!("`{keyword}` takes at least one name"),
        }
    }
}

/// The tokens of a name of GNU ld's EXPRESSION state, as in `EXTERN`:
/// those of a name in an expression. (ld skips `[` and `]` there with a
/// warning, and a name ends before them.)
const EXTERN_NAME_TOKENS: &[SyntaxKind] = &[IDENT, NUMBER, SLASH, TILDE];

/// Whether a name of the argument list of a command starts here, as GNU
/// ld reads names in `state`: a quoted string, or a word whose first
/// character is one that starts a name there (`FILENAMECHAR1` in its
/// `ldlex.l` in the SCRIPT state, where a `~` alone is the complement
/// operator; a letter, `_`, `.`, `$` or `\` in the EXPRESSION state).
pub(crate) fn at_state_name_start(p: &Parser, state: LexMode) -> bool {
    if at_command_start(p) {
        return false;
    }
    if p.at(STRING) {
        return true;
    }
    let first = p.current_text().chars().next().unwrap_or(' ');
    let letter = first.is_ascii_alphabetic() || matches!(first, '_' | '.' | '$' | '\\');
    match state {
        LexMode::Expression => p.at(IDENT) && letter,
        _ => {
            (p.at(IDENT) && letter)
                || p.at(SLASH)
                || (p.at(TILDE) && p.nth_joined(1) && LD_SCRIPT_NAME_TOKENS.contains(&p.nth(1)))
        }
    }
}

/// The `( files )` of `INPUT` and `GROUP`, which GNU ld lexes in its
/// INPUTLIST state ([`LexMode::FileList`]) up to the `)` that closes it.
fn file_list(p: &mut Parser, keyword: &str) {
    let m = p.start();
    p.bump(L_PAREN);
    let list = p.relex_until_close(LexMode::FileList);
    files(p, keyword);
    p.expect(R_PAREN);
    list.end(p);
    m.complete(p, ARG_LIST);
}

/// `( names )` of `keyword` as an `ARG_LIST`, where GNU ld reads the names
/// in `state` and takes what its [`ArgGrammar`] says. In the SCRIPT state,
/// what ld skips is skipped; see [`skip_what_script_skips`].
fn arg_list(p: &mut Parser, keyword: &str, state: LexMode) {
    let m = p.start();
    p.bump(L_PAREN);
    let mut check = ArgCheck::new(keyword);
    let tokens = if state == LexMode::Expression {
        EXTERN_NAME_TOKENS
    } else {
        LD_SCRIPT_NAME_TOKENS
    };
    loop {
        let before = p.progress();
        if state == LexMode::Script && skip_what_script_skips(p) {
            p.ensure_progress(before);
            continue;
        }
        if state == LexMode::Expression && p.at_any(&[L_BRACK, R_BRACK]) {
            // ld skips them with a warning, as in expressions.
            p.skip_as_invalid(1);
            continue;
        }
        if p.at(COMMA) {
            check.comma(p);
            p.bump(COMMA);
        } else if p.at_any(&[R_PAREN, EOF, SEMICOLON, L_CURLY, R_CURLY]) || at_command_start(p) {
            break;
        } else if state == LexMode::Expression
            && p.at(IDENT)
            && crate::lexer::is_expression_number(p.nth_rest(0))
        {
            // As `ABh` or `$1f`, which ld reads as numbers there.
            check.failed = true;
            let message = format!(
                "GNU ld reads `{}` as a number here, not a name; quote it to use it as a name",
                p.current_text()
            );
            p.err_and_bump(&message);
        } else if number_as_name(p) {
            check.failed = true;
            p.bump(NUMBER);
        } else if state == LexMode::Expression && expr::at_discard_token(p) {
            check.name(p);
            let name_m = p.start();
            for _ in 0..3 {
                p.bump_any();
            }
            name_m.complete(p, NAME);
        } else if at_state_name_start(p, state) {
            check.name(p);
            if state == LexMode::Expression {
                expr::expression_keyword_as_name(p);
            } else {
                keyword_as_name(p, |p| ld_script_name_len(p, 0), SCRIPT_KEYWORDS);
            }
            let (string, rest, start) = (p.at(STRING), p.nth_rest(0), p.position());
            let len = name(p, tokens);
            // ld reads the `/` of a comment written right after a name as
            // part of the name, and then what is in the comment: `x/` and
            // `/` in `x/**/`; in its EXPRESSION state it stops at the `*`.
            let cut = !string && rest.get(len..).is_some_and(|r| r.starts_with("/*"));
            let more = state == LexMode::Expression
                || matches!(check.grammar, ArgGrammar::One | ArgGrammar::Format);
            if cut && more && !check.failed {
                check.failed = true;
                if let Some(range) = p.range_since(start) {
                    p.error_at_range(
                        "ld reads the `/` of a comment written right after a name as part of \
                         the name, and the rest of the comment as more of the list; write a \
                         space before `/*`",
                        range,
                    );
                }
            }
        } else {
            check.failed = true;
            p.err_and_bump("expected a name");
        }
        p.ensure_progress(before);
    }
    check.end(p);
    p.expect(R_PAREN);
    m.complete(p, ARG_LIST);
}

/// The files of `keyword`, `INPUT`, `GROUP` or `AS_NEEDED`, up to `)`,
/// with a comma between two or not, where `AS_NEEDED(...)` nests as a
/// `COMMAND`. `;`, `{` and `}` are taken in where a `)` closes the list
/// after them; see [`file_list_goes_on`].
fn files(p: &mut Parser, keyword: &str) {
    let mut check = ArgCheck::new(keyword);
    loop {
        let before = p.progress();
        if p.at_kw("AS_NEEDED") && p.nth(1) == L_PAREN {
            check.name(p);
            if !p.enter() {
                expr::skip_too_deep(p);
                p.ensure_progress(before);
                continue;
            }
            let m = p.start();
            p.bump(IDENT);
            let args = p.start();
            p.bump(L_PAREN);
            files(p, "AS_NEEDED");
            p.expect(R_PAREN);
            args.complete(p, ARG_LIST);
            m.complete(p, COMMAND);
            p.leave();
        } else if at_name_start(p) {
            check.name(p);
            // ld reads `AS_NEEDED` alone as its keyword, which wants `(`.
            keyword_as_name(p, |p| 1 + p.joined_run(1, FILE_NAME_TOKENS), &["AS_NEEDED"]);
            name(p, FILE_NAME_TOKENS);
        } else if p.at(COMMA) {
            check.comma(p);
            p.bump(COMMA);
        } else if p.at_any(&[SEMICOLON, L_CURLY, R_CURLY]) && file_list_goes_on(p) {
            p.bump_any();
        } else if p.at_any(&[R_PAREN, EOF, SEMICOLON, L_CURLY, R_CURLY]) || at_command_start(p) {
            break;
        } else {
            check.failed = true;
            p.err_and_bump("expected a name");
        }
        p.ensure_progress(before);
    }
    check.end(p);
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

/// Reports a number of GNU ld's SCRIPT state where its grammar wants a
/// name, as `$AB` (see the lexer's `number_word`), and returns whether
/// there was one. The caller reads it as the name meant.
pub(crate) fn number_as_name(p: &mut Parser) -> bool {
    if !(p.at(NUMBER) && p.current_text().starts_with('$')) {
        return false;
    }
    let message = format!(
        "GNU ld reads `{}` as a number here, not a name; quote it to use it as a name",
        p.current_text()
    );
    p.error_at_next(1, &message);
    true
}

fn at_name_start(p: &Parser) -> bool {
    (p.at(STRING) || p.at_any(NAME_TOKENS)) && !at_command_start(p)
}

/// `NAME`: a quoted string, or tokens of `names` written without spaces
/// between them. Callers check [`at_name_start`] first.
/// Returns the length of its text.
fn name(p: &mut Parser, names: &[SyntaxKind]) -> usize {
    let m = p.start();
    let mut len = p.current_text().len();
    if !p.eat(STRING) {
        p.bump_any();
        while p.at_any(names) && p.at_joined() {
            len += p.current_text().len();
            p.bump_any();
        }
    }
    m.complete(p, NAME);
    len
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
            number_as_name(p);
            keyword_as_name(p, |p| ld_script_name_len(p, 0), SCRIPT_KEYWORDS);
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
/// `PROVIDE_HIDDEN`, `HIDDEN`) as a `PROVIDE` around one; ended by `;` or `,`
/// (except `PROVIDE`/`PROVIDE_HIDDEN`/`HIDDEN` inside section bodies, where
/// GNU ld requires `;`).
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
    let comma_allowed = !(kind == PROVIDE && target == LexMode::Wild);
    if !p.eat(SEMICOLON) && !(comma_allowed && p.eat(COMMA)) {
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
        None => match script_name_start(p) {
            Some(len) => expr::target(p, len),
            None => return false,
        },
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

#[cfg(test)]
mod tests {
    #[test]
    fn keyword_lists_are_sorted() {
        // `keyword_as_name` and `is_function_keyword` look words up in them
        // with a binary search.
        for list in [
            super::SCRIPT_KEYWORDS,
            super::EXPRESSION_KEYWORDS,
            super::WILD_KEYWORDS,
            super::FUNCTION_KEYWORDS,
        ] {
            assert!(list.windows(2).all(|w| w[0] < w[1]), "{list:?}");
        }
    }
}
