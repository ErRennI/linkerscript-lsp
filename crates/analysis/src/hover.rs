//! Hover: documentation of keywords, definitions and values of names, and
//! computed values of expressions.

use syntax::ast::{Assignment, AstNode, Expr, MemoryRegion, OutputSection, RegionAlias};
use syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use crate::docs::{self, DocKind};
use crate::known_symbols::lookup_known;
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
    let token = token_at(&root, offset)?;
    let range = token.text_range();

    if let Some(result) = include_hover(an, file, &token) {
        return Some(result);
    }
    let model = an.model(file);
    let markdown = if let Some(def) = model.def_at(file, range.start()) {
        name_hover(an, file, def.kind, &def.name)
    } else if let Some(doc) = keyword_doc(&token) {
        Some(format!("```ld\n{}\n```\n\n{}", doc.signature, doc.doc))
    } else if let Some(r) = model.ref_at(file, range.start()) {
        name_hover(an, file, r.kind, &r.name)
    } else {
        value_hover(an, file, &token)
    }?;
    Some(HoverResult { range, markdown })
}

/// The token to hover at `offset`: a word next to it, else any token that
/// is no trivia.
pub(crate) fn token_at(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    let (left, right) = (
        root.token_at_offset(offset).left_biased(),
        root.token_at_offset(offset).right_biased(),
    );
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
        .find(|&(start, _)| start == range.start())
    {
        Some((_, target)) => format!("Included file: `{}`", an.file_path(target).display()),
        None => "Included file: not found".to_string(),
    };
    Some(HoverResult { range, markdown })
}

fn keyword_doc(token: &SyntaxToken) -> Option<&'static docs::KeywordDoc> {
    if token.kind() != IDENT {
        return None;
    }
    let doc = docs::lookup(token.text())?;
    if doc.kind == DocKind::MemoryAttr {
        // Only a letter in the attribute list of a region.
        token
            .parent_ancestors()
            .any(|n| n.kind() == MEMORY_ATTRS)
            .then_some(doc)
    } else {
        Some(doc)
    }
}

/// The hover of the value of the expression the token is part of: a
/// number, or the operator of an expression.
fn value_hover(an: &Analysis, file: FileId, token: &SyntaxToken) -> Option<String> {
    if matches!(token.kind(), L_PAREN | R_PAREN | COMMA | SEMICOLON) {
        return None;
    }
    let expr = Expr::cast(token.parent()?)?;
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
        if let Some(value) = symbol_value(an, file, def) {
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

/// The assignment that defines `def`.
fn assignment_of(an: &Analysis, def: &Def) -> Option<Assignment> {
    let root = an.parse(def.file).syntax_node();
    let token = root
        .token_at_offset(def.name_range.start())
        .right_biased()?;
    token
        .parent_ancestors()
        .find(|n| n.kind() == ASSIGNMENT)
        .and_then(Assignment::cast)
}

fn is_provide(an: &Analysis, def: &Def) -> bool {
    assignment_of(an, def)
        .and_then(|a| a.syntax().parent())
        .filter(|p| p.kind() == PROVIDE)
        .and_then(|p| p.first_token())
        .is_some_and(|t| matches!(t.text(), "PROVIDE" | "PROVIDE_HIDDEN"))
}

fn symbol_value(an: &Analysis, file: FileId, def: &Def) -> Option<u64> {
    let assignment = assignment_of(an, def)?;
    if assignment.op()?.kind() != EQ {
        return None;
    }
    eval(an, file, &assignment.value()?)
}

fn region_hover(an: &Analysis, file: FileId, def: &Def) -> String {
    let node = defining_node(an, def, |k| matches!(k, MEMORY_REGION | REGION_ALIAS_CMD));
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
    let text = def_text(an, def);
    let header_end = text.find([':', '{']).unwrap_or(text.len());
    let header = first_line(text[..header_end].trim());
    let mut parts = vec![code_block(&header)];
    let section = defining_node(an, def, |k| k == OUTPUT_SECTION).and_then(OutputSection::cast);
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

/// The innermost node around the name of `def` whose kind satisfies `pred`.
fn defining_node(
    an: &Analysis,
    def: &Def,
    pred: impl Fn(SyntaxKind) -> bool,
) -> Option<SyntaxNode> {
    let root = an.parse(def.file).syntax_node();
    let token = root
        .token_at_offset(def.name_range.start())
        .right_biased()?;
    token.parent_ancestors().find(|n| pred(n.kind()))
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
