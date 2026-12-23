//! Syntax kinds and the `rowan` language binding.

/// Kinds of tokens and tree nodes.
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum SyntaxKind {
    WHITESPACE,
    /// `/* ... */`, or `#` up to the end of the line.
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
    /// Characters that start no token, such as `@` or a byte order mark.
    /// GNU ld skips them with a warning, so they are trivia.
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
    /// `a op b op c ...`: operands and binary operators of one precedence,
    /// applied from left to right.
    BIN_EXPR,
    /// `- + ! ~` followed by an operand.
    PREFIX_EXPR,
    /// `cond ? then : else`.
    TERNARY_EXPR,
    PAREN_EXPR,
    /// `FUNC(args)`: an `IDENT` and an `ARG_LIST`.
    CALL_EXPR,
    /// A symbol or section name, which may be quoted, used as a value or
    /// assignment target.
    NAME_REF,
    /// A `NUMBER`, or the quoted message of `ASSERT`.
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

    /// `name [addr] [(type)] : [attributes] { body } [>region] [AT>region]
    /// [:phdr...] [=fill]` inside `SECTIONS`; the name is a `NAME`.
    OUTPUT_SECTION,
    /// The address expression before an output section's `:`.
    SECTION_ADDR,
    /// `(NOLOAD)`, `(DSECT)`, `(COPY)`, `(INFO)`, `(OVERLAY)`, `(READONLY)`,
    /// `(TYPE = expr)` or `(READONLY (TYPE = expr))`.
    SECTION_TYPE,
    /// `AT(expr)`: the load address of an output section or overlay.
    AT_LMA,
    /// `ALIGN(expr)` after an output section's `:`.
    ALIGN_SPEC,
    ALIGN_WITH_INPUT,
    /// `SUBALIGN(expr)`.
    SUBALIGN_SPEC,
    /// `ONLY_IF_RO`, `ONLY_IF_RW` or `SPECIAL`.
    SECTION_CONSTRAINT,
    /// `{ statements and input section descriptions }` of an output or
    /// overlay section.
    SECTION_BODY,
    /// `>region`: a `NAME_REF` to the memory region a section is placed in.
    REGION_REF,
    /// `AT>region`: a `NAME_REF` to the memory region of a section's load address.
    LMA_REGION_REF,
    /// `:phdr`: a `NAME_REF` to a segment.
    PHDR_REF,
    /// `=expr` after a section's body: the fill pattern.
    FILL_EXPR,
    /// `[INPUT_SECTION_FLAGS(...)] [EXCLUDE_FILE(...)] file [(sections)]`.
    INPUT_SECTION,
    /// A file name pattern such as `*`, `foo-bar.o` or `libc.a:printf.o`.
    FILE_PATTERN,
    /// A section name pattern such as `.text.*` or `COMMON`.
    SECTION_PATTERN,
    /// `INPUT_SECTION_FLAGS(flag & !flag ...)`.
    INPUT_SECTION_FLAGS,
    /// `EXCLUDE_FILE(file patterns)`, applying to the pattern after it.
    EXCLUDE_FILE,
    /// The parenthesized section patterns of an input section description.
    SECTION_PATTERN_LIST,
    /// `SORT_BY_NAME(...)`, `SORT_BY_ALIGNMENT(...)`, `SORT_BY_INIT_PRIORITY(...)`,
    /// `SORT_NONE(...)`, `SORT(...)` or `REVERSE(...)` around patterns; may nest.
    SORT_SPEC,
    /// `KEEP(input section descriptions)`.
    KEEP,
    /// `BYTE(expr)`, `SHORT(expr)`, `LONG(expr)`, `QUAD(expr)` or `SQUAD(expr)`.
    DATA_CMD,
    /// `FILL(expr)`.
    FILL_CMD,
    CREATE_OBJECT_SYMBOLS,
    CONSTRUCTORS,
    /// `LINKER_VERSION` in a section body, which places the version of the
    /// linker there as a string.
    LINKER_VERSION,
    /// `ASCIZ "text"` in a section body; the text is a `LITERAL`.
    ASCIZ_CMD,
    /// `OVERLAY [start] : [NOCROSSREFS] [AT(lma)] { overlay sections } ...`.
    OVERLAY_CMD,
    /// `name { body } [:phdr...] [=fill]` inside `OVERLAY`; the name is a `NAME`.
    OVERLAY_SECTION,

    /// Not a kind: the number of kinds. New kinds go above this line.
    #[doc(hidden)]
    __LAST,
}

impl SyntaxKind {
    /// Whitespace, comments and invalid characters, which the parser skips.
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            SyntaxKind::WHITESPACE | SyntaxKind::COMMENT | SyntaxKind::ERROR
        )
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
