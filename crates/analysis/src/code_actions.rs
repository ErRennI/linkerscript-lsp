//! Quick fixes for the diagnostics of a file. Each fix removes the
//! diagnostic it is offered for.

use std::collections::HashSet;

use syntax::ast::{AstNode, CallExpr};
use syntax::{lex, SyntaxKind, TextRange};

use crate::diagnostics::{diagnostics, node_covering, read_order, roots, Diagnostic};
use crate::navigation::{check_not_reserved, inner_range, validate_bare_name};
use crate::{Analysis, DefKind, FileId, Ref};

/// A replacement of the text at `range` in `file` with `new_text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEdit {
    pub file: FileId,
    pub range: TextRange,
    pub new_text: String,
}

/// A quick fix, titled `title`, for the diagnostic with the code
/// `diagnostic_code` on `diagnostic_range`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    pub diagnostic_code: &'static str,
    pub diagnostic_range: TextRange,
    pub edits: Vec<FileEdit>,
}

/// The actions for the diagnostics of `file` that overlap `range`, or touch
/// it, so that a cursor at the end of a name finds them.
pub fn code_actions(an: &Analysis, file: FileId, range: TextRange) -> Vec<CodeAction> {
    diagnostics(an, file)
        .iter()
        .filter(|d| d.range.start() <= range.end() && range.start() <= d.range.end())
        .flat_map(|d| fixes(an, file, d))
        .collect()
}

/// The fixes of the diagnostic `d` of `file`, by its code.
fn fixes(an: &Analysis, file: FileId, d: &Diagnostic) -> Vec<CodeAction> {
    match d.code {
        "undefined-region" | "undefined-phdr" | "undefined-symbol" | "undefined-section" => {
            change_to(an, file, d)
        }
        _ => Vec::new(),
    }
}

/// The most names offered for a misspelled one.
const MAX_SUGGESTIONS: usize = 3;

/// "Change to `name`" for the defined names closest to the undefined one
/// that `d` is about: those of its kind, in the include closure.
fn change_to(an: &Analysis, file: FileId, d: &Diagnostic) -> Vec<CodeAction> {
    let model = an.model(file);
    let Some(r) = model
        .refs()
        .iter()
        .find(|r| r.file == file && r.range == d.range)
    else {
        return Vec::new();
    };
    let written: Vec<char> = r.name.chars().collect();
    let limit = (written.len() / 3).max(1);
    let usable = if r.kind == DefKind::Section {
        usable_sections(an, r)
    } else {
        None
    };
    let mut close: Vec<(usize, &str)> = model
        .defs()
        .iter()
        .filter(|def| def.kind == r.kind && def.name != r.name)
        // `. = ...` defines no name, and `/DISCARD/` is no section.
        .filter(|def| def.name != "." && def.name != "/DISCARD/")
        .filter(|def| usable.as_ref().is_none_or(|u| u.contains(&def.name)))
        // A symbol or alias cannot be used in its own definition. A
        // section's definition holds other things, so it is left in.
        .filter(|def| {
            def.kind == DefKind::Section
                || def.file != file
                || !def.full_range.contains_range(r.range)
        })
        .filter_map(|def| {
            let name: Vec<char> = def.name.chars().collect();
            // The distance is at least the difference of the lengths.
            if name.len().abs_diff(written.len()) > limit {
                return None;
            }
            let distance = levenshtein(&written, &name);
            (distance <= limit).then_some((distance, def.name.as_str()))
        })
        .collect();
    close.sort_unstable();
    close.dedup();
    close
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, name)| CodeAction {
            title: format!("Change to `{name}`"),
            diagnostic_code: d.code,
            diagnostic_range: d.range,
            edits: vec![replacement(an, r, name)],
        })
        .collect()
}

/// The output sections that GNU ld (2.42) takes where `r`, the argument of
/// a section function, is; `None` if it takes all of them. In the header of
/// an output section or overlay it needs some of them to be placed already,
/// which is so only of those it has read before.
fn usable_sections(an: &Analysis, r: &Ref) -> Option<HashSet<String>> {
    let node = node_covering(&an.parse(r.file).syntax_node(), r.range)?;
    let func = node
        .ancestors()
        .find_map(CallExpr::cast)?
        .func_name()
        .to_string();
    let address = matches!(func.as_str(), "ADDR" | "LOADADDR");
    let part = node.ancestors().find(|n| {
        matches!(
            n.kind(),
            SyntaxKind::SECTION_BODY
                | SyntaxKind::SECTION_ADDR
                | SyntaxKind::SUBALIGN_SPEC
                | SyntaxKind::AT_LMA
                | SyntaxKind::ALIGN_SPEC
                | SyntaxKind::FILL_EXPR
        )
    })?;
    // Whether the sections of the statement itself are among them.
    let own = match part.kind() {
        SyntaxKind::SECTION_ADDR | SyntaxKind::SUBALIGN_SPEC if address => false,
        // The load address of a section may use its own address.
        SyntaxKind::AT_LMA if address => func == "ADDR",
        // No section function is constant enough there.
        SyntaxKind::ALIGN_SPEC | SyntaxKind::FILL_EXPR => return Some(HashSet::new()),
        _ => return None,
    };
    let statement = part.ancestors().find(|n| {
        matches!(
            n.kind(),
            SyntaxKind::OUTPUT_SECTION | SyntaxKind::OVERLAY_CMD
        )
    })?;
    let span = statement.text_range();
    let mut usable: Option<HashSet<String>> = None;
    for root in roots(an, r.file) {
        let model = an.model(root);
        let mut names: HashSet<String> = read_order(an, root, &model)
            .defs
            .into_iter()
            .take_while(|d| d.file != r.file || d.name_range.start() < span.start())
            .filter(|d| d.kind == DefKind::Section)
            .map(|d| d.name.clone())
            .collect();
        if own {
            names.extend(
                model
                    .defs()
                    .iter()
                    .filter(|d| d.kind == DefKind::Section && d.file == r.file)
                    .filter(|d| span.contains_range(d.name_range))
                    .map(|d| d.name.clone()),
            );
        }
        match &mut usable {
            Some(usable) => usable.retain(|n| names.contains(n)),
            None => usable = Some(names),
        }
    }
    usable
}

/// The edit that makes the use `r` name `name`. A quoted use keeps its
/// quotes, and a name that would not be read as one gets them.
fn replacement(an: &Analysis, r: &Ref, name: &str) -> FileEdit {
    let quoted = an.file_text(r.file)[r.range].starts_with('"');
    let (range, new_text) = if quoted {
        (inner_range(an, r.file, r.range), name.to_string())
    } else if is_bare_name(r.kind, name) {
        (r.range, name.to_string())
    } else {
        (r.range, format!("\"{name}\""))
    };
    FileEdit {
        file: r.file,
        range,
        new_text,
    }
}

/// Whether `name`, unquoted, is read as this one name where a `kind` is
/// used.
fn is_bare_name(kind: DefKind, name: &str) -> bool {
    let starts_a_name = |c: char| c.is_ascii_alphabetic() || "_.\\$".contains(c);
    let goes_on = |others: &str| {
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || others.contains(c))
    };
    if !name.starts_with(starts_a_name) {
        return false;
    }
    if kind == DefKind::Symbol {
        // A symbol is used in expressions, where ld ends a name at `-`,
        // `+` and more.
        goes_on("_/.\\$~")
            && validate_bare_name(kind, name).is_ok()
            && matches!(lex(name).as_slice(), [t] if t.kind == SyntaxKind::IDENT)
    } else {
        // Regions, segments and the arguments of section functions are
        // read as other names are, which go on through `-` and `+`.
        goes_on("_/.\\$~-+") && check_not_reserved(kind, name).is_ok()
    }
}

/// How many characters must be inserted, removed or replaced to make `b`
/// from `a`.
fn levenshtein(a: &[char], b: &[char]) -> usize {
    // The distances from the part of `a` read so far to each prefix of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &ac) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &bc) in b.iter().enumerate() {
            let replaced = diagonal + usize::from(ac != bc);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}
