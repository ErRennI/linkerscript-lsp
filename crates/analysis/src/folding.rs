//! Folding ranges: blocks and comments that span several lines.

use rowan::GreenNodeData;
use syntax::{NodeOrToken, SyntaxKind};

use crate::tree::kind_of;
use crate::{Analysis, FileId, TextRange, TextSize};

use SyntaxKind::*;

/// The ranges of `file` that can be folded, sorted by start: each `{ ... }`
/// block from its `{` to its `}` (to its last token if it was left
/// unclosed), and each block comment, if it spans several lines.
pub fn folding_ranges(an: &Analysis, file: FileId) -> Vec<TextRange> {
    let text = an.file_text(file);
    let root = an.parse(file).syntax_node();
    let mut ranges = Vec::new();
    // The nodes in preorder, as `descendants` goes, but over the green
    // tree, which makes no handle for each node: the children left to walk
    // of each node, with where the next of them starts.
    let green = root.green();
    let start = root.text_range().start();
    node_ranges(&green, start, &mut ranges);
    let mut stack = vec![(green.children(), start)];
    while let Some((children, start)) = stack.last_mut() {
        let Some(child) = children.next() else {
            stack.pop();
            continue;
        };
        let child_start = *start;
        *start += child.text_len();
        if let NodeOrToken::Node(node) = child {
            node_ranges(node, child_start, &mut ranges);
            stack.push((node.children(), child_start));
        }
    }
    ranges.retain(|&range| text[range].contains(['\n', '\r']));
    ranges.sort_by_key(|range| range.start());
    ranges
}

/// Pushes the ranges of the blocks and comments of `node`, which starts at
/// `start`, to `ranges`. The braces of a block are tokens of the same node,
/// the block's.
fn node_ranges(node: &GreenNodeData, start: TextSize, ranges: &mut Vec<TextRange>) {
    let mut open = Vec::new();
    let mut offset = start;
    for child in node.children() {
        let range = TextRange::at(offset, child.text_len());
        offset = range.end();
        let NodeOrToken::Token(token) = child else {
            continue;
        };
        match kind_of(token.kind()) {
            L_CURLY => open.push(range.start()),
            R_CURLY => {
                if let Some(start) = open.pop() {
                    ranges.push(TextRange::new(start, range.end()));
                }
            }
            COMMENT => ranges.push(range),
            _ => {}
        }
    }
    if !open.is_empty() {
        let end = last_token_end(node, start);
        ranges.extend(open.into_iter().map(|start| TextRange::new(start, end)));
    }
}

/// Where the last token of `node`, which starts at `start`, that is no
/// trivia ends; where `node` ends if it has none.
fn last_token_end(node: &GreenNodeData, start: TextSize) -> TextSize {
    let node_end = start + node.text_len();
    // The children left to look at, from the last, of each node on the way
    // down, with where the next of them ends.
    let mut stack = vec![(node.children().rev(), node_end)];
    while let Some((children, end)) = stack.last_mut() {
        let Some(child) = children.next() else {
            stack.pop();
            continue;
        };
        let child_end = *end;
        *end -= child.text_len();
        match child {
            NodeOrToken::Token(token) => {
                if !kind_of(token.kind()).is_trivia() {
                    return child_end;
                }
            }
            NodeOrToken::Node(node) => stack.push((node.children().rev(), child_end)),
        }
    }
    node_end
}
