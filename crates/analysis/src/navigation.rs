//! Goto definition, references and rename.

use syntax::{lex, SyntaxKind, TextRange, TextSize};

use crate::docs::{self, DocKind};
use crate::hover::token_at;
use crate::{Analysis, Def, DefKind, FileId, FileRange};

/// The name at an offset: the kind of definition it stands for, its text
/// (without quotes) and the range it is written at.
struct NameAt {
    kind: DefKind,
    name: String,
    range: TextRange,
}

fn name_at(an: &Analysis, file: FileId, offset: TextSize) -> Option<NameAt> {
    let model = an.model(file);
    if let Some(def) = model.def_at(file, offset) {
        return Some(NameAt {
            kind: def.kind,
            name: def.name.clone(),
            range: def.name_range,
        });
    }
    let r = model.ref_at(file, offset)?;
    Some(NameAt {
        kind: r.kind,
        name: r.name.clone(),
        range: r.range,
    })
}

/// The file an `INCLUDE` path at `offset` names.
fn include_target(an: &Analysis, file: FileId, offset: TextSize) -> Option<FileId> {
    let root = an.parse(file).syntax_node();
    if offset > root.text_range().end() {
        return None;
    }
    let token = token_at(&root, offset)?;
    let name = token.parent_ancestors().find(|n| {
        n.kind() == SyntaxKind::NAME
            && n.parent()
                .is_some_and(|p| p.kind() == SyntaxKind::INCLUDE_CMD)
    })?;
    an.resolved_includes(file)
        .into_iter()
        .find(|&(start, _)| start == name.text_range().start())
        .map(|(_, target)| target)
}

/// Where the name at `offset` is defined: every definition of that kind
/// and name. On an `INCLUDE` path, the start of the file it names.
pub fn goto_definition(an: &Analysis, file: FileId, offset: TextSize) -> Vec<FileRange> {
    if let Some(target) = include_target(an, file, offset) {
        return vec![FileRange {
            file: target,
            range: TextRange::empty(0.into()),
        }];
    }
    let Some(at) = name_at(an, file, offset) else {
        return Vec::new();
    };
    an.model(file)
        .defs_named(at.kind, &at.name)
        .map(|d| FileRange {
            file: d.file,
            range: d.name_range,
        })
        .collect()
}

/// The definitions of the name at `offset` and everything that uses it, in
/// the files that see the definitions, sorted by file path and position.
/// The definitions are left out unless `include_declaration`.
pub fn references(
    an: &Analysis,
    file: FileId,
    offset: TextSize,
    include_declaration: bool,
) -> Vec<FileRange> {
    match name_at(an, file, offset) {
        Some(at) => occurrences(an, file, &at, include_declaration).1,
        None => Vec::new(),
    }
}

/// The definitions of `at` seen from `file`, and its occurrences sorted
/// (the definitions only if `include_declaration`).
fn occurrences(
    an: &Analysis,
    file: FileId,
    at: &NameAt,
    include_declaration: bool,
) -> (Vec<Def>, Vec<FileRange>) {
    let defs: Vec<Def> = an
        .model(file)
        .defs_named(at.kind, &at.name)
        .cloned()
        .collect();
    // The model of a definition's file also covers the other scripts that
    // include it; without a definition, only this file's closure is known.
    let mut model_files: Vec<FileId> = defs.iter().map(|d| d.file).collect();
    if model_files.is_empty() {
        model_files.push(file);
    }
    model_files.sort_by_key(|f| an.file_path(*f).to_path_buf());
    model_files.dedup();

    let mut found: Vec<FileRange> = Vec::new();
    for model_file in model_files {
        let model = an.model(model_file);
        found.extend(
            model
                .refs
                .iter()
                .filter(|r| r.kind == at.kind && r.name == at.name)
                .map(|r| FileRange {
                    file: r.file,
                    range: r.range,
                }),
        );
    }
    if include_declaration {
        found.extend(defs.iter().map(|d| FileRange {
            file: d.file,
            range: d.name_range,
        }));
    }
    found.sort_by_key(|r| (an.file_path(r.file).to_path_buf(), r.range.start()));
    found.dedup();
    (defs, found)
}

/// Why the name at `offset` cannot be renamed.
fn renameable(an: &Analysis, file: FileId, offset: TextSize) -> Result<NameAt, String> {
    let Some(at) = name_at(an, file, offset) else {
        let root = an.parse(file).syntax_node();
        let keyword = token_at(&root, offset)
            .filter(|t| t.kind() == SyntaxKind::IDENT)
            .is_some_and(|t| docs::lookup(t.text()).is_some());
        return Err(if keyword {
            "cannot rename a keyword or builtin function"
        } else {
            "nothing to rename here"
        }
        .to_string());
    };
    if at.kind == DefKind::Section && at.name == "/DISCARD/" {
        return Err("cannot rename `/DISCARD/`".to_string());
    }
    Ok(at)
}

/// The range of the name at `offset` that a rename replaces, if it can be
/// renamed: the name inside the quotes of a quoted name.
pub fn prepare_rename(an: &Analysis, file: FileId, offset: TextSize) -> Option<TextRange> {
    let at = renameable(an, file, offset).ok()?;
    an.model(file).defs_named(at.kind, &at.name).next()?;
    Some(inner_range(an, file, at.range))
}

/// `range` without the quotes around the name, if it has any.
fn inner_range(an: &Analysis, file: FileId, range: TextRange) -> TextRange {
    let text = &an.file_text(file)[range];
    if !text.starts_with('"') {
        return range;
    }
    let end = if text.len() >= 2 && text.ends_with('"') {
        range.end() - TextSize::of('"')
    } else {
        range.end()
    };
    TextRange::new(range.start() + TextSize::of('"'), end)
}

/// The edits that rename the name at `offset` (all its definitions and
/// uses) to `new_name`, sorted by file path and position. Quoted
/// occurrences keep their quotes and bare ones stay bare.
pub fn rename(
    an: &Analysis,
    file: FileId,
    offset: TextSize,
    new_name: &str,
) -> Result<Vec<(FileId, TextRange, String)>, String> {
    let at = renameable(an, file, offset)?;
    let (defs, found) = occurrences(an, file, &at, true);
    if defs.is_empty() {
        return Err("no definition found".to_string());
    }
    let is_quoted = |r: &FileRange| an.file_text(r.file)[r.range].starts_with('"');
    if found.iter().all(is_quoted) {
        if new_name.is_empty() || new_name.contains(['"', '\n', '\r']) {
            return Err("a quoted name cannot be empty or contain quotes or line breaks".into());
        }
    } else {
        validate_bare_name(new_name)?;
    }
    Ok(found
        .into_iter()
        .map(|r| {
            (
                r.file,
                inner_range(an, r.file, r.range),
                new_name.to_string(),
            )
        })
        .collect())
}

fn validate_bare_name(name: &str) -> Result<(), String> {
    let tokens = lex(name);
    let single_ident = matches!(tokens.as_slice(), [t]
        if t.kind == SyntaxKind::IDENT && usize::from(t.len) == name.len());
    if !single_ident || name == "." {
        return Err(format!("`{name}` is not a valid name"));
    }
    // A keyword would change the meaning of the script (the letters of
    // memory attributes are keywords only inside attribute lists).
    if docs::lookup(name).is_some_and(|d| d.kind != DocKind::MemoryAttr) {
        return Err(format!("`{name}` is a keyword"));
    }
    Ok(())
}
