//! Diagnostics of a file: syntax errors, invalid characters, names that
//! are not defined or defined twice, overlapping memory regions, unknown
//! functions, wrong argument counts and invalid numbers.
//!
//! Severities follow what GNU ld (2.42) does: what it rejects is an error,
//! what it accepts is at most a warning. So is what may be fine: a symbol
//! can come from an object file, and an `INCLUDE`d file can come from a
//! library search path or a build directory. What ld rejects for a missing
//! definition (an undefined segment, a `REGION_ALIAS` of an undefined
//! region) is only a warning when a file that might define it was not seen.

mod calls;
mod const_eval;
mod names;
mod script_order;
mod sections;
mod syntax_traps;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use syntax::{NodeOrToken, SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::{ld_stack, Analysis, DefKind, FileId, Model};

pub(crate) use crate::tree::node_covering;
pub(crate) use names::{glued_as_in_commands, parenthesized_reads_expression, unseen_definitions};
pub(crate) use script_order::{
    placed_before_in, read_order, read_positions, roots, ReadOrder, ReadPositions,
};
pub(crate) use syntax_traps::assignment_operator;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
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
    let text = an.file_text(file);
    let mut covering = Covering::new(&root);
    for &range in parse.invalid_chars() {
        out.push(syntax_traps::invalid_chars(
            &text[range],
            range,
            syntax_traps::in_file_list(&mut covering, range),
        ));
    }
    for &range in parse.assignments_read_as_files() {
        let ended =
            text[range].ends_with(',') || text[range.end().into()..].trim_start().starts_with(';');
        out.push(syntax_traps::assignment_as_file(
            &mut covering,
            &text[range],
            range,
            ended,
        ));
    }
    out.extend(script_order::include_cycles(an, file));
    out.extend(script_order::include_depth(an, file));
    if let Some(range) = ld_stack::overflow(&root) {
        out.push(Diagnostic {
            range,
            severity: Severity::Error,
            code: "parser-stack",
            message: "GNU ld's parser runs out of stack here: it holds 10 000 states at most, \
                      and the nesting this far takes more; ld stops with \"memory exhausted\""
                .to_string(),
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
    // Calls, numbers and the nodes whose names need no definition, in one
    // walk over the nodes: walking a tree costs. Its diagnostics go after
    // those of the undefined names, which need the nodes it finds.
    let kind = an.fragment_kind(file);
    let mut ctx = CheckContext::for_file(an, file, parse);
    let mut walked = Vec::new();
    let mut numbers = Vec::new();
    let mut exempting = names::Exempting::default();
    let mut section_uses = Vec::new();
    for node in root.descendants() {
        node_checks(&node, parse, &mut ctx, &mut walked, &mut numbers);
        match node.kind() {
            SyntaxKind::CALL_EXPR => {
                section_uses.extend(script_order::section_use(&node, kind, &mut ctx));
                exempting.add(node);
            }
            SyntaxKind::COMMAND => exempting.add(node),
            _ => {}
        }
    }
    names::undefined_names(an, file, &root, &exempting, &mut out);
    script_order::unplaced_sections(an, file, &section_uses, &mut out);
    for root_file in roots(an, file) {
        let model = an.model(root_file);
        let order: ReadOrder<'_> = read_order(an, root_file, &model);
        script_order::duplicates(an, file, &order, &mut out);
        script_order::overlaps(an, file, root_file, &order, &mut out);
        script_order::region_alias_order(an, file, root_file, &model, &mut out);
    }
    out.append(&mut walked);
    out.append(&mut numbers);
    finish(out)
}

/// The diagnostics that `node` of `parse` tells alone, in the walk of
/// [`diagnostics`] and of [`tree_errors`]: those of numbers go to
/// `numbers`, the others to `walked`.
fn node_checks(
    node: &SyntaxNode,
    parse: &syntax::Parse,
    ctx: &mut CheckContext,
    walked: &mut Vec<Diagnostic>,
    numbers: &mut Vec<Diagnostic>,
) {
    if const_eval::may_divide(node.kind()) && const_eval::is_whole_expression(node) {
        const_eval::constant_divisions(node, ctx, walked);
    }
    match node.kind() {
        SyntaxKind::CALL_EXPR => {
            calls::call(node, ctx, walked);
            sections::statement_errors(node, ctx, walked);
        }
        SyntaxKind::COMMAND => {}
        SyntaxKind::ARG_LIST => walked.extend(syntax_traps::skipped_in_file_list(node)),
        SyntaxKind::LITERAL => const_eval::number(node, numbers),
        SyntaxKind::SECTION_PATTERN | SyntaxKind::FILE_PATTERN => {
            if node.kind() == SyntaxKind::FILE_PATTERN {
                walked.extend(syntax_traps::command_as_file(node));
            }
            // A file name of what reads as an assignment has the Warning
            // of that.
            walked.extend(syntax_traps::glued_comma(node).filter(|d| {
                !syntax_traps::contained_in_any_range(parse.assignments_read_as_files(), d.range)
            }));
        }
        SyntaxKind::INPUT_SECTION_FLAGS => syntax_traps::unknown_section_flags(node, walked),
        SyntaxKind::PHDR => walked.extend(sections::segment_type(node, ctx)),
        _ => sections::statement_errors(node, ctx, walked),
    }
}

/// The codes of the Errors that the tree `parse` of a file tells alone,
/// without the files it includes or that include it, sorted, once for each
/// place: its syntax errors, GNU ld's parser stack, and those of the walk
/// over its nodes (see [`node_checks`]), such as unknown functions,
/// invalid numbers and constant divisions. A quick fix must not add any
/// (see `code_actions::checked`).
pub(crate) fn tree_errors(parse: &syntax::Parse) -> Vec<&'static str> {
    let root = parse.syntax_node();
    let mut ctx = CheckContext::for_parse(parse);
    let mut found = Vec::new();
    let mut numbers = Vec::new();
    for node in root.descendants() {
        node_checks(&node, parse, &mut ctx, &mut found, &mut numbers);
    }
    found.append(&mut numbers);
    let mut seen = HashSet::new();
    let mut codes: Vec<&'static str> = found
        .into_iter()
        .filter(|d| d.severity == Severity::Error && seen.insert((d.range, d.code)))
        .map(|d| d.code)
        .collect();
    codes.extend(parse.errors().iter().map(|_| "syntax"));
    codes.extend(ld_stack::overflow(&root).map(|_| "parser-stack"));
    codes.sort_unstable();
    codes
}

/// Sorts `diags` by start and drops repeats of a code on a range, keeping
/// `Severity::Error` over `Severity::Warning` when both appear on the same
/// `(range, code)`.
fn finish(mut diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diags.sort_by_key(|d| {
        (
            d.range.start(),
            d.range.end(),
            u8::from(d.severity != Severity::Error),
        )
    });
    let mut seen = HashSet::new();
    diags.retain(|d| seen.insert((d.range, d.code)));
    diags
}

pub(super) fn file_name(an: &Analysis, file: FileId) -> String {
    let path = an.file_path(file);
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Per-file state shared across `node_checks` so deep expressions and files
/// with many errors or `CONSTANT(...)` divisions stay linear and bounded.
struct CheckContext {
    /// Remaining node-evaluation budget for `eval_time_divisions` across the
    /// whole file.
    eval_time_budget: usize,
    /// Sorted start offsets of syntax errors in `parse`, for O(log E) lookup.
    error_starts: Vec<TextSize>,
    /// Memoized parse-time folded values of `TERNARY_EXPR` conditions by
    /// condition range, populated once per enclosing whole expression.
    ternary_conds: HashMap<TextRange, Option<u64>>,
    /// Memoized [`CheckContext::evaluated`] results by `(kind, range)`.
    evaluated_cache: HashMap<(SyntaxKind, TextRange), sections::Evaluated>,
    /// `(model, has_unseen)` for `script_may_define` in `diagnostics()`, or
    /// `None` in `tree_errors()` where `DEFINED`-only warnings are ignored.
    defined_lookup: Option<(Arc<Model>, bool)>,
}

impl CheckContext {
    fn for_file(an: &Analysis, file: FileId, parse: &syntax::Parse) -> Self {
        let mut ctx = Self::for_parse(parse);
        ctx.defined_lookup = Some((an.model(file), unseen_definitions(an, file).is_some()));
        ctx
    }

    fn for_parse(parse: &syntax::Parse) -> Self {
        let mut error_starts: Vec<TextSize> =
            parse.errors().iter().map(|e| e.range.start()).collect();
        error_starts.sort_unstable();
        CheckContext {
            eval_time_budget: const_eval::EVAL_TIME_BUDGET,
            error_starts,
            ternary_conds: HashMap::new(),
            evaluated_cache: HashMap::new(),
            defined_lookup: None,
        }
    }

    /// Whether any syntax error starts strictly inside `range`
    /// (`range.start() <= err_start < range.end()`).
    pub(super) fn has_error_in(&self, range: TextRange) -> bool {
        let idx = self.error_starts.partition_point(|&s| s < range.start());
        self.error_starts.get(idx).is_some_and(|&s| s < range.end())
    }

    /// Whether the script (or an unseen included file) may define one of
    /// `names`, checked against the cached [`Model`] in O(log D) per name.
    pub(super) fn script_may_define(&self, names: &[String]) -> bool {
        let Some((model, has_unseen)) = &self.defined_lookup else {
            return true;
        };
        if *has_unseen {
            return true;
        }
        names
            .iter()
            .any(|name| model.defs_named(DefKind::Symbol, name).next().is_some())
    }
}

/// Finds [`node_covering`] one range after another in a tree, keeping the
/// nodes that hold the range found last, from the root down: the search
/// for the next range goes up from there as far as needed, and down again.
/// A search from the root goes as deep as the node it finds, and the uses
/// of names in a `DEFINED(c) ? c : ...` chain are as deep as the chain is
/// long; for ranges in text order, the searches from one to the next walk
/// each edge of the tree at most twice in all. What exempts a use of a
/// name from a definition there (see `names::is_exempt_symbol`), and whether
/// they are in a file list (see [`syntax_traps::in_file_list`]), is kept
/// along these nodes, so that no use looks at all the nodes around it
/// either.
pub(super) struct Covering<'a> {
    root: &'a SyntaxNode,
    /// The nodes from the root down to the one found last, each with the
    /// names that its parent guards in it (see [`names::guarded_in`]).
    path: Vec<(SyntaxNode, Vec<String>)>,
    /// How many nodes of `path` are [`names::is_exempting`].
    exempting: usize,
    /// How many nodes of `path` are [`syntax_traps::is_file_list`].
    file_lists: usize,
    /// The names that nodes of `path` guard, with how many guard each.
    guarded: HashMap<String, usize>,
}

impl<'a> Covering<'a> {
    pub(super) fn new(root: &'a SyntaxNode) -> Self {
        let mut covering = Covering {
            root,
            path: Vec::new(),
            exempting: 0,
            file_lists: 0,
            guarded: HashMap::new(),
        };
        covering.push(root.clone());
        covering
    }

    /// `node_covering(root, range)`.
    pub(super) fn node(&mut self, range: TextRange) -> Option<SyntaxNode> {
        if !self.root.text_range().contains_range(range) {
            return None;
        }
        // The nodes that hold a range that is not empty are the ancestors of
        // the one that covers it, so the search from one of them ends where
        // the search from the root does. An empty range may be at the end
        // of one node and the start of another: it is looked up from the
        // root.
        while self.path.len() > 1
            && (range.is_empty() || !self.innermost().text_range().contains_range(range))
        {
            self.pop();
        }
        // As `SyntaxNode::covering_element` goes down, with the parent of
        // the token it may end at.
        while let Some(NodeOrToken::Node(child)) = self.innermost().child_or_token_at_range(range) {
            self.push(child);
        }
        Some(self.innermost().clone())
    }

    /// Whether a use of `name` in the node found last needs no definition:
    /// that node or one around it [`names::is_exempting`], or guards `name`
    /// in it.
    pub(super) fn exempts(&self, name: &str) -> bool {
        self.exempting > 0 || self.guarded.contains_key(name)
    }

    /// Whether the node found last is in the files of an `INPUT` or
    /// `GROUP` list: it or one around it [`syntax_traps::is_file_list`].
    pub(super) fn in_file_list(&self) -> bool {
        self.file_lists > 0
    }

    fn innermost(&self) -> &SyntaxNode {
        &self.path.last().expect("the root is always there").0
    }

    fn push(&mut self, node: SyntaxNode) {
        let guarded = self
            .path
            .last()
            .map_or_else(Vec::new, |(parent, _)| names::guarded_in(parent, &node));
        for name in &guarded {
            *self.guarded.entry(name.clone()).or_default() += 1;
        }
        self.exempting += usize::from(names::is_exempting(&node));
        self.file_lists += usize::from(syntax_traps::is_file_list(&node));
        self.path.push((node, guarded));
    }

    fn pop(&mut self) {
        let (node, guarded) = self.path.pop().expect("a node to pop");
        self.exempting -= usize::from(names::is_exempting(&node));
        self.file_lists -= usize::from(syntax_traps::is_file_list(&node));
        for name in guarded {
            let count = self.guarded.get_mut(&name).expect("pushed");
            *count -= 1;
            if *count == 0 {
                self.guarded.remove(&name);
            }
        }
    }
}
