//! Syntax tree, lexer and parser for GNU ld linker scripts.

pub mod ast;
mod grammar;
mod kind;
mod lexer;
mod parser;

pub use kind::{LinkerScriptLang, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use lexer::{lex, Token};
pub use rowan::{TextRange, TextSize};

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
}

impl Parse {
    pub fn syntax_node(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// Errors sorted by start offset.
    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }
}

/// Parses `text` into a tree whose text is exactly `text`. Never panics.
pub fn parse(text: &str) -> Parse {
    let tokens = lex(text);
    let mut p = parser::Parser::new(text, &tokens);
    grammar::script(&mut p);
    let (green, errors) = parser::build_tree(text, &tokens, p.finish());
    Parse { green, errors }
}
