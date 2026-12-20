//! Folding ranges: blocks and comments that span several lines.

use syntax::{SyntaxKind, SyntaxNode};

use crate::{Analysis, FileId, TextRange, TextSize};

use SyntaxKind::*;

/// The ranges of `file` that can be folded, sorted by start: each `{ ... }`
/// block from its `{` to its `}` (to its last token if it was left
/// unclosed), and each block comment, if it spans several lines.
pub fn folding_ranges(an: &Analysis, file: FileId) -> Vec<TextRange> {
    let text = an.file_text(file);
    let root = an.parse(file).syntax_node();
    let mut ranges = Vec::new();
    // The braces of a block are tokens of the same node, the block's.
    for node in root.descendants() {
        let mut open = Vec::new();
        for token in node.children_with_tokens().filter_map(|e| e.into_token()) {
            match token.kind() {
                L_CURLY => open.push(token.text_range().start()),
                R_CURLY => {
                    if let Some(start) = open.pop() {
                        ranges.push(TextRange::new(start, token.text_range().end()));
                    }
                }
                COMMENT => ranges.push(token.text_range()),
                _ => {}
            }
        }
        if !open.is_empty() {
            let end = last_token_end(&node);
            ranges.extend(open.into_iter().map(|start| TextRange::new(start, end)));
        }
    }
    ranges.retain(|&range| text[range].contains('\n'));
    ranges.sort_by_key(|range| range.start());
    ranges
}

/// Where the last token of `node` that is no trivia ends.
fn last_token_end(node: &SyntaxNode) -> TextSize {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .last()
        .map_or(node.text_range().end(), |t| t.text_range().end())
}
