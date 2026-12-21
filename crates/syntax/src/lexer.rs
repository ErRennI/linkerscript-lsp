//! Fine-grained lexer. Every input byte belongs to a token. The only
//! context it uses is the tokens just before, to tell `o1/*.o` from a
//! comment.
//!
//! As in GNU ld, `#` starts a comment that runs to the end of the line,
//! and characters that start no token (such as `@` or a byte order mark)
//! are skipped like whitespace: they form `ERROR` tokens, which are trivia.

use crate::SyntaxKind::{self, *};
use rowan::TextSize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: TextSize,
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

/// What the lexer knows of the tokens before the next one.
#[derive(Clone, Copy, Default)]
struct Before {
    /// The kind of the last token.
    last: Option<SyntaxKind>,
    /// Whether `/*` would continue a name after a number here: the number
    /// comes right after a `/`, in a run of tokens written without spaces
    /// that is a path, as in `build/2` or `*/1`.
    path_number: bool,
    /// Whether the tokens since the last one that cannot be part of a path
    /// make a path so far: a name, or a wildcard right before a `/`, then
    /// only names, numbers and `/`. An operator such as `*`, `-` or `+`
    /// ends the run, as it ends a name for ld in an expression, so the `/*`
    /// in `2*3/4/*c*/` still opens a comment.
    run_is_path: bool,
}

impl Before {
    fn push(&mut self, kind: SyntaxKind) {
        self.path_number = kind == NUMBER && self.last == Some(SLASH) && self.run_is_path;
        self.run_is_path = match kind {
            IDENT => true,
            // `*/`, `?/` and `]/` only occur in paths.
            SLASH if matches!(self.last, Some(STAR | QUESTION | R_BRACK)) => true,
            NUMBER | SLASH => self.run_is_path,
            _ => false,
        };
        self.last = Some(kind);
    }
}

/// Whether `/*` written after `before` continues a file name pattern such
/// as `o1/*.o` or `build/2/*.o` instead of opening a comment, given the
/// text `after` it. GNU ld reads such a pattern as one name. A comment
/// still opens after whitespace, a number (other than one in a path after
/// a `/`) or punctuation other than `*`, `?` and `]`, and whenever a space
/// or `*` follows `/*`.
fn continues_glob(before: Before, after: &str) -> bool {
    (matches!(before.last, Some(IDENT | STAR | QUESTION | R_BRACK)) || before.path_number)
        && after.starts_with(|c: char| !c.is_whitespace() && c != '*')
}

/// Lexes one token at the start of `rest` (which must be non-empty), right
/// after the tokens `before`, returning its kind and byte length.
fn next_token(rest: &str, before: Before) -> (SyntaxKind, usize) {
    let prev = before.last;
    let c = rest.chars().next().expect("non-empty input");
    if is_whitespace(c) {
        let len = rest.find(|c: char| !is_whitespace(c)).unwrap_or(rest.len());
        return (WHITESPACE, len);
    }
    if let Some(body) = rest.strip_prefix("/*") {
        if !continues_glob(before, body) {
            let len = body.find("*/").map_or(rest.len(), |i| 2 + i + 2);
            return (COMMENT, len);
        }
    }
    if c == '#' {
        // Up to the `\n` that ends the line, as in ld; that and a `\r`
        // before it stay out of the comment.
        let end = rest.find('\n').unwrap_or(rest.len());
        let len = end - usize::from(rest[..end].ends_with('\r'));
        return (COMMENT, len);
    }
    if c == BOM && prev.is_none() {
        return (ERROR, BOM.len_utf8());
    }
    if c == '"' {
        let len = rest[1..].find('"').map_or(rest.len(), |i| 1 + i + 1);
        return (STRING, len);
    }
    if c.is_ascii_digit() {
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        return (NUMBER, len);
    }
    if is_ident_start(c) {
        let len = rest
            .find(|c: char| !is_ident_continue(c))
            .unwrap_or(rest.len());
        return (IDENT, len);
    }
    if let Some((op, kind)) = operator(rest) {
        return (*kind, op.len());
    }
    // Consecutive characters that start no valid token form one ERROR token.
    // GNU ld ignores them (with a warning), so they are trivia.
    let len = rest
        .char_indices()
        .find(|&(i, _)| i > 0 && starts_token(&rest[i..]))
        .map_or(rest.len(), |(i, _)| i);
    (ERROR, len)
}

/// Whether a valid (non-ERROR) token starts at the beginning of `rest`.
fn starts_token(rest: &str) -> bool {
    let c = rest.chars().next().expect("non-empty input");
    is_whitespace(c)
        || c == '"'
        || c == '#'
        || c.is_ascii_digit()
        || is_ident_start(c)
        || operator(rest).is_some()
}

/// The operator of [`OPERATORS`] at the start of `rest`, if any: the first
/// in the table that `rest` starts with. The first byte is compared before
/// the whole operator, which saves comparing most of the table.
fn operator(rest: &str) -> Option<&'static (&'static str, SyntaxKind)> {
    let first = *rest.as_bytes().first()?;
    OPERATORS
        .iter()
        .find(|(op, _)| op.as_bytes()[0] == first && rest.starts_with(op))
}

/// Splits `text` into tokens covering every byte. Never panics.
pub fn lex(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut before = Before::default();
    let mut pos = 0;
    while pos < text.len() {
        let (kind, len) = next_token(&text[pos..], before);
        before.push(kind);
        tokens.push(Token {
            kind,
            len: TextSize::try_from(len).expect("token length fits in u32"),
        });
        pos += len;
    }
    tokens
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
    #[test]
    fn lex_unterminated_comment() {
        assert_eq!(kinds("/* abc"), [COMMENT]);
    }
    #[test]
    fn lex_unterminated_string() {
        assert_eq!(kinds("\"abc"), [STRING]);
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
        // After a number that follows a `/` in a path, as in `build/2/*.o`.
        assert_eq!(
            kinds("build/2/*.o"),
            [IDENT, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(
            kinds("*/1/2/*.o"),
            [STAR, SLASH, NUMBER, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        assert_eq!(kinds("4/2/*c*/"), [NUMBER, SLASH, NUMBER, COMMENT]);
        assert_eq!(
            kinds("lib[ab]/2/*.o"),
            [IDENT, L_BRACK, IDENT, R_BRACK, SLASH, NUMBER, SLASH, STAR, IDENT]
        );
        // An operator ends a path, as it ends a name for ld in an
        // expression: these `/*` open comments.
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
