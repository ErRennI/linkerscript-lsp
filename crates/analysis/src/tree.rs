//! Finding the token at an offset of a syntax tree, and the kinds of the
//! elements of a green tree.
//!
//! rowan's `token_at_offset` looks at every child of each node on its way
//! down, so each lookup costs as much as the root has children: thousands
//! in a large script, where a lookup for each definition made diagnostics
//! quadratic. These find the same tokens by a binary search among the
//! children of each node.

use syntax::{SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize};

/// The kind of a node or token of the green tree, which a walk over it
/// sees without making a node or token handle.
pub(crate) fn kind_of(raw: rowan::SyntaxKind) -> SyntaxKind {
    <syntax::LinkerScriptLang as rowan::Language>::kind_from_raw(raw)
}

/// What `node.token_at_offset(offset).left_biased()` gives: the token that
/// holds the character before `offset`, or at the start of `node` its first
/// token; `None` if `node` is empty. Panics, as that does, if `offset` is
/// not in `node`.
pub(crate) fn left_token_at(node: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    let range = in_range(node, offset);
    if range.is_empty() {
        return None;
    }
    let byte = if offset == range.start() {
        offset
    } else {
        offset - TextSize::from(1)
    };
    token_holding(node, byte)
}

/// What `node.token_at_offset(offset).right_biased()` gives: the token that
/// holds the character at `offset`, or at the end of `node` its last token;
/// `None` if `node` is empty. Panics, as that does, if `offset` is not in
/// `node`.
pub(crate) fn right_token_at(node: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    let range = in_range(node, offset);
    if range.is_empty() {
        return None;
    }
    let byte = if offset == range.end() {
        offset - TextSize::from(1)
    } else {
        offset
    };
    token_holding(node, byte)
}

/// The range of `node`, which must hold `offset`.
fn in_range(node: &SyntaxNode, offset: TextSize) -> TextRange {
    let range = node.text_range();
    assert!(
        range.start() <= offset && offset <= range.end(),
        "Bad offset: range {range:?} offset {offset:?}"
    );
    range
}

/// The token that holds the byte at `offset`, which is in `node`: tokens
/// are never empty, so one holds each byte, and `covering_element` goes
/// down to it.
fn token_holding(node: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    node.covering_element(TextRange::at(offset, TextSize::from(1)))
        .into_token()
}
