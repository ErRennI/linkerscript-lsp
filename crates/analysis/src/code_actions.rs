//! Quick fixes for the diagnostics of a file. Each fix removes the
//! diagnostic it is offered for, and makes the text read, for GNU ld
//! (2.42), as what was evidently meant; where that cannot be told, or ld
//! would not read the fixed text either, none is offered.

use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use syntax::ast::{AstNode, CallExpr};
use syntax::{lex, FragmentKind, SyntaxElement, SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::diagnostics::{
    assignment_operator, diagnostics, node_covering, placed_before, read_order, read_positions,
    roots, tree_errors, unseen_definitions, Diagnostic,
};
use crate::docs::{self, DocKind};
use crate::format::INDENT;
use crate::model::{defining_node, Def};
use crate::navigation::{check_not_reserved, inner_range, validate_bare_name};
use crate::{parse_number, Analysis, DefKind, FileId, Ref};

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
    code_actions_for(an, file, range, &diagnostics(an, file))
}

/// [`code_actions`] for `diagnostics`, the diagnostics of `file` as
/// [`diagnostics`] gives them, for a caller that has them already.
pub fn code_actions_for(
    an: &Analysis,
    file: FileId,
    range: TextRange,
    diagnostics: &[Diagnostic],
) -> Vec<CodeAction> {
    let fixes = Fixes {
        an,
        file,
        memory: OnceCell::new(),
        scripts: OnceCell::new(),
    };
    diagnostics
        .iter()
        .filter(|d| d.range.start() <= range.end() && range.start() <= d.range.end())
        .flat_map(|d| fixes.of(d))
        .collect()
}

/// The fixes for diagnostics of `file`, which share what they find out
/// about the file.
struct Fixes<'a> {
    an: &'a Analysis,
    file: FileId,
    /// Where "Add to MEMORY" adds a region, found for the first one.
    memory: OnceCell<Option<RegionPlace>>,
    /// How ld reads the scripts that the file is part of, found for the
    /// first fix that needs it.
    scripts: OnceCell<Vec<ReadScript>>,
}

/// The definitions of a script in the order GNU ld reads them (see
/// [`read_order`]).
struct ReadScript {
    /// The file and the start of the name of each definition, and the name
    /// of each output section.
    defs: Vec<(FileId, TextSize, Option<String>)>,
}

impl Fixes<'_> {
    /// The fixes of the diagnostic `d`, by its code.
    fn of(&self, d: &Diagnostic) -> Vec<CodeAction> {
        let (an, file) = (self.an, self.file);
        let fix = match d.code {
            "undefined-region" => {
                let mut found = change_to(self, d);
                found.extend(checked(an, d, self.add_to_memory(d)));
                return found;
            }
            "undefined-phdr" | "undefined-symbol" | "undefined-section" => {
                return change_to(self, d)
            }
            "glued-comma" => remove_comma(an, file, d),
            "glued-operator" => {
                parenthesize_address(an, file, d).or_else(|| space_slashes(an, file, d))
            }
            "assignment-as-file" => space_assignment(an, file, d),
            _ => None,
        };
        checked(an, d, fix).into_iter().collect()
    }

    /// How ld reads each script that the file is part of.
    fn scripts(&self) -> &[ReadScript] {
        self.scripts.get_or_init(|| {
            roots(self.an, self.file)
                .into_iter()
                .map(|root| {
                    let model = self.an.model(root);
                    let defs = read_order(self.an, root, &model)
                        .defs
                        .into_iter()
                        .map(|d| {
                            let section = (d.kind == DefKind::Section).then(|| d.name.clone());
                            (d.file, d.name_range.start(), section)
                        })
                        .collect();
                    ReadScript { defs }
                })
                .collect()
        })
    }
}

/// Whether `after` has more Errors of some code than `before`; both are
/// sorted codes (see [`tree_errors`]).
fn adds_errors(before: &[&str], after: &[&str]) -> bool {
    let count = |codes: &[&str], code: &str| codes.iter().filter(|&&c| c == code).count();
    after
        .chunk_by(|a, b| a == b)
        .any(|run| run.len() > count(before, run[0]))
}

/// The fix for `d` that `fix` titles and makes, unless the file after its
/// edit has more Errors of some kind that its tree tells than before,
/// anywhere (GNU ld would then most likely not read it either; see
/// [`tree_errors`]), or still has as many of the Warnings that
/// the parse tells, assignment-as-file, as `x=a, y=.;` in a section body
/// would with spaces around the first `=`: ld then reads `y=.` as a file
/// name. The other fixes resolve their diagnostic by what they write: a
/// name that is defined, or spaces that end a name.
fn checked(an: &Analysis, d: &Diagnostic, fix: Option<(String, FileEdit)>) -> Option<CodeAction> {
    let (title, edit) = fix?;
    let mut text = an.file_text(edit.file).to_string();
    text.replace_range(std::ops::Range::<usize>::from(edit.range), &edit.new_text);
    // A file that no `INCLUDE` names is read as its text says.
    let fixed = if an.includers(edit.file).is_empty() {
        crate::workspace::standalone_parse(&text)
    } else {
        syntax::parse_fragment(&text, an.fragment_kind(edit.file))
    };
    let before = an.parse(edit.file);
    let adds = adds_errors(&tree_errors(before), &tree_errors(&fixed));
    // A quoted name written is one string, which a lone `"` before it,
    // which ld skips, does not pair with.
    let quoted = matches!(lex(&edit.new_text).as_slice(), [t] if t.kind == SyntaxKind::STRING);
    if quoted {
        let start = edit.range.start();
        let string = fixed
            .syntax_node()
            .token_at_offset(start)
            .right_biased()
            .is_some_and(|t| {
                t.kind() == SyntaxKind::STRING
                    && t.text_range() == TextRange::at(start, TextSize::of(edit.new_text.as_str()))
            });
        if !string {
            return None;
        }
    }
    let resolved = d.code != "assignment-as-file"
        || fixed.assignments_read_as_files().len() < before.assignments_read_as_files().len();
    (!adds && resolved).then(|| CodeAction {
        title,
        diagnostic_code: d.code,
        diagnostic_range: d.range,
        edits: vec![edit],
    })
}

impl Fixes<'_> {
    /// "Add `name` to MEMORY" for the use, which `d` is about, of a region
    /// that is not defined: the line `name : ORIGIN = 0, LENGTH = 0`, for
    /// the user to fill in, where [`RegionPlace::of`] finds.
    ///
    /// The region has no attributes. ld (2.42) puts each output section
    /// that has no region of its own into the first region whose
    /// attributes match its flags, so a region with `(rwx)` would take in
    /// such sections, and they would overflow its length.
    ///
    /// None is offered where ld would read the region after a use that it
    /// looks the region up at (see [`looked_up_where_read`]).
    fn add_to_memory(&self, d: &Diagnostic) -> Option<(String, FileEdit)> {
        let (an, file) = (self.an, self.file);
        let place = self
            .memory
            .get_or_init(|| RegionPlace::of(an, file))
            .as_ref()?;
        let model = an.model(file);
        let r = model
            .refs()
            .iter()
            .find(|r| r.kind == DefKind::Region && r.file == file && r.range == d.range)?;
        let quoted = an.file_text(file)[r.range].starts_with('"');
        let name = if quoted || !is_bare_name(DefKind::Region, &r.name) {
            format!("\"{}\"", r.name)
        } else {
            r.name.clone()
        };
        let edit = place.edit(&format!("{name} : ORIGIN = 0, LENGTH = 0"));
        let early_uses = model.refs().iter().filter(|u| {
            u.kind == DefKind::Region && u.name == r.name && looked_up_where_read(an, u)
        });
        for early in early_uses {
            for reading in &place.readings {
                let added = reading.place(edit.file, edit.range.start());
                let used = reading.place(early.file, early.range.start());
                if added.is_some() && used.is_some() && added > used {
                    return None;
                }
            }
        }
        Some((format!("Add `{}` to MEMORY", r.name), edit))
    }
}

/// Where "Add to MEMORY" puts the line of a region used in a file.
struct RegionPlace {
    /// The file to edit.
    file: FileId,
    slot: Slot,
    /// How ld reads the scripts that the file of the use is part of.
    readings: Vec<Reading>,
}

/// A range that an edit replaces with a line between `before` and
/// `after`.
struct Slot {
    range: TextRange,
    before: String,
    after: String,
}

impl RegionPlace {
    /// Where to add a region used in `file`: at the end of the first
    /// MEMORY block of the file, else of the first one that GNU ld reads in
    /// the script, else in a new MEMORY block at the start of the file (a
    /// script, not a fragment).
    ///
    /// None where a definition may be in a file not seen, where the scripts
    /// that the file is part of read different MEMORY blocks first, or
    /// where the file to edit is read more than once (ld would read the
    /// region twice) or is another one outside the workspace.
    fn of(an: &Analysis, file: FileId) -> Option<RegionPlace> {
        if unseen_definitions(an, file).is_some() {
            return None;
        }
        let readings: Vec<Reading> = roots(an, file)
            .into_iter()
            .map(|root| Reading::of(an, root))
            .collect();
        let (target, slot) = match memory_block(an, file, &readings)? {
            Some((target, memory)) => (target, append_region(an, target, &memory)?),
            None if an.fragment_kind(file) == FragmentKind::Script => {
                (file, new_memory_block(an, file))
            }
            None => return None,
        };
        if readings
            .iter()
            .any(|reading| reading.again.contains(&target))
            || (target != file && !an.in_workspace(target))
        {
            return None;
        }
        Some(RegionPlace {
            file: target,
            slot,
            readings,
        })
    }

    /// The edit that adds the line `region`.
    fn edit(&self, region: &str) -> FileEdit {
        let Slot {
            range,
            before,
            after,
        } = &self.slot;
        FileEdit {
            file: self.file,
            range: *range,
            new_text: format!("{before}{region}{after}"),
        }
    }
}

/// Whether GNU ld (2.42) looks up the region that `r` uses where it reads
/// `r`, so that a region declared later is not the one used: the region of
/// a `REGION_ALIAS`, where ld stops ("memory region ... for alias ... does
/// not exist"), and an `ORIGIN` or `LENGTH` in a memory region, which ld
/// silently reads as 0 or the largest length. Other uses get the region
/// declared after them.
fn looked_up_where_read(an: &Analysis, r: &Ref) -> bool {
    node_covering(&an.parse(r.file).syntax_node(), r.range).is_some_and(|node| {
        node.ancestors().any(|n| {
            matches!(
                n.kind(),
                SyntaxKind::REGION_ALIAS_CMD | SyntaxKind::MEMORY_REGION
            )
        })
    })
}

/// How GNU ld reads the files of a script: each where its `INCLUDE` is, an
/// include cycle not followed around.
struct Reading {
    /// The offsets of the `INCLUDE`s through which ld first reads each file
    /// it reads, from the script on.
    first: HashMap<FileId, Vec<TextSize>>,
    /// The files that ld reads more than once.
    again: HashSet<FileId>,
}

impl Reading {
    fn of(an: &Analysis, root: FileId) -> Reading {
        let mut reading = Reading {
            first: HashMap::new(),
            again: HashSet::new(),
        };
        reading.read(an, root, &mut Vec::new(), &mut Vec::new());
        reading
    }

    /// Reads `file`, reached through the `INCLUDE`s at `path` of the files
    /// on `stack`. A file read twice already is not read again: what it
    /// includes is read twice already too.
    fn read(
        &mut self,
        an: &Analysis,
        file: FileId,
        path: &mut Vec<TextSize>,
        stack: &mut Vec<FileId>,
    ) {
        match self.first.entry(file) {
            Entry::Occupied(_) => {
                self.again.insert(file);
            }
            Entry::Vacant(first) => {
                first.insert(path.clone());
            }
        }
        stack.push(file);
        for (at, target) in an.resolved_includes(file) {
            if !stack.contains(&target) && !self.again.contains(&target) {
                path.push(at.start());
                self.read(an, target, path, stack);
                path.pop();
            }
        }
        stack.pop();
    }

    /// Where ld first reads `offset` in `file`, as a key that orders such
    /// places as ld reads them; `None` if it does not read `file`.
    fn place(&self, file: FileId, offset: TextSize) -> Option<Vec<TextSize>> {
        let mut place = self.first.get(&file)?.clone();
        place.push(offset);
        Some(place)
    }
}

/// The MEMORY block to add a region to for a use in `file`: the first one
/// of `file`, else the first one that ld reads in each of `readings`, the
/// scripts that `file` is part of; `Some(None)` if they read none, and
/// `None` if they read different ones first.
fn memory_block(
    an: &Analysis,
    file: FileId,
    readings: &[Reading],
) -> Option<Option<(FileId, SyntaxNode)>> {
    if let Some(memory) = first_memory_block(an, file) {
        return Some(Some((file, memory)));
    }
    let blocks: Vec<(FileId, SyntaxNode)> = an
        .include_closure(file)
        .into_iter()
        .filter_map(|f| Some((f, first_memory_block(an, f)?)))
        .collect();
    let firsts: Vec<Option<&(FileId, SyntaxNode)>> = readings
        .iter()
        .map(|reading| {
            blocks
                .iter()
                .filter_map(|block| {
                    let place = reading.place(block.0, block.1.text_range().start())?;
                    Some((place, block))
                })
                .min_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, block)| block)
        })
        .collect();
    let first = *firsts.first()?;
    let file_of = |block: Option<&(FileId, SyntaxNode)>| block.map(|b| b.0);
    firsts
        .iter()
        .all(|&other| file_of(other) == file_of(first))
        .then(|| first.cloned())
}

/// The first MEMORY block of `file`.
fn first_memory_block(an: &Analysis, file: FileId) -> Option<SyntaxNode> {
    an.parse(file)
        .syntax_node()
        .children()
        .find(|n| n.kind() == SyntaxKind::MEMORY_CMD)
}

/// Where a region goes at the end of `memory`, a MEMORY block of `file`:
/// before its `}`, on a line of its own, indented one level deeper than the
/// block. A `}` after other text goes on a line of its own too.
fn append_region(an: &Analysis, file: FileId, memory: &SyntaxNode) -> Option<Slot> {
    let text = an.file_text(file);
    let eol = line_ending(text);
    let close = memory
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::R_CURLY)?;
    let close = usize::from(close.text_range().start());
    let line_start = |at: usize| text[..at].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let indent_at = |line: usize| {
        let code = text[line..].trim_start_matches([' ', '\t']);
        &text[line..text.len() - code.len()]
    };
    let indent = indent_at(line_start(usize::from(memory.text_range().start())));
    let line = line_start(close);
    let (range, before, after) = if line + indent_at(line).len() == close {
        // The `}` starts its line.
        (
            TextRange::empty(offset(line)),
            format!("{indent}{INDENT}"),
            eol.to_string(),
        )
    } else {
        let start = text[..close].trim_end_matches([' ', '\t']).len();
        (
            TextRange::new(offset(start), offset(close)),
            format!("{eol}{indent}{INDENT}"),
            format!("{eol}{indent}"),
        )
    };
    Some(Slot {
        range,
        before,
        after,
    })
}

/// Where a region goes in a new MEMORY block at the start of `file`, after
/// a byte order mark and the comments it starts with, apart from them and
/// what follows by a blank line.
fn new_memory_block(an: &Analysis, file: FileId) -> Slot {
    let text = an.file_text(file);
    let eol = line_ending(text);
    let mut start = TextSize::from(0);
    let mut comments = false;
    let mut code = TextSize::of(text);
    let root = an.parse(file).syntax_node();
    for token in root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        let range = token.text_range();
        match token.kind() {
            SyntaxKind::COMMENT => {
                start = range.end();
                comments = true;
            }
            SyntaxKind::ERROR if range.start() == 0.into() && token.text() == "\u{feff}" => {
                start = range.end();
            }
            SyntaxKind::WHITESPACE => {}
            // Code, or a character that ld skips, which stays where it is.
            _ => {
                code = range.start();
                break;
            }
        }
    }
    let blank = if comments {
        eol.repeat(2)
    } else {
        String::new()
    };
    let after = if code < TextSize::of(text) { eol } else { "" };
    Slot {
        range: TextRange::new(start, code),
        before: format!("{blank}MEMORY{eol}{{{eol}{INDENT}"),
        after: format!("{eol}}}{eol}{after}"),
    }
}

/// The line ending of most lines of `text`, `\r\n` or `\n`: the first one
/// on a tie, `\n` if it has none.
fn line_ending(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let first_crlf = text.find('\n').is_some_and(|i| text[..i].ends_with('\r'));
    if crlf > lf || (crlf == lf && first_crlf) {
        "\r\n"
    } else {
        "\n"
    }
}

fn offset(at: usize) -> TextSize {
    TextSize::try_from(at).expect("the offsets of a text fit in a `TextSize`")
}

/// "Remove the comma" for a pattern that a comma is glued to the end of,
/// or a file name pattern that one starts, or "Remove the commas" for one
/// that several are (`.a,,`). GNU ld (2.42)
/// has no comma between patterns: it reads those glued to a pattern as part
/// of it, also with a space after them, and one on its own as a pattern or
/// file of its own (`* , (.t)` names the file `,`), so only without the
/// commas does it read the patterns as written. None is offered in a
/// `SORT(...)` of more than one pattern, which ld rejects with the comma
/// and without.
fn remove_comma(an: &Analysis, file: FileId, d: &Diagnostic) -> Option<(String, FileEdit)> {
    let is_pattern = |n: &SyntaxNode| {
        matches!(
            n.kind(),
            SyntaxKind::SECTION_PATTERN | SyntaxKind::FILE_PATTERN
        )
    };
    let pattern = node_covering(&an.parse(file).syntax_node(), d.range)?
        .ancestors()
        .find(|n| is_pattern(n) && n.text_range() == d.range)?;
    if let Some(sort) = pattern
        .parent()
        .filter(|p| p.kind() == SyntaxKind::SORT_SPEC)
    {
        if sort.children().filter(is_pattern).count() > 1 {
            return None;
        }
    }
    let parts: Vec<SyntaxElement> = pattern.children_with_tokens().collect();
    let glued = parts
        .iter()
        .rev()
        .take_while(|part| part.kind() == SyntaxKind::COMMA)
        .count();
    // Or those that a file name pattern starts with, as in `,*(.a)`.
    let leading = parts
        .iter()
        .take_while(|part| part.kind() == SyntaxKind::COMMA)
        .count();
    let edit = if leading > 0 && glued > 0 && leading + glued < parts.len() {
        // Both, as in `,*.a,(.data)`: the pattern keeps what is between.
        let kept = &parts[leading..parts.len() - glued];
        let kept = TextRange::new(
            kept.first()?.text_range().start(),
            kept.last()?.text_range().end(),
        );
        FileEdit {
            file,
            range: pattern.text_range(),
            new_text: an.file_text(file)[kept].to_string(),
        }
    } else {
        let commas = if glued == 0 {
            &parts[..leading]
        } else {
            &parts[parts.len() - glued..]
        };
        FileEdit {
            file,
            range: TextRange::new(
                commas.first()?.text_range().start(),
                commas.last()?.text_range().end(),
            ),
            new_text: String::new(),
        }
    };
    let glued = if leading + glued < parts.len() {
        leading + glued
    } else {
        glued.max(leading)
    };
    let title = if glued == 1 {
        "Remove the comma"
    } else {
        "Remove the commas"
    };
    Some((title.to_string(), edit))
}

/// "Put `base+0x10` in parentheses" for the first word of an output
/// section's address that GNU ld (2.42) reads as one symbol name, as it
/// reads names in commands there: in parentheses, ld reads an expression.
fn parenthesize_address(an: &Analysis, file: FileId, d: &Diagnostic) -> Option<(String, FileEdit)> {
    let root = an.parse(file).syntax_node();
    let name = node_covering(&root, d.range)?
        .ancestors()
        .find(|n| n.kind() == SyntaxKind::NAME_REF && n.text_range() == d.range)?;
    let address = name
        .ancestors()
        .find(|n| n.kind() == SyntaxKind::SECTION_ADDR)
        .filter(|a| a.text_range().start() == d.range.start())?;
    address
        .parent()
        .filter(|p| p.kind() == SyntaxKind::OUTPUT_SECTION)?;
    let written = &an.file_text(file)[d.range];
    if !crate::diagnostics::glued_as_in_commands(written)
        || !crate::diagnostics::parenthesized_reads_expression(written)
    {
        return None;
    }
    let edit = FileEdit {
        file,
        range: d.range,
        new_text: format!("({written})"),
    };
    Some((format!("Put `{written}` in parentheses"), edit))
}

/// "Add spaces around `/`" for a name in an expression with a `/` glued
/// into it, such as `y/2`, which GNU ld reads as one symbol name: each `/`
/// spaced, so that ld reads divisions. Each operand must then read as one:
/// a name, a number, `.` or `SIZEOF_HEADERS`, complemented or not
/// (`a/~b`); the last one may also be a function called (`y/MAX(a, b)`),
/// or what follows a name that ends in `/` (`y/ 2`, `y/-1`). For ld `~` is
/// no operator between two operands, so a name with one there (`a~b`,
/// `a/b~c`) gets no fix. Where a comment follows a name that ends in `/`,
/// as in `y/* c */`, that `/` is spaced before only, which makes ld read
/// the comment ("Add a space before `/*`"). A name that starts with `~`
/// gets none: ld reads it so only as in commands, as in the first word of
/// an output section's address, where the `~` stays part of the name
/// before the first `/` (`~y / 2` divides the symbol `~y`).
fn space_slashes(an: &Analysis, file: FileId, d: &Diagnostic) -> Option<(String, FileEdit)> {
    let text = an.file_text(file);
    let written = &text[d.range];
    if written.starts_with('~') {
        return None;
    }
    let rest = &text[usize::from(d.range.end())..];
    let pieces: Vec<&str> = written.split('/').collect();
    let last = pieces.len() - 1;
    if last == 0 {
        return None;
    }
    for (i, piece) in pieces.iter().enumerate() {
        let operand = piece.trim_start_matches('~');
        let reads = if i == last && piece.is_empty() {
            // What follows is the operand.
            true
        } else if i == last && rest.trim_start().starts_with('(') {
            builtin(operand).is_some_and(|f| f.signature.contains('('))
        } else {
            is_operand(operand)
        };
        if !reads {
            return None;
        }
    }
    // Right after the name, `/*` opens no comment for ld; with a space
    // before it, it does.
    let comment = pieces[last].is_empty() && rest.starts_with('*') && rest[1..].contains("*/");
    let (spaced, title) = if comment {
        let spaced = format!("{} /", pieces[..last].join(" / "));
        let title = if last == 1 {
            "Add a space before `/*`"
        } else {
            "Add spaces around `/`"
        };
        (spaced, title)
    } else {
        let mut spaced = pieces.join(" / ");
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            spaced.truncate(spaced.trim_end().len());
        }
        (spaced, "Add spaces around `/`")
    };
    let edit = FileEdit {
        file,
        range: d.range,
        new_text: spaced,
    };
    Some((title.to_string(), edit))
}

/// Whether `text` alone reads as one operand in an expression: `.`, a
/// valid number, a symbol name or a builtin value that takes no
/// parentheses (`SIZEOF_HEADERS`).
fn is_operand(text: &str) -> bool {
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        parse_number(text).is_some()
    } else {
        text == "."
            || (!text.contains('~') && is_bare_name(DefKind::Symbol, text))
            || builtin(text).is_some_and(|f| !f.signature.contains('('))
    }
}

/// The builtin function of expressions named `name`.
fn builtin(name: &str) -> Option<&'static docs::KeywordDoc> {
    docs::lookup(name).filter(|d| d.kind == DocKind::Function)
}

/// "Add spaces around `=`", or around the operator written, for an
/// assignment in an output section body that GNU ld (2.42) reads as file
/// names, as it does `_etext=.;` or `x =1;`: with spaces around the
/// operator, ld reads the assignment. Where no `;` ends it, as in
/// `x=. *(.data)`, nor a comma that ld would read as its separator then,
/// the fix adds one ("Add spaces around `=` and a `;`").
fn space_assignment(an: &Analysis, file: FileId, d: &Diagnostic) -> Option<(String, FileEdit)> {
    let text = an.file_text(file);
    let written = &text[d.range];
    let ended = written.ends_with(',')
        || text[usize::from(d.range.end())..]
            .trim_start()
            .starts_with(';');
    let op = assignment_operator(written)?;
    if !reads_as_expression(&written[op.end..]) {
        return None;
    }
    let before = if written[..op.start].ends_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let after = if written[op.end..].starts_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let op_text = &written[op.clone()];
    if !ended {
        let edit = FileEdit {
            file,
            range: TextRange::new(d.range.start() + offset(op.start), d.range.end()),
            new_text: format!("{before}{op_text}{after}{};", &written[op.end..]),
        };
        return Some((format!("Add spaces around `{op_text}` and a `;`"), edit));
    }
    let edit = FileEdit {
        file,
        range: TextRange::new(
            d.range.start() + offset(op.start),
            d.range.start() + offset(op.end),
        ),
        new_text: format!("{before}{op_text}{after}"),
    };
    Some((format!("Add spaces around `{op_text}`"), edit))
}

/// Whether `value`, the value of an assignment that a fix would make GNU ld
/// read, reads as an expression: it is not empty, each of its numbers is
/// valid, and each name called in it is a function of expressions. ld
/// stops with a syntax error at `1NOCROSSREFS` or `RALIGN(4)`.
fn reads_as_expression(value: &str) -> bool {
    let tokens: Vec<(SyntaxKind, &str)> = lex(value)
        .into_iter()
        .scan(0usize, |start, token| {
            let at = *start;
            *start += usize::from(token.len);
            Some((token.kind, &value[at..*start]))
        })
        .filter(|(kind, _)| !kind.is_trivia())
        .collect();
    !tokens.is_empty()
        && tokens
            .iter()
            .enumerate()
            .all(|(i, &(kind, text))| match kind {
                SyntaxKind::NUMBER => parse_number(text).is_some(),
                SyntaxKind::IDENT
                    if tokens
                        .get(i + 1)
                        .is_some_and(|t| t.0 == SyntaxKind::L_PAREN) =>
                {
                    builtin(text).is_some_and(|f| f.signature.contains('('))
                }
                _ => true,
            })
}

/// The most names offered for a misspelled one.
const MAX_SUGGESTIONS: usize = 3;

/// "Change to `name`" for the defined names closest to the undefined one
/// that `d` is about: those of its kind, in the include closure.
fn change_to(fixes: &Fixes, d: &Diagnostic) -> Vec<CodeAction> {
    let (an, file) = (fixes.an, fixes.file);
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
        usable_sections(fixes, r)
    } else {
        None
    };
    // A region alias that ld reads after the use stops it there (see
    // `diagnostics::region_alias_order`).
    let alias_read_after = |def: &Def| {
        def.kind == DefKind::Region
            && defining_node(an, def).is_some_and(|n| n.kind() == SyntaxKind::REGION_ALIAS_CMD)
            && roots(an, file).into_iter().any(|root| {
                let positions = read_positions(an, root);
                match (
                    positions.at(def.file, def.name_range.start()),
                    positions.at(r.file, r.range.start()),
                ) {
                    (Some(def), Some(used)) => def > used,
                    _ => true,
                }
            })
    };
    // `x += 1` defines `x` only where something else does.
    let only_compound = |def: &Def| {
        def.kind == DefKind::Symbol
            && model
                .defs_named(DefKind::Symbol, &def.name)
                .all(|d| d.compound)
    };
    let mut close: Vec<(usize, &str)> = model
        .defs()
        .iter()
        .filter(|def| def.kind == r.kind && def.name != r.name)
        // `. = ...` defines no name, and `/DISCARD/` is no section.
        .filter(|def| def.name != "." && def.name != "/DISCARD/")
        .filter(|def| usable.as_ref().is_none_or(|u| u.contains(&def.name)))
        .filter(|def| !only_compound(def) && !alias_read_after(def))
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
    // A quoted name may pair with a `"` that no `"` followed before, which
    // ld skips: `checked` leaves out such a change.
    close
        .into_iter()
        .filter_map(|(_, name)| {
            let fix = (format!("Change to `{name}`"), replacement(an, r, name));
            checked(an, d, Some(fix))
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// The output sections that GNU ld (2.42) takes where `r`, the argument of
/// a section function, is; `None` if it takes all of them. In the address,
/// `SUBALIGN` or `AT(...)` of an output section or overlay and in an
/// assignment to `.`, `ADDR` and `LOADADDR` need the section placed
/// already, which is so only of those it has read before (see
/// `diagnostics::placed_before`); in `ALIGN(...)` and a fill after a
/// section, no section function is constant enough.
fn usable_sections(fixes: &Fixes, r: &Ref) -> Option<HashSet<String>> {
    let an = fixes.an;
    let node = node_covering(&an.parse(r.file).syntax_node(), r.range)?;
    let call = node
        .ancestors()
        .find(|n| n.kind() == SyntaxKind::CALL_EXPR)?;
    let part = node.ancestors().find(|n| {
        matches!(
            n.kind(),
            SyntaxKind::SECTION_BODY | SyntaxKind::ALIGN_SPEC | SyntaxKind::FILL_EXPR
        )
    });
    if part.is_some_and(|p| p.kind() != SyntaxKind::SECTION_BODY) {
        return Some(HashSet::new());
    }
    let address = match CallExpr::cast(call.clone())?.func_name().as_str() {
        "ADDR" => true,
        "LOADADDR" => false,
        _ => return None,
    };
    let (at, _) = placed_before(&call, address)?;
    let mut usable: Option<HashSet<String>> = None;
    for script in fixes.scripts() {
        let names: HashSet<String> = script
            .defs
            .iter()
            .take_while(|&&(file, def, _)| file != r.file || def < at)
            .filter_map(|(_, _, section)| section.clone())
            .collect();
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
/// used, and, for a region, where it is declared in MEMORY after another
/// one: ld reads such a name in an expression, so that it reads `BBB` there
/// as a number (see [`check_not_reserved`]).
pub(crate) fn is_bare_name(kind: DefKind, name: &str) -> bool {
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
