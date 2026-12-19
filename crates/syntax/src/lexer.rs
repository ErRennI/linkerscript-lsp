//! Context-free, fine-grained lexer. Every input byte belongs to a token.

use crate::SyntaxKind::{self, *};
use rowan::TextSize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: TextSize,
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '_' | '.' | '$')
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$')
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

/// Lexes one token at the start of `rest` (which must be non-empty),
/// returning its kind and byte length.
fn next_token(rest: &str) -> (SyntaxKind, usize) {
    let c = rest.chars().next().expect("non-empty input");
    if c.is_whitespace() {
        let len = rest
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(rest.len());
        return (WHITESPACE, len);
    }
    if let Some(body) = rest.strip_prefix("/*") {
        let len = body.find("*/").map_or(rest.len(), |i| 2 + i + 2);
        return (COMMENT, len);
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
    if let Some((op, kind)) = OPERATORS.iter().find(|(op, _)| rest.starts_with(op)) {
        return (*kind, op.len());
    }
    // Consecutive characters that start no valid token form one ERROR token.
    let len = rest
        .char_indices()
        .find(|&(i, _)| i > 0 && starts_token(&rest[i..]))
        .map_or(rest.len(), |(i, _)| i);
    (ERROR, len)
}

/// Whether a valid (non-ERROR) token starts at the beginning of `rest`.
fn starts_token(rest: &str) -> bool {
    let c = rest.chars().next().expect("non-empty input");
    c.is_whitespace()
        || c == '"'
        || c.is_ascii_digit()
        || is_ident_start(c)
        || OPERATORS.iter().any(|(op, _)| rest.starts_with(op))
}

/// Splits `text` into tokens covering every byte. Never panics.
pub fn lex(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let (kind, len) = next_token(&text[pos..]);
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
