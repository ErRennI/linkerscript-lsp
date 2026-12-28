//! Syntax tree, lexer and parser for GNU ld linker scripts.

pub mod ast;
mod grammar;
mod green;
mod kind;
mod lexer;
mod parser;

pub use grammar::ASSIGN_OPS;
pub use kind::{LinkerScriptLang, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use lexer::{lex, Token};
pub use rowan::{NodeOrToken, TextRange, TextSize, WalkEvent};

/// A syntax error and the text range it applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub range: TextRange,
}

/// A lossless syntax tree together with the syntax errors found.
#[derive(Clone, Debug)]
pub struct Parse {
    green: rowan::GreenNode,
    errors: Vec<SyntaxError>,
    invalid_chars: Vec<TextRange>,
    assignments_read_as_files: Vec<TextRange>,
}

impl Parse {
    pub fn syntax_node(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// Errors sorted by start offset.
    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }

    /// The runs of characters that start no token, such as `@` or a byte
    /// order mark, in order. GNU ld skips them with a warning ("ignoring
    /// invalid character"), and so does the parser: they are no errors.
    pub fn invalid_chars(&self) -> &[TextRange] {
        &self.invalid_chars
    }

    /// Where an output section body holds what reads as an assignment in
    /// commands, such as `_etext=.;`, but GNU ld reads input file names, in
    /// order: each range runs from the first name to the `;` (excluded).
    pub fn assignments_read_as_files(&self) -> &[TextRange] {
        &self.assignments_read_as_files
    }
}

/// What a file is parsed as: a whole script, or the inside of the block
/// that `INCLUDE`s it, where GNU ld reads the included text.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FragmentKind {
    /// A whole script, or a file included at the top level.
    Script,
    /// Memory regions, included in `MEMORY { }`.
    MemoryBody,
    /// Output sections and statements, included in `SECTIONS { }`.
    SectionsBody,
    /// Input section descriptions and statements, included in the `{ }` of
    /// an output section.
    OutputSectionBody,
}

/// Whether `word` is the keyword of a top-level command, such as
/// `SECTIONS`, `ENTRY` or `INCLUDE` (case-sensitive, as GNU ld keywords
/// are).
pub fn is_top_level_keyword(word: &str) -> bool {
    grammar::is_top_level_keyword(word)
}

/// Whether `word` is a keyword in GNU ld's `SCRIPT` lexer state (commands,
/// memory regions, output section names, `>`/`AT>`/`:` targets, etc.).
pub fn is_script_keyword(word: &str) -> bool {
    grammar::is_script_keyword(word)
}

/// Whether `word` is a keyword in GNU ld's `EXPRESSION` lexer state.
pub fn is_expression_keyword(word: &str) -> bool {
    grammar::is_expression_keyword(word)
}

/// Whether `word` is a keyword in GNU ld's `WILD` lexer state (inside output
/// section bodies).
pub fn is_wild_keyword(word: &str) -> bool {
    grammar::is_wild_keyword(word)
}

/// Parses `text` into a tree whose text is exactly `text`. Never panics.
pub fn parse(text: &str) -> Parse {
    parse_fragment(text, FragmentKind::Script)
}

/// Parses `text` as a file included in `kind`. The root is a `SCRIPT` node
/// holding what the block would hold inside its braces. Never panics.
pub fn parse_fragment(text: &str, kind: FragmentKind) -> Parse {
    let mut p = parser::Parser::new(text);
    grammar::fragment(&mut p, kind);
    let (events, tokens, errors, assignments_read_as_files) = p.finish();
    let built = parser::build_tree(text, &tokens, events, errors);
    Parse {
        green: built.green,
        errors: built.errors,
        invalid_chars: built.invalid_chars,
        assignments_read_as_files,
    }
}
