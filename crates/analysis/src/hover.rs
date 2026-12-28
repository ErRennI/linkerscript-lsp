//! Hover: documentation of keywords, definitions and values of names, and
//! computed values of expressions.

use syntax::ast::{AstNode, CallExpr, Expr, MemoryRegion, OutputSection, RegionAlias};
use syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use crate::docs::{self, DocKind};
use crate::eval::symbol_value;
use crate::known_symbols::lookup_known;
use crate::model::{assignment_of, defining_node};
use crate::tree::{left_token_at, right_token_at};
use crate::{eval, region_bounds, Analysis, Def, DefKind, FileId, TextRange, TextSize};

use SyntaxKind::*;

/// What hovering a token shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverResult {
    /// The token (or, for an `INCLUDE` path, the path) hovered.
    pub range: TextRange,
    pub markdown: String,
}

/// How many definitions of one name are shown.
const MAX_SHOWN_DEFS: usize = 5;

/// The hover of the token at `offset` in `file`; `None` on trivia and on
/// what has nothing to show.
pub fn hover(an: &Analysis, file: FileId, offset: TextSize) -> Option<HoverResult> {
    let root = an.parse(file).syntax_node();
    if offset > root.text_range().end() {
        return None;
    }
    if let Some(result) = memory_attr_bang_at(&root, offset) {
        return Some(result);
    }
    let token = token_at(&root, offset)?;

    if let Some(result) = include_hover(an, file, &token) {
        return Some(result);
    }
    if let Some(result) = memory_attr_hover(&token, offset) {
        return Some(result);
    }
    let glued = glued_name_range(&token);
    let range = glued.unwrap_or_else(|| token.text_range());
    let model = an.model(file);
    let markdown = if let Some(def) = model.def_at(file, range.start()) {
        name_hover(an, file, def.kind, &def.name)
    } else if let Some(r) = model.ref_at(file, range.start()) {
        name_hover(an, file, r.kind, &r.name)
    } else if let Some(doc) = keyword_doc(&token).filter(|_| glued.is_none()) {
        Some(format_doc(doc))
    } else {
        value_hover(an, file, &token)
    }?;
    Some(HoverResult { range, markdown })
}

fn format_doc(doc: &docs::KeywordDoc) -> String {
    format!("```ld\n{}\n```\n\n{}", doc.signature, doc.doc)
}

/// Hover on `!` inside `MEMORY_ATTRS` when `offset` points directly at `!`
/// (e.g. `r!w` at the `!`, where `token_at` would otherwise prefer the
/// adjacent word `r`).
fn memory_attr_bang_at(root: &SyntaxNode, offset: TextSize) -> Option<HoverResult> {
    if offset >= root.text_range().end() {
        return None;
    }
    let right = right_token_at(root, offset)?;
    if right.kind() == BANG
        && right.text_range().start() == offset
        && right.parent_ancestors().any(|n| n.kind() == MEMORY_ATTRS)
    {
        let doc = docs::lookup("!")?;
        return Some(HoverResult {
            range: right.text_range(),
            markdown: format_doc(doc),
        });
    }
    None
}

/// Hover on a memory attribute letter or `!` inside `MEMORY_ATTRS`.
fn memory_attr_hover(token: &SyntaxToken, offset: TextSize) -> Option<HoverResult> {
    if !token.parent_ancestors().any(|n| n.kind() == MEMORY_ATTRS) {
        return None;
    }
    match token.kind() {
        BANG => {
            let doc = docs::lookup("!")?;
            Some(HoverResult {
                range: token.text_range(),
                markdown: format_doc(doc),
            })
        }
        IDENT => {
            let range = token.text_range();
            let text = token.text();
            if text.is_empty() {
                return None;
            }
            let rel = usize::from(offset).saturating_sub(usize::from(range.start()));
            let idx = if rel < text.len() {
                rel
            } else {
                text.len() - 1
            };
            let byte = *text.as_bytes().get(idx)?;
            if !byte.is_ascii_alphabetic() {
                return None;
            }
            let lower = [byte.to_ascii_lowercase()];
            let key = std::str::from_utf8(&lower).ok()?;
            let doc = docs::lookup(key).filter(|d| d.kind == DocKind::MemoryAttr)?;
            let letter_start = range.start() + TextSize::from(idx as u32);
            Some(HoverResult {
                range: TextRange::at(letter_start, TextSize::from(1)),
                markdown: format_doc(doc),
            })
        }
        _ => None,
    }
}

/// The token to hover at `offset`: a word next to it, else any token that
/// is no trivia.
pub(crate) fn token_at(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    let (left, right) = (left_token_at(root, offset), right_token_at(root, offset));
    let candidates = [right, left]
        .into_iter()
        .flatten()
        .filter(|t| !t.kind().is_trivia() && t.kind() != EOF);
    let candidates: Vec<SyntaxToken> = candidates.collect();
    let is_word = |t: &&SyntaxToken| {
        t.text()
            .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '"' | '\''))
    };
    let token = candidates
        .iter()
        .find(is_word)
        .or_else(|| candidates.first())?
        .clone();
    // A token the offset is not in or at the end of (`Single` at the end of
    // the file).
    token
        .text_range()
        .contains_inclusive(offset)
        .then_some(token)
}

fn include_hover(an: &Analysis, file: FileId, token: &SyntaxToken) -> Option<HoverResult> {
    let name = token
        .parent_ancestors()
        .take_while(|n| n.kind() != SCRIPT)
        .find(|n| n.kind() == NAME && n.parent().is_some_and(|p| p.kind() == INCLUDE_CMD))?;
    let range = name.text_range();
    let markdown = match an
        .resolved_includes(file)
        .into_iter()
        .find(|&(at, _)| at.start() == range.start())
    {
        Some((_, target)) => format!("Included file: `{}`", an.file_path(target).display()),
        None => "Included file: not found".to_string(),
    };
    Some(HoverResult { range, markdown })
}

/// The range of the name `token` is a piece of, if GNU ld reads it on
/// through other tokens written right after it, as `SIZEOF_HEADERS/2`,
/// a symbol, or `RAM:text`, a memory region.
fn glued_name_range(token: &SyntaxToken) -> Option<TextRange> {
    let name = token
        .parent()
        .filter(|n| matches!(n.kind(), NAME | NAME_REF))?;
    let mut pieces = name
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia());
    let first = pieces.next()?.text_range();
    let last = pieces.last()?.text_range();
    Some(first.cover(last))
}

fn keyword_doc(token: &SyntaxToken) -> Option<&'static docs::KeywordDoc> {
    if token.kind() != IDENT {
        return None;
    }
    if let Some(parent) = token.parent() {
        if parent.kind() == LENGTH_SPEC && token.text() == "l" {
            return docs::lookup("LENGTH");
        }
        if let Some(call) = CallExpr::cast(parent) {
            if call.syntax().first_token().as_ref() == Some(token) {
                let func = call.func_name();
                return docs::lookup(&func).filter(|d| d.kind != DocKind::MemoryAttr);
            }
        }
    }
    docs::lookup(token.text()).filter(|d| d.kind != DocKind::MemoryAttr)
}

/// Whether `node`, a `LITERAL`, is text rather than an expression value
/// (the string of `ASCIZ` or the message argument of `ASSERT`).
fn is_non_expr_literal(node: &SyntaxNode) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    if parent.kind() == ASCIZ_CMD {
        return true;
    }
    if parent.kind() == ARG_LIST {
        let is_assert = parent.parent().is_some_and(|owner| {
            owner.kind() == ASSERT_CMD
                || CallExpr::cast(owner).is_some_and(|c| c.func_name() == "ASSERT")
        });
        if is_assert {
            return parent
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| t.kind() == COMMA && t.text_range().end() <= node.text_range().start());
        }
    }
    false
}

/// The hover of the value of the expression the token is part of: a
/// number, or the operator of an expression.
fn value_hover(an: &Analysis, file: FileId, token: &SyntaxToken) -> Option<String> {
    if matches!(token.kind(), L_PAREN | R_PAREN | COMMA | SEMICOLON) {
        return None;
    }
    let parent = token.parent()?;
    if parent.kind() == LITERAL && is_non_expr_literal(&parent) {
        return None;
    }
    let expr = Expr::cast(parent)?;
    let value = eval(an, file, &expr)?;
    Some(format!("= {}", hex(value)))
}

fn hex(value: u64) -> String {
    format!("{value:#x}")
}

/// A length as `128 KiB`, `2 MiB` or `1500 bytes`.
fn size(length: u64) -> String {
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    if length != 0 && length.is_multiple_of(MIB) {
        format!("{} MiB", length / MIB)
    } else if length != 0 && length.is_multiple_of(KIB) {
        format!("{} KiB", length / KIB)
    } else {
        format!("{length} bytes")
    }
}

fn name_hover(an: &Analysis, file: FileId, kind: DefKind, name: &str) -> Option<String> {
    let model = an.model(file);
    let defs: Vec<&Def> = model.defs_named(kind, name).collect();
    match kind {
        DefKind::Symbol => Some(symbol_hover(an, file, name, &defs)).filter(|s| !s.is_empty()),
        DefKind::Region => {
            let def = defs.first()?;
            Some(region_hover(an, file, def))
        }
        DefKind::Section => {
            let def = defs.first()?;
            Some(section_hover(an, def))
        }
        DefKind::Phdr | DefKind::VersionNode => {
            let def = defs.first()?;
            Some(code_block(&first_line(&def_text(an, def))))
        }
    }
}

fn symbol_hover(an: &Analysis, file: FileId, name: &str, defs: &[&Def]) -> String {
    let known = lookup_known(name);
    let mut parts: Vec<String> = Vec::new();
    if defs.is_empty() {
        if let Some(known) = known {
            parts.push(format!(
                "`{name}` is defined in Rust code by `{}`.\n\n{}",
                known.source, known.doc
            ));
        }
        return parts.join("\n\n");
    }
    let lines: Vec<String> = defs
        .iter()
        .take(MAX_SHOWN_DEFS)
        .map(|d| first_line(&def_text(an, d)))
        .collect();
    parts.push(code_block(&lines.join("\n")));
    if let [def] = defs {
        if let Some(value) = symbol_value(an, file, &def.name) {
            let note = if is_provide(an, def) {
                " (PROVIDE default (an object file may override it))"
            } else {
                ""
            };
            parts.push(format!("= {}{note}", hex(value)));
        } else if is_provide(an, def) {
            parts.push("PROVIDE default (an object file may override it)".to_string());
        }
    }
    if let Some(known) = known {
        parts.push(format!(
            "The runtime `{}` also uses it: {}",
            known.source, known.doc
        ));
    }
    parts.join("\n\n")
}

fn is_provide(an: &Analysis, def: &Def) -> bool {
    assignment_of(an, def)
        .and_then(|a| a.syntax().parent())
        .filter(|p| p.kind() == PROVIDE)
        .and_then(|p| p.first_token())
        .is_some_and(|t| matches!(t.text(), "PROVIDE" | "PROVIDE_HIDDEN"))
}

fn region_hover(an: &Analysis, file: FileId, def: &Def) -> String {
    let node = defining_node(an, def);
    let mut parts = vec![code_block(&first_line(&def_text(an, def)))];
    if let Some(node) = node {
        if let Some(region) = MemoryRegion::cast(node.clone()) {
            if let Some(attrs) = region.attrs() {
                parts.push(format!("attributes `({attrs})`"));
            }
        } else if let Some(target) = RegionAlias::cast(node).and_then(|a| a.region()) {
            parts.push(format!("alias of {}", target.text()));
        }
    }
    if let Some((origin, length)) = region_bounds(an, file, &def.name) {
        let mut line = format!("origin {} · length {}", hex(origin), size(length));
        if let Some(end) = origin.checked_add(length) {
            line.push_str(&format!(" · end {}", hex(end)));
        }
        parts.push(line);
    }
    parts.join("\n\n")
}

fn section_hover(an: &Analysis, def: &Def) -> String {
    let file_text = an.file_text(def.file);
    let node = defining_node(an, def);
    let header_slice = node
        .as_ref()
        .and_then(|n| {
            let stop = n
                .children_with_tokens()
                .find(|e| matches!(e.kind(), COLON | SECTION_BODY))?;
            let start = def.full_range.start();
            let end = stop.text_range().start();
            (start <= end).then(|| &file_text[TextRange::new(start, end)])
        })
        .unwrap_or_else(|| {
            let text = &file_text[def.full_range];
            let header_end = text.find([':', '{']).unwrap_or(text.len());
            &text[..header_end]
        });
    let header = first_line(header_slice.trim());
    let mut parts = vec![code_block(&header)];
    let section = node.and_then(OutputSection::cast);
    if let Some(section) = section {
        if let Some(region) = section.region() {
            parts.push(format!("region `>{}`", region.text()));
        }
        if let Some(region) = section.lma_region() {
            parts.push(format!("load region `AT>{}`", region.text()));
        }
    }
    parts.join("\n\n")
}

fn def_text(an: &Analysis, def: &Def) -> String {
    an.file_text(def.file)[def.full_range].trim().to_string()
}

/// `text` up to its first line break, without the whitespace around.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

fn code_block(text: &str) -> String {
    format!("```ld\n{text}\n```")
}
