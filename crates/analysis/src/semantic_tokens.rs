//! Semantic tokens: what each name, keyword, literal, comment and operator
//! of a file is, for highlighting.

use std::collections::HashMap;

use syntax::{NodeOrToken, SyntaxKind};

use crate::docs::{self, DocKind};
use crate::tree::{first_token_text, kind_of};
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
    let root = an.parse(file).syntax_node();
    let mut tokens = Vec::new();
    // Whether to walk into a node of `kind` at `range`, whose first token
    // is of the kind `first` gives: not into patterns, names, name
    // references, or non-expression literals (`ASCIZ` text and `ASSERT`
    // messages).
    let walk_into = |tokens: &mut Vec<(TextRange, TokenType)>,
                     kind: SyntaxKind,
                     range: TextRange,
                     non_expr_literal: bool,
                     first: &dyn Fn() -> Option<SyntaxKind>| match kind {
        FILE_PATTERN | SECTION_PATTERN | VERSION_PATTERN => false,
        NAME | NAME_REF => {
            if let Some(ty) = name_type(kind, first(), range, &names) {
                push_lines(tokens, range, &text[range], ty);
            }
            false
        }
        LITERAL if non_expr_literal => {
            if first() == Some(STRING) {
                push_lines(tokens, range, &text[range], TokenType::String);
            }
            false
        }
        _ => true,
    };
    // A walk over the elements in preorder, as `preorder_with_tokens` goes,
    // but over the green tree, which makes no handle for each element: the
    // children left to walk of each node, with where the next of them
    // starts, the kind of the node, and whether we are inside an `ASSERT`
    // message argument.
    let green = root.green();
    let mut stack = Vec::new();
    if walk_into(&mut tokens, root.kind(), root.text_range(), false, &|| {
        root.first_token().map(|t| t.kind())
    }) {
        stack.push((
            green.children(),
            root.text_range().start(),
            root.kind(),
            false,
            false,
            false,
        ));
    }
    while let Some((children, start, parent, parent_is_assert, is_assert_args, seen_comma)) =
        stack.last_mut()
    {
        let Some(child) = children.next() else {
            stack.pop();
            continue;
        };
        let range = TextRange::at(*start, child.text_len());
        *start = range.end();
        let parent = *parent;
        let parent_is_assert = *parent_is_assert;
        let in_assert_message = *is_assert_args && *seen_comma;
        match child {
            NodeOrToken::Node(node) => {
                let kind = kind_of(node.kind());
                // The kind of the first token, as `SyntaxNode::first_token`
                // finds it.
                let first = || {
                    let mut first = node;
                    loop {
                        match first.children().next()? {
                            NodeOrToken::Node(child) => first = child,
                            NodeOrToken::Token(token) => return Some(kind_of(token.kind())),
                        }
                    }
                };
                let non_expr_literal =
                    kind == LITERAL && (parent == ASCIZ_CMD || in_assert_message);
                if walk_into(&mut tokens, kind, range, non_expr_literal, &first) {
                    let is_assert_node = kind == ASSERT_CMD
                        || (kind == CALL_EXPR && first_token_text(node) == Some("ASSERT"));
                    let child_is_assert_args = kind == ARG_LIST && parent_is_assert;
                    stack.push((
                        node.children(),
                        range.start(),
                        kind,
                        is_assert_node,
                        child_is_assert_args,
                        false,
                    ));
                }
            }
            NodeOrToken::Token(token) => {
                let kind = kind_of(token.kind());
                if *is_assert_args && kind == COMMA {
                    *seen_comma = true;
                }
                if let Some(ty) = token_type(kind, token.text(), parent) {
                    push_lines(&mut tokens, range, token.text(), ty);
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
///
/// The node is of `kind`, at `range`, and its first token, if any, of
/// `first`.
fn name_type(
    kind: SyntaxKind,
    first: Option<SyntaxKind>,
    range: TextRange,
    names: &HashMap<TextRange, DefKind>,
) -> Option<TokenType> {
    if let Some(&kind) = names.get(&range) {
        return def_type(kind);
    }
    if first == Some(STRING) {
        return Some(TokenType::String);
    }
    (kind == NAME_REF).then_some(TokenType::Keyword)
}

/// The type of a token outside names and patterns: one of `kind` and
/// `text`, in a node of the kind `parent`.
fn token_type(kind: SyntaxKind, text: &str, parent: SyntaxKind) -> Option<TokenType> {
    let parent = Some(parent);
    let ty = match kind {
        COMMENT => TokenType::Comment,
        NUMBER => TokenType::Number,
        // Quoted names are `NAME`s and `NAME_REF`s; this is other text,
        // such as the message of `ASSERT`.
        STRING => TokenType::String,
        IDENT => match parent {
            Some(CALL_EXPR) => TokenType::Function,
            Some(DOT_EXPR) => TokenType::Symbol,
            // Words skipped by error recovery (excluding memory attribute letters).
            Some(ERROR_NODE | SCRIPT) | None => {
                return docs::lookup(text)
                    .filter(|d| d.kind != DocKind::MemoryAttr)
                    .map(|_| TokenType::Keyword)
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
/// without the line breaks (`\r\n`, `\n`, or standalone `\r`, matching
/// `LineIndex`); LSP tokens cannot span lines.
fn push_lines(
    tokens: &mut Vec<(TextRange, TokenType)>,
    range: TextRange,
    text: &str,
    ty: TokenType,
) {
    let bytes = text.as_bytes();
    let base = range.start();
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            if i > line_start {
                tokens.push((
                    TextRange::new(
                        base + TextSize::from(line_start as u32),
                        base + TextSize::from(i as u32),
                    ),
                    ty,
                ));
            }
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
            line_start = i;
        } else {
            i += 1;
        }
    }
    if line_start < bytes.len() {
        tokens.push((
            TextRange::new(base + TextSize::from(line_start as u32), range.end()),
            ty,
        ));
    }
}
