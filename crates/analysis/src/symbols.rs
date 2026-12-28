//! The outline of a file and the symbols of the workspace.

use syntax::ast::{Assignment, AstNode, MemoryRegion, OutputSection, OverlaySection, Phdr};
use syntax::{SyntaxKind, SyntaxNode, TextRange};

use crate::{Analysis, DefKind, FileId, FileRange};

/// What a symbol is.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Region,
    Section,
    Symbol,
    Phdr,
    VersionNode,
    /// A block of commands: `MEMORY`, `SECTIONS`, `PHDRS`, `VERSION` or
    /// `OVERLAY`.
    Block,
}

impl From<DefKind> for SymbolKind {
    fn from(kind: DefKind) -> SymbolKind {
        match kind {
            DefKind::Symbol => SymbolKind::Symbol,
            DefKind::Region => SymbolKind::Region,
            DefKind::Section => SymbolKind::Section,
            DefKind::Phdr => SymbolKind::Phdr,
            DefKind::VersionNode => SymbolKind::VersionNode,
        }
    }
}

/// An entry of the outline of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The whole construct.
    pub range: TextRange,
    /// The name (or, for a block, its keyword).
    pub selection_range: TextRange,
    pub children: Vec<DocumentSymbol>,
}

/// The outline of `file`: blocks with their regions, sections, segments
/// and version nodes, and symbol assignments. The tree is walked rather
/// than the top-level items, so that a file included into a block (whose
/// root holds regions or sections directly) has an outline too.
pub fn document_symbols(an: &Analysis, file: FileId) -> Vec<DocumentSymbol> {
    let mut out = Vec::new();
    collect(&an.parse(file).syntax_node(), &mut out);
    out
}

fn collect(parent: &SyntaxNode, out: &mut Vec<DocumentSymbol>) {
    use SyntaxKind::*;
    for node in parent.children() {
        let symbol = match node.kind() {
            MEMORY_CMD | SECTIONS_CMD | PHDRS_CMD | VERSION_CMD | OVERLAY_CMD => block(&node),
            MEMORY_REGION => named(&node, SymbolKind::Region, |n| {
                MemoryRegion::cast(n)?
                    .name()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            REGION_ALIAS_CMD => named(&node, SymbolKind::Region, |n| {
                syntax::ast::RegionAlias::cast(n)?
                    .alias()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            OUTPUT_SECTION => named(&node, SymbolKind::Section, |n| {
                OutputSection::cast(n)?
                    .name()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            OVERLAY_SECTION => named(&node, SymbolKind::Section, |n| {
                OverlaySection::cast(n)?
                    .name()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            PHDR => named(&node, SymbolKind::Phdr, |n| {
                Phdr::cast(n)?
                    .name()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            VERSION_NODE => named(&node, SymbolKind::VersionNode, |n| {
                syntax::ast::VersionNode::cast(n)?
                    .name()
                    .map(|n| (n.text(), n.syntax().text_range()))
            }),
            ASSIGNMENT => assignment(&node),
            // Subtrees that can never hold a `DocumentSymbol` are skipped.
            SECTION_BODY | PROVIDE => {
                collect(&node, out);
                continue;
            }
            _ => continue,
        };
        match symbol {
            Some(mut symbol) => {
                if matches!(symbol.kind, SymbolKind::Block | SymbolKind::Section) {
                    collect(&node, &mut symbol.children);
                }
                out.push(symbol);
            }
            // A block or section without a name of its own: what is inside
            // belongs to the enclosing symbol.
            None if matches!(
                node.kind(),
                MEMORY_CMD
                    | SECTIONS_CMD
                    | PHDRS_CMD
                    | VERSION_CMD
                    | OVERLAY_CMD
                    | OUTPUT_SECTION
                    | OVERLAY_SECTION
            ) =>
            {
                collect(&node, out);
            }
            None => {}
        }
    }
}

/// The range of `node` without the trivia around it.
fn trimmed(node: &SyntaxNode) -> TextRange {
    let significant = |t: &syntax::SyntaxToken| !t.kind().is_trivia();
    let first = std::iter::successors(node.first_token(), |t| t.next_token())
        .take_while(|t| t.text_range().start() < node.text_range().end())
        .find(significant);
    let last = std::iter::successors(node.last_token(), |t| t.prev_token())
        .take_while(|t| t.text_range().end() > node.text_range().start())
        .find(significant);
    match (first, last) {
        (Some(first), Some(last)) => {
            TextRange::new(first.text_range().start(), last.text_range().end())
        }
        _ => node.text_range(),
    }
}

fn block(node: &SyntaxNode) -> Option<DocumentSymbol> {
    let keyword = std::iter::successors(node.first_token(), |t| t.next_token())
        .find(|t| !t.kind().is_trivia())?;
    Some(DocumentSymbol {
        name: keyword.text().to_string(),
        kind: SymbolKind::Block,
        range: trimmed(node),
        selection_range: keyword.text_range(),
        children: Vec::new(),
    })
}

fn named(
    node: &SyntaxNode,
    kind: SymbolKind,
    name: impl Fn(SyntaxNode) -> Option<(String, TextRange)>,
) -> Option<DocumentSymbol> {
    let (text, selection_range) = name(node.clone())?;
    if text.is_empty() {
        return None;
    }
    Some(DocumentSymbol {
        name: text,
        kind,
        range: trimmed(node),
        selection_range,
        children: Vec::new(),
    })
}

fn assignment(node: &SyntaxNode) -> Option<DocumentSymbol> {
    let target = Assignment::cast(node.clone())?.target()?;
    let name = target.text();
    // `. = ...` moves the location counter; it defines nothing.
    if name.is_empty() || name == "." {
        return None;
    }
    let full = match node.parent() {
        Some(p) if p.kind() == SyntaxKind::PROVIDE => p,
        _ => node.clone(),
    };
    Some(DocumentSymbol {
        name,
        kind: SymbolKind::Symbol,
        range: trimmed(&full),
        selection_range: target.syntax().text_range(),
        children: Vec::new(),
    })
}

/// The definitions in all loaded files whose name contains `query`,
/// ignoring case; every definition once, in file and document order.
pub fn workspace_symbols(an: &Analysis, query: &str) -> Vec<(String, SymbolKind, FileRange)> {
    let query = query.to_lowercase();
    let mut found = Vec::new();
    for file in an.files() {
        let model = an.model(file);
        found.extend(
            model
                .defs()
                .iter()
                .filter(|d| d.file == file && d.name.to_lowercase().contains(&query))
                .map(|d| {
                    (
                        d.name.clone(),
                        SymbolKind::from(d.kind),
                        FileRange {
                            file,
                            range: d.name_range,
                        },
                    )
                }),
        );
    }
    found
}
