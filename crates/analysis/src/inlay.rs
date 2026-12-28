//! Inlay hints: where each memory region ends.

use syntax::ast::{AstNode, MemoryRegion};
use syntax::SyntaxKind;

use crate::eval::Evaluator;
use crate::tree::{kind_of, nodes_where};
use crate::{Analysis, FileId, TextSize};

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
    if regions.is_empty() {
        return Vec::new();
    }
    let mut evaluator = Evaluator::new(an, file);
    regions
        .into_iter()
        .filter_map(MemoryRegion::cast)
        .filter_map(|region| {
            let origin = evaluator.eval(&region.origin()?)?;
            let length = evaluator.eval(&region.length()?)?;
            let end = origin.checked_add(length)?;
            let start = region.syntax().text_range().start();
            let last = std::iter::successors(region.syntax().last_token(), |t| t.prev_token())
                .take_while(|t| t.text_range().end() > start)
                .find(|t| !t.kind().is_trivia())?;
            Some(InlayHint {
                offset: last.text_range().end(),
                label: format!("→ end {end:#x}"),
            })
        })
        .collect()
}
