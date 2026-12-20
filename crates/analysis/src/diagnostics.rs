//! Diagnostics of a file: syntax errors, names that are not defined or
//! defined twice, overlapping memory regions, unknown functions, wrong
//! argument counts and invalid numbers.
//!
//! What may be fine in a valid GNU ld script is a warning: a symbol can
//! come from an object file, and an `INCLUDE`d file can come from a library
//! search path or a build directory. Undefined regions and segments are
//! errors, unless a file that might define them was not seen.

use std::collections::HashSet;

use syntax::ast::{AstNode, CallExpr, Expr, MemoryRegion, TernaryExpr};
use syntax::{SyntaxError, SyntaxKind, SyntaxNode, TextRange};

use crate::docs::{self, DocKind};
use crate::known_symbols::lookup_known;
use crate::{eval, parse_number, Analysis, Def, DefKind, FileId, FragmentKind, Ref};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: TextRange,
    pub severity: Severity,
    /// What kind of problem it is, such as `undefined-region`.
    pub code: &'static str,
    pub message: String,
}

/// The diagnostics of `file`, all with ranges in `file`, in order of their
/// start.
pub fn diagnostics(an: &Analysis, file: FileId) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let parse = an.parse(file);
    let root = parse.syntax_node();
    for error in parse.errors() {
        out.push(Diagnostic {
            range: error.range,
            severity: Severity::Error,
            code: "syntax",
            message: error.message.clone(),
        });
    }
    for (range, path) in an.unresolved_includes(file) {
        out.push(Diagnostic {
            range,
            severity: Severity::Warning,
            code: "include-not-found",
            message: format!(
                "`{path}` not found; the linker may find it in a library search path \
                 (`-L`) or the build output (such as Rust's `OUT_DIR`)"
            ),
        });
    }
    undefined_names(an, file, &root, &mut out);
    for root_file in roots(an, file) {
        duplicates(an, file, root_file, &mut out);
        overlaps(an, file, root_file, &mut out);
    }
    calls(&root, parse.errors(), &mut out);
    numbers(&root, &mut out);
    finish(out)
}

/// Sorts `diags` by start and drops repeats of a code on a range.
fn finish(mut diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diags.sort_by_key(|d| (d.range.start(), d.range.end()));
    let mut seen = HashSet::new();
    diags.retain(|d| seen.insert((d.range, d.code)));
    diags
}

/// Uses in `file` of regions, segments and symbols that the include
/// closure of `file` does not define.
fn undefined_names(an: &Analysis, file: FileId, root: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let model = an.model(file);
    let (severity, maybe) = match unseen_definitions(an, file) {
        Some(reason) => (Severity::Warning, reason),
        None => (Severity::Error, String::new()),
    };
    for r in model.refs.iter().filter(|r| r.file == file) {
        if model.defs_named(r.kind, &r.name).next().is_some() {
            continue;
        }
        let (severity, code, message) = match r.kind {
            DefKind::Region => (
                severity,
                "undefined-region",
                format!("memory region `{}` is not defined{maybe}", r.name),
            ),
            DefKind::Phdr => (
                severity,
                "undefined-phdr",
                if maybe.is_empty() {
                    format!("segment `{}` is not defined in `PHDRS`", r.name)
                } else {
                    format!("segment `{}` is not defined{maybe}", r.name)
                },
            ),
            DefKind::Symbol if !is_exempt_symbol(root, r) => (
                Severity::Warning,
                "undefined-symbol",
                format!(
                    "symbol `{}` is not defined in the script; it may come from an \
                     input file",
                    r.name
                ),
            ),
            _ => continue,
        };
        out.push(Diagnostic {
            range: r.range,
            severity,
            code,
            message,
        });
    }
}

/// Why a definition of a name used in `file` may be in a file that was not
/// seen, if it may: an `INCLUDE` in the closure of `file` names no file
/// found, or a file that is parsed in another context than this `INCLUDE`
/// reads it in, or a file of the closure is a fragment that no open script
/// includes. The reason is worded to end a message.
fn unseen_definitions(an: &Analysis, file: FileId) -> Option<String> {
    an.include_closure(file).into_iter().find_map(|f| {
        if let Some((_, path)) = an.unresolved_includes(f).into_iter().next() {
            Some(format!(
                " in the files found; it may be in `{path}`, which was not found"
            ))
        } else if let Some(target) = an.include_read_otherwise(f) {
            Some(format!(
                " in the files found; it may be in `{}`, which is read as another \
                 script includes it",
                file_name(an, target)
            ))
        } else if an.fragment_kind(f) != FragmentKind::Script && an.includers(f).is_empty() {
            Some(format!(
                " in the files found; it may be in the script that includes `{}`",
                file_name(an, f)
            ))
        } else {
            None
        }
    })
}

fn file_name(an: &Analysis, file: FileId) -> String {
    let path = an.file_path(file);
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Whether an undefined symbol is fine where `r` uses it: a known symbol of
/// a Rust embedded runtime, a name in `ENTRY(...)`, `EXTERN(...)` or
/// `DEFINED(...)`, or a use guarded by `DEFINED(name) ? name : ...`.
fn is_exempt_symbol(root: &SyntaxNode, r: &Ref) -> bool {
    if lookup_known(&r.name).is_some() {
        return true;
    }
    let Some(node) = node_covering(root, r.range) else {
        return false;
    };
    node.ancestors().any(|n| {
        let command = n.kind() == SyntaxKind::COMMAND
            && n.first_token()
                .is_some_and(|t| matches!(t.text(), "ENTRY" | "EXTERN"));
        command
            || CallExpr::cast(n.clone()).is_some_and(|c| c.func_name() == "DEFINED")
            || TernaryExpr::cast(n).is_some_and(|t| is_guarded_by_defined(&t, r))
    })
}

/// Whether `r` is in the `then` branch of `t` and the condition of `t`
/// tests `DEFINED` of the same name.
fn is_guarded_by_defined(t: &TernaryExpr, r: &Ref) -> bool {
    let in_then = t
        .then_branch()
        .is_some_and(|e| e.syntax().text_range().contains_range(r.range));
    let Some(condition) = t.condition() else {
        return false;
    };
    in_then
        && condition
            .syntax()
            .descendants()
            .filter_map(CallExpr::cast)
            .filter(|c| c.func_name() == "DEFINED")
            .flat_map(|c| c.args().collect::<Vec<_>>())
            .any(|arg| matches!(arg, Expr::NameRef(n) if n.text() == r.name))
}

/// The scripts that `file` is part of: the files in its include closure
/// that no file includes, or `file` itself when an include cycle leaves
/// none.
fn roots(an: &Analysis, file: FileId) -> Vec<FileId> {
    let roots: Vec<FileId> = an
        .include_closure(file)
        .into_iter()
        .filter(|&f| an.includers(f).is_empty())
        .collect();
    if roots.is_empty() {
        vec![file]
    } else {
        roots
    }
}

/// Regions and output sections in `file` that are defined again within the
/// script `root`, after an earlier definition. `/DISCARD/` and sections
/// with a constraint such as `ONLY_IF_RO`, which may well have the name of
/// another, are left out.
fn duplicates(an: &Analysis, file: FileId, root: FileId, out: &mut Vec<Diagnostic>) {
    let model = an.model(root);
    let mut regions = HashSet::new();
    let mut sections = HashSet::new();
    for def in &model.defs {
        let (first, severity, code, what) = match def.kind {
            DefKind::Region => (
                regions.insert(def.name.as_str()),
                Severity::Error,
                "duplicate-region",
                "memory region",
            ),
            DefKind::Section if def.name != "/DISCARD/" && !has_constraint(an, def) => (
                sections.insert(def.name.as_str()),
                Severity::Warning,
                "duplicate-section",
                "output section",
            ),
            _ => continue,
        };
        if !first && def.file == file {
            out.push(Diagnostic {
                range: def.name_range,
                severity,
                code,
                message: format!("{what} `{}` is already defined", def.name),
            });
        }
    }
}

/// Whether the output section of `def` has a constraint (`ONLY_IF_RO`,
/// `ONLY_IF_RW` or `SPECIAL`).
fn has_constraint(an: &Analysis, def: &Def) -> bool {
    defining_node(an, def, SyntaxKind::OUTPUT_SECTION).is_some_and(|section| {
        section
            .children()
            .any(|n| n.kind() == SyntaxKind::SECTION_CONSTRAINT)
    })
}

/// Memory regions in `file` whose addresses overlap those of an earlier
/// region of the script `root`. Only regions whose origin and length are
/// both known are compared; aliases are not regions of their own.
fn overlaps(an: &Analysis, file: FileId, root: FileId, out: &mut Vec<Diagnostic>) {
    let model = an.model(root);
    let regions: Vec<(&Def, u128, u128)> = model
        .defs
        .iter()
        .filter(|d| d.kind == DefKind::Region)
        .filter_map(|def| {
            let region = MemoryRegion::cast(defining_node(an, def, SyntaxKind::MEMORY_REGION)?)?;
            let origin = u128::from(eval(an, root, &region.origin()?)?);
            let length = u128::from(eval(an, root, &region.length()?)?);
            Some((def, origin, origin + length))
        })
        .collect();
    for (i, &(def, start, end)) in regions.iter().enumerate() {
        if def.file != file || start == end {
            continue;
        }
        let overlapped: Vec<String> = regions[..i]
            .iter()
            .filter(|&&(other, s, e)| other.name != def.name && s < end && start < e)
            .map(|&(other, s, e)| format!("`{}` ({s:#x}..{e:#x})", other.name))
            .collect();
        if !overlapped.is_empty() {
            out.push(Diagnostic {
                range: def.name_range,
                severity: Severity::Warning,
                code: "overlapping-regions",
                message: format!(
                    "memory region `{}` ({start:#x}..{end:#x}) overlaps {}",
                    def.name,
                    overlapped.join(", ")
                ),
            });
        }
    }
}

/// Calls of functions that do not exist, and calls with a wrong number of
/// arguments. The count is not checked where the call has a syntax error.
/// `AT(...)` and `FLAGS(...)` of a segment are no function calls.
fn calls(root: &SyntaxNode, errors: &[SyntaxError], out: &mut Vec<Diagnostic>) {
    let calls = root
        .descendants()
        .filter(|n| n.parent().is_none_or(|p| p.kind() != SyntaxKind::PHDR))
        .filter_map(CallExpr::cast);
    for call in calls {
        let Some(name_token) = call.syntax().first_token() else {
            continue;
        };
        let name = name_token.text();
        let doc = docs::lookup(name);
        let Some(doc) = doc.filter(|d| d.kind == DocKind::Function) else {
            let message = if doc.is_some() {
                format!("`{name}` cannot be used in an expression")
            } else {
                match docs::lookup(&name.to_ascii_uppercase()) {
                    Some(d) if d.kind == DocKind::Function => {
                        format!("unknown function `{name}`; did you mean `{}`?", d.name)
                    }
                    _ => format!("unknown function `{name}`"),
                }
            };
            out.push(Diagnostic {
                range: name_token.text_range(),
                severity: Severity::Error,
                code: "unknown-function",
                message,
            });
            continue;
        };
        let range = call.syntax().text_range();
        if errors
            .iter()
            .any(|e| range.contains_inclusive(e.range.start()))
        {
            continue;
        }
        let count = call.args().count();
        let (min, max) = (usize::from(doc.min_args), usize::from(doc.max_args));
        if (min..=max).contains(&count) {
            continue;
        }
        let expected = match (min, max) {
            (1, 1) => "1 argument".to_string(),
            (min, max) if min == max => format!("{min} arguments"),
            (min, max) => format!("{min} or {max} arguments"),
        };
        let given = match count {
            1 => "1 was given".to_string(),
            n => format!("{n} were given"),
        };
        let args = call
            .syntax()
            .children()
            .find(|n| n.kind() == SyntaxKind::ARG_LIST)
            .map_or(range, |list| list.text_range());
        out.push(Diagnostic {
            range: args,
            severity: Severity::Error,
            code: "arg-count",
            message: format!("`{name}` takes {expected}, but {given}"),
        });
    }
}

/// Numbers in expressions that GNU ld would not read as a 64-bit value.
/// Digits in names and patterns, such as `2ndfile.o`, are no numbers.
fn numbers(root: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let tokens = root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::NUMBER)
        .filter(|t| t.parent().is_some_and(|p| p.kind() == SyntaxKind::LITERAL));
    for token in tokens {
        if parse_number(token.text()).is_none() {
            out.push(Diagnostic {
                range: token.text_range(),
                severity: Severity::Error,
                code: "invalid-number",
                message: format!("invalid number `{}`", token.text()),
            });
        }
    }
}

/// The node of `kind` whose range is the full range of `def`.
fn defining_node(an: &Analysis, def: &Def, kind: SyntaxKind) -> Option<SyntaxNode> {
    let root = an.parse(def.file).syntax_node();
    node_covering(&root, def.full_range)?
        .ancestors()
        .find(|n| n.kind() == kind && n.text_range() == def.full_range)
}

/// The innermost node covering `range`.
fn node_covering(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let element = root.covering_element(range);
    match element.as_node() {
        Some(node) => Some(node.clone()),
        None => element.as_token()?.parent(),
    }
}
