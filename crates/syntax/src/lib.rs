//! Syntax tree and lexer for GNU ld linker scripts.

mod kind;
mod lexer;

pub use kind::{LinkerScriptLang, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use lexer::{lex, Token};
