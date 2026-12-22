//! Semantic tokens: what each name, keyword, literal, comment and operator
//! of a file is, for highlighting.

use std::collections::HashMap;

use syntax::{NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, WalkEvent};

use crate::docs;
use crate::{Analysis, DefKind, FileId, TextRange, TextSize};

use SyntaxKind::*;

/// The type of a semantic token. The LSP legend lists them in this order,
/// so `ty as u32` is the index of `ty` in it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TokenType {
    /// A command or other keyword, such as `SECTIONS`, `KEEP`, `NOLOAD` or
    /// a memory region attribute.
    Keyword,
    /// The function of a call in an expression, such as `ALIGN(4)`.
    Function,
    /// A memory region.
    Region,
    /// An output section.
    Section,
    /// A symbol, or the location counter `.`.
    Symbol,
    Number,
    String,
    Comment,
    Operator,
    /// A segment of `PHDRS`.
    Phdr,
}

/// The semantic tokens of `file`, sorted and disjoint, each within one
/// line (a comment or string on several lines gives one token per line).
/// File and section name patterns are left out: their parts are no names.
pub fn semantic_tokens(an: &Analysis, file: FileId) -> Vec<(TextRange, TokenType)> {
    let model = an.model(file);
    // What the name at each range of `file` is, as the model knows it;
    // made as large as it gets at once, rather than grown step by step.
    let mut names: HashMap<TextRange, DefKind> =
        HashMap::with_capacity(model.defs().len() + model.refs().len());
    names.extend(
        model
            .defs()
            .iter()
            .filter(|d| d.file == file)
            .map(|d| (d.name_range, d.kind))
            .chain(
                model
                    .refs()
                    .iter()
                    .filter(|r| r.file == file)
                    .map(|r| (r.range, r.kind)),
            ),
    );
    let text = an.file_text(file);
    let mut tokens = Vec::new();
    let mut preorder = an.parse(file).syntax_node().preorder_with_tokens();
    while let Some(event) = preorder.next() {
        let WalkEvent::Enter(element) = event else {
            continue;
        };
        match element {
            NodeOrToken::Node(node) => match node.kind() {
                FILE_PATTERN | SECTION_PATTERN | VERSION_PATTERN => preorder.skip_subtree(),
                NAME | NAME_REF => {
                    if let Some(ty) = name_type(&node, &names) {
                        let range = node.text_range();
                        push_lines(&mut tokens, range, &text[range], ty);
                    }
                    preorder.skip_subtree();
                }
                _ => {}
            },
            NodeOrToken::Token(token) => {
                if let Some(ty) = token_type(&token) {
                    push_lines(&mut tokens, token.text_range(), token.text(), ty);
                }
            }
        }
    }
    tokens
}

/// The type of a name the model knows as `kind`; `None` for version nodes.
fn def_type(kind: DefKind) -> Option<TokenType> {
    match kind {
        DefKind::Symbol => Some(TokenType::Symbol),
        DefKind::Region => Some(TokenType::Region),
        DefKind::Section => Some(TokenType::Section),
        DefKind::Phdr => Some(TokenType::Phdr),
        DefKind::VersionNode => None,
    }
}

/// The type of a `NAME` or `NAME_REF`: what the model knows it as. Any
/// other quoted name, such as a file name or the segment name in
/// `SEGMENT_START("text-segment", ...)`, is a string. An unquoted
/// `NAME_REF` the model does not know, such as `MAXPAGESIZE` in
/// `CONSTANT(...)`, `SIZEOF_HEADERS` or `NONE` in `:NONE`, is a keyword;
/// an unquoted `NAME` is nothing.
fn name_type(node: &SyntaxNode, names: &HashMap<TextRange, DefKind>) -> Option<TokenType> {
    if let Some(&kind) = names.get(&node.text_range()) {
        return def_type(kind);
    }
    if node.first_token().is_some_and(|t| t.kind() == STRING) {
        return Some(TokenType::String);
    }
    (node.kind() == NAME_REF).then_some(TokenType::Keyword)
}

/// The type of a token outside names and patterns.
fn token_type(token: &SyntaxToken) -> Option<TokenType> {
    let parent = token.parent().map(|p| p.kind());
    let ty = match token.kind() {
        COMMENT => TokenType::Comment,
        NUMBER => TokenType::Number,
        // Quoted names are `NAME`s and `NAME_REF`s; this is other text,
        // such as the message of `ASSERT`.
        STRING => TokenType::String,
        IDENT => match parent {
            Some(CALL_EXPR) => TokenType::Function,
            Some(DOT_EXPR) => TokenType::Symbol,
            // Words skipped by error recovery.
            Some(ERROR_NODE | SCRIPT) | None => {
                return docs::lookup(token.text()).map(|_| TokenType::Keyword)
            }
            // Outside names, patterns and literals, every word is a keyword.
            Some(_) => TokenType::Keyword,
        },
        BANG if parent == Some(MEMORY_ATTRS) => TokenType::Keyword,
        // The `:` of a section, a memory region or a `global:` label is
        // punctuation.
        COLON if parent == Some(TERNARY_EXPR) => TokenType::Operator,
        kind if is_operator(kind) => TokenType::Operator,
        _ => return None,
    };
    Some(ty)
}

fn is_operator(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        EQ | PLUS_EQ
            | MINUS_EQ
            | STAR_EQ
            | SLASH_EQ
            | SHL_EQ
            | SHR_EQ
            | AMP_EQ
            | PIPE_EQ
            | CARET_EQ
            | PLUS
            | MINUS
            | STAR
            | SLASH
            | PERCENT
            | SHL
            | SHR
            | AMP
            | AMP2
            | PIPE
            | PIPE2
            | CARET
            | TILDE
            | BANG
            | EQ2
            | NEQ
            | LT
            | GT
            | LTEQ
            | GTEQ
            | QUESTION
    )
}

/// Pushes a token of type `ty` for each line of `text`, which is at `range`,
/// without the line breaks; LSP tokens cannot span lines.
fn push_lines(
    tokens: &mut Vec<(TextRange, TokenType)>,
    range: TextRange,
    text: &str,
    ty: TokenType,
) {
    let mut start = range.start();
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        if !content.is_empty() {
            tokens.push((TextRange::at(start, TextSize::of(content)), ty));
        }
        start += TextSize::of(line);
    }
}
