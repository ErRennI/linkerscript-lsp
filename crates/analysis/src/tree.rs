//! Finding the token at an offset of a syntax tree, and the nodes and the
//! kinds of elements of its green tree, which a walk over it sees without
//! making a node or token handle for each.
//!
//! rowan's `token_at_offset` looks at every child of each node on its way
//! down, so each lookup costs as much as the root has children: thousands
//! in a large script, where a lookup for each definition made diagnostics
//! quadratic. These find the same tokens by a binary search among the
//! children of each node.

use rowan::GreenNodeData;
use syntax::{NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize};

/// The kind of a node or token of the green tree, which a walk over it
/// sees without making a node or token handle.
pub(crate) fn kind_of(raw: rowan::SyntaxKind) -> SyntaxKind {
    <syntax::LinkerScriptLang as rowan::Language>::kind_from_raw(raw)
}

/// The nodes of the tree `root` that are not empty and that `wanted`
/// takes (given their green nodes), in preorder, `root` included. They
/// are found in the green tree, which makes no handle for each node it
/// walks, as `SyntaxNode::descendants` does; a handle is made for each
/// node found, from the root down.
pub(crate) fn nodes_where(
    root: &SyntaxNode,
    wanted: impl Fn(&GreenNodeData) -> bool,
) -> Vec<SyntaxNode> {
    let mut found = Vec::new();
    let green = root.green();
    if !root.text_range().is_empty() && wanted(&green) {
        found.push(root.clone());
    }
    // The ranges of the nodes from below the root down to the one being
    // walked, and the children left to walk of each node from the root
    // down, with where the next of them starts.
    let mut path: Vec<TextRange> = Vec::new();
    let mut stack = vec![(green.children(), root.text_range().start())];
    while let Some((children, start)) = stack.last_mut() {
        let Some(child) = children.next() else {
            stack.pop();
            path.pop();
            continue;
        };
        let range = TextRange::at(*start, child.text_len());
        *start = range.end();
        let NodeOrToken::Node(node) = child else {
            continue;
        };
        path.push(range);
        stack.push((node.children(), range.start()));
        if !range.is_empty() && wanted(node) {
            // Each range of the path is that of a child of the node before,
            // which no other child holds: none of them is empty, as they
            // hold the range of the node found.
            let mut found_node = root.clone();
            for &range in &path {
                found_node = match found_node.child_or_token_at_range(range) {
                    Some(NodeOrToken::Node(child)) => child,
                    _ => unreachable!("the path is one of nodes of the tree"),
                };
            }
            found.push(found_node);
        }
    }
    found
}

/// The text of the first token of `node`, as `SyntaxNode::first_token`
/// finds it, in the green tree.
pub(crate) fn first_token_text(node: &GreenNodeData) -> Option<&str> {
    let mut first = node;
    loop {
        match first.children().next()? {
            NodeOrToken::Node(child) => first = child,
            NodeOrToken::Token(token) => return Some(token.text()),
        }
    }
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
