//! Diagnostics that depend on the order GNU ld reads a script and its
//! `INCLUDE`d files: duplicate regions and sections, files included twice,
//! include cycles and nesting depth, overlapping memory regions,
//! `REGION_ALIAS` ordering, self-referencing `REGION_ALIAS`, and forward
//! `ADDR`/`LOADADDR` references to unplaced sections.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use syntax::ast::{Assignment, AstNode, CallExpr, Expr, MemoryRegion, RegionAlias};
use syntax::{SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::model::defining_node;
use crate::{eval, Analysis, Def, DefKind, FileId, FragmentKind, Model};

use super::names::{region_use, unseen_definitions, RegionUse};
use super::sections::Evaluated;
use super::{file_name, CheckContext, Covering, Diagnostic, Severity};

/// The scripts that `file` is part of: the files in its include closure
/// that no file includes, or `file` itself when an include cycle leaves
/// none.
pub(crate) fn roots(an: &Analysis, file: FileId) -> Vec<FileId> {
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
/// script of `order`, after an earlier definition in the order GNU ld reads
/// them (see [`read_order`]). `/DISCARD/` and sections with a constraint
/// such as `ONLY_IF_RO`, which may well have the name of another, are left
/// out.
///
/// GNU ld only warns about a region declared again, and the later `ORIGIN`
/// and `LENGTH` win; it rejects a `REGION_ALIAS` whose name it has read
/// before, as an alias or a region.
pub(super) fn duplicates(
    an: &Analysis,
    file: FileId,
    order: &ReadOrder<'_>,
    out: &mut Vec<Diagnostic>,
) {
    let mut regions = HashSet::new();
    let mut sections = HashSet::new();
    for &def in &order.defs {
        match def.kind {
            DefKind::Region => {
                let first = regions.insert(def.name.as_str());
                if !first && def.file == file {
                    out.push(duplicate_region(an, def));
                }
            }
            DefKind::Section if def.name != "/DISCARD/" && !has_constraint(an, def) => {
                let first = sections.insert(def.name.as_str());
                if !first && def.file == file {
                    out.push(Diagnostic {
                        range: def.name_range,
                        severity: Severity::Warning,
                        code: "duplicate-section",
                        message: format!("output section `{}` is already defined", def.name),
                    });
                }
            }
            _ => {}
        }
    }
    for repeat in order.repeats.iter().filter(|r| r.includer == file) {
        out.extend(included_twice(an, &order.defs[repeat.span.clone()], repeat));
    }
}

/// The diagnostic of an `INCLUDE` that reads a file again, if reading
/// `defs` again makes GNU ld warn or stop: it warns about a region declared
/// again, and stops at a `REGION_ALIAS` of a name it has read before. The
/// definitions are not reported again where they are, and neither are
/// other things the file defines.
fn included_twice(an: &Analysis, defs: &[&Def], repeat: &Repeat) -> Option<Diagnostic> {
    let regions: Vec<&Def> = defs
        .iter()
        .copied()
        .filter(|d| d.kind == DefKind::Region)
        .collect();
    let is_alias =
        |d: &Def| defining_node(an, d).is_some_and(|n| n.kind() == SyntaxKind::REGION_ALIAS_CMD);
    regions.first()?;
    let (severity, outcome) = if regions.iter().any(|d| is_alias(d)) {
        (
            Severity::Error,
            "ld stops with an error at the `REGION_ALIAS`",
        )
    } else {
        (
            Severity::Warning,
            "ld will warn and use the later ORIGIN and LENGTH",
        )
    };
    // Memory regions, then region aliases, each named as what it is.
    let what = [(false, "memory region", "s"), (true, "region alias", "es")]
        .iter()
        .filter_map(|&(alias, kind, plural)| {
            let names: Vec<String> = regions
                .iter()
                .filter(|d| is_alias(d) == alias)
                .map(|d| format!("`{}`", d.name))
                .collect();
            let more = if names.len() > 1 { plural } else { "" };
            (!names.is_empty()).then(|| format!("{kind}{more} {}", names.join(", ")))
        })
        .collect::<Vec<_>>()
        .join(" and ");
    Some(Diagnostic {
        range: repeat.range,
        severity,
        code: "included-twice",
        message: format!(
            "`{}` is already included, and reading it again defines {what} again ({outcome})",
            file_name(an, repeat.target),
        ),
    })
}

/// The diagnostic of the region or alias `def`, whose name GNU ld has read
/// before; see [`duplicates`].
fn duplicate_region(an: &Analysis, def: &Def) -> Diagnostic {
    let name = &def.name;
    let (severity, message) =
        if defining_node(an, def).is_some_and(|n| n.kind() == SyntaxKind::REGION_ALIAS_CMD) {
            (
                Severity::Error,
                format!(
                    "memory region `{name}` is already defined; ld stops with an error at \
                 this `REGION_ALIAS`"
                ),
            )
        } else {
            (
                Severity::Warning,
                format!(
                    "memory region `{name}` is already defined (ld will warn and use this \
                 ORIGIN and LENGTH for it)"
                ),
            )
        };
    Diagnostic {
        range: def.name_range,
        severity,
        code: "duplicate-region",
        message,
    }
}

/// The definitions of `model`, the model of the script `root`, in the order
/// GNU ld reads them: the text of `root`, with each `INCLUDE`d file read
/// where its `INCLUDE` is. A file included more than once counts where it
/// is first read, and an include cycle is not followed around. Files that
/// `root` does not reach (only in an include cycle with no root, see
/// [`roots`]) follow, read the same way.
pub(crate) fn read_order<'m>(an: &Analysis, root: FileId, model: &'m Model) -> ReadOrder<'m> {
    let mut by_file: HashMap<FileId, Vec<&Def>> = HashMap::new();
    // The model holds the files in id order.
    let mut files = vec![root];
    for def in model.defs() {
        let defs = by_file.entry(def.file).or_default();
        if defs.is_empty() {
            files.push(def.file);
        }
        defs.push(def);
    }
    let mut read = HashMap::new();
    let mut order = ReadOrder {
        defs: Vec::with_capacity(model.defs().len()),
        repeats: Vec::new(),
    };
    for file in files {
        if !read.contains_key(&file) {
            read_file(an, file, &by_file, &mut read, &mut Vec::new(), &mut order);
        }
    }
    order
}

/// What [`read_order`] finds.
pub(crate) struct ReadOrder<'m> {
    /// The definitions, in the order GNU ld reads them.
    pub(crate) defs: Vec<&'m Def>,
    /// The `INCLUDE`s that read a file again, in the order GNU ld reads
    /// them.
    repeats: Vec<Repeat>,
}

/// An `INCLUDE` of a file that GNU ld has read before. The definitions of
/// the file are read again, and are not in [`ReadOrder::defs`] a second
/// time.
struct Repeat {
    /// The file with the `INCLUDE`.
    includer: FileId,
    /// The path in the `INCLUDE`.
    range: TextRange,
    target: FileId,
    /// The definitions of the file and of what it includes, as a range of
    /// [`ReadOrder::defs`].
    span: Range<usize>,
}

/// Appends the definitions of `file` to `out` in the order GNU ld reads
/// them, reading each `INCLUDE`d file that is not `read` yet where its
/// `INCLUDE` is.
fn read_file<'m>(
    an: &Analysis,
    file: FileId,
    by_file: &HashMap<FileId, Vec<&'m Def>>,
    read: &mut HashMap<FileId, Range<usize>>,
    stack: &mut Vec<FileId>,
    order: &mut ReadOrder<'m>,
) {
    let start = order.defs.len();
    stack.push(file);
    read.insert(file, start..start);
    let mut defs = by_file.get(&file).into_iter().flatten().copied().peekable();
    for (at, target) in an.resolved_includes(file) {
        while let Some(def) = defs.next_if(|d| d.name_range.start() < at.start()) {
            order.defs.push(def);
        }
        if let Some(span) = read.get(&target) {
            // An include cycle is no file read twice.
            if !stack.contains(&target) {
                order.repeats.push(Repeat {
                    includer: file,
                    range: at,
                    target,
                    span: span.clone(),
                });
            }
        } else {
            read_file(an, target, by_file, read, stack, order);
        }
    }
    order.defs.extend(defs);
    stack.pop();
    read.insert(file, start..order.defs.len());
}

/// The `INCLUDE`s of `file` that are part of an include cycle: the file
/// they include reads `file` again, through its own `INCLUDE`s. GNU ld
/// stops at an `INCLUDE` of a file it is reading ("linker script file
/// 'a.ld' appears multiple times"), which such a cycle comes to wherever
/// ld starts reading it; a file read twice one after the other is fine
/// (checked with GNU ld 2.42). ld finds an `INCLUDE` in its working
/// directory and the `-L` paths, not next to the script, where another
/// file may be: a Warning.
pub(super) fn include_cycles(an: &Analysis, file: FileId) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for (range, target) in an.resolved_includes(file) {
        let mut seen = HashSet::new();
        let mut next = vec![target];
        let mut cycle = false;
        while let Some(f) = next.pop() {
            if f == file {
                cycle = true;
                break;
            }
            if seen.insert(f) {
                next.extend(an.resolved_includes(f).into_iter().map(|(_, t)| t));
            }
        }
        if cycle {
            out.push(Diagnostic {
                range,
                severity: Severity::Warning,
                code: "include-cycle",
                message: format!(
                    "`{}` includes this file again, and GNU ld stops at an INCLUDE of a file \
                     it is reading: \"linker script file ... appears multiple times\"",
                    file_name(an, target)
                ),
            });
        }
    }
    out
}

/// The most files GNU ld reads in a chain of `INCLUDE`s, the outermost
/// script included: it stops at the `INCLUDE` of the 11th with "includes
/// nested too deeply" (checked with GNU ld 2.42, for a script given with
/// `-T`, with `-dT` or as an input file).
const MAX_INCLUDE_DEPTH: usize = 10;

/// The `INCLUDE`s of `file` that start chains of more files than GNU ld
/// reads, with `file` (see [`MAX_INCLUDE_DEPTH`]). `file` may itself be
/// read through `INCLUDE`s, which only makes the chain longer. A Warning,
/// as ld may find other files (see [`include_cycles`]).
pub(super) fn include_depth(an: &Analysis, file: FileId) -> Vec<Diagnostic> {
    let includes = an.resolved_includes(file);
    if includes.is_empty() {
        return Vec::new();
    }
    // The files in the longest chain each file starts, itself included,
    // worked out without recursion; an INCLUDE back into the chain (a
    // cycle, see `include_cycles`) adds nothing.
    let mut depth: HashMap<FileId, usize> = HashMap::new();
    let mut open = HashSet::new();
    let deepest =
        |target: FileId, depth: &mut HashMap<FileId, usize>, open: &mut HashSet<FileId>| {
            let mut stack = vec![(target, false)];
            while let Some((f, done)) = stack.pop() {
                if done {
                    let below = an
                        .resolved_includes(f)
                        .into_iter()
                        .map(|(_, t)| depth.get(&t).copied().unwrap_or(0))
                        .max()
                        .unwrap_or(0);
                    depth.insert(f, below + 1);
                    open.remove(&f);
                } else if !depth.contains_key(&f) && open.insert(f) {
                    stack.push((f, true));
                    for (_, t) in an.resolved_includes(f) {
                        if !depth.contains_key(&t) && !open.contains(&t) {
                            stack.push((t, false));
                        }
                    }
                }
            }
            depth.get(&target).copied().unwrap_or(0)
        };
    open.insert(file);
    let mut out = Vec::new();
    for (range, target) in includes {
        let files = 1 + deepest(target, &mut depth, &mut open);
        if files > MAX_INCLUDE_DEPTH {
            out.push(Diagnostic {
                range,
                severity: Severity::Warning,
                code: "include-depth",
                message: format!(
                    "this INCLUDE starts a chain of {files} files with this one, and GNU ld reads \
                     {MAX_INCLUDE_DEPTH} at most: it stops with \"includes nested too deeply\""
                ),
            });
        }
    }
    out
}

/// The uses of regions in `file` that GNU ld reads before the
/// definitions of their names, in the script `root`, where it stops: a
/// region placed in (`>A`, `AT>A`) before `REGION_ALIAS("A", ...)`, which
/// ld makes up there ("memory region `A' not declared") and then refuses
/// to alias ("redefinition of memory region alias"), and the region of a
/// `REGION_ALIAS` declared only after it ("memory region `RAM' for alias
/// `A' does not exist"; checked with GNU ld 2.42). `ORIGIN` and `LENGTH`
/// are evaluated later, and make up no region. A script given before
/// with `-T` may declare the region of an alias, a Warning; a region made
/// up at a use stops ld at the alias whatever it read before.
pub(super) fn region_alias_order(
    an: &Analysis,
    file: FileId,
    root: FileId,
    model: &Model,
    out: &mut Vec<Diagnostic>,
) {
    let refs = || {
        model
            .refs()
            .iter()
            .filter(|r| r.file == file && r.kind == DefKind::Region)
    };
    // Without a `REGION_ALIAS`, which ld reads as it comes to it, no use
    // comes too early.
    let aliases = || {
        model.defs().iter().any(|d| {
            d.kind == DefKind::Region
                && an.file_text(d.file)[d.full_range].starts_with("REGION_ALIAS")
        })
    };
    if refs().next().is_none() || !aliases() {
        return;
    }
    let positions = read_positions(an, root);
    let tree = an.parse(file).syntax_node();
    let mut covering = Covering::new(&tree);
    let severity = if unseen_definitions(an, root).is_some() {
        Severity::Warning
    } else {
        Severity::Error
    };
    for r in refs() {
        let used = region_use(&mut covering, r);
        if !matches!(
            used,
            RegionUse::Place | RegionUse::LoadPlace | RegionUse::Alias
        ) {
            continue;
        }
        let Some(at) = positions.at(r.file, r.range.start()) else {
            continue;
        };
        let defs: Vec<&Def> = model.defs_named(DefKind::Region, &r.name).collect();
        let later = |d: &&Def| {
            positions
                .at(d.file, d.name_range.start())
                .is_some_and(|p| p > at)
        };
        if defs.is_empty() || !defs.iter().all(later) {
            continue;
        }
        let is_alias = |d: &&Def| {
            defining_node(an, d).is_some_and(|n| n.kind() == SyntaxKind::REGION_ALIAS_CMD)
        };
        let name = &r.name;
        let (severity, message) = if used == RegionUse::Alias {
            let alias = covering
                .node(r.range)
                .and_then(|n| n.ancestors().find_map(RegionAlias::cast))
                .and_then(|a| a.alias())
                .map_or(String::new(), |a| format!(" `{}'", a.text()));
            let message = format!(
                "memory region `{name}` is defined only after this `REGION_ALIAS`, and GNU ld \
                 stops here unless a script read before declares it: \"memory region \
                 `{name}' for alias{alias} does not exist\""
            );
            (Severity::Warning, message)
        } else if defs.iter().any(is_alias) {
            let message = format!(
                "region alias `{name}` is defined only after this use, where GNU ld makes up a \
                 region `{name}`; it then stops at the `REGION_ALIAS`: \"redefinition of memory \
                 region alias `{name}'\". Define the alias before its first use"
            );
            (severity, message)
        } else {
            continue;
        };
        out.push(Diagnostic {
            range: r.range,
            severity,
            code: "region-alias-order",
            message,
        });
    }
}

/// Where GNU ld reads the text of the files of a script, as offsets into
/// the text it reads, the text of each `INCLUDE`d file where its
/// `INCLUDE` is (see [`read_order`]).
pub(crate) struct ReadPositions {
    /// For each file read, the pieces of its text read one after the other:
    /// where each starts and ends in the file, and where it starts in what
    /// ld reads.
    pieces: HashMap<FileId, Vec<(TextSize, TextSize, u64)>>,
}

impl ReadPositions {
    /// The position at which ld reads `offset` of `file`, if it reads it.
    pub(crate) fn at(&self, file: FileId, offset: TextSize) -> Option<u64> {
        self.pieces
            .get(&file)?
            .iter()
            .find(|&&(start, end, _)| start <= offset && offset <= end)
            .map(|&(start, _, at)| at + u64::from(u32::from(offset - start)))
    }
}

/// The [`ReadPositions`] of the files the script `root` reads.
pub(crate) fn read_positions(an: &Analysis, root: FileId) -> ReadPositions {
    let mut positions = ReadPositions {
        pieces: HashMap::new(),
    };
    let mut next = 0;
    read_pieces(an, root, &mut positions, &mut next);
    positions
}

/// Adds the pieces of `file`, read from `next` on, and of the files it
/// includes that are not read yet, to `positions`.
fn read_pieces(an: &Analysis, file: FileId, positions: &mut ReadPositions, next: &mut u64) {
    positions.pieces.insert(file, Vec::new());
    let end = TextSize::of(an.file_text(file));
    let mut start = TextSize::from(0);
    let add = |positions: &mut ReadPositions, next: &mut u64, from: TextSize, to: TextSize| {
        if let Some(pieces) = positions.pieces.get_mut(&file) {
            pieces.push((from, to, *next));
        }
        *next += u64::from(u32::from(to - from)) + 1;
    };
    for (at, target) in an.resolved_includes(file) {
        add(positions, next, start, at.end());
        start = at.end();
        if !positions.pieces.contains_key(&target) {
            read_pieces(an, target, positions, next);
        }
    }
    add(positions, next, start, end);
}

/// Whether the output section of `def` has a constraint (`ONLY_IF_RO`,
/// `ONLY_IF_RW` or `SPECIAL`).
fn has_constraint(an: &Analysis, def: &Def) -> bool {
    defining_node(an, def).is_some_and(|section| {
        section.kind() == SyntaxKind::OUTPUT_SECTION
            && section
                .children()
                .any(|n| n.kind() == SyntaxKind::SECTION_CONSTRAINT)
    })
}

/// Memory regions in `file` whose addresses overlap those of an earlier
/// region of the script `root`, in the order GNU ld reads them (see
/// [`read_order`]). When a region is redeclared, its later bounds replace
/// the earlier ones. Only regions whose origin and length are both known
/// are compared; aliases are not regions of their own.
pub(super) fn overlaps(
    an: &Analysis,
    file: FileId,
    root: FileId,
    order: &ReadOrder<'_>,
    out: &mut Vec<Diagnostic>,
) {
    let mut evaluator = eval::Evaluator::new(an, root);
    let mut active: Vec<(&str, Option<(u128, u128)>)> = Vec::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for &def in &order.defs {
        if def.kind != DefKind::Region {
            continue;
        }
        let Some(region) = defining_node(an, def).and_then(MemoryRegion::cast) else {
            continue;
        };
        let bounds = region
            .origin()
            .and_then(|o| evaluator.eval(&o))
            .zip(region.length().and_then(|l| evaluator.eval(&l)))
            .map(|(origin, length)| {
                let start = u128::from(origin);
                (start, start + u128::from(length))
            });
        if let Some((start, end)) = bounds {
            if def.file == file && start != end {
                let overlapped: Vec<String> = active
                    .iter()
                    .filter_map(|&(other, other_bounds)| {
                        let (s, e) = other_bounds?;
                        (other != def.name && s != e && s < end && start < e)
                            .then(|| format!("`{other}` ({s:#x}..{e:#x})"))
                    })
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
        match by_name.get(def.name.as_str()).copied() {
            Some(idx) => active[idx].1 = bounds,
            None => {
                by_name.insert(def.name.as_str(), active.len());
                active.push((def.name.as_str(), bounds));
            }
        }
    }
}

/// A use of an output section in `ADDR(...)` or `LOADADDR(...)` where
/// GNU ld surely evaluates it before it goes on to the next statement (see
/// [`section_use`]).
pub(super) struct SectionUse {
    /// The call.
    range: TextRange,
    /// The name of the section, without quotes.
    name: String,
    /// Where ld evaluates it: the sections defined before are placed.
    at: TextSize,
    /// What ld says where it stops.
    stops: String,
}

/// The use of a section in `call`, if it is an `ADDR(...)` or
/// `LOADADDR(...)` that GNU ld surely evaluates where it stops unless it
/// has placed the section: in the address, `SUBALIGN` or `AT(...)` of an
/// output section or overlay, or in an assignment to `.` in `SECTIONS`
/// (checked with GNU ld 2.42; ld works out the `SUBALIGN` of an overlay
/// for each of its sections that takes input sections). ld places an
/// output section once it has read what is in it, and works out its load
/// address after that: so `AT(ADDR(.a))` in `.a` is fine, but
/// `AT(LOADADDR(.a))` is not; the `AT(...)` of an overlay is that of its
/// first section.
pub(super) fn section_use(
    call: &SyntaxNode,
    kind: FragmentKind,
    ctx: &mut CheckContext,
) -> Option<SectionUse> {
    let expr = CallExpr::cast(call.clone())?;
    let func = expr.func_name();
    let address = match func.as_str() {
        "ADDR" => true,
        "LOADADDR" => false,
        _ => return None,
    };
    let Some(Expr::NameRef(arg)) = expr.args().next() else {
        return None;
    };
    let text = arg.text();
    let name = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(&text)
        .to_string();
    let (at, stops) = placed_before_in(call, address, kind)?;
    matches!(ctx.evaluated(call), Evaluated::Surely).then(|| SectionUse {
        range: call.text_range(),
        name,
        at,
        stops,
    })
}

/// Where GNU ld evaluates `call`, an `ADDR(...)` (`address`) or
/// `LOADADDR(...)`, if it stops there unless it has placed the section
/// (see [`section_use`]): the output sections read before that place are
/// placed. With what ld says where it stops. In a
/// [`FragmentKind::SectionsBody`] or [`FragmentKind::OutputSectionBody`]
/// fragment, top-level assignments to `.` are directly in `SECTIONS` or an
/// output section body.
pub(crate) fn placed_before_in(
    call: &SyntaxNode,
    address: bool,
    kind: FragmentKind,
) -> Option<(TextSize, String)> {
    use SyntaxKind::*;
    let name_start = |statement: &SyntaxNode| {
        statement
            .children()
            .find(|c| c.kind() == NAME)
            .map(|n| n.text_range().start())
    };
    let section_name = |statement: &SyntaxNode| {
        statement
            .children()
            .find(|c| c.kind() == NAME)
            .map(|n| n.text().to_string().trim_matches('"').to_string())
    };
    call.ancestors().skip(1).find_map(|node| {
        let found = match node.kind() {
            SECTION_ADDR | SUBALIGN_SPEC | AT_LMA => {
                let statement = node.parent()?;
                match (statement.kind(), node.kind()) {
                    (OUTPUT_SECTION, SECTION_ADDR) => (
                        name_start(&statement)?,
                        format!(
                            "non constant or forward reference address expression for section {}",
                            section_name(&statement)?
                        ),
                    ),
                    (OUTPUT_SECTION, SUBALIGN_SPEC) => (
                        name_start(&statement)?,
                        "nonconstant expression for subsection alignment".to_string(),
                    ),
                    (OUTPUT_SECTION, AT_LMA) => {
                        let start = name_start(&statement)?;
                        let at = if address {
                            start + TextSize::from(1)
                        } else {
                            start
                        };
                        (at, "nonconstant expression for load base".to_string())
                    }
                    (OVERLAY_CMD, SECTION_ADDR) => {
                        let first = statement.children().find(|c| c.kind() == OVERLAY_SECTION)?;
                        (
                            statement.text_range().start(),
                            format!(
                                "non constant or forward reference address expression for \
                                 section {}",
                                section_name(&first)?
                            ),
                        )
                    }
                    (OVERLAY_CMD, SUBALIGN_SPEC) => (
                        statement.text_range().start(),
                        "nonconstant expression for subsection alignment".to_string(),
                    ),
                    (OVERLAY_CMD, AT_LMA) => {
                        let first = statement.children().find(|c| c.kind() == OVERLAY_SECTION)?;
                        let at = if address {
                            name_start(&first)? + TextSize::from(1)
                        } else {
                            statement.text_range().start()
                        };
                        (at, "nonconstant expression for load base".to_string())
                    }
                    _ => return Some(None),
                }
            }
            ASSIGNMENT => {
                if !Assignment::cast(node.clone())?.target_is_dot() {
                    return Some(None);
                }
                let parent = node.parent()?;
                let at = match parent.kind() {
                    SECTIONS_CMD => node.text_range().start(),
                    SECTION_BODY => name_start(&parent.parent()?)?,
                    SCRIPT => match kind {
                        FragmentKind::SectionsBody | FragmentKind::OutputSectionBody => {
                            node.text_range().start()
                        }
                        _ => return Some(None),
                    },
                    _ => return Some(None),
                };
                (at, "invalid assignment to location counter".to_string())
            }
            SECTION_BODY | SECTIONS_CMD | OUTPUT_SECTION | OVERLAY_CMD | OVERLAY_SECTION
            | ALIGN_SPEC | FILL_EXPR | FILL_CMD | DATA_CMD | COMMAND | PROVIDE => {
                return Some(None)
            }
            _ => return None,
        };
        Some(Some(found))
    })?
}

/// The Warnings for the `uses` of output sections in `file` that GNU ld
/// has not placed where it evaluates them, in each script that `file` is
/// part of: it stops there, unless a script that it reads before places
/// the section (see [`section_use`]). A section that no script defines
/// has the Warning of that.
pub(super) fn unplaced_sections(
    an: &Analysis,
    file: FileId,
    uses: &[SectionUse],
    out: &mut Vec<Diagnostic>,
) {
    if uses.is_empty() {
        return;
    }
    #[derive(Copy, Clone)]
    struct PlacedSection {
        name_start: u64,
        name_end: u64,
        full_end: u64,
    }

    // For each root script, map each section name to the read positions of
    // its first definition.
    let scripts: Vec<(ReadPositions, HashMap<String, PlacedSection>)> = roots(an, file)
        .into_iter()
        .map(|root| {
            let model = an.model(root);
            let positions = read_positions(an, root);
            let mut first: HashMap<String, PlacedSection> = HashMap::new();
            for def in model.defs().iter().filter(|d| d.kind == DefKind::Section) {
                let (Some(name_start), Some(name_end), Some(full_end)) = (
                    positions.at(def.file, def.name_range.start()),
                    positions.at(def.file, def.name_range.end()),
                    positions.at(def.file, def.full_range.end()),
                ) else {
                    continue;
                };
                let placed = PlacedSection {
                    name_start,
                    name_end,
                    full_end,
                };
                first
                    .entry(def.name.clone())
                    .and_modify(|cur| {
                        if name_start < cur.name_start {
                            *cur = placed;
                        }
                    })
                    .or_insert(placed);
            }
            (positions, first)
        })
        .collect();
    for u in uses {
        let unplaced = !scripts.is_empty()
            && scripts.iter().all(|(positions, first)| {
                let Some(&placed) = first.get(&u.name) else {
                    return false;
                };
                let Some(use_pos) = positions.at(file, u.at) else {
                    return false;
                };
                // Unplaced if the section starts at or after the use, or if
                // the use is inside an included fragment within the section's
                // own body (strictly between `name_end` and `full_end`; an
                // `AT(ADDR(.s))` on `.s` itself sits at `name_start + 1 <= name_end`).
                placed.name_start >= use_pos
                    || (placed.name_end < use_pos && use_pos < placed.full_end)
            });
        if !unplaced {
            continue;
        }
        out.push(Diagnostic {
            range: u.range,
            severity: Severity::Warning,
            code: "unplaced-section",
            message: format!(
                "GNU ld has not placed `{name}` here yet, and stops with \"{stops}\"; it places \
                 an output section once it has read what is in it, and works out its load \
                 address after that (unless a script that ld reads before this one places \
                 `{name}`)",
                name = u.name,
                stops = u.stops,
            ),
        });
    }
}

/// The Error for `node`, a `REGION_ALIAS` whose alias name and target region
/// name are identical (as `REGION_ALIAS("A", A)`): GNU ld 2.42 rejects this
/// unconditionally — either `"memory region ... does not exist"` if the
/// region was not declared before, or `"redefinition of memory region alias"`
/// if it was.
pub(super) fn self_region_alias(node: &SyntaxNode) -> Option<Diagnostic> {
    let alias = RegionAlias::cast(node.clone())?;
    let name = alias.alias()?;
    let target = alias.region()?;
    let text = name.text();
    if text.is_empty() || text != target.text() {
        return None;
    }
    Some(Diagnostic {
        range: name.syntax().text_range(),
        severity: Severity::Error,
        code: "duplicate-region",
        message: format!(
            "`REGION_ALIAS` cannot give memory region `{text}` its own name as an alias: \
             GNU ld stops here whether `{text}` is declared before or not"
        ),
    })
}
