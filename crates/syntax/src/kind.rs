//! Syntax kinds and the `rowan` language binding.

/// Kinds of tokens (and, in later tasks, tree nodes).
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum SyntaxKind {
    WHITESPACE,
    COMMENT,
    IDENT,
    NUMBER,
    STRING,
    L_PAREN,
    R_PAREN,
    L_CURLY,
    R_CURLY,
    L_BRACK,
    R_BRACK,
    COMMA,
    SEMICOLON,
    COLON,
    QUESTION,
    EQ,
    PLUS_EQ,
    MINUS_EQ,
    STAR_EQ,
    SLASH_EQ,
    SHL_EQ,
    SHR_EQ,
    AMP_EQ,
    PIPE_EQ,
    CARET_EQ,
    PLUS,
    MINUS,
    STAR,
    SLASH,
    PERCENT,
    SHL,
    SHR,
    AMP,
    AMP2,
    PIPE,
    PIPE2,
    CARET,
    TILDE,
    BANG,
    EQ2,
    NEQ,
    LT,
    GT,
    LTEQ,
    GTEQ,
    ERROR,
    EOF,
}

/// Last variant; keep in sync when adding kinds (used for raw conversion).
const LAST_KIND: SyntaxKind = SyntaxKind::EOF;

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        rowan::SyntaxKind(kind as u16)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkerScriptLang {}

impl rowan::Language for LinkerScriptLang {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        assert!(raw.0 <= LAST_KIND as u16);
        // SAFETY: `SyntaxKind` is `repr(u16)` with contiguous discriminants
        // from 0 to `LAST_KIND`, and `raw` was just checked to be in range.
        unsafe { std::mem::transmute::<u16, SyntaxKind>(raw.0) }
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<LinkerScriptLang>;
pub type SyntaxToken = rowan::SyntaxToken<LinkerScriptLang>;
pub type SyntaxElement = rowan::SyntaxElement<LinkerScriptLang>;
