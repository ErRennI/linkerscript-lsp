//! Inlay hints: where each memory region ends.

use syntax::ast::{AstNode, MemoryRegion};
use syntax::SyntaxKind;

use crate::tree::{kind_of, nodes_where};
use crate::{region_bounds, Analysis, FileId, TextSize};

/// A label shown in the text at `offset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHint {
    pub offset: TextSize,
    pub label: String,
}

/// A hint after each memory region of `file` whose bounds are known, with
/// the address it ends at.
pub fn inlay_hints(an: &Analysis, file: FileId) -> Vec<InlayHint> {
    let root = an.parse(file).syntax_node();
    // A region that is empty holds no token (no token is empty), so it
    // gets no hint: those that are not empty are all to look at.
    let regions = nodes_where(&root, |node| {
        kind_of(node.kind()) == SyntaxKind::MEMORY_REGION
    });
    regions
        .into_iter()
        .filter_map(MemoryRegion::cast)
        .filter_map(|region| {
            let name = region.name()?.text();
            let (origin, length) = region_bounds(an, file, &name)?;
            let end = origin.checked_add(length)?;
            let last = region
                .syntax()
                .descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| !t.kind().is_trivia())
                .last()?;
            Some(InlayHint {
                offset: last.text_range().end(),
                label: format!("→ end {end:#x}"),
            })
        })
        .collect()
}
