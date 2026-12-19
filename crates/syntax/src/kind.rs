//! Syntax kinds and the `rowan` language binding.

/// Kinds of tokens and tree nodes.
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

    // Nodes.
    SCRIPT,
    /// A command with an optional `ARG_LIST`, e.g. `ENTRY(main)`, `AS_NEEDED(...)`.
    COMMAND,
    /// A parenthesized argument list.
    ARG_LIST,
    MEMORY_CMD,
    SECTIONS_CMD,
    PHDRS_CMD,
    VERSION_CMD,
    ASSIGNMENT,
    /// `PROVIDE`, `PROVIDE_HIDDEN` or `HIDDEN` wrapping an `ASSIGNMENT`.
    PROVIDE,
    ASSERT_CMD,
    INCLUDE_CMD,
    INSERT_CMD,
    REGION_ALIAS_CMD,
    /// Tokens skipped by error recovery.
    ERROR_NODE,
    /// A name-like word: a quoted string or adjacent tokens such as `/usr/lib/crt1.o`.
    NAME,
    /// `lhs op rhs`.
    BIN_EXPR,
    /// `- ! ~` followed by an operand.
    PREFIX_EXPR,
    /// `cond ? then : else`.
    TERNARY_EXPR,
    PAREN_EXPR,
    /// `FUNC(args)`: an `IDENT` and an `ARG_LIST`.
    CALL_EXPR,
    /// A symbol or section name used as a value or assignment target.
    NAME_REF,
    /// A `NUMBER` or `STRING`.
    LITERAL,
    /// The location counter `.`.
    DOT_EXPR,

    /// `name (attrs) : ORIGIN = expr, LENGTH = expr` inside `MEMORY`.
    MEMORY_REGION,
    /// The parenthesized attribute group of a memory region, e.g. `(rx!w)`.
    MEMORY_ATTRS,
    /// `ORIGIN = expr` (also `org`, `o`).
    ORIGIN_SPEC,
    /// `LENGTH = expr` (also `len`, `l`).
    LENGTH_SPEC,
    /// `name type [FILEHDR] [PHDRS] [AT(expr)] [FLAGS(expr)] ;` inside `PHDRS`.
    PHDR,
    /// `[name] { scopes } [dependency] ;` inside `VERSION`; the name is a
    /// `NAME`, the dependency a `NAME_REF`.
    VERSION_NODE,
    /// An optional `global:` / `local:` label and the patterns under it.
    VERSION_SCOPE,
    /// A symbol pattern: an identifier, glob or quoted string.
    VERSION_PATTERN,
    /// `extern "C++" { scopes } ;` inside a version node.
    VERSION_EXTERN,

    /// Not a kind: the number of kinds. New kinds go above this line.
    #[doc(hidden)]
    __LAST,
}

impl SyntaxKind {
    /// Whitespace and comments, which the parser skips.
    pub fn is_trivia(self) -> bool {
        matches!(self, SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
    }
}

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
        assert!(raw.0 < SyntaxKind::__LAST as u16);
        // SAFETY: `SyntaxKind` is `repr(u16)` with contiguous discriminants
        // from 0 to `__LAST`, and `raw` was just checked to be below it.
        unsafe { std::mem::transmute::<u16, SyntaxKind>(raw.0) }
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<LinkerScriptLang>;
pub type SyntaxToken = rowan::SyntaxToken<LinkerScriptLang>;
pub type SyntaxElement = rowan::SyntaxElement<LinkerScriptLang>;

#[cfg(test)]
mod tests {
    use super::*;
    use rowan::Language;

    #[test]
    fn every_kind_round_trips_through_raw() {
        for raw in 0..SyntaxKind::__LAST as u16 {
            let kind = LinkerScriptLang::kind_from_raw(rowan::SyntaxKind(raw));
            assert_eq!(LinkerScriptLang::kind_to_raw(kind).0, raw);
        }
        assert_eq!(
            LinkerScriptLang::kind_from_raw(SyntaxKind::NAME.into()),
            SyntaxKind::NAME
        );
    }

    #[test]
    #[should_panic]
    fn out_of_range_raw_kind_is_rejected() {
        LinkerScriptLang::kind_from_raw(rowan::SyntaxKind(SyntaxKind::__LAST as u16));
    }
}
