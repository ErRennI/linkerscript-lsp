//! Goto definition, references and rename.

use std::collections::HashSet;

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
        .find(|&(at, _)| at.start() == name.text_range().start())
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

/// The definitions and uses of the name `at` (seen from `file`), sorted
/// by file path and position; the definitions are included only if
/// `include_declaration`. The scope is closed: every file that holds a
/// definition or use found is searched through its own model too, because
/// that model also covers the other scripts that include the file.
fn occurrences(
    an: &Analysis,
    file: FileId,
    at: &NameAt,
    include_declaration: bool,
) -> (Vec<Def>, Vec<FileRange>) {
    let mut defs: Vec<Def> = Vec::new();
    let mut uses: Vec<FileRange> = Vec::new();
    let mut visited: HashSet<FileId> = HashSet::new();
    let mut pending = vec![file];
    while let Some(next) = pending.pop() {
        if !visited.insert(next) {
            continue;
        }
        let model = an.model(next);
        for def in model.defs_named(at.kind, &at.name) {
            if !defs.contains(def) {
                defs.push(def.clone());
            }
            pending.push(def.file);
        }
        for r in model
            .refs()
            .iter()
            .filter(|r| r.kind == at.kind && r.name == at.name)
        {
            uses.push(FileRange {
                file: r.file,
                range: r.range,
            });
            pending.push(r.file);
        }
    }
    let mut found = uses;
    if include_declaration {
        found.extend(defs.iter().map(|d| FileRange {
            file: d.file,
            range: d.name_range,
        }));
    }
    found.sort_by(|a, b| {
        an.file_path(a.file)
            .cmp(an.file_path(b.file))
            .then_with(|| a.range.start().cmp(&b.range.start()))
    });
    found.dedup();
    (defs, found)
}

/// The path of each `INCLUDE` of `file` whose file was found, and that
/// file, in document order. A link covers the path only, not the quotes of
/// a quoted one, so that an editor underlines just the file name.
pub fn document_links(an: &Analysis, file: FileId) -> Vec<(TextRange, FileId)> {
    an.resolved_includes(file)
        .into_iter()
        .map(|(range, target)| (inner_range(an, file, range), target))
        .collect()
}

/// The ranges in `file` of what [`references`] finds for the name at
/// `offset`, its definitions included, in document order; with each,
/// whether it is a definition (a write) and not a use (a read). Empty off
/// a name.
pub fn document_highlights(
    an: &Analysis,
    file: FileId,
    offset: TextSize,
) -> Vec<(TextRange, bool)> {
    let Some(at) = name_at(an, file, offset) else {
        return Vec::new();
    };
    let model = an.model(file);
    let mut found: Vec<(TextRange, bool)> = model
        .defs_named(at.kind, &at.name)
        .filter(|d| d.file == file)
        .map(|d| (d.name_range, true))
        .chain(
            model
                .refs()
                .iter()
                .filter(|r| r.file == file && r.kind == at.kind && r.name == at.name)
                .map(|r| (r.range, false)),
        )
        .collect();
    found.sort_by_key(|&(range, write)| (range.start(), !write));
    found.dedup_by_key(|&mut (range, _)| range);
    found
}

/// Why the name at `offset` cannot be renamed.
fn renameable(an: &Analysis, file: FileId, offset: TextSize) -> Result<NameAt, String> {
    let root = an.parse(file).syntax_node();
    if offset > root.text_range().end() {
        return Err("nothing to rename here".to_string());
    }
    let Some(at) = name_at(an, file, offset) else {
        let keyword = token_at(&root, offset)
            .filter(|t| t.kind() == SyntaxKind::IDENT)
            .is_some_and(|t| docs::lookup(t.text()).is_some_and(|d| d.kind != DocKind::MemoryAttr));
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

/// Whether `defs` has at least one real definition of `kind` (for symbols,
/// not solely compound assignments such as `x += 1;`).
fn has_definition(kind: DefKind, defs: &[Def]) -> bool {
    !defs.is_empty() && (kind != DefKind::Symbol || defs.iter().any(|d| !d.compound))
}

/// The range of the name at `offset` that a rename replaces, if it can be
/// renamed: the name inside the quotes of a quoted name.
pub fn prepare_rename(an: &Analysis, file: FileId, offset: TextSize) -> Option<TextRange> {
    let at = renameable(an, file, offset).ok()?;
    let (defs, found) = occurrences(an, file, &at, true);
    if !has_definition(at.kind, &defs) {
        return None;
    }
    if found.iter().any(|r| !an.in_workspace(r.file)) {
        return None;
    }
    Some(inner_range(an, file, at.range))
}

/// `range` without the quotes around the name, if it has any.
pub(crate) fn inner_range(an: &Analysis, file: FileId, range: TextRange) -> TextRange {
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
    if !has_definition(at.kind, &defs) {
        return Err("no definition found".to_string());
    }
    if found.iter().any(|r| !an.in_workspace(r.file)) {
        return Err("cannot rename outside the workspace".to_string());
    }
    if at.kind == DefKind::Section && new_name == "/DISCARD/" {
        return Err("cannot rename to `/DISCARD/`".to_string());
    }
    let is_quoted = |r: &FileRange| an.file_text(r.file)[r.range].starts_with('"');
    if found.iter().all(is_quoted) {
        if new_name.is_empty() || new_name.contains(['"', '\n', '\r']) {
            return Err("a quoted name cannot be empty or contain quotes or line breaks".into());
        }
    } else {
        validate_bare_name(at.kind, new_name)?;
    }
    if new_name != at.name {
        let mut checked_files = HashSet::new();
        for r in &found {
            if checked_files.insert(r.file)
                && an
                    .model(r.file)
                    .defs_named(at.kind, new_name)
                    .next()
                    .is_some()
            {
                return Err(format!("`{new_name}` is already defined"));
            }
        }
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

pub(crate) fn validate_bare_name(kind: DefKind, name: &str) -> Result<(), String> {
    let tokens = lex(name);
    let single_ident = matches!(tokens.as_slice(), [t]
        if t.kind == SyntaxKind::IDENT && usize::from(t.len) == name.len());
    if !single_ident || name == "." {
        return Err(format!("`{name}` is not a valid name"));
    }
    check_not_reserved(kind, name)
}

/// Why the one name `name` cannot be written unquoted for a `kind`, if ld
/// or the grammar reads it as something else.
pub(crate) fn check_not_reserved(kind: DefKind, name: &str) -> Result<(), String> {
    // A keyword in any of GNU ld's lexer states would change the meaning of
    // the script.
    if syntax::is_script_keyword(name)
        || syntax::is_expression_keyword(name)
        || syntax::is_wild_keyword(name)
    {
        return Err(format!("`{name}` is a keyword"));
    }
    // Words the grammar of the context reads as something else.
    let reserved: &[&str] = match kind {
        DefKind::Phdr => &["NONE", "FILEHDR", "PHDRS", "AT", "FLAGS"],
        _ => &[],
    };
    if reserved.contains(&name) {
        return Err(format!("`{name}` is reserved here"));
    }
    // Symbols are used in expressions, and ld reads the name of a region
    // declared after another one (or a section declared after a fill
    // expression) in the lookahead of the expression before it, where it
    // ends the name at `-` and `+`: `FD-CAN` reads as the number `F` with
    // the radix letter `D`, then `-CAN`.
    let read = match kind {
        DefKind::Region | DefKind::Section => name.split(['-', '+']).next().unwrap_or(name),
        _ => name,
    };
    let in_expression = matches!(kind, DefKind::Symbol | DefKind::Region | DefKind::Section);
    if reads_as_number(read, in_expression) {
        return Err(format!("ld reads `{read}` as a number"));
    }
    Ok(())
}

/// Whether GNU ld (2.42) reads `name`, unquoted, as a number: `$` and hex
/// digits, with `K` or `M` after them or not (`$AB` is 0xab), anywhere;
/// in an expression also hex digits and a radix letter, `h`, `x`, `o`,
/// `b` or `d` in either case (`ABH` is 0xab, `BBB` is `BB` in binary). A
/// longer name is a name: ld takes the longest word it can read.
fn reads_as_number(name: &str, in_expression: bool) -> bool {
    let hex = |digits: &str| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_hexdigit());
    if let Some(digits) = name.strip_prefix('$') {
        if hex(digits.strip_suffix(['K', 'k', 'M', 'm']).unwrap_or(digits)) {
            return true;
        }
    }
    in_expression
        && name
            .strip_suffix(['H', 'h', 'X', 'x', 'O', 'o', 'B', 'b', 'D', 'd'])
            .is_some_and(hex)
}
