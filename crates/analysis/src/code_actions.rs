//! Quick fixes for the diagnostics of a file. Each fix removes the
//! diagnostic it is offered for.

use syntax::{lex, SyntaxKind, TextRange};

use crate::diagnostics::{diagnostics, Diagnostic};
use crate::navigation::{inner_range, validate_bare_name};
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
    let mut close: Vec<(usize, &str)> = model
        .defs()
        .iter()
        .filter(|def| def.kind == r.kind && def.name != r.name)
        // `. = ...` defines no name, and `/DISCARD/` is no section.
        .filter(|def| def.name != "." && def.name != "/DISCARD/")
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
    if validate_bare_name(kind, name).is_err() {
        return false;
    }
    // In an expression, ld ends a symbol name at more characters, such as
    // `-`, than elsewhere.
    kind != DefKind::Symbol
        || (name.starts_with(|c: char| c.is_ascii_alphabetic() || "_.\\$".contains(c))
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_/.\\$~".contains(c))
            && matches!(lex(name).as_slice(), [t] if t.kind == SyntaxKind::IDENT))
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
