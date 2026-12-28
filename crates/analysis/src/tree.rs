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
    // walked, with a lazily materialized handle for each so shared ancestors
    // are built at most once; and the children left to walk of each node from
    // the root down, with where the next of them starts.
    let mut path: Vec<(TextRange, Option<SyntaxNode>)> = Vec::new();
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
        path.push((range, None));
        stack.push((node.children(), range.start()));
        if !range.is_empty() && wanted(node) {
            // Materialize only the unbuilt suffix of `path`, from the deepest
            // ancestor already built (or `root`). Each range of the path is
            // that of a non-empty child of the node before.
            let mut base = path.len();
            while base > 0 && path[base - 1].1.is_none() {
                base -= 1;
            }
            let mut found_node = if base == 0 {
                root.clone()
            } else {
                path[base - 1].1.clone().expect("checked Some above")
            };
            for (step_range, slot) in &mut path[base..] {
                found_node = match found_node.child_or_token_at_range(*step_range) {
                    Some(NodeOrToken::Node(child)) => child,
                    _ => unreachable!("the path is one of nodes of the tree"),
                };
                *slot = Some(found_node.clone());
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

/// Whether `kind` is that of an expression node.
pub(crate) fn is_expression(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        LITERAL
            | NAME_REF
            | DOT_EXPR
            | PAREN_EXPR
            | PREFIX_EXPR
            | BIN_EXPR
            | TERNARY_EXPR
            | CALL_EXPR
    )
}

/// The innermost node covering `range`.
pub(crate) fn node_covering(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let element = root.covering_element(range);
    match element.as_node() {
        Some(node) => Some(node.clone()),
        None => element.as_token()?.parent(),
    }
}
