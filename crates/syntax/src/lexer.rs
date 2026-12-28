//! Fine-grained lexer. Every input byte belongs to a token.
//!
//! GNU ld reads names differently depending on where they are: its lexer
//! has states (SCRIPT, EXPRESSION, WILD for the patterns of input section
//! descriptions, INPUTLIST for the files of `INPUT` and `GROUP`) that its
//! parser switches. The parser here does the same with [`LexMode`]. In
//! every mode, a name is made of the same small tokens (words, numbers and
//! punctuation), which the parser joins into one name when they are written
//! without spaces between them; the mode decides where a name ends, what
//! opens a comment and which characters are invalid.
//!
//! As in GNU ld, `#` starts a comment that runs to the end of the line
//! (except in [`LexMode::FileList`]), and characters that start no token
//! (such as `@` or a byte order mark) are skipped like whitespace: they
//! form `ERROR` tokens, which are trivia.

use crate::SyntaxKind::{self, *};
use rowan::TextSize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: TextSize,
}

/// The state of GNU ld's lexer that applies to some text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LexMode {
    /// Commands and the names in their arguments (ld's SCRIPT state).
    Script,
    /// Expressions (ld's EXPRESSION state), where a name goes on through
    /// `/` and `~`: `y/2` and `a~b` are symbols.
    Expression,
    /// The file and section name patterns of input section descriptions,
    /// in output section bodies and `KEEP(...)` (ld's WILD state).
    Wild,
    /// The files of `INPUT(...)` and `GROUP(...)`, and of `AS_NEEDED(...)`
    /// in them (ld's INPUTLIST state).
    FileList,
    /// The inside of `VERSION { ... }` (ld's VERS_SCRIPT and VERS_NODE
    /// states), where no name goes on through `/`.
    Version,
}

/// The byte order mark, which some editors write at the start of a file.
const BOM: char = '\u{feff}';

/// Whitespace as GNU ld reads it. Other spacing characters, such as a form
/// feed or a no-break space, start no token: ld ignores them with a
/// warning, as it does `@`.
fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// GNU ld reads `\\` as part of a name everywhere, as it does `_`, `.`
/// and `$`: in symbols, file names and patterns (where it escapes the
/// next character).
fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '_' | '.' | '$' | '\\')
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\')
}

/// The characters that go on with a name in ld's EXPRESSION state.
fn is_symbol_char(c: char) -> bool {
    is_ident_continue(c) || matches!(c, '/' | '~')
}

/// The characters of a pattern in ld's WILD state.
pub(crate) fn is_wild_char(c: char) -> bool {
    is_ident_continue(c)
        || matches!(
            c,
            '/' | '~' | '-' | '+' | ':' | '[' | ']' | ',' | '=' | '?' | '*' | '^' | '!'
        )
}

/// The length of the name of [`LexMode::Wild`] at the start of `text`, if
/// it starts with a character of names there: the longest run of the
/// characters of patterns.
pub(crate) fn wild_name_len(text: &str) -> usize {
    ascii_run(text, is_wild_char)
}

/// The length of the run of characters at the start of `text` that `class`
/// takes, for a `class` that takes ASCII characters only. It looks at
/// bytes: a character that is not ASCII starts with a byte that is not
/// either, which `class` does not take, so the run ends at the same place
/// as a run of `char`s.
fn ascii_run(text: &str, class: impl Fn(char) -> bool) -> usize {
    text.bytes()
        .position(|b| !(b.is_ascii() && class(char::from(b))))
        .unwrap_or(text.len())
}

/// The characters that start a file name in ld's INPUTLIST state.
fn is_file_name_start(c: char) -> bool {
    is_ident_start(c) || matches!(c, '/' | '~')
}

/// The characters that go on with a file name in ld's INPUTLIST state.
fn is_file_name_char(c: char) -> bool {
    is_ident_continue(c) || matches!(c, '/' | '~' | '-' | '+' | ':' | '[' | ']' | ',' | '=')
}

/// Operators, longest first so that e.g. `<<=` wins over `<<` and `<`.
pub(crate) const OPERATORS: &[(&str, SyntaxKind)] = &[
    ("<<=", SHL_EQ),
    (">>=", SHR_EQ),
    ("<<", SHL),
    (">>", SHR),
    ("<=", LTEQ),
    (">=", GTEQ),
    ("==", EQ2),
    ("!=", NEQ),
    ("&&", AMP2),
    ("||", PIPE2),
    ("+=", PLUS_EQ),
    ("-=", MINUS_EQ),
    ("*=", STAR_EQ),
    ("/=", SLASH_EQ),
    ("&=", AMP_EQ),
    ("|=", PIPE_EQ),
    ("^=", CARET_EQ),
    ("(", L_PAREN),
    (")", R_PAREN),
    ("{", L_CURLY),
    ("}", R_CURLY),
    ("[", L_BRACK),
    ("]", R_BRACK),
    (",", COMMA),
    (";", SEMICOLON),
    (":", COLON),
    ("?", QUESTION),
    ("=", EQ),
    ("+", PLUS),
    ("-", MINUS),
    ("*", STAR),
    ("/", SLASH),
    ("%", PERCENT),
    ("&", AMP),
    ("|", PIPE),
    ("^", CARET),
    ("~", TILDE),
    ("!", BANG),
    ("<", LT),
    (">", GT),
];

/// The tokens of ld's WILD state other than names, longest first. Where
/// one is as long as the name that starts at the same place, as `=` alone
/// or `+=` followed by a space, it wins, as the earlier rule does in ld.
const WILD_OPERATORS: &[(&str, SyntaxKind)] = &[
    ("<<=", SHL_EQ),
    (">>=", SHR_EQ),
    ("+=", PLUS_EQ),
    ("-=", MINUS_EQ),
    ("*=", STAR_EQ),
    ("/=", SLASH_EQ),
    ("&=", AMP_EQ),
    ("|=", PIPE_EQ),
    ("^=", CARET_EQ),
    ("=", EQ),
    ("{", L_CURLY),
    ("}", R_CURLY),
    ("(", L_PAREN),
    (")", R_PAREN),
    (";", SEMICOLON),
    ("[", L_BRACK),
    ("]", R_BRACK),
    ("&", AMP),
];

/// What the lexer knows of the tokens before the next one.
#[derive(Clone, Copy, Default)]
pub(crate) struct Before {
    /// The kind of the last token.
    last: Option<SyntaxKind>,
    /// Whether the last token is part of a name that the next character
    /// goes on with if it is a character of names, as ld reads names in
    /// [`LexMode::Expression`], [`LexMode::Wild`] and [`LexMode::FileList`].
    in_name: bool,
}

impl Before {
    /// Right after a token of `kind` (with no trivia in between), to go on
    /// lexing in `mode`. A word goes on into a name of [`LexMode::Wild`] or
    /// [`LexMode::FileList`], as `CONSTRUCTORS/*c*/` is one name for ld in
    /// a section body, and an identifier into a name of
    /// [`LexMode::Expression`] (a number starts none there); punctuation
    /// lexed in another mode may be no part of a name, as the `,` that ends
    /// an assignment.
    pub(crate) fn after(kind: SyntaxKind, mode: LexMode) -> Before {
        let in_name = match mode {
            LexMode::Wild | LexMode::FileList => matches!(kind, IDENT | NUMBER),
            LexMode::Expression => kind == IDENT,
            LexMode::Script | LexMode::Version => false,
        };
        Before {
            last: Some(kind),
            in_name,
        }
    }

    /// Where the next character goes on with the name that the last token
    /// is part of, if it is a character of names.
    pub(crate) fn in_name(self) -> Before {
        Before {
            in_name: true,
            ..self
        }
    }
}

/// Whether `/*` written after `before` continues a file name pattern such
/// as `o1/*.o` instead of opening a comment, given the text `after` it, in
/// [`LexMode::Script`]. GNU ld reads such a pattern as one name. A comment
/// still opens after whitespace, a number or punctuation other than `*`,
/// `?` and `]`, and whenever a space or `*` follows `/*`.
fn continues_glob(before: Before, after: &str) -> bool {
    matches!(before.last, Some(IDENT | STAR | QUESTION | R_BRACK))
        && after.starts_with(|c: char| !c.is_whitespace() && c != '*')
}

/// Lexes one token at the start of `rest` (which must be non-empty), right
/// after the tokens `before`, in `mode`. Returns its kind and byte length,
/// and updates `before` to include it.
///
/// It runs for every token, and the compiler does not inline it into the
/// parser's `Lexer::lex_next` by itself since grammar helpers that look
/// past skipped characters call it too.
#[inline(always)]
pub(crate) fn next_token(rest: &str, before: &mut Before, mode: LexMode) -> (SyntaxKind, usize) {
    let (kind, len, in_name) = match mode {
        LexMode::Script => {
            let (kind, len) = script_token(rest, *before);
            (kind, len, false)
        }
        LexMode::Expression => expression_token(rest, *before),
        LexMode::Wild => wild_token(rest, *before),
        LexMode::FileList => file_list_token(rest, *before),
        LexMode::Version => {
            let (kind, len) = version_token(rest, *before);
            (kind, len, false)
        }
    };
    *before = Before {
        last: Some(kind),
        in_name,
    };
    (kind, len)
}

/// A token of [`LexMode::Script`].
fn script_token(rest: &str, before: Before) -> (SyntaxKind, usize) {
    let c = rest.chars().next().expect("non-empty input");
    if let Some(token) = trivia_or_string(rest, before) {
        return token;
    }
    if let Some(body) = rest.strip_prefix("/*") {
        if !continues_glob(before, body) {
            return comment(rest);
        }
    }
    if is_ident_start(c) {
        return number_word(rest, is_file_name_char, false).unwrap_or_else(|| word(rest));
    }
    if c.is_ascii_digit() {
        return word(rest);
    }
    operator(rest).unwrap_or_else(|| invalid(rest, starts_token))
}

/// The length of the number at the start of `rest` as GNU ld's SCRIPT
/// state reads one (`ldlex.l`): decimal digits, or hexadecimal ones after
/// `0x` or `$`, and then a `K` or `M` in either case; 0 if none starts it.
pub(crate) fn script_number_len(rest: &str) -> usize {
    let hex = |start: usize| ascii_run(&rest[start..], |c| c.is_ascii_hexdigit());
    let len = if rest.starts_with('$') && hex(1) > 0 {
        1 + hex(1)
    } else if (rest.starts_with("0x") || rest.starts_with("0X")) && hex(2) > 0 {
        2 + hex(2)
    } else {
        ascii_run(rest, |c| c.is_ascii_digit())
    };
    let scaled = len > 0 && rest[len..].starts_with(['K', 'k', 'M', 'm']);
    len + usize::from(scaled)
}

/// Whether GNU ld's EXPRESSION state reads the word at the start of
/// `rest`, which starts with a character of [`is_ident_start`], as a
/// number, as `ABh` or `$1f` (see [`number_word`]).
pub(crate) fn is_expression_number(rest: &str) -> bool {
    number_word(rest, is_symbol_char, true).is_some()
}

/// The number at the start of `rest`, which starts with a character of
/// [`is_ident_start`],
/// where GNU ld reads it as one: `$` and hexadecimal digits, and `K` or `M`
/// (in either case), where it reads commands and expressions; with
/// `suffixed`, in expressions, also hexadecimal digits and a base letter
/// (`h`, `x`, `o`, `b` or `d`, in either case), as `ABh` and `bad`. Its
/// lexer (`ldlex.l`) takes the longest match, and a number over a name as
/// long: a number is one only where the name of characters `name_char`
/// at the start of `rest` is no longer, so that `$AB/2` and `ABh/2` are
/// names in expressions.
fn number_word(
    rest: &str,
    name_char: impl Fn(char) -> bool,
    suffixed: bool,
) -> Option<(SyntaxKind, usize)> {
    let hex = |text: &str| ascii_run(text, |c| c.is_ascii_hexdigit());
    let dollar = rest.strip_prefix('$').map(hex).filter(|&n| n > 0).map(|n| {
        let scaled = rest[1 + n..].starts_with(['K', 'k', 'M', 'm']);
        1 + n + usize::from(scaled)
    });
    let suffix = || {
        let digits = hex(rest);
        let bytes = rest.as_bytes();
        if bytes.get(digits).is_some_and(|b| b"hHxXoO".contains(b)) && digits > 0 {
            return Some(digits + 1);
        }
        // `b` and `d` are hexadecimal digits too.
        (2..=digits)
            .rev()
            .find(|&n| b"bBdD".contains(&bytes[n - 1]))
    };
    let len = dollar.or_else(|| suffixed.then(suffix).flatten())?;
    (len == ascii_run(rest, name_char)).then_some((NUMBER, len))
}

/// A token of [`LexMode::Version`], as GNU ld's version script states read
/// it: as in [`LexMode::Script`], but the names there have no `/`, `+` or
/// `~`, so that `/*` opens a comment right after a name too (`foo/*c*/` is
/// `foo`), and `/`, `+` and `~` start no token (ld skips them with a
/// warning).
fn version_token(rest: &str, before: Before) -> (SyntaxKind, usize) {
    if rest.starts_with("/*") {
        comment(rest)
    } else if rest.starts_with(['/', '+', '~']) {
        (ERROR, 1)
    } else if rest.starts_with(is_ident_start) {
        // No `$` starts a number there.
        word(rest)
    } else {
        script_token(rest, before)
    }
}

/// A token of [`LexMode::Expression`], as GNU ld's EXPRESSION state reads
/// it: a name starts with a character of [`is_ident_start`] and goes on
/// through [`is_symbol_char`], `/` and `~` included, so that `y/2`, `./2`
/// and `a~b` are names, and so is the `y/` of `y/*2`. `/*` opens a comment
/// anywhere else. Numbers and operators are those of [`LexMode::Script`]
/// but `[` and `]`, which start no token there, and a name is made of
/// words, numbers and `/` and `~`, which the parser joins.
fn expression_token(rest: &str, before: Before) -> (SyntaxKind, usize, bool) {
    let c = rest.chars().next().expect("non-empty input");
    if before.in_name && is_symbol_char(c) {
        return match c {
            '/' => (SLASH, 1, true),
            '~' => (TILDE, 1, true),
            _ => {
                let (kind, len) = word(rest);
                (kind, len, true)
            }
        };
    }
    if let Some((kind, len)) = trivia_or_string(rest, before) {
        return (kind, len, false);
    }
    if rest.starts_with("/*") {
        let (kind, len) = comment(rest);
        return (kind, len, false);
    }
    if c.is_ascii_digit() || is_ident_start(c) {
        let number = is_ident_start(c)
            .then(|| number_word(rest, is_symbol_char, true))
            .flatten();
        let (kind, len) = number.unwrap_or_else(|| word(rest));
        return (kind, len, kind == IDENT);
    }
    // ld's EXPRESSION state has no `[` or `]`, which it skips with a
    // warning ("ignoring invalid character").
    let (kind, len) = match operator(rest) {
        Some(token) if !matches!(c, '[' | ']') => token,
        _ => invalid(rest, starts_expression_token),
    };
    (kind, len, false)
}

/// Whether a valid (non-ERROR) token of [`LexMode::Expression`] starts at
/// the beginning of `rest`: one of [`LexMode::Script`] but `[` and `]`.
fn starts_expression_token(rest: &str) -> bool {
    !rest.starts_with(['[', ']']) && starts_token(rest)
}

/// Whitespace, a `#` comment, a leading byte order mark or a string at the
/// start of `rest`, which GNU ld reads alike in every state but
/// INPUTLIST, where `#` is no comment.
fn trivia_or_string(rest: &str, before: Before) -> Option<(SyntaxKind, usize)> {
    let c = rest.chars().next().expect("non-empty input");
    if is_whitespace(c) {
        return Some((WHITESPACE, ascii_run(rest, is_whitespace)));
    }
    if c == '#' {
        // Up to the `\n` that ends the line, as in ld; that and a `\r`
        // before it stay out of the comment.
        let end = rest.find('\n').unwrap_or(rest.len());
        let len = end - usize::from(rest[..end].ends_with('\r'));
        return Some((COMMENT, len));
    }
    if c == BOM && before.last.is_none() {
        return Some((ERROR, BOM.len_utf8()));
    }
    if c == '"' {
        return Some(string(rest));
    }
    None
}

/// The `/* ... */` comment at the start of `rest`, unterminated if no
/// `*/` follows.
fn comment(rest: &str) -> (SyntaxKind, usize) {
    let len = rest[2..].find("*/").map_or(rest.len(), |i| 2 + i + 2);
    (COMMENT, len)
}

/// The string at the start of `rest`, up to the next `"`, line breaks
/// included, as GNU ld reads it. A `"` that no `"` follows starts no
/// token: ld skips it with a warning ("ignoring invalid character") and
/// reads on.
fn string(rest: &str) -> (SyntaxKind, usize) {
    match rest[1..].find('"') {
        Some(i) => (STRING, 1 + i + 1),
        None => (ERROR, 1),
    }
}

/// The number or identifier at the start of `rest`, which starts with a
/// digit or a character of [`is_ident_start`].
fn word(rest: &str) -> (SyntaxKind, usize) {
    let c = rest.chars().next().expect("non-empty input");
    if c.is_ascii_digit() {
        let len = ascii_run(rest, |c| c.is_ascii_alphanumeric() || c == '_');
        return (NUMBER, len);
    }
    (IDENT, ascii_run(rest, is_ident_continue))
}

/// The next small token of a name in [`LexMode::Wild`] or
/// [`LexMode::FileList`], which starts with a character of the name: a
/// word, a number, or one punctuation character.
fn name_piece(rest: &str) -> (SyntaxKind, usize, bool) {
    let c = rest.chars().next().expect("non-empty input");
    if c.is_ascii_digit() || is_ident_start(c) {
        let (kind, len) = word(rest);
        return (kind, len, true);
    }
    let kind = match c {
        '*' => STAR,
        '?' => QUESTION,
        '-' => MINUS,
        '+' => PLUS,
        '/' => SLASH,
        '[' => L_BRACK,
        ']' => R_BRACK,
        '!' => BANG,
        '^' => CARET,
        ':' => COLON,
        '~' => TILDE,
        ',' => COMMA,
        '=' => EQ,
        _ => unreachable!("not a character of names: {c:?}"),
    };
    (kind, 1, true)
}

/// A token of [`LexMode::Wild`], as GNU ld's WILD state reads it: a name
/// is the longest run of [`is_wild_char`] characters, so that `2/*.o` and
/// `.text,` are names, except that a name never starts with `/*`, which
/// opens a comment.
fn wild_token(rest: &str, before: Before) -> (SyntaxKind, usize, bool) {
    let c = rest.chars().next().expect("non-empty input");
    if before.in_name && is_wild_char(c) {
        return name_piece(rest);
    }
    if let Some((kind, len)) = trivia_or_string(rest, before) {
        return (kind, len, false);
    }
    if rest.starts_with("/*") {
        let (kind, len) = comment(rest);
        return (kind, len, false);
    }
    let name = wild_name_len(rest);
    if let Some((op, kind)) = wild_operator(rest) {
        if op.len() >= name {
            return (*kind, op.len(), false);
        }
    }
    if name > 0 {
        return name_piece(rest);
    }
    let (kind, len) = invalid(rest, starts_wild_token);
    (kind, len, false)
}

fn wild_operator(rest: &str) -> Option<&'static (&'static str, SyntaxKind)> {
    WILD_OPERATORS.iter().find(|(op, _)| rest.starts_with(op))
}

/// Whether `rest` starts with characters that start no token in
/// [`LexMode::Wild`], which GNU ld skips in its WILD state with a warning
/// ("ignoring invalid character"), as `|`, `%`, `<` and `>`, which start
/// tokens in [`LexMode::Script`].
pub(crate) fn starts_no_wild_token(rest: &str) -> bool {
    !rest.is_empty() && !starts_wild_token(rest)
}

/// The length of the run of characters at the start of `rest` that start a
/// token in [`LexMode::Script`] but none in GNU ld's SCRIPT state, which
/// skips them with a warning ("ignoring invalid character"): `*`, `|`, `&`
/// and `^` but before `=`, `<` but in `<<=`, `%`, `?`, `[` and `]`. ld's
/// SCRIPT state has no operators of expressions, only those of
/// assignments, and no names that start with `[` or `]`. So `x <= 1;`
/// assigns 1 to `x` where ld reads commands, and `x ||= 1;` is `x |= 1;`.
pub(crate) fn script_skipped_len(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut len = 0;
    while let Some(&b) = bytes.get(len) {
        let next = bytes.get(len + 1).copied();
        let skipped = match b {
            b'*' | b'|' | b'&' | b'^' => next != Some(b'='),
            b'<' => !bytes[len..].starts_with(b"<<="),
            b'%' | b'?' | b'[' | b']' => true,
            _ => false,
        };
        if !skipped {
            break;
        }
        len += 1;
    }
    len
}

/// Whether a valid (non-ERROR) token of [`LexMode::Wild`] starts at the
/// beginning of `rest`.
fn starts_wild_token(rest: &str) -> bool {
    let c = rest.chars().next().expect("non-empty input");
    is_whitespace(c) || matches!(c, '"' | '#') || is_wild_char(c) || wild_operator(rest).is_some()
}

/// A token of [`LexMode::FileList`], as GNU ld's INPUTLIST state reads it.
/// A name starts with a character of [`is_file_name_start`], with `=` and
/// one of those (a path under the sysroot) or with `-l` (a library), and
/// goes on through [`is_file_name_char`], so that a comma written right
/// after it is part of it. Other characters, `#` among them, start no
/// token: ld skips them (it prints them, with no warning).
///
/// Unlike ld, which skips them too, `;`, `{` and `}` are tokens here, so
/// that the parser can tell where a list left unclosed ends.
fn file_list_token(rest: &str, before: Before) -> (SyntaxKind, usize, bool) {
    let c = rest.chars().next().expect("non-empty input");
    if before.in_name && is_file_name_char(c) {
        return name_piece(rest);
    }
    if is_whitespace(c) {
        return (WHITESPACE, ascii_run(rest, is_whitespace), false);
    }
    if c == BOM && before.last.is_none() {
        return (ERROR, BOM.len_utf8(), false);
    }
    if c == '"' {
        let (kind, len) = string(rest);
        return (kind, len, false);
    }
    if rest.starts_with("/*") {
        let (kind, len) = comment(rest);
        return (kind, len, false);
    }
    let kind = match c {
        ',' => Some(COMMA),
        '(' => Some(L_PAREN),
        ')' => Some(R_PAREN),
        ';' => Some(SEMICOLON),
        '{' => Some(L_CURLY),
        '}' => Some(R_CURLY),
        _ => None,
    };
    if let Some(kind) = kind {
        return (kind, 1, false);
    }
    if starts_file_name(rest) {
        return name_piece(rest);
    }
    let (kind, len) = invalid(rest, starts_file_list_token);
    (kind, len, false)
}

/// Whether a file name starts at the beginning of `rest`; see
/// [`file_list_token`].
fn starts_file_name(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if is_file_name_start(c) => true,
        Some('=') => chars.next().is_some_and(is_file_name_start),
        Some('-') => chars.next() == Some('l') && chars.next().is_some_and(is_file_name_char),
        _ => false,
    }
}

/// Whether a valid (non-ERROR) token of [`LexMode::FileList`] starts at
/// the beginning of `rest`.
fn starts_file_list_token(rest: &str) -> bool {
    let c = rest.chars().next().expect("non-empty input");
    is_whitespace(c)
        || matches!(c, '"' | ',' | '(' | ')' | ';' | '{' | '}')
        || starts_file_name(rest)
}

/// The run of characters at the start of `rest` that start no valid
/// token, as `starts` tells, as one ERROR token. GNU ld ignores them, so
/// they are trivia.
fn invalid(rest: &str, starts: fn(&str) -> bool) -> (SyntaxKind, usize) {
    let len = rest
        .char_indices()
        .find(|&(i, _)| i > 0 && starts(&rest[i..]))
        .map_or(rest.len(), |(i, _)| i);
    (ERROR, len)
}

/// Whether a valid (non-ERROR) token of [`LexMode::Script`] starts at the
/// beginning of `rest`.
fn starts_token(rest: &str) -> bool {
    let c = rest.chars().next().expect("non-empty input");
    is_whitespace(c)
        || c == '"'
        || c == '#'
        || c.is_ascii_digit()
        || is_ident_start(c)
        || operator(rest).is_some()
}

/// The kind and length of the operator of [`OPERATORS`] at the start of
/// `rest`, if any: the first in the table that `rest` starts with, which is
/// the longest. It is found by its first bytes, without a walk over the
/// table.
fn operator(rest: &str) -> Option<(SyntaxKind, usize)> {
    let bytes = rest.as_bytes();
    let second = bytes.get(1).copied();
    // An operator of one character, or of two if `with_eq` follows it
    // before a `=`.
    let or_eq = |alone: SyntaxKind, with_eq: SyntaxKind| match second {
        Some(b'=') => (with_eq, 2),
        _ => (alone, 1),
    };
    let token = match *bytes.first()? {
        b'<' | b'>' => {
            let (shift, shift_eq, cmp, cmp_eq) = if bytes[0] == b'<' {
                (SHL, SHL_EQ, LT, LTEQ)
            } else {
                (SHR, SHR_EQ, GT, GTEQ)
            };
            match (second, bytes.get(2)) {
                (Some(s), Some(b'=')) if s == bytes[0] => (shift_eq, 3),
                (Some(s), _) if s == bytes[0] => (shift, 2),
                (Some(b'='), _) => (cmp_eq, 2),
                _ => (cmp, 1),
            }
        }
        b'&' | b'|' => {
            let (alone, double, with_eq) = if bytes[0] == b'&' {
                (AMP, AMP2, AMP_EQ)
            } else {
                (PIPE, PIPE2, PIPE_EQ)
            };
            match second {
                Some(s) if s == bytes[0] => (double, 2),
                _ => or_eq(alone, with_eq),
            }
        }
        b'=' => or_eq(EQ, EQ2),
        b'!' => or_eq(BANG, NEQ),
        b'+' => or_eq(PLUS, PLUS_EQ),
        b'-' => or_eq(MINUS, MINUS_EQ),
        b'*' => or_eq(STAR, STAR_EQ),
        b'/' => or_eq(SLASH, SLASH_EQ),
        b'^' => or_eq(CARET, CARET_EQ),
        b'(' => (L_PAREN, 1),
        b')' => (R_PAREN, 1),
        b'{' => (L_CURLY, 1),
        b'}' => (R_CURLY, 1),
        b'[' => (L_BRACK, 1),
        b']' => (R_BRACK, 1),
        b',' => (COMMA, 1),
        b';' => (SEMICOLON, 1),
        b':' => (COLON, 1),
        b'?' => (QUESTION, 1),
        b'%' => (PERCENT, 1),
        b'~' => (TILDE, 1),
        _ => return None,
    };
    Some(token)
}

/// Splits `text` into tokens covering every byte, in `mode`. Never panics.
pub(crate) fn lex_in(text: &str, mode: LexMode) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut before = Before::default();
    let mut pos = 0;
    while pos < text.len() {
        let (kind, len) = next_token(&text[pos..], &mut before, mode);
        tokens.push(Token {
            kind,
            len: TextSize::try_from(len).expect("token length fits in u32"),
        });
        pos += len;
    }
    tokens
}

/// Splits `text` into tokens covering every byte, as in commands
/// ([`LexMode::Script`]). Never panics.
pub fn lex(text: &str) -> Vec<Token> {
    lex_in(text, LexMode::Script)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &str) -> Vec<SyntaxKind> {
        lex(s).iter().map(|t| t.kind).collect()
    }

    #[test]
    fn lex_roundtrip_lengths() {
        let s = "MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K } /* ç */";
        assert_eq!(
            lex(s).iter().map(|t| u32::from(t.len)).sum::<u32>() as usize,
            s.len()
        );
    }
    #[test]
    fn lex_kinds() {
        let k: Vec<_> = lex("a<<=0x10;").iter().map(|t| t.kind).collect();
        assert_eq!(k, [IDENT, SHL_EQ, NUMBER, SEMICOLON]);
    }
    #[test]
    fn lex_dot_ident() {
        assert_eq!(kinds(".text.*"), [IDENT, STAR]);
    }
    /// [`operator`] finds what the first entry of [`OPERATORS`] that `rest`
    /// starts with gives, for every text of up to three characters made of
    /// the characters of operators and a few others. The characters are
    /// those of the table, so that an operator added to it is tested.
    #[test]
    fn operator_is_the_first_of_the_table() {
        let mut chars: Vec<char> = OPERATORS.iter().flat_map(|(op, _)| op.chars()).collect();
        chars.extend("a 1\"\u{e9}".chars());
        chars.sort_unstable();
        chars.dedup();
        let mut texts = vec![String::new()];
        for _ in 0..3 {
            let longer: Vec<String> = texts
                .iter()
                .flat_map(|t| chars.iter().map(move |&c| format!("{t}{c}")))
                .collect();
            texts.extend(longer);
        }
        for text in texts {
            let by_table = OPERATORS
                .iter()
                .find(|(op, _)| text.starts_with(op))
                .map(|&(op, kind)| (kind, op.len()));
            assert_eq!(operator(&text), by_table, "{text:?}");
        }
    }

    #[test]
    fn lex_unterminated_comment() {
        assert_eq!(kinds("/* abc"), [COMMENT]);
    }
    #[test]
    fn lex_unclosed_quote() {
        // As in ld, a `"` that no `"` follows starts no token.
        assert_eq!(kinds("\"abc"), [ERROR, IDENT]);
        assert_eq!(kinds("\"a\"\"b"), [STRING, ERROR, IDENT]);
        assert_eq!(kinds("@\"x"), [ERROR, ERROR, IDENT]);
    }
    #[test]
    fn lex_garbage_is_error() {
        assert_eq!(kinds("@"), [ERROR]);
    }
    #[test]
    fn lex_never_panics_on_utf8() {
        lex("é🙂\u{0}");
    }
    #[test]
    fn lex_garbage_run_is_one_error() {
        assert_eq!(kinds("@@@"), [ERROR]);
        assert_eq!(kinds("a@@b"), [IDENT, ERROR, IDENT]);
        assert_eq!(kinds("é🙂"), [ERROR]);
    }
    #[test]
    fn lex_slash_and_comment() {
        assert_eq!(kinds("a/b"), [IDENT, SLASH, IDENT]);
        assert_eq!(kinds("/**/x"), [COMMENT, IDENT]);
        assert_eq!(kinds("/=1"), [SLASH_EQ, NUMBER]);
    }
    #[test]
    fn version_names_have_no_slash() {
        let version = |s| kinds_in(LexMode::Version, s);
        assert_eq!(version("foo/*c*/;"), [IDENT, COMMENT, SEMICOLON]);
        assert_eq!(version("a/b"), [IDENT, ERROR, IDENT]);
        assert_eq!(version("ns::f*"), [IDENT, COLON, COLON, IDENT, STAR]);
    }
    #[test]
    fn lex_slash_star_glued_to_a_name_is_a_glob() {
        assert_eq!(kinds("o1/*.o"), [IDENT, SLASH, STAR, IDENT]);
        assert_eq!(
            kinds("*/*crt?.o"),
            [STAR, SLASH, STAR, IDENT, QUESTION, IDENT]
        );
        assert_eq!(
            kinds("[ab]/*/x"),
            [L_BRACK, IDENT, R_BRACK, SLASH, STAR, SLASH, IDENT]
        );
        // A comment still starts after a space or punctuation, when a space
        // or `*` follows `/*`, and after a number.
        assert_eq!(kinds("a /*.o*/"), [IDENT, WHITESPACE, COMMENT]);
        assert_eq!(kinds(");/*x*/"), [R_PAREN, SEMICOLON, COMMENT]);
        assert_eq!(kinds("a/* c */"), [IDENT, COMMENT]);
        assert_eq!(kinds("a/**/"), [IDENT, COMMENT]);
        assert_eq!(kinds("512K/*c*/"), [NUMBER, COMMENT]);
        assert_eq!(kinds("/*a*//*b*/"), [COMMENT, COMMENT]);
        assert_eq!(kinds("a/*"), [IDENT, COMMENT]);
        // After a number, even one in a path: file name patterns are lexed
        // in `LexMode::Wild`, where `build/2/*.o` is one name.
        assert_eq!(kinds("build/2/*c*/"), [IDENT, SLASH, NUMBER, COMMENT]);
        assert_eq!(kinds("4/2/*c*/"), [NUMBER, SLASH, NUMBER, COMMENT]);
        // After an operator and a number, as in an expression.
        assert_eq!(
            kinds("2*3/4/*c*/"),
            [NUMBER, STAR, NUMBER, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(
            kinds("a*8/2/*c*/"),
            [IDENT, STAR, NUMBER, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(
            kinds("a-1/2/*c*/"),
            [IDENT, MINUS, NUMBER, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(
            kinds("1+a+4/2/*c*/"),
            [NUMBER, PLUS, IDENT, PLUS, NUMBER, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(
            kinds("2 *3/4/*c*/"),
            [NUMBER, WHITESPACE, STAR, NUMBER, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(kinds("a-2/*c*/"), [IDENT, MINUS, NUMBER, COMMENT]);
        assert_eq!(
            kinds("(a)/2/*c*/"),
            [L_PAREN, IDENT, R_PAREN, SLASH, NUMBER, COMMENT]
        );
        assert_eq!(
            kinds("a /2/*c*/"),
            [IDENT, WHITESPACE, SLASH, NUMBER, COMMENT]
        );
    }
    fn kinds_in(mode: LexMode, s: &str) -> Vec<SyntaxKind> {
        lex_in(s, mode).iter().map(|t| t.kind).collect()
    }
    #[test]
    fn wild_names_go_on_through_slash_star() {
        let wild = |s| kinds_in(LexMode::Wild, s);
        // GNU ld's WILD state reads the longest run of the characters of
        // patterns as one name, `/*` included.
        assert_eq!(
            wild("build/2/*.o"),
            [IDENT, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(
            wild("*/1/2/*.o"),
            [STAR, SLASH, NUMBER, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(
            wild("lib[ab]/2/*.o"),
            [IDENT, L_BRACK, IDENT, R_BRACK, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(wild("2/*.o"), [NUMBER, SLASH, STAR, IDENT]);
        assert_eq!(
            wild("lib-1/*.o"),
            [IDENT, MINUS, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(
            wild("a/* c */"),
            [IDENT, SLASH, STAR, WHITESPACE, IDENT, WHITESPACE, STAR, SLASH]
        );
        assert_eq!(wild(".text,.data"), [IDENT, COMMA, IDENT]);
        assert_eq!(wild(".a+=b"), [IDENT, PLUS, EQ, IDENT]);
        assert_eq!(wild("+=x"), [PLUS, EQ, IDENT]);
        // A name never starts with `/*`, which opens a comment.
        assert_eq!(wild("/*c*/x"), [COMMENT, IDENT]);
        assert_eq!(wild("a /*c*/"), [IDENT, WHITESPACE, COMMENT]);
        assert_eq!(wild("a#b\nc"), [IDENT, COMMENT, WHITESPACE, IDENT]);
        // An operator as long as the name there wins.
        assert_eq!(wild("+= ="), [PLUS_EQ, WHITESPACE, EQ]);
        assert_eq!(wild("( ) { } ; & [ ]"), {
            let mut k = Vec::new();
            for kind in [L_PAREN, R_PAREN, L_CURLY, R_CURLY, SEMICOLON, AMP, L_BRACK] {
                k.extend([kind, WHITESPACE]);
            }
            k.push(R_BRACK);
            k
        });
        assert_eq!(wild("<<= >>="), [SHL_EQ, WHITESPACE, SHR_EQ]);
        // ld ignores `<`, `>`, `|` and `%` there, with a warning.
        assert_eq!(wild(".a>>.b"), [IDENT, ERROR, IDENT]);
        assert_eq!(wild("<|%"), [ERROR]);
    }
    #[test]
    fn expression_names_go_on_through_slash_and_tilde() {
        let expr = |s| kinds_in(LexMode::Expression, s);
        // GNU ld's EXPRESSION state: a name starts with `[_a-zA-Z.\\$]` and
        // goes on through `[_a-zA-Z0-9/.\\$~]`, `/*` included, so that ld
        // 2.42 reads `y/*2` as the symbol `y/` times 2 and rejects
        // `y/* c */` and `y/**/`.
        assert_eq!(expr("y/2"), [IDENT, SLASH, NUMBER]);
        assert_eq!(expr("a~b"), [IDENT, TILDE, IDENT]);
        assert_eq!(expr("y/*2"), [IDENT, SLASH, STAR, NUMBER]);
        assert_eq!(
            expr("y/* c */"),
            [IDENT, SLASH, STAR, WHITESPACE, IDENT, WHITESPACE, STAR, SLASH]
        );
        assert_eq!(expr("y/**/"), [IDENT, SLASH, STAR, STAR, SLASH]);
        assert_eq!(
            expr("a/2/*c*/"),
            [IDENT, SLASH, NUMBER, SLASH, STAR, IDENT, STAR, SLASH]
        );
        // Anywhere else `/*` opens a comment: after a number, an operator,
        // a bracket or a space.
        assert_eq!(expr("2/*c*/"), [NUMBER, COMMENT]);
        assert_eq!(expr("4/2/*c*/"), [NUMBER, SLASH, NUMBER, COMMENT]);
        assert_eq!(expr("a-2/*c*/"), [IDENT, MINUS, NUMBER, COMMENT]);
        assert_eq!(expr("2*/*c*/"), [NUMBER, STAR, COMMENT]);
        assert_eq!(expr("(a)/*c*/"), [L_PAREN, IDENT, R_PAREN, COMMENT]);
        assert_eq!(expr("a /*c*/"), [IDENT, WHITESPACE, COMMENT]);
        assert_eq!(expr("/*c*/a"), [COMMENT, IDENT]);
        // `/=` is an operator where no name goes on with its `/`.
        assert_eq!(expr("2/=a"), [NUMBER, SLASH_EQ, IDENT]);
        assert_eq!(expr("a/=2"), [IDENT, SLASH, EQ, NUMBER]);
        // `/DISCARD/` after a fill pattern keeps its tokens.
        assert_eq!(
            expr("0x90/DISCARD/ :"),
            [NUMBER, SLASH, IDENT, SLASH, WHITESPACE, COLON]
        );
    }
    #[test]
    fn file_list_names() {
        let files = |s| kinds_in(LexMode::FileList, s);
        // GNU ld's INPUTLIST state: no `#` comments, and a comma right
        // after a name is part of it.
        assert_eq!(files("e.o #)"), [IDENT, WHITESPACE, ERROR, R_PAREN]);
        assert_eq!(files("a.o,b.o"), [IDENT, COMMA, IDENT]);
        assert_eq!(files("a.o ,b.o"), [IDENT, WHITESPACE, COMMA, IDENT]);
        assert_eq!(
            files("-lc =/usr"),
            [MINUS, IDENT, WHITESPACE, EQ, SLASH, IDENT]
        );
        // A name does not start with a digit, `*`, a lone `-` or `=`.
        assert_eq!(files("2.o"), [ERROR, IDENT]);
        assert_eq!(files("*-x =2"), [ERROR, IDENT, WHITESPACE, ERROR]);
        // `/*` opens a comment where no name goes on with it.
        assert_eq!(files("/*c*/x"), [COMMENT, IDENT]);
        assert_eq!(
            files("e.o/*c*/"),
            [IDENT, SLASH, ERROR, IDENT, ERROR, SLASH]
        );
        assert_eq!(files("\"a b\";{}"), [STRING, SEMICOLON, L_CURLY, R_CURLY]);
    }
    #[test]
    fn lex_only_the_whitespace_of_ld() {
        assert_eq!(kinds(" \t\r\n"), [WHITESPACE]);
        // GNU ld 2.42 warns "ignoring invalid character" for these.
        assert_eq!(kinds("a\u{c}b"), [IDENT, ERROR, IDENT]);
        assert_eq!(kinds("a\u{b}\u{a0}\u{2003}b"), [IDENT, ERROR, IDENT]);
        assert_eq!(kinds("a \u{c}\n"), [IDENT, WHITESPACE, ERROR, WHITESPACE]);
    }
    #[test]
    fn lex_backslash_is_part_of_names() {
        assert_eq!(kinds(".te\\xt"), [IDENT]);
        assert_eq!(kinds("\\x"), [IDENT]);
    }
    #[test]
    fn lex_hash_comment_runs_to_the_end_of_the_line() {
        // GNU ld 2.42 reads `#` up to the line break as a comment anywhere,
        // even in the middle of a name or an expression.
        assert_eq!(kinds("# 1 \"foo.ld\"\nENTRY"), [COMMENT, WHITESPACE, IDENT]);
        assert_eq!(kinds("a#b ) (\nc"), [IDENT, COMMENT, WHITESPACE, IDENT]);
        assert_eq!(kinds("#x\r\ny"), [COMMENT, WHITESPACE, IDENT]);
        assert_eq!(kinds("#\r\n"), [COMMENT, WHITESPACE]);
        // A `\r` alone ends no line.
        assert_eq!(kinds("#a\rb\nc"), [COMMENT, WHITESPACE, IDENT]);
        assert_eq!(
            kinds("x = 1 #"),
            [IDENT, WHITESPACE, EQ, WHITESPACE, NUMBER, WHITESPACE, COMMENT]
        );
        assert_eq!(kinds("\"a#b\" /* # */"), [STRING, WHITESPACE, COMMENT]);
    }
    #[test]
    fn lex_invalid_characters_are_trivia() {
        assert!(ERROR.is_trivia());
        // A leading byte order mark is a token of its own.
        assert_eq!(kinds("\u{feff}@x"), [ERROR, ERROR, IDENT]);
        assert_eq!(kinds("a\u{feff}b"), [IDENT, ERROR, IDENT]);
    }
    #[test]
    fn lex_brackets_and_operators() {
        assert_eq!(kinds("[ab]*.o"), [L_BRACK, IDENT, R_BRACK, STAR, IDENT]);
        assert_eq!(
            kinds("a>>=b>>c>=d&&e||f!=g==h"),
            [
                IDENT, SHR_EQ, IDENT, SHR, IDENT, GTEQ, IDENT, AMP2, IDENT, PIPE2, IDENT, NEQ,
                IDENT, EQ2, IDENT
            ]
        );
        assert_eq!(
            kinds("+=-=*=&=|=^=<=<>~!%?:,"),
            [
                PLUS_EQ, MINUS_EQ, STAR_EQ, AMP_EQ, PIPE_EQ, CARET_EQ, LTEQ, LT, GT, TILDE, BANG,
                PERCENT, QUESTION, COLON, COMMA
            ]
        );
    }
    #[test]
    fn lex_whitespace_numbers_strings() {
        assert_eq!(
            kinds(" \t\n\"a b\" 0x1F 512K 1_0"),
            [WHITESPACE, STRING, WHITESPACE, NUMBER, WHITESPACE, NUMBER, WHITESPACE, NUMBER]
        );
        assert_eq!(kinds("$x _y"), [IDENT, WHITESPACE, IDENT]);
    }
}
