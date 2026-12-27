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

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use syntax::ast::{
    AstNode, BinExpr, CallExpr, Expr, MemoryRegion, Name, NameRef, RegionAlias, TernaryExpr,
};
use syntax::{
    NodeOrToken, SyntaxError, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize, WalkEvent,
};

use crate::docs::{self, DocKind};
use crate::known_symbols::lookup_known;
use crate::model::defining_node;
use crate::{
    eval, ld_stack, parse_number, Analysis, Def, DefKind, FileId, FragmentKind, Model, Ref,
};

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
        out.push(invalid_chars(
            &text[range],
            range,
            in_file_list(&mut covering, range),
        ));
    }
    for &range in parse.assignments_read_as_files() {
        let ended =
            text[range].ends_with(',') || text[range.end().into()..].trim_start().starts_with(';');
        out.push(assignment_as_file(&root, &text[range], range, ended));
    }
    out.extend(include_cycles(an, file));
    out.extend(include_depth(an, file));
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
    let mut walked = Vec::new();
    let mut numbers = Vec::new();
    let mut exempting = Exempting::default();
    let mut section_uses = Vec::new();
    for node in root.descendants() {
        node_checks(&node, parse, &mut walked, &mut numbers);
        match node.kind() {
            SyntaxKind::CALL_EXPR => {
                section_uses.extend(section_use(&node));
                exempting.add(node);
            }
            SyntaxKind::COMMAND => exempting.add(node),
            _ => {}
        }
    }
    undefined_names(an, file, &root, &exempting, &mut out);
    unplaced_sections(an, file, &section_uses, &mut out);
    for root_file in roots(an, file) {
        duplicates(an, file, root_file, &mut out);
        overlaps(an, file, root_file, &mut out);
        region_alias_order(an, file, root_file, &mut out);
    }
    out.append(&mut walked);
    out.append(&mut numbers);
    finish(out)
}

/// The warning for `chars`, characters at `range` that start no token.
/// GNU ld (2.42) skips them, warning "ignoring invalid character" for each
/// byte, and goes on reading the script; in the file list of `INPUT` or
/// `GROUP` (`in_file_list`), it skips them with no warning, but prints
/// them.
fn invalid_chars(chars: &str, range: TextRange, in_file_list: bool) -> Diagnostic {
    let message = if in_file_list && chars.starts_with('#') {
        "`#` starts no comment in a file list; ld skips it, printing it, and reads the \
         names after it as files"
            .to_string()
    } else if chars == "\u{feff}" {
        "byte order mark; ld ignores it with a warning (\"ignoring invalid character\" \
         for each of its bytes)"
            .to_string()
    } else {
        // Spacing and control characters escaped, so that they show.
        let chars: String = chars
            .chars()
            .map(|c| {
                if c.is_whitespace() || c.is_control() {
                    c.escape_default().to_string()
                } else {
                    c.to_string()
                }
            })
            .collect();
        if in_file_list {
            format!("`{chars}` is not valid in a file list; ld skips it, printing it")
        } else {
            format!("`{chars}` is not valid here; ld ignores it with a warning")
        }
    };
    Diagnostic {
        range,
        severity: Severity::Warning,
        code: "invalid-character",
        message,
    }
}

/// The warnings for the `;`, `{` and `}` in the argument list `node`, if it
/// is the file list of `INPUT`, `GROUP` or `AS_NEEDED`: GNU ld (2.42) skips
/// them there, printing them, as it does the characters that start no file
/// name. The parser takes them into such a list only, where a `)` closes
/// it after them.
fn skipped_in_file_list(node: &SyntaxNode) -> Vec<Diagnostic> {
    if node.parent().map(|p| p.kind()) != Some(SyntaxKind::COMMAND) {
        return Vec::new();
    }
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            matches!(
                token.kind(),
                SyntaxKind::SEMICOLON | SyntaxKind::L_CURLY | SyntaxKind::R_CURLY
            )
        })
        .map(|token| invalid_chars(token.text(), token.text_range(), true))
        .collect()
}

/// Whether `range` is in the files of an `INPUT` or `GROUP` list (which GNU
/// ld reads in its INPUTLIST state), `AS_NEEDED(...)` in them included.
fn in_file_list(covering: &mut Covering, range: TextRange) -> bool {
    covering.node(range).is_some() && covering.in_file_list()
}

/// Whether `node` is the argument list of `INPUT` or `GROUP`.
fn is_file_list(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::ARG_LIST
        && node
            .parent()
            .and_then(|command| command.first_token())
            .is_some_and(|kw| matches!(kw.text(), "INPUT" | "GROUP"))
}

/// The warning for a pattern `node` that ends in a comma, or that a comma
/// is written right before. GNU ld (2.42) reads a comma next to a name, as
/// in `*(.text, .data)` or `*(.text ,.data)`, as part of the name, so that
/// `.text,` and `,.data` are patterns, which match no `.text` and `.data`
/// sections; those are then placed by no one. (The parser leaves a comma
/// before a name out of a section pattern, and keeps it in a file name
/// pattern, as in `,*(.a)`.) A file name pattern is glued the same way in
/// an `EXCLUDE_FILE` list (the file is not excluded) and, if it has
/// wildcard characters, before a section list (it matches no files). A
/// plain file name with a comma, as `a.o,(.t)`, or a comma alone where a
/// file name pattern goes, makes ld look for a file of that name, and
/// stop with "cannot find" unless there is one. (A comma alone among
/// section patterns matches no section, and does no harm.)
fn glued_comma(node: &SyntaxNode) -> Option<Diagnostic> {
    // Most patterns have no comma: they are told apart by their tokens,
    // before their text is made.
    let before = node
        .prev_sibling_or_token()
        .filter(|e| e.kind() == SyntaxKind::COMMA);
    let first = node.first_token()?;
    let last = node.last_token()?;
    let file = node.kind() == SyntaxKind::FILE_PATTERN;
    let led = file && first.kind() == SyntaxKind::COMMA;
    if before.is_none() && last.kind() != SyntaxKind::COMMA && !led {
        return None;
    }
    if first.kind() == SyntaxKind::STRING || (before.is_none() && first == last && !led) {
        return None;
    }
    let pattern = node.text().to_string();
    let (range, text) = match before {
        Some(comma) => (
            TextRange::new(comma.text_range().start(), node.text_range().end()),
            format!(",{pattern}"),
        ),
        None => (node.text_range(), pattern.clone()),
    };
    let name = pattern.trim_matches(',');
    let excluded = node
        .parent()
        .is_some_and(|p| p.kind() == SyntaxKind::EXCLUDE_FILE);
    let warning = |message| Diagnostic {
        range,
        severity: Severity::Warning,
        code: "glued-comma",
        message,
    };
    if name.is_empty() {
        return (file && !excluded).then(|| {
            warning(
                "ld reads `,` here as a file name, and stops with \"cannot find ,\" unless \
                 there is such a file; ld has no comma between input section descriptions"
                    .to_string(),
            )
        });
    }
    let (what, effect) = if node.kind() == SyntaxKind::SECTION_PATTERN {
        ("sections", "so that no such section is placed here")
    } else if excluded {
        ("files", "so that no file is excluded by it")
    } else if name.contains(['*', '?', '[']) {
        ("files", "so that it matches no file")
    } else {
        return Some(warning(format!(
            "ld reads `{text}` as one file name, the comma included, and stops with \
             \"cannot find {text}\" unless there is such a file; separate the patterns with \
             spaces, as ld has no comma here"
        )));
    };
    Some(warning(format!(
        "ld reads `{text}` as one pattern, which matches no `{name}` {what}, {effect}; \
         separate the patterns with spaces, as ld has no comma here"
    )))
}

/// The section flags that GNU ld 2.42 knows in `INPUT_SECTION_FLAGS`
/// (those of ELF, and `SHF_ARM_PURECODE` on ARM targets).
const SECTION_FLAGS: &[&str] = &[
    "SHF_WRITE",
    "SHF_ALLOC",
    "SHF_EXECINSTR",
    "SHF_MERGE",
    "SHF_STRINGS",
    "SHF_INFO_LINK",
    "SHF_LINK_ORDER",
    "SHF_OS_NONCONFORMING",
    "SHF_GROUP",
    "SHF_TLS",
    "SHF_MASKOS",
    "SHF_EXCLUDE",
    "SHF_ARM_PURECODE",
];

/// Warnings for the flags of `INPUT_SECTION_FLAGS(...)` (`node`) that GNU
/// ld does not know. A flag is the name of the tokens written without
/// spaces between them, as ld reads it in its WILD state (`SHF_ALLOC/*c*/`
/// is one), without one `!` before it. ld warns "unrecognized
/// INPUT_SECTION_FLAG", and the input section description then matches no
/// section.
fn unknown_section_flags(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    let mut flag: Option<(TextRange, String)> = None;
    let check = |flag: &mut Option<(TextRange, String)>, out: &mut Vec<Diagnostic>| {
        let Some((range, written)) = flag.take() else {
            return;
        };
        let name = written.strip_prefix('!').unwrap_or(&written);
        if !SECTION_FLAGS.contains(&name) {
            out.push(Diagnostic {
                range,
                severity: Severity::Warning,
                code: "unknown-section-flag",
                message: format!(
                    "ld does not know the section flag `{name}`: it warns \"unrecognized \
                     INPUT_SECTION_FLAG\" and this input section description matches no \
                     section"
                ),
            });
        }
    };
    // The keyword and `(` come first, with whitespace or comments between
    // them, as in the GNU ld manual's `INPUT_SECTION_FLAGS (SHF_ALLOC)`.
    let flags = node
        .children_with_tokens()
        .skip_while(|element| element.kind() != SyntaxKind::L_PAREN)
        .skip(1);
    for element in flags {
        match element {
            NodeOrToken::Token(token)
                if !token.kind().is_trivia()
                    && !matches!(token.kind(), SyntaxKind::AMP | SyntaxKind::R_PAREN) =>
            {
                let (range, written) =
                    flag.get_or_insert_with(|| (token.text_range(), String::new()));
                *range = range.cover(token.text_range());
                written.push_str(token.text());
            }
            _ => check(&mut flag, out),
        }
    }
    check(&mut flag, out);
}

/// The warning for `written`, at `range` in an output section body, which
/// reads as an assignment but which GNU ld (2.42), reading section bodies
/// in its WILD state, reads as input file names: `_etext=.;` names the
/// file `_etext=.`, and `x =1;` the files `x` and `=1`. The symbol is not
/// assigned, and the link fails unless the names match no file or only
/// patterns that match none, as `x*=1` does. Unless `ended` by a `;` (or
/// a comma that ld reads into the name), an assignment also needs one.
fn assignment_as_file(
    root: &SyntaxNode,
    written: &str,
    range: TextRange,
    ended: bool,
) -> Diagnostic {
    let op = assignment_operator(written).map_or("=", |at| &written[at]);
    let names = node_covering(root, range).map_or(0, |node| {
        node.descendants()
            .filter(|n| n.kind() == SyntaxKind::INPUT_SECTION)
            .filter(|n| range.contains_range(n.text_range()))
            .count()
    });
    let what = if names > 1 {
        "input file names"
    } else {
        "an input file name"
    };
    Diagnostic {
        range,
        severity: Severity::Warning,
        code: "assignment-as-file",
        message: format!(
            "ld reads `{written}` in a section body as {what}, not as an assignment; with \
             spaces around `{op}`{}, ld reads an assignment",
            if ended { "" } else { " and a `;` after it" }
        ),
    }
}

/// The Warning for `node`, the pattern of the files of input sections,
/// if it is the keyword of a command, as in `ENTRY(.text)`: GNU ld (2.42)
/// takes no command in a section body but `ASSERT`, `INCLUDE` and the
/// `PROVIDE`s, so that it reads the keyword as the name of a file there,
/// and stops with "cannot find ENTRY" unless there is such a file.
fn command_as_file(node: &SyntaxNode) -> Option<Diagnostic> {
    // The pattern is looked at in the green tree, which makes no token
    // handles: most patterns are `*` or a file name, no keyword.
    let green = node.green();
    let mut children = green.children();
    let (Some(NodeOrToken::Token(token)), None) = (children.next(), children.next()) else {
        return None;
    };
    let word = token.text();
    // Those that ld takes there are keywords, a syntax error, as a name.
    let command = word.starts_with(|c: char| c.is_ascii_uppercase())
        && syntax::is_top_level_keyword(word)
        && !matches!(word, "ASSERT" | "INCLUDE" | "PROVIDE" | "PROVIDE_HIDDEN");
    if !command {
        return None;
    }
    Some(Diagnostic {
        range: node.text_range(),
        severity: Severity::Warning,
        code: "command-as-file",
        message: format!(
            "ld reads `{word}` here as the name of an input file, not as a command: in a \
             section body it takes no command but `ASSERT`, `INCLUDE` and the `PROVIDE`s, and \
             stops with \"cannot find {word}\" unless there is such a file"
        ),
    })
}

/// Where the first assignment operator is in `written`, text that reads as
/// an assignment but that GNU ld reads as file names.
pub(crate) fn assignment_operator(written: &str) -> Option<Range<usize>> {
    syntax::lex(written)
        .into_iter()
        .scan(0usize, |start, token| {
            let at = *start;
            *start += usize::from(token.len);
            Some((token.kind, at..*start))
        })
        .find(|(kind, _)| syntax::ASSIGN_OPS.contains(kind))
        .map(|(_, at)| at)
}

/// Sorts `diags` by start and drops repeats of a code on a range.
/// The diagnostics that `node` of `parse` tells alone, in the walk of
/// [`diagnostics`] and of [`tree_errors`]: those of numbers go to
/// `numbers`, the others to `walked`.
fn node_checks(
    node: &SyntaxNode,
    parse: &syntax::Parse,
    walked: &mut Vec<Diagnostic>,
    numbers: &mut Vec<Diagnostic>,
) {
    if may_divide(node.kind()) && is_whole_expression(node) {
        constant_divisions(node, walked);
    }
    match node.kind() {
        SyntaxKind::CALL_EXPR => {
            call(node, parse.errors(), walked);
            statement_errors(node, walked);
        }
        SyntaxKind::COMMAND => {}
        SyntaxKind::ARG_LIST => walked.extend(skipped_in_file_list(node)),
        SyntaxKind::LITERAL => number(node, numbers),
        SyntaxKind::SECTION_PATTERN | SyntaxKind::FILE_PATTERN => {
            if node.kind() == SyntaxKind::FILE_PATTERN {
                walked.extend(command_as_file(node));
            }
            // A file name of what reads as an assignment has the Warning
            // of that.
            walked.extend(glued_comma(node).filter(|d| {
                !parse
                    .assignments_read_as_files()
                    .iter()
                    .any(|r| r.contains_range(d.range))
            }));
        }
        SyntaxKind::INPUT_SECTION_FLAGS => unknown_section_flags(node, walked),
        SyntaxKind::PHDR => walked.extend(segment_type(node)),
        _ => statement_errors(node, walked),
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
    let mut found = Vec::new();
    let mut numbers = Vec::new();
    for node in root.descendants() {
        node_checks(&node, parse, &mut found, &mut numbers);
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

fn finish(mut diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diags.sort_by_key(|d| (d.range.start(), d.range.end()));
    let mut seen = HashSet::new();
    diags.retain(|d| seen.insert((d.range, d.code)));
    diags
}

/// Uses in `file` of regions, segments, sections and symbols that the include
/// closure of `file` does not define. `exempting` holds the nodes of the
/// file whose names need no definition.
fn undefined_names(
    an: &Analysis,
    file: FileId,
    root: &SyntaxNode,
    exempting: &Exempting,
    out: &mut Vec<Diagnostic>,
) {
    let model = an.model(file);
    unassigned_phdrs(an, &model, file, root, out);
    let maybe = unseen_definitions(an, file).unwrap_or_default();
    let text = an.file_text(file);
    let sections_known = OnceCell::new();
    let mut covering = Covering::new(root);
    // A compound assignment, as `x += 1`, defines `x` only where something
    // else does; it reads `x`.
    let defined = |kind: DefKind, name: &str| {
        let mut defs = model.defs_named(kind, name).peekable();
        defs.peek().is_some() && (kind != DefKind::Symbol || defs.any(|d| !d.compound))
    };
    for def in model.defs().iter().filter(|d| d.file == file && d.compound) {
        if defined(DefKind::Symbol, &def.name) || lookup_known(&def.name).is_some() {
            continue;
        }
        let op = covering
            .node(def.full_range)
            .and_then(syntax::ast::Assignment::cast)
            .and_then(|a| a.op())
            .map_or_else(|| "+=".to_string(), |op| op.text().to_string());
        out.push(Diagnostic {
            range: def.name_range,
            severity: Severity::Warning,
            code: "undefined-symbol",
            message: format!(
                "symbol `{}` is not defined in the script, and `{op}` reads it; it may come \
                 from an input file",
                def.name
            ),
        });
    }
    for r in model.refs().iter().filter(|r| r.file == file) {
        if defined(r.kind, &r.name) {
            continue;
        }
        let (severity, code, message) = match r.kind {
            DefKind::Region => {
                let (severity, message) = undefined_region(&mut covering, r, &maybe);
                (severity, "undefined-region", message)
            }
            // ld stops with an error where it makes a section placed in the
            // segment, empty or not, which may rest on the inputs, but a
            // `PHDRS` in another script given with `-T`, before or after
            // this one, may define it.
            DefKind::Phdr => (
                Severity::Warning,
                "undefined-phdr",
                if maybe.is_empty() {
                    format!(
                        "segment `{}` is not defined in `PHDRS`; ld stops with an error if \
                         it makes a section placed in it, unless a `PHDRS` in another script \
                         given with `-T` defines the segment",
                        r.name
                    )
                } else {
                    format!("segment `{}` is not defined{maybe}", r.name)
                },
            ),
            DefKind::Symbol if !is_exempt_symbol(&mut covering, r, exempting) => {
                let written = &text[r.range];
                let (code, message) = if first_word_of_address(&mut covering, r, written) {
                    let advice = if parenthesized_reads_expression(written) {
                        format!("; in parentheses, as `({written})`, ld reads an expression")
                    } else {
                        String::new()
                    };
                    (
                        "glued-operator",
                        format!(
                            "ld reads `{written}`, the first word of the address, as one \
                             symbol name, which is not defined in the script{advice}"
                        ),
                    )
                } else {
                    undefined_symbol(written, &r.name, &text[r.range.end().into()..])
                };
                (Severity::Warning, code, message)
            }
            DefKind::Section
                if names_an_output_section(&mut covering, r)
                    && *sections_known.get_or_init(|| lays_out_all_sections(an, file)) =>
            {
                (
                    Severity::Warning,
                    "undefined-section",
                    undefined_section(&r.name, &maybe),
                )
            }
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

/// The warning for the `PHDRS` of `file` where it declares segments and
/// no output section of the include closure is assigned to one: GNU ld
/// 2.42 stops with "no sections assigned to phdrs", unless another script
/// given with `-T` assigns one. `:NONE` counts as one.
fn unassigned_phdrs(
    an: &Analysis,
    model: &Model,
    file: FileId,
    root: &SyntaxNode,
    out: &mut Vec<Diagnostic>,
) {
    let Some(phdrs) = root.children().find(|n| n.kind() == SyntaxKind::PHDRS_CMD) else {
        return;
    };
    let declared = || {
        model
            .defs()
            .iter()
            .any(|d| d.kind == DefKind::Phdr && d.file == file)
    };
    let assigned = || model.refs().iter().any(|r| r.kind == DefKind::Phdr);
    // `:NONE`, which names no segment, is an assignment too: ld then
    // places the sections after it in no segment.
    let none = || {
        an.include_closure(file).into_iter().any(|f| {
            an.parse(f).syntax_node().descendants().any(|n| {
                n.kind() == SyntaxKind::PHDR_REF
                    && n.children()
                        .find_map(syntax::ast::NameRef::cast)
                        .is_some_and(|name| name.text() == "NONE")
            })
        })
    };
    if !declared() || assigned() || none() {
        return;
    }
    let Some(keyword) = phdrs.first_token() else {
        return;
    };
    out.push(Diagnostic {
        range: keyword.text_range(),
        severity: Severity::Warning,
        code: "unassigned-phdrs",
        message: "no output section is assigned to a segment of `PHDRS` (as with `:name` after \
                  it); GNU ld stops with \"no sections assigned to phdrs\" unless another \
                  script assigns one"
            .to_string(),
    });
}

/// Whether `written` is a name only where GNU ld reads names as it does in
/// commands: with a character that an expression goes on past, as `+` in
/// `base+0x10`, or a `~` that starts it, the complement in expressions.
/// (`/` and `~` after the start, as in `y/2` and `a~b`, glue names in
/// expressions too; see [`undefined_symbol`].)
pub(crate) fn glued_as_in_commands(written: &str) -> bool {
    !written.starts_with('"')
        && (written.starts_with('~') || written.contains(['+', '-', '=', ',', '[', ']', ':']))
}

/// Whether `written`, a name that GNU ld reads as it reads names in
/// commands, is an expression in parentheses, where ld reads it as an
/// expression: a symbol and `+` or `-` with what follows, as `base+0x10`
/// or `~b-2`, but not `base,x`, `base=1`, `base:` or `/b-2`, nor `y/2+1` or
/// `a~b+1`, in which ld reads `y/2` and `a~b` as names in expressions too.
pub(crate) fn parenthesized_reads_expression(written: &str) -> bool {
    written.starts_with(|c: char| c.is_ascii_alphabetic() || "_.$~".contains(c))
        && !written.contains([',', '=', '[', ']', '/', ':'])
        && !written[1..].contains('~')
}

/// Whether the use `r`, `written`, is the first word of an output
/// section's address that GNU ld reads as one name where an expression
/// would go on past a name, as `base+0x10` (see the parser's
/// `first_word_of_address`).
fn first_word_of_address(covering: &mut Covering, r: &Ref, written: &str) -> bool {
    if !glued_as_in_commands(written) {
        return false;
    }
    let Some(name) = covering.node(r.range) else {
        return false;
    };
    name.ancestors()
        .find(|n| n.kind() == SyntaxKind::SECTION_ADDR)
        .is_some_and(|addr| {
            addr.text_range().start() == r.range.start()
                && addr
                    .parent()
                    .is_some_and(|p| p.kind() == SyntaxKind::OUTPUT_SECTION)
        })
}

/// The message of a use in `ADDR`, `SIZEOF` and the like of the section
/// `name`, which the script does not define. GNU ld stops where it evaluates
/// it (not in an unused `PROVIDE`, say) unless it is an output section after
/// all, as that of an input section the script does not place is, which the
/// script cannot tell.
fn undefined_section(name: &str, maybe: &str) -> String {
    if maybe.is_empty() {
        format!(
            "`{name}` is not an output section; ld stops with an error if it evaluates \
             this, unless an input section of that name ends up as an orphan output section"
        )
    } else {
        format!("section `{name}` is not defined{maybe}")
    }
}

/// Whether `r` is the argument of a builtin function that must be an output
/// section: not a name in `NOCROSSREFS` or `INSERT`, and not the
/// `NEXT_SECTION` that `SIZEOF` and `ALIGNOF` take for the output section
/// that follows.
fn names_an_output_section(covering: &mut Covering, r: &Ref) -> bool {
    covering
        .node(r.range)
        .and_then(|node| node.ancestors().find_map(CallExpr::cast))
        .is_some_and(|call| {
            r.name != "NEXT_SECTION" || !matches!(call.func_name().as_str(), "SIZEOF" | "ALIGNOF")
        })
}

/// Whether the output sections are those the script of `file` names: it has
/// a `SECTIONS` command, and no `INSERT`. Without the one, or with the
/// other, those of ld's default script are there too. Nor can they be told
/// after a syntax error, which may have swallowed one.
fn lays_out_all_sections(an: &Analysis, file: FileId) -> bool {
    let mut sections = false;
    for f in an.include_closure(file) {
        let parse = an.parse(f);
        if !parse.errors().is_empty() {
            return false;
        }
        for node in parse.syntax_node().descendants() {
            match node.kind() {
                SyntaxKind::SECTIONS_CMD => sections = true,
                SyntaxKind::INSERT_CMD => return false,
                _ => {}
            }
        }
    }
    sections
}

/// The code and message of a use, written `written`, of the symbol `name`,
/// which is not defined, and which the text `after` follows. GNU ld reads
/// a name in an expression on through `/` and `~`, so that `y/2` is a
/// symbol for it, not a division, `_end/* c */` the symbol `_end/` and then
/// `* c */`, and `x/* 2` the symbol `x/` times 2; such a name, unless
/// quoted, gets the code `glued-operator`, which says so. A `/` or `~`
/// that starts the name, as in the first words `/x` and `~x` of an
/// address, is no operator glued to it.
fn undefined_symbol(written: &str, name: &str, after: &str) -> (&'static str, String) {
    let glued = if written.starts_with('"') {
        None
    } else {
        written.chars().skip(1).find(|&c| matches!(c, '/' | '~'))
    };
    let star_after = written.ends_with('/') && after.starts_with('*');
    match glued {
        Some('/') if star_after && after[1..].contains("*/") => (
            "glued-operator",
            format!(
                "ld reads `{name}` as one symbol name, which is not defined in the script: \
                 right after a name, `/*` starts no comment for ld; with a space before \
                 `/*`, it does"
            ),
        ),
        Some('/') if star_after => (
            "glued-operator",
            format!(
                "ld reads `{name}` as one symbol name, which is not defined in the script, \
                 and the `*` after it as a product: right after a name, `/*` starts no \
                 comment for ld"
            ),
        ),
        Some('/') => (
            "glued-operator",
            format!(
                "ld reads `{name}` as one symbol name, which is not defined in the script; \
                 with spaces around `/`, ld reads a division"
            ),
        ),
        // `a ~ b` is a syntax error for ld.
        Some(_) => (
            "glued-operator",
            format!(
                "ld reads `{name}` as one symbol name, which is not defined in the script; \
                 `~` is only a prefix operator for ld (the complement), so `{}` is no \
                 expression either",
                name.replacen('~', " ~ ", 1).trim_end()
            ),
        ),
        None => (
            "undefined-symbol",
            format!("symbol `{name}` is not defined in the script; it may come from an input file"),
        ),
    }
}

/// The severity and message of the use `r` of an undefined region, given
/// the reason why a definition may not have been seen, if there is one.
/// GNU ld only warns about such a region and makes one up, which starts at
/// 0 and has the largest length, except in a `REGION_ALIAS`, which it
/// rejects unless a script it read before declares the region: a Warning
/// in every use.
fn undefined_region(covering: &mut Covering, r: &Ref, maybe: &str) -> (Severity, String) {
    let name = &r.name;
    let used = region_use(covering, r);
    if !maybe.is_empty() {
        return (
            Severity::Warning,
            format!("memory region `{name}` is not defined{maybe}"),
        );
    }
    let what_ld_does = match used {
        // A script given before, with `-T`, may declare it.
        RegionUse::Alias => {
            return (
                Severity::Warning,
                format!(
                    "memory region `{name}` is not defined; ld stops with an error at a \
                     `REGION_ALIAS` of it unless a script read before declares it"
                ),
            )
        }
        RegionUse::Place => " and place the section in its default region".to_string(),
        RegionUse::LoadPlace => " and place the load address in its default region".to_string(),
        RegionUse::Origin => format!(" and read `ORIGIN({name})` as 0"),
        RegionUse::Length => format!(" and read `LENGTH({name})` as 0xffffffffffffffff"),
        RegionUse::Other => String::new(),
    };
    (
        Severity::Warning,
        format!("memory region `{name}` is not defined (ld will warn{what_ld_does})"),
    )
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum RegionUse {
    /// `>region`.
    Place,
    /// `AT>region`.
    LoadPlace,
    Origin,
    Length,
    /// The region of `REGION_ALIAS(alias, region)`.
    Alias,
    Other,
}

/// Where `r`, a use of a region, is.
fn region_use(covering: &mut Covering, r: &Ref) -> RegionUse {
    let Some(node) = covering.node(r.range) else {
        return RegionUse::Other;
    };
    node.ancestors()
        .find_map(|n| match n.kind() {
            SyntaxKind::REGION_REF => Some(RegionUse::Place),
            SyntaxKind::LMA_REGION_REF => Some(RegionUse::LoadPlace),
            SyntaxKind::REGION_ALIAS_CMD => Some(RegionUse::Alias),
            SyntaxKind::CALL_EXPR => Some(match CallExpr::cast(n)?.func_name().as_str() {
                "ORIGIN" => RegionUse::Origin,
                "LENGTH" => RegionUse::Length,
                _ => RegionUse::Other,
            }),
            _ => None,
        })
        .unwrap_or(RegionUse::Other)
}

/// Why a definition of a name used in `file` may be in a file that was not
/// seen, if it may: an `INCLUDE` in the closure of `file` names no file
/// found, or a file that is parsed in another context than this `INCLUDE`
/// reads it in, or a file of the closure is a fragment that no open script
/// includes. The reason is worded to end a message.
pub(crate) fn unseen_definitions(an: &Analysis, file: FileId) -> Option<String> {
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
/// `exempting` holds the nodes of the file whose names need no definition;
/// `covering` finds the node of `r`, and knows what exempts a use there.
fn is_exempt_symbol(covering: &mut Covering, r: &Ref, exempting: &Exempting) -> bool {
    if lookup_known(&r.name).is_some() {
        return true;
    }
    if !exempting.may_exempt(&r.name) {
        return false;
    }
    let Some(node) = covering.node(r.range) else {
        return false;
    };
    if !r.range.is_empty() {
        return covering.exempts(&r.name);
    }
    node.ancestors().any(|n| {
        is_exempting(&n) || TernaryExpr::cast(n).is_some_and(|t| is_guarded_by_defined(&t, r))
    })
}

/// Whether the names in `node` need no definition: it is an `ENTRY(...)`
/// or `EXTERN(...)` command or a `DEFINED(...)` call.
fn is_exempting(node: &SyntaxNode) -> bool {
    let keywords: &[&str] = match node.kind() {
        SyntaxKind::COMMAND => &["ENTRY", "EXTERN"],
        SyntaxKind::CALL_EXPR => &["DEFINED"],
        _ => return false,
    };
    // The keyword is the first child. The green tree gives it without
    // making a node for it, which this check on every call and command
    // would cost.
    let green = node.green();
    green
        .children()
        .next()
        .and_then(|child| child.into_token())
        .is_some_and(|keyword| keywords.contains(&keyword.text()))
}

/// The nodes of a file that are [`is_exempting`].
#[derive(Default)]
struct Exempting {
    nodes: Vec<SyntaxNode>,
    /// The names written in `nodes`, once asked for.
    names: OnceCell<HashSet<String>>,
}

impl Exempting {
    /// Adds `node` if it is [`is_exempting`].
    fn add(&mut self, node: SyntaxNode) {
        if is_exempting(&node) {
            self.nodes.push(node);
        }
    }

    /// Whether a use of `name` may be exempt where it is: only a name
    /// written in one of the nodes can be in one of them or guarded by
    /// `DEFINED(name)`. The uses of other names, deep in a long `?:` chain
    /// say, need no walk up to the root.
    fn may_exempt(&self, name: &str) -> bool {
        let names = self.names.get_or_init(|| {
            let mut names = HashSet::new();
            for inner in self.nodes.iter().flat_map(|node| node.descendants()) {
                if let Some(name) = NameRef::cast(inner.clone()) {
                    names.insert(name.text());
                } else if let Some(name) = Name::cast(inner) {
                    names.insert(name.text());
                }
            }
            names
        });
        names.contains(name)
    }
}

/// Whether `r` is in the branch of `t` that is taken only when `name` is
/// defined: the `then` branch where the condition tests `DEFINED(name)`,
/// the `else` branch where it tests `!DEFINED(name)`.
fn is_guarded_by_defined(t: &TernaryExpr, r: &Ref) -> bool {
    let within = |branch: Option<Expr>| {
        branch.is_some_and(|e| e.syntax().text_range().contains_range(r.range))
    };
    let Some(condition) = t.condition() else {
        return false;
    };
    (within(t.then_branch()) && implies_defined(&condition, &r.name, true))
        || (within(t.else_branch()) && implies_defined(&condition, &r.name, false))
}

/// Whether `condition` having the truth value `truth` means that `name` is
/// defined: `DEFINED(name)` when true, `!DEFINED(name)` when false, and so
/// on through `!`, parentheses, `&&` and `||`. Any other shape that has a
/// `DEFINED(name)` in it counts when true, which may miss a warning.
fn implies_defined(condition: &Expr, name: &str, truth: bool) -> bool {
    match condition {
        Expr::Call(c) if c.func_name() == "DEFINED" => {
            truth
                && c.args()
                    .any(|arg| matches!(arg, Expr::NameRef(n) if n.text() == name))
        }
        Expr::Paren(p) => p.inner().is_some_and(|e| implies_defined(&e, name, truth)),
        Expr::Prefix(p) if p.op().is_some_and(|op| op.text() == "!") => p
            .operand()
            .is_some_and(|e| implies_defined(&e, name, !truth)),
        Expr::Bin(b) => {
            let ops = b.ops();
            let all = |text: &str| ops.iter().all(|(op, _)| op.text() == text);
            let operands: Vec<Expr> = b
                .lhs()
                .into_iter()
                .chain(ops.iter().filter_map(|(_, e)| e.clone()))
                .collect();
            let some = |truth| operands.iter().any(|e| implies_defined(e, name, truth));
            // `a && b` is true only if both are, `a || b` is false only if
            // both are; the other way round, one operand is enough.
            if all("&&") && !ops.is_empty() {
                truth && some(true)
            } else if all("||") && !ops.is_empty() {
                !truth && some(false)
            } else {
                truth
                    && condition
                        .syntax()
                        .descendants()
                        .filter_map(CallExpr::cast)
                        .filter(|c| c.func_name() == "DEFINED")
                        .flat_map(|c| c.args().collect::<Vec<_>>())
                        .any(|arg| matches!(arg, Expr::NameRef(n) if n.text() == name))
            }
        }
        _ => false,
    }
}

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
/// script `root`, after an earlier definition in the order GNU ld reads
/// them (see [`read_order`]). `/DISCARD/` and sections with a constraint
/// such as `ONLY_IF_RO`, which may well have the name of another, are left
/// out.
///
/// GNU ld only warns about a region declared again, and the later `ORIGIN`
/// and `LENGTH` win; it rejects a `REGION_ALIAS` whose name it has read
/// before, as an alias or a region.
fn duplicates(an: &Analysis, file: FileId, root: FileId, out: &mut Vec<Diagnostic>) {
    let model = an.model(root);
    let mut regions = HashSet::new();
    let mut sections = HashSet::new();
    let order = read_order(an, root, &model);
    for def in &order.defs {
        let def = *def;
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
fn include_cycles(an: &Analysis, file: FileId) -> Vec<Diagnostic> {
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
fn include_depth(an: &Analysis, file: FileId) -> Vec<Diagnostic> {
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
fn region_alias_order(an: &Analysis, file: FileId, root: FileId, out: &mut Vec<Diagnostic>) {
    let model = an.model(root);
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
    let severity = if unseen_definitions(an, file).is_some() {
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
/// region of the script `root`. Only regions whose origin and length are
/// both known are compared; aliases are not regions of their own.
fn overlaps(an: &Analysis, file: FileId, root: FileId, out: &mut Vec<Diagnostic>) {
    let model = an.model(root);
    let regions: Vec<(&Def, u128, u128)> = model
        .defs()
        .iter()
        .filter(|d| d.kind == DefKind::Region)
        .filter_map(|def| {
            let region = MemoryRegion::cast(defining_node(an, def)?)?;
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
            .filter(|&&(other, s, e)| other.name != def.name && s != e && s < end && start < e)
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

/// A call, `node`, of a function that does not exist, or with a wrong
/// number of arguments. The count is not checked where the call has a
/// syntax error. `AT(...)` and `FLAGS(...)` of a segment are no function
/// calls.
fn call(node: &SyntaxNode, errors: &[SyntaxError], out: &mut Vec<Diagnostic>) {
    if node.parent().is_some_and(|p| p.kind() == SyntaxKind::PHDR) {
        return;
    }
    let Some(call) = CallExpr::cast(node.clone()) else {
        return;
    };
    let Some(name_token) = call.syntax().first_token() else {
        return;
    };
    // `o(RAM)` as the first word of an address is `ORIGIN(RAM)` for ld.
    let func = call.func_name();
    let doc = docs::lookup(&func);
    let name = name_token.text();
    let bind = func == "BIND" && is_bind_address(&call);
    let (min, max) = match doc.filter(|d| d.kind == DocKind::Function) {
        Some(doc) => (usize::from(doc.min_args), usize::from(doc.max_args)),
        None if bind => (1, 1),
        None => {
            unknown_function(&func, &name_token, doc.is_some(), out);
            return;
        }
    };
    let range = call.syntax().text_range();
    if errors
        .iter()
        .any(|e| range.contains_inclusive(e.range.start()))
    {
        return;
    }
    let count = call.args().count();
    let args = call
        .syntax()
        .children()
        .find(|n| n.kind() == SyntaxKind::ARG_LIST)
        .map_or(range, |list| list.text_range());
    // `SIZEOF_HEADERS` is a value of its own for ld, which stops at a `(`
    // after it.
    if max == 0 {
        out.push(Diagnostic {
            range: args,
            severity: Severity::Error,
            code: "arg-count",
            message: format!("`{name}` is written without parentheses for GNU ld"),
        });
        return;
    }
    if (min..=max).contains(&count) {
        if name == "CONSTANT" {
            out.extend(unknown_constant(&call));
        }
        return;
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
    out.push(Diagnostic {
        range: args,
        severity: Severity::Error,
        code: "arg-count",
        message: format!("`{name}` takes {expected}, but {given}"),
    });
}

/// Reports the call of `func`, which GNU ld knows as no function: a
/// keyword of another kind if `keyword`.
fn unknown_function(
    func: &str,
    name_token: &SyntaxToken,
    keyword: bool,
    out: &mut Vec<Diagnostic>,
) {
    let name = name_token.text();
    let message = if keyword {
        format!("`{name}` cannot be used in an expression")
    } else if func == "BIND" {
        "GNU ld reads `BIND(addr)` only as the whole address of an output section, as in \
         `.text BIND(0x4000) : {`"
            .to_string()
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
}

/// Whether `call` is the `BIND(addr)` that GNU ld 2.42 reads as the
/// address of an output section, in the syntax of SunOS's linker: the
/// first part of the address, which the parser leaves alone in it but for
/// a `BLOCK(align)`.
fn is_bind_address(call: &CallExpr) -> bool {
    let Some(address) = call.syntax().parent() else {
        return false;
    };
    address.kind() == SyntaxKind::SECTION_ADDR
        && address
            .parent()
            .is_some_and(|s| s.kind() == SyntaxKind::OUTPUT_SECTION)
        && address.first_child().as_ref() == Some(call.syntax())
}

/// The segment types GNU ld (2.42) knows by name.
const SEGMENT_TYPES: &[&str] = &[
    "PT_NULL",
    "PT_LOAD",
    "PT_DYNAMIC",
    "PT_INTERP",
    "PT_NOTE",
    "PT_SHLIB",
    "PT_PHDR",
    "PT_TLS",
    "PT_GNU_EH_FRAME",
    "PT_GNU_STACK",
    "PT_GNU_RELRO",
    "PT_GNU_PROPERTY",
];

/// The Error for the type of the segment `phdr`, a `PHDR`, where GNU ld
/// stops at it: a name alone, quoted or in parentheses, that is none of
/// [`SEGMENT_TYPES`] ("unknown phdr type"), or an expression that is not
/// constant as ld reads the script (see [`nonconstant_part`]):
/// "nonconstant expression for program header type" (checked with GNU ld
/// 2.42).
fn segment_type(phdr: &SyntaxNode) -> Option<Diagnostic> {
    use SyntaxKind::*;
    let ty = phdr
        .children_with_tokens()
        .skip_while(|e| e.kind() != NAME)
        .skip(1)
        .find(|e| !e.kind().is_trivia())?;
    let unknown = |name: &str, range: TextRange| {
        let known = SEGMENT_TYPES.contains(&name);
        let hint = match SEGMENT_TYPES.iter().find(|t| t.eq_ignore_ascii_case(name)) {
            Some(t) if !known => format!("; did you mean `{t}`?"),
            _ => String::new(),
        };
        (!known).then(|| Diagnostic {
            range,
            severity: Severity::Error,
            code: "segment-type",
            message: format!(
                "GNU ld knows no segment type `{name}`, and stops with \"unknown phdr type\": \
                 give a number or a name such as `PT_LOAD`{hint}"
            ),
        })
    };
    let expr = match ty {
        NodeOrToken::Token(t) if t.kind() == IDENT => return unknown(t.text(), t.text_range()),
        NodeOrToken::Node(n) if is_expression(n.kind()) => n,
        _ => return None,
    };
    let mut inner = expr.clone();
    while inner.kind() == PAREN_EXPR {
        inner = inner.children().find(|c| is_expression(c.kind()))?;
    }
    if inner.kind() == LITERAL {
        let token = inner.first_token()?;
        return match token.kind() {
            NUMBER => None,
            STRING => unknown(token.text().trim_matches('"'), inner.text_range()),
            _ => unknown(&inner.text().to_string(), inner.text_range()),
        };
    }
    let nonconstant = nonconstant_part(&expr)?;
    let what = nonconstant.text().to_string();
    Some(Diagnostic {
        range: nonconstant.text_range(),
        severity: Severity::Error,
        code: "segment-type",
        message: format!(
            "GNU ld wants a segment type it can work out as it reads the script: with `{what}` \
             in it, it stops with \"nonconstant expression for program header type\""
        ),
    })
}

/// The functions whose value GNU ld does not know as it reads the script:
/// those of the location counter and of the layout of sections.
const NONCONSTANT_FUNCTIONS: &[&str] = &[
    "NEXT",
    "BLOCK",
    "DATA_SEGMENT_ALIGN",
    "DATA_SEGMENT_RELRO_END",
    "DATA_SEGMENT_END",
    "ADDR",
    "SIZEOF",
    "LOADADDR",
    "ALIGNOF",
];

/// The first part of `expr`, an expression node, that keeps GNU ld from
/// working out its value as it reads the script, where ld wants a
/// constant (a segment type, a fill): a symbol, quoted or not, defined or
/// not, `SIZEOF_HEADERS`, `ALIGN` of the location counter, or a function
/// of [`NONCONSTANT_FUNCTIONS`], where ld surely evaluates it. A branch of
/// `?:` that a constant condition never takes, `.`, and the name
/// arguments of functions are no such parts; nor are DEFINED, CONSTANT,
/// ORIGIN, LENGTH, ABSOLUTE, MIN, MAX, LOG2CEIL or SEGMENT_START of
/// constants (checked with GNU ld 2.42).
fn nonconstant_part(expr: &SyntaxNode) -> Option<SyntaxNode> {
    nonconstant_in(expr, true)
}

/// The first part of `expr` that [`nonconstant_part`] finds, symbols
/// counted only if `symbols`, `SIZEOF_HEADERS` always: where GNU ld works
/// out the alignment of an output section, it knows the symbols that the
/// script defines, before or after it.
fn nonconstant_in(expr: &SyntaxNode, symbols: bool) -> Option<SyntaxNode> {
    use SyntaxKind::*;
    expr.descendants().find(|n| {
        let nonconstant = match n.kind() {
            NAME_REF if !symbols => n.text() == "SIZEOF_HEADERS",
            NAME_REF => !is_name_argument(n),
            CALL_EXPR => CallExpr::cast(n.clone()).is_some_and(|call| {
                let name = call.func_name();
                NONCONSTANT_FUNCTIONS.contains(&name.as_str())
                    || (name == "ALIGN" && call.args().count() == 1)
            }),
            _ => false,
        };
        nonconstant && matches!(evaluated(n), Evaluated::Surely)
    })
}

/// Whether `node`, a `NAME_REF`, is the name argument of a function, as in
/// `DEFINED(x)` or `ORIGIN(RAM)`, which names something without
/// evaluating it.
fn is_name_argument(node: &SyntaxNode) -> bool {
    let Some(list) = node.parent().filter(|p| p.kind() == SyntaxKind::ARG_LIST) else {
        return false;
    };
    let Some(call) = list.parent().and_then(CallExpr::cast) else {
        return false;
    };
    let first = list.children().find(|c| is_expression(c.kind()));
    first.as_ref() == Some(node)
        && matches!(
            call.func_name().as_str(),
            "DEFINED"
                | "CONSTANT"
                | "ORIGIN"
                | "LENGTH"
                | "ADDR"
                | "SIZEOF"
                | "LOADADDR"
                | "ALIGNOF"
                | "SEGMENT_START"
        )
}

/// The Error for a fill, `node`, a `FILL_CMD` or `FILL_EXPR`, that GNU ld
/// cannot work out as it reads the script: it stops with "nonconstant
/// expression for fill value" (see [`nonconstant_part`]).
fn nonconstant_fill(node: &SyntaxNode) -> Option<Diagnostic> {
    let expr = node.children().find(|c| is_expression(c.kind()))?;
    let nonconstant = nonconstant_part(&expr)?;
    let what = nonconstant.text().to_string();
    Some(Diagnostic {
        range: nonconstant.text_range(),
        severity: Severity::Error,
        code: "nonconstant-fill",
        message: format!(
            "GNU ld wants a fill it can work out as it reads the script: with `{what}` in it, \
             it stops with \"nonconstant expression for fill value\""
        ),
    })
}

/// The Error for the `ALIGN(...)` of an output section, `node`, an
/// `ALIGN_SPEC`, that GNU ld cannot work out where it makes the section,
/// before it places any: it stops with "nonconstant expression for section
/// alignment" (checked with GNU ld 2.42). Symbols are fine there.
///
/// ld works it out where it makes the section (see [`made`]): whatever
/// the inputs where its constraint keeps it and a statement of the body
/// other than input section descriptions makes it, an Error; never where
/// its constraint drops it whatever the inputs; otherwise for an input
/// section placed there, or for its constraint, which the inputs decide,
/// a Warning.
fn nonconstant_alignment(node: &SyntaxNode) -> Option<Diagnostic> {
    let section = node
        .parent()
        .filter(|p| p.kind() == SyntaxKind::OUTPUT_SECTION)?;
    let expr = node.children().find(|c| is_expression(c.kind()))?;
    let nonconstant = nonconstant_in(&expr, false)?;
    let what = nonconstant.text().to_string();
    let (severity, when) = match (made(&section), kept(&section)) {
        (Evaluated::Never, _) => return None,
        (Evaluated::Surely, _) => (Severity::Error, ""),
        (Evaluated::Maybe, Evaluated::Maybe) => (
            Severity::Warning,
            ", where the constraint of the section keeps it, which its input sections decide",
        ),
        (Evaluated::Maybe, _) => (
            Severity::Warning,
            ", where an input section placed in it makes ld make the section",
        ),
    };
    Some(Diagnostic {
        range: nonconstant.text_range(),
        severity,
        code: "nonconstant-alignment",
        message: format!(
            "GNU ld works out the alignment of an output section before it places any \
             section: with `{what}` in it, it stops with \"nonconstant expression for \
             section alignment\"{when}"
        ),
    })
}

/// Whether the body of the output section `section` has a statement that
/// makes GNU ld make the section: an assignment, `PROVIDE`, data, a fill,
/// `ASSERT` or `CREATE_OBJECT_SYMBOLS` (checked with ld 2.42).
fn has_making_statement(section: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    body_of(section).is_some_and(|body| {
        body.children().any(|c| {
            matches!(
                c.kind(),
                ASSIGNMENT
                    | PROVIDE
                    | DATA_CMD
                    | ASCIZ_CMD
                    | FILL_CMD
                    | ASSERT_CMD
                    | CREATE_OBJECT_SYMBOLS
            )
        })
    })
}

/// The body of `section`, an output section or a section of an overlay.
fn body_of(section: &SyntaxNode) -> Option<SyntaxNode> {
    section
        .children()
        .find(|c| c.kind() == SyntaxKind::SECTION_BODY)
}

/// Whether the body of `section`, an output section or a section of an
/// overlay, may place input sections in it: it has something other than
/// the statements that ld runs whatever the inputs, such as an input
/// section description, `KEEP`, `CONSTRUCTORS` (which places the
/// constructors of the inputs) or an `INCLUDE`.
fn takes_inputs(section: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    body_of(section).is_some_and(|body| {
        body.children().any(|c| {
            !matches!(
                c.kind(),
                ASSIGNMENT
                    | PROVIDE
                    | DATA_CMD
                    | ASCIZ_CMD
                    | FILL_CMD
                    | ASSERT_CMD
                    | CREATE_OBJECT_SYMBOLS
                    | LINKER_VERSION
            )
        })
    })
}

/// Whether GNU ld keeps the output section `section` for its constraint
/// (checked with GNU ld 2.42). It drops an `ONLY_IF_RO` section where an
/// input section placed in it is writable, and an `ONLY_IF_RW` one where
/// none is: so with nothing in the body that places input sections, it
/// keeps an `ONLY_IF_RO` section and drops an `ONLY_IF_RW` one whatever
/// the inputs. It keeps a `SPECIAL` one.
fn kept(section: &SyntaxNode) -> Evaluated {
    match constraint(section) {
        Constraint::None | Constraint::Special => Evaluated::Surely,
        _ if takes_inputs(section) => Evaluated::Maybe,
        Constraint::OnlyIfRo => Evaluated::Surely,
        Constraint::OnlyIfRw => Evaluated::Never,
    }
}

/// The constraint of an output section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Constraint {
    None,
    Special,
    OnlyIfRo,
    OnlyIfRw,
}

/// The constraint of `section`, read in the green tree, which makes no
/// node handles: most sections have none.
fn constraint(section: &SyntaxNode) -> Constraint {
    let green = section.green();
    let Some(node) = green.children().find_map(|c| {
        c.into_node()
            .filter(|n| syntax_kind(n.kind()) == SyntaxKind::SECTION_CONSTRAINT)
    }) else {
        return Constraint::None;
    };
    let word = node.children().find_map(|c| {
        c.into_token()
            .filter(|t| !syntax_kind(t.kind()).is_trivia())
    });
    match word.map(rowan::GreenTokenData::text) {
        Some("ONLY_IF_RO") => Constraint::OnlyIfRo,
        Some("ONLY_IF_RW") => Constraint::OnlyIfRw,
        _ => Constraint::Special,
    }
}

/// Whether GNU ld makes the output section `section`, where it works out
/// its `AT(...)` and `ALIGN(...)` (checked with GNU ld 2.42): never for
/// `/DISCARD/` or where its constraint drops it; whatever the inputs where
/// its constraint keeps it and its body has a statement that makes it (see
/// [`has_making_statement`]); otherwise where an input section is placed
/// in it, which may be one of its name that nothing else takes (an
/// orphan), even with an empty body.
fn made(section: &SyntaxNode) -> Evaluated {
    if names_discard(section) {
        return Evaluated::Never;
    }
    match kept(section) {
        Evaluated::Never => Evaluated::Never,
        Evaluated::Surely if has_making_statement(section) => Evaluated::Surely,
        _ => Evaluated::Maybe,
    }
}

/// Whether GNU ld works out the `SUBALIGN(...)` of `statement`, an output
/// section or an overlay: where it places an input section in one of its
/// sections by a description in the body, not for an orphan, and never in
/// `/DISCARD/` (checked with GNU ld 2.42).
fn subaligned(statement: &SyntaxNode) -> Evaluated {
    let places = |section: &SyntaxNode| !names_discard(section) && takes_inputs(section);
    let any = if statement.kind() == SyntaxKind::OVERLAY_CMD {
        statement
            .children()
            .filter(|c| c.kind() == SyntaxKind::OVERLAY_SECTION)
            .any(|section| places(&section))
    } else {
        places(statement)
    };
    if any {
        Evaluated::Maybe
    } else {
        Evaluated::Never
    }
}

/// Whether `statement`, an output section or a section of an overlay, is
/// `/DISCARD/`, which ld also takes quoted.
fn names_discard(statement: &SyntaxNode) -> bool {
    // The name is looked at in the green tree, which makes no node
    // handles, and is put together only if it is as long as `/DISCARD/`.
    let green = statement.green();
    let name = green.children().find_map(|c| match c {
        NodeOrToken::Node(n) if syntax_kind(n.kind()) == SyntaxKind::NAME => Some(n),
        _ => None,
    });
    name.is_some_and(|name| match u32::from(name.text_len()) {
        9 => name.to_string() == "/DISCARD/",
        11 => name.to_string() == "\"/DISCARD/\"",
        _ => false,
    })
}

/// Where GNU ld evaluates `node`, an expression node, if it is in the
/// address, `AT(...)`, `ALIGN(...)` or `SUBALIGN(...)` of an output
/// section or in the `SUBALIGN(...)` of an overlay: the address where the
/// constraint of the section keeps it ([`kept`]), `AT(...)` and
/// `ALIGN(...)` where ld makes the section ([`made`]), `SUBALIGN(...)`
/// where it places an input section in it ([`subaligned`]). With what
/// decides it, to tell where ld may not.
fn attribute_evaluated(node: &SyntaxNode) -> Option<(Evaluated, &'static str)> {
    use SyntaxKind::*;
    let attribute = node
        .ancestors()
        .find(|n| !is_expression(n.kind()) && n.kind() != ARG_LIST)?;
    let statement = attribute.parent()?;
    match (attribute.kind(), statement.kind()) {
        // ld does not use the `BLOCK(align)` after a `BIND(addr)`.
        (SECTION_ADDR, OUTPUT_SECTION)
            if node
                .ancestors()
                .find(|n| n.parent().as_ref() == Some(&attribute))
                .is_some_and(|part| attribute.first_child() != Some(part)) =>
        {
            Some((Evaluated::Never, ""))
        }
        (SECTION_ADDR, OUTPUT_SECTION) => Some((
            kept(&statement),
            ", which it does where the constraint of the output section keeps it",
        )),
        (AT_LMA | ALIGN_SPEC, OUTPUT_SECTION) => Some((
            made(&statement),
            ", which it does where it makes the output section",
        )),
        (SUBALIGN_SPEC, OUTPUT_SECTION | OVERLAY_CMD) => Some((
            subaligned(&statement),
            ", which it does where it places an input section in the output section",
        )),
        _ => None,
    }
}

/// Whether GNU ld evaluates the expression node `node` where it is, with
/// what decides it where ld may not: as [`evaluated`] has it, and in the
/// attributes of an output section only where ld uses them (see
/// [`attribute_evaluated`]).
fn evaluated_by_ld(node: &SyntaxNode) -> (Evaluated, &'static str) {
    let (section, when) = attribute_evaluated(node).unwrap_or((Evaluated::Surely, ""));
    match (evaluated(node), section) {
        (Evaluated::Never, _) | (_, Evaluated::Never) => (Evaluated::Never, ""),
        (Evaluated::Maybe, _) => (Evaluated::Maybe, ""),
        (Evaluated::Surely, section) => (section, when),
    }
}

/// A use of an output section in `ADDR(...)` or `LOADADDR(...)` where
/// GNU ld surely evaluates it before it goes on to the next statement (see
/// [`section_use`]).
struct SectionUse {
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
fn section_use(call: &SyntaxNode) -> Option<SectionUse> {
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
    let (at, stops) = placed_before(call, address)?;
    matches!(evaluated(call), Evaluated::Surely).then(|| SectionUse {
        range: call.text_range(),
        name,
        at,
        stops,
    })
}

/// Where GNU ld evaluates `call`, an `ADDR(...)` (`address`) or
/// `LOADADDR(...)`, if it stops there unless it has placed the section
/// (see [`section_use`]): the output sections read before that place are
/// placed. With what ld says where it stops.
pub(crate) fn placed_before(call: &SyntaxNode, address: bool) -> Option<(TextSize, String)> {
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
                if !syntax::ast::Assignment::cast(node.clone())?.target_is_dot() {
                    return Some(None);
                }
                let parent = node.parent()?;
                let at = match parent.kind() {
                    SECTIONS_CMD => node.text_range().start(),
                    SECTION_BODY => name_start(&parent.parent()?)?,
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
fn unplaced_sections(an: &Analysis, file: FileId, uses: &[SectionUse], out: &mut Vec<Diagnostic>) {
    if uses.is_empty() {
        return;
    }
    let scripts: Vec<PlacedSections> = roots(an, file)
        .into_iter()
        .map(|root| {
            let model = an.model(root);
            let sections = read_order(an, root, &model)
                .defs
                .into_iter()
                .filter(|d| d.kind == DefKind::Section);
            PlacedSections::new(
                file,
                sections.map(|d| (d.file, d.name_range.start(), &d.name)),
            )
        })
        .collect();
    for u in uses {
        if scripts.is_empty() || !scripts.iter().all(|s| s.unplaced(&u.name, u.at)) {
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

/// The output sections of a script in the order GNU ld reads them, looked
/// up by name, for the uses of sections in one of its files, `file` (see
/// [`unplaced_sections`]).
struct PlacedSections {
    /// Where in the order the first definition of each name is.
    first: HashMap<String, usize>,
    /// The definitions in `file`, in the order: where each is in it, and
    /// the latest start in `file` of one up to it, which never decreases.
    in_file: Vec<(usize, TextSize)>,
}

impl PlacedSections {
    fn new<'a>(
        file: FileId,
        sections: impl Iterator<Item = (FileId, TextSize, &'a String)>,
    ) -> Self {
        let mut first = HashMap::new();
        let mut in_file: Vec<(usize, TextSize)> = Vec::new();
        for (i, (f, at, name)) in sections.enumerate() {
            first.entry(name.clone()).or_insert(i);
            if f == file {
                let latest = in_file.last().map_or(at, |&(_, l)| l.max(at));
                in_file.push((i, latest));
            }
        }
        PlacedSections { first, in_file }
    }

    /// Whether the script defines a section `name` and ld has placed none
    /// of that name where it reads `at` in `file`: none comes before the
    /// first definition in `file` that starts at `at` or after it.
    fn unplaced(&self, name: &str, at: TextSize) -> bool {
        let Some(&first) = self.first.get(name) else {
            return false;
        };
        let k = self.in_file.partition_point(|&(_, latest)| latest < at);
        let cut = self.in_file.get(k).map_or(usize::MAX, |&(i, _)| i);
        first >= cut
    }
}

/// The Error for `node`, an `ASSERT` statement or call, if its condition
/// is 0 whatever the input files, where GNU ld surely checks it: ld stops
/// there with its message (checked with GNU ld 2.42). It checks it only
/// in its last pass over the script (see [`checked_in_last_pass`]).
fn failing_assert(node: &SyntaxNode) -> Option<Diagnostic> {
    let args = match node.kind() {
        SyntaxKind::CALL_EXPR => {
            if node.first_token()?.text() != "ASSERT" {
                return None;
            }
            node.children().find(|c| c.kind() == SyntaxKind::ARG_LIST)?
        }
        _ => node.children().find(|c| c.kind() == SyntaxKind::ARG_LIST)?,
    };
    let mut parts = args.children().filter(|c| is_expression(c.kind()));
    let condition = parts.next()?;
    if constant_value(&condition)? != 0
        || !checked_in_last_pass(node)
        || !matches!(evaluated(node), Evaluated::Surely)
    {
        return None;
    }
    let message = parts
        .next()
        .map_or_else(String::new, |m| m.text().to_string());
    Some(Diagnostic {
        range: condition.text_range(),
        severity: Severity::Error,
        code: "failing-assert",
        message: format!(
            "the condition of this `ASSERT` is 0 whatever the input files: GNU ld stops \
             here with its message, {message}"
        ),
    })
}

/// Whether GNU ld checks the condition of `node`, an `ASSERT` statement or
/// call, where it is: ld checks it in its last pass over the script, which
/// runs assignments, data and `ASSERT` statements, also in the body of a
/// section that a constraint drops. It works out the attributes of a
/// section, an overlay or a segment, fills and memory regions before, and
/// does not stop at an `ASSERT` there (checked with GNU ld 2.42: `.x :
/// AT(ASSERT(0, "m")) { LONG(0) }` links).
fn checked_in_last_pass(node: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    node.kind() == ASSERT_CMD
        || node
            .ancestors()
            .skip(1)
            .find(|n| !is_expression(n.kind()) && n.kind() != ARG_LIST)
            .is_some_and(|statement| matches!(statement.kind(), ASSIGNMENT | DATA_CMD | ASSERT_CMD))
}

/// The Error for `node`, a `PROVIDE` or `PROVIDE_HIDDEN` of the location
/// counter: GNU ld stops with "can not PROVIDE assignment to location
/// counter" there, wherever it is. (`HIDDEN(. = 4)` is an assignment to
/// it; an operator other than `=` is a syntax error.)
fn provided_dot(node: &SyntaxNode) -> Option<Diagnostic> {
    let keyword = node
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|t| !t.kind().is_trivia())?;
    if keyword.text() == "HIDDEN" {
        return None;
    }
    let assignment = node.children().find_map(syntax::ast::Assignment::cast)?;
    if !assignment.target_is_dot() || assignment.op()?.kind() != SyntaxKind::EQ {
        return None;
    }
    let dot = assignment
        .syntax()
        .children()
        .find(|c| c.kind() == SyntaxKind::DOT_EXPR)?;
    Some(Diagnostic {
        range: dot.text_range(),
        severity: Severity::Error,
        code: "provided-dot",
        message: format!(
            "GNU ld stops with \"can not PROVIDE assignment to location counter\": `{}` \
             defines symbols only; an assignment to `.` goes without it",
            keyword.text()
        ),
    })
}

/// The Error for `node`, a statement in the body of `/DISCARD/` that GNU
/// ld would need an output section for: an assignment (`PROVIDE` and
/// `ASSERT` too), data, a fill or `CREATE_OBJECT_SYMBOLS`. ld makes no
/// section of `/DISCARD/`, and stops with "illegal use of `/DISCARD/'
/// section" there, whatever the input files hold, unless a constraint
/// drops the section (see [`kept`]; checked with GNU ld 2.42). An
/// assignment to `.` that a constraint may drop stops ld either way, which
/// [`dot_in_dropped_section`] reports.
fn discarded_statement(node: &SyntaxNode) -> Option<Diagnostic> {
    let body = node
        .parent()
        .filter(|p| p.kind() == SyntaxKind::SECTION_BODY)?;
    let statement = body.parent()?;
    if !names_discard(&statement) {
        return None;
    }
    let what = match node.kind() {
        SyntaxKind::ASSIGNMENT | SyntaxKind::PROVIDE => "an assignment",
        SyntaxKind::ASSERT_CMD => "an `ASSERT`",
        SyntaxKind::FILL_CMD => "a fill",
        SyntaxKind::DATA_CMD | SyntaxKind::ASCIZ_CMD => "data",
        _ => "`CREATE_OBJECT_SYMBOLS`",
    };
    // `ONLY_IF_RW` or `ONLY_IF_RO` keeps the section or not by its input
    // sections, which the inputs may decide.
    let (severity, unless) = match kept(&statement) {
        Evaluated::Never => return None,
        Evaluated::Maybe if assigns_dot(node) => return None,
        Evaluated::Maybe => (
            Severity::Warning,
            " unless its constraint drops the section",
        ),
        Evaluated::Surely => (Severity::Error, ""),
    };
    Some(Diagnostic {
        range: node.text_range(),
        severity,
        code: "discarded-statement",
        message: format!(
            "GNU ld makes no output section of `/DISCARD/`, and stops with \"illegal use \
             of `/DISCARD/' section\" at {what} in it{unless}; only input section \
             descriptions go there"
        ),
    })
}

/// Whether `node`, a statement, is an assignment to `.`, or a `PROVIDE` or
/// `HIDDEN` of one.
fn assigns_dot(node: &SyntaxNode) -> bool {
    let assignment = if node.kind() == SyntaxKind::PROVIDE {
        node.children().find_map(syntax::ast::Assignment::cast)
    } else {
        syntax::ast::Assignment::cast(node.clone())
    };
    assignment.is_some_and(|a| a.target_is_dot())
}

/// The diagnostic for `node`, an assignment to `.` in the body of an output
/// section (or in a `HIDDEN` there), if the constraint of the section may
/// drop it: GNU ld stops with "invalid assignment to location counter"
/// there. It drops an `ONLY_IF_RW` section with no input section
/// description whatever the inputs, an Error; otherwise its input sections
/// decide, a Warning, but an Error in `/DISCARD/`, where ld stops too if it
/// keeps the section (see [`kept`] and [`discarded_statement`]; checked
/// with GNU ld 2.42).
fn dot_in_dropped_section(node: &SyntaxNode) -> Option<Diagnostic> {
    let mut parent = node.parent()?;
    if parent.kind() == SyntaxKind::PROVIDE {
        let keyword = parent
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .find(|t| !t.kind().is_trivia())?;
        if keyword.text() != "HIDDEN" {
            return None;
        }
        parent = parent.parent()?;
    }
    if parent.kind() != SyntaxKind::SECTION_BODY {
        return None;
    }
    let section = parent
        .parent()
        .filter(|s| s.kind() == SyntaxKind::OUTPUT_SECTION)?;
    // Most sections have no constraint, which keeps them.
    if matches!(constraint(&section), Constraint::None | Constraint::Special)
        || !syntax::ast::Assignment::cast(node.clone())?.target_is_dot()
    {
        return None;
    }
    let (severity, when) = match kept(&section) {
        Evaluated::Surely => return None,
        Evaluated::Never => (
            Severity::Error,
            "with no input section description, `ONLY_IF_RW` drops it whatever the inputs",
        ),
        Evaluated::Maybe if names_discard(&section) => (
            Severity::Error,
            "if its constraint drops it, and with \"illegal use of `/DISCARD/' section\" if not",
        ),
        Evaluated::Maybe => (
            Severity::Warning,
            "if its constraint drops it, which its input sections decide",
        ),
    };
    Some(Diagnostic {
        range: node.text_range(),
        severity,
        code: "dot-in-dropped-section",
        message: format!(
            "GNU ld stops with \"invalid assignment to location counter\" at an assignment \
             to `.` in a section that it drops: {when}"
        ),
    })
}

/// The diagnostic for `CONSTANT(name)`, `call`, where GNU ld knows no
/// constant `name`: it knows `MAXPAGESIZE` and `COMMONPAGESIZE`, and stops
/// with "unknown constant" where it evaluates any other. It evaluates it
/// wherever it is, which is an Error, but in a branch of `?:`, in a
/// `PROVIDE` or in an attribute of an output section that ld uses only for
/// some inputs, where it may not, which is a Warning (see
/// [`evaluated_by_ld`]; checked with GNU ld 2.42).
fn unknown_constant(call: &CallExpr) -> Option<Diagnostic> {
    let Expr::NameRef(arg) = call.args().next()? else {
        return None;
    };
    let name = arg.text();
    if crate::completion::CONSTANT_NAMES.contains(&name.as_str()) {
        return None;
    }
    let known = "it knows `MAXPAGESIZE` and `COMMONPAGESIZE`";
    let (evaluated, when) = evaluated_by_ld(call.syntax());
    let (severity, message) = match evaluated {
        Evaluated::Never => return None,
        Evaluated::Maybe => (
            Severity::Warning,
            format!(
                "`{name}` is no constant for GNU ld, which stops with \"unknown constant\" \
                 if it evaluates this{when}; {known}"
            ),
        ),
        Evaluated::Surely => (
            Severity::Error,
            format!("`{name}` is no constant for GNU ld, which stops with \"unknown constant\"; {known}"),
        ),
    };
    Some(Diagnostic {
        range: arg.syntax().text_range(),
        severity,
        code: "unknown-constant",
        message,
    })
}

/// Whether GNU ld evaluates an expression node.
enum Evaluated {
    Surely,
    /// It is in a branch of `?:` whose condition ld works out only as it
    /// evaluates it, or in a `PROVIDE` or `PROVIDE_HIDDEN`, which ld
    /// evaluates only if the symbol is used.
    Maybe,
    /// It is in a branch of `?:` that a constant condition never takes.
    Never,
}

/// Whether GNU ld evaluates the expression node `node`: wherever it is,
/// but in a branch of `?:` or a `PROVIDE` (checked with GNU ld 2.42).
fn evaluated(node: &SyntaxNode) -> Evaluated {
    let mut evaluated = Evaluated::Surely;
    let mut child = node.clone();
    for parent in node.ancestors().skip(1) {
        match parent.kind() {
            SyntaxKind::TERNARY_EXPR => {
                let ternary = TernaryExpr::cast(parent.clone());
                let condition = ternary.as_ref().and_then(TernaryExpr::condition);
                if condition.as_ref().is_some_and(|c| c.syntax() == &child) {
                    child = parent;
                    continue;
                }
                let then = ternary.as_ref().and_then(TernaryExpr::then_branch);
                let in_then = then.is_some_and(|t| t.syntax() == &child);
                match condition.and_then(|c| constant_value(c.syntax())) {
                    Some(value) if (value != 0) != in_then => return Evaluated::Never,
                    Some(_) => {}
                    None => evaluated = Evaluated::Maybe,
                }
            }
            SyntaxKind::PROVIDE => {
                let keyword = parent
                    .children_with_tokens()
                    .filter_map(NodeOrToken::into_token)
                    .find(|t| !t.kind().is_trivia());
                if keyword.is_none_or(|k| k.text() != "HIDDEN") {
                    evaluated = Evaluated::Maybe;
                }
            }
            _ => {}
        }
        child = parent;
    }
    evaluated
}

/// The Errors that `node` alone makes, a statement, an attribute of an
/// output section or an `ASSERT` call, which GNU ld stops at whatever the
/// rest of the script: a fill or an alignment that ld cannot work out, a
/// statement in `/DISCARD/`, a `PROVIDE` of `.`, an `ASSERT` whose
/// condition is 0.
fn statement_errors(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    match node.kind() {
        SyntaxKind::CALL_EXPR => out.extend(failing_assert(node)),
        SyntaxKind::ASSERT_CMD => {
            out.extend(failing_assert(node));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::PROVIDE => {
            out.extend(provided_dot(node));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::FILL_CMD | SyntaxKind::FILL_EXPR => {
            out.extend(nonconstant_fill(node));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::ALIGN_SPEC => out.extend(nonconstant_alignment(node)),
        SyntaxKind::ASSIGNMENT => {
            out.extend(discarded_statement(node));
            out.extend(dot_in_dropped_section(node));
        }
        SyntaxKind::DATA_CMD | SyntaxKind::ASCIZ_CMD | SyntaxKind::CREATE_OBJECT_SYMBOLS => {
            out.extend(discarded_statement(node));
        }
        _ => {}
    }
}

/// Whether `kind` is that of an expression node.
fn is_expression(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        LITERAL
            | NAME_REF
            | DOT_EXPR
            | PAREN_EXPR
            | PREFIX_EXPR
            | BIN_EXPR
            | TERNARY_EXPR
            | CALL_EXPR
    )
}

/// Whether `kind` is that of an expression node that may hold a division.
fn may_divide(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        PAREN_EXPR | PREFIX_EXPR | BIN_EXPR | TERNARY_EXPR | CALL_EXPR
    )
}

/// Whether `node`, an expression node, is a whole expression: no operand
/// of an operator or argument of a function.
fn is_whole_expression(node: &SyntaxNode) -> bool {
    match node.parent() {
        Some(parent) if is_expression(parent.kind()) => false,
        Some(parent) if parent.kind() == SyntaxKind::ARG_LIST => parent
            .parent()
            .is_none_or(|call| call.kind() != SyntaxKind::CALL_EXPR),
        _ => true,
    }
}

/// The divisions of `expr`, a whole expression, that GNU ld stops or
/// crashes at as it reads the script. ld works out an operator whose
/// operands are constant as it parses it (`exp_binop` and the like in its
/// `ldexp.c`), wherever it is: in a branch of `?:` never taken, in a
/// `PROVIDE` never used. There a zero divisor stops it ("/ by zero"), and
/// the quotient of the smallest 64-bit value by -1 crashes it (checked
/// with GNU ld 2.42).
///
/// The values are worked out bottom-up in one walk, so that this takes
/// time in proportion to the size of `expr`, however deep it is.
fn constant_divisions(expr: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    // Most expressions have no division at all; looking at the green tree
    // makes no node handles.
    let green = expr.green();
    if !green_division(&green) {
        return;
    }
    let mut parse_time = Vec::new();
    if green_constant_division(&green) {
        fold(expr, &mut parse_time);
    }
    if green_unsure_divisor(&green) {
        eval_time_divisions(expr, &parse_time, out);
    }
    out.append(&mut parse_time);
}

/// Whether the green expression `node` has a `/` or `%` operator.
fn green_division(node: &rowan::GreenNodeData) -> bool {
    node.children().any(|child| match child {
        NodeOrToken::Token(t) => matches!(
            syntax_kind(t.kind()),
            SyntaxKind::SLASH | SyntaxKind::PERCENT
        ),
        NodeOrToken::Node(n) => green_division(n),
    })
}

/// Whether the green expression `node` has a `/` or `%` whose divisor is
/// other than a number that is not 0: only such a divisor may be 0 where
/// GNU ld evaluates it (see [`eval_time_divisions`]).
fn green_unsure_divisor(node: &rowan::GreenNodeData) -> bool {
    let mut division = false;
    for child in node.children() {
        match child {
            NodeOrToken::Token(t) => {
                let kind = syntax_kind(t.kind());
                if !kind.is_trivia() {
                    division = matches!(kind, SyntaxKind::SLASH | SyntaxKind::PERCENT);
                }
            }
            NodeOrToken::Node(n) => {
                if division && !green_nonzero_number(n) || green_unsure_divisor(n) {
                    return true;
                }
                division = false;
            }
        }
    }
    false
}

/// Whether the green node `node` is a number whose value is not 0.
fn green_nonzero_number(node: &rowan::GreenNodeData) -> bool {
    if syntax_kind(node.kind()) != SyntaxKind::LITERAL {
        return false;
    }
    let mut tokens = node.children().filter_map(NodeOrToken::into_token);
    tokens.next().is_some_and(|t| {
        syntax_kind(t.kind()) == SyntaxKind::NUMBER
            && parse_number(t.text())
                .or_else(|| ld_number_value(t.text()))
                .is_some_and(|value| value != 0)
    })
}

/// Whether the green expression `node` names `constant` in a
/// `CONSTANT(...)`.
fn green_names_constant(node: &rowan::GreenNodeData, constant: &str) -> bool {
    node.children().any(|child| match child {
        NodeOrToken::Token(t) => syntax_kind(t.kind()) == SyntaxKind::IDENT && t.text() == constant,
        NodeOrToken::Node(n) => green_names_constant(n, constant),
    })
}

/// The most expression nodes times page sizes that
/// [`eval_time_divisions`] works out values for.
const EVAL_TIME_BUDGET: usize = 1 << 16;

/// The divisions of `expr`, a whole expression, beyond those that GNU ld
/// works out as it reads the script (`parse_time`, reported there), whose
/// divisor is 0 whatever the input files and the command line, where ld
/// evaluates them: it stops there with "/ by zero" (checked with GNU ld
/// 2.42). Such a divisor is made of numbers, `ABSOLUTE(...)` of them and
/// `CONSTANT(MAXPAGESIZE)` and `CONSTANT(COMMONPAGESIZE)`, which are 0
/// for every page size (a power of two, which `-z max-page-size` and `-z
/// common-page-size` may set); what it divides may be anything, as in
/// `y / 0`. In a `PROVIDE`, a branch of `?:` that ld may not take, or an
/// attribute of an output section that ld uses only for some inputs (see
/// [`evaluated_by_ld`]), that is a Warning. ld works out the `AT(...)` and
/// `FLAGS(...)` of a segment without stopping at a division.
///
/// A `DEFINED(y)` is 0 where ld evaluates it unless something defines `y`
/// before: an input file or a `--defsym` given before the script, or the
/// script. So a divisor that is 0 where every `DEFINED(...)` is 0 is a
/// Warning too, where the script assigns none of their names (and
/// includes no file, which may).
fn eval_time_divisions(expr: &SyntaxNode, parse_time: &[Diagnostic], out: &mut Vec<Diagnostic>) {
    let green = expr.green();
    let pages = |name: &str| -> Vec<u64> {
        if green_names_constant(&green, name) {
            (0..64).map(|k| 1 << k).collect()
        } else {
            vec![0x1000]
        }
    };
    let (max, common) = (pages("MAXPAGESIZE"), pages("COMMONPAGESIZE"));
    let nodes = expr.descendants().count();
    if nodes.saturating_mul(max.len() * common.len()) > EVAL_TIME_BUDGET {
        return;
    }
    // The divisions by 0 for every page size, where `DEFINED(...)` is
    // `defined`.
    let zero_for = |defined: Option<u64>| {
        let mut zero: Option<Vec<(TextRange, SyntaxKind)>> = None;
        for &max in &max {
            for &common in &common {
                let mut found = Vec::new();
                fold_by(expr, |node, operands| {
                    eval_time_value(node, operands, (max, common, defined), &mut found)
                });
                zero = Some(match zero {
                    None => found,
                    Some(before) => before.into_iter().filter(|d| found.contains(d)).collect(),
                });
                if zero.as_ref().is_some_and(Vec::is_empty) {
                    return Vec::new();
                }
            }
        }
        zero.unwrap_or_default()
    };
    let whatever = zero_for(None);
    let defined = green_names_constant(&green, "DEFINED")
        .then(|| defined_names(expr))
        .filter(|names| !names.is_empty() && !script_may_define(expr, names));
    if let Some(names) = &defined {
        let mut unless_defined = zero_for(Some(0));
        unless_defined.retain(|d| !whatever.contains(d));
        let names = names
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(" or ");
        for (range, op) in unless_defined {
            let Some(division) = covering_node(expr, range) else {
                continue;
            };
            if in_segment_attribute(&division) {
                continue;
            }
            let op = if op == SyntaxKind::PERCENT { "%" } else { "/" };
            let when = match evaluated_by_ld(&division) {
                (Evaluated::Never, _) => continue,
                (Evaluated::Maybe, "") => " if it evaluates this".to_string(),
                (_, when) => format!(" where it evaluates this{when}"),
            };
            out.push(Diagnostic {
                range,
                severity: Severity::Warning,
                code: "constant-division",
                message: format!(
                    "the divisor is 0 unless {names} is defined before this, by an input \
                     file or a `--defsym` given before the script: GNU ld stops with \
                     \"{op} by zero\"{when}"
                ),
            });
        }
    }
    for (range, op) in whatever {
        if parse_time.iter().any(|d| d.range.start() == range.start()) {
            continue;
        }
        let Some(division) = covering_node(expr, range) else {
            continue;
        };
        if in_segment_attribute(&division) {
            continue;
        }
        let op = if op == SyntaxKind::PERCENT { "%" } else { "/" };
        let (evaluated, when) = evaluated_by_ld(&division);
        let (severity, message) = match evaluated {
            Evaluated::Never => continue,
            Evaluated::Maybe => (
                Severity::Warning,
                format!(
                    "the divisor is 0 whatever the input files: GNU ld stops with \"{op} by \
                     zero\" if it evaluates this{when}"
                ),
            ),
            Evaluated::Surely => (
                Severity::Error,
                format!(
                    "the divisor is 0 whatever the input files: GNU ld stops with \"{op} by \
                     zero\" where it evaluates this"
                ),
            ),
        };
        out.push(Diagnostic {
            range,
            severity,
            code: "constant-division",
            message,
        });
    }
}

/// The names in the `DEFINED(...)` calls of `expr`.
fn defined_names(expr: &SyntaxNode) -> Vec<String> {
    let mut names: Vec<String> = expr
        .descendants()
        .filter_map(CallExpr::cast)
        .filter(|call| call.func_name() == "DEFINED")
        .filter_map(|call| call.args().next())
        .map(|arg| {
            arg.syntax()
                .text()
                .to_string()
                .trim_matches('"')
                .to_string()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether the file of `expr` may define one of `names`: it assigns one
/// of them, also in a `PROVIDE`, or includes a file, which may.
fn script_may_define(expr: &SyntaxNode, names: &[String]) -> bool {
    let Some(root) = expr.ancestors().last() else {
        return true;
    };
    root.descendants().any(|n| match n.kind() {
        SyntaxKind::INCLUDE_CMD => true,
        SyntaxKind::ASSIGNMENT => syntax::ast::Assignment::cast(n)
            .and_then(|a| a.target())
            .is_some_and(|t| {
                let text = t.syntax().text().to_string();
                names.iter().any(|name| *name == text.trim_matches('"'))
            }),
        _ => false,
    })
}

/// The node of `expr` that covers `range`, the smallest.
fn covering_node(expr: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    match expr.covering_element(range) {
        NodeOrToken::Node(node) => Some(node),
        NodeOrToken::Token(token) => token.parent(),
    }
}

/// Whether `node` is in the `AT(...)` or `FLAGS(...)` of a segment of
/// `PHDRS`, which GNU ld works out without stopping at a division by zero
/// or an `ASSERT` that fails (checked with GNU ld 2.42).
fn in_segment_attribute(node: &SyntaxNode) -> bool {
    node.ancestors().any(|n| {
        n.kind() == SyntaxKind::CALL_EXPR
            && n.parent().is_some_and(|p| p.kind() == SyntaxKind::PHDR)
    })
}

/// The value of `node`, an expression node whose operands, in order, have
/// the values `operands`, where GNU ld evaluates it, if that is the same
/// whatever the input files, with `pages` the values of
/// `CONSTANT(MAXPAGESIZE)` and `CONSTANT(COMMONPAGESIZE)`: as
/// [`parse_time_value`] has it, and `ABSOLUTE(...)` of such a value,
/// those constants, and the branch of `?:` that a known condition takes.
/// The divisions by 0 in it, their operator and divisor, are pushed to
/// `zero`, with their operator.
fn eval_time_value(
    node: &SyntaxNode,
    operands: &[Option<u64>],
    (max_page, common_page, defined): (u64, u64, Option<u64>),
    zero: &mut Vec<(TextRange, SyntaxKind)>,
) -> Option<u64> {
    use SyntaxKind::*;
    match (node.kind(), operands) {
        (TERNARY_EXPR, &[condition, then, other]) => {
            if condition? != 0 {
                then
            } else {
                other
            }
        }
        (BIN_EXPR, [lhs, rhs @ ..]) => {
            let bin = BinExpr::cast(node.clone())?;
            let ops = bin.ops();
            if ops.len() != rhs.len() {
                return None;
            }
            let mut value = *lhs;
            for ((op, rhs_node), &divisor) in ops.iter().zip(rhs) {
                if matches!(op.kind(), SLASH | PERCENT) && divisor == Some(0) {
                    if let Some(rhs) = rhs_node {
                        let end = rhs.syntax().text_range().end();
                        zero.push((TextRange::new(op.text_range().start(), end), op.kind()));
                    }
                    value = None;
                    continue;
                }
                value = match (value, divisor) {
                    (Some(lhs), Some(rhs)) => eval::binary(op.kind(), lhs, rhs),
                    _ => None,
                };
            }
            value
        }
        (CALL_EXPR, args) => {
            let name = node.first_token()?;
            match (name.text(), args) {
                ("ABSOLUTE", &[x]) => x,
                ("CONSTANT", _) => {
                    let arg = node
                        .children()
                        .find(|c| c.kind() == ARG_LIST)?
                        .children()
                        .find(|c| c.kind() == NAME_REF)?;
                    match arg.text().to_string().as_str() {
                        "MAXPAGESIZE" => Some(max_page),
                        "COMMONPAGESIZE" => Some(common_page),
                        _ => None,
                    }
                }
                ("DEFINED", _) => defined,
                _ => parse_time_value(node, operands, &mut Vec::new()),
            }
        }
        _ => parse_time_value(node, operands, &mut Vec::new()),
    }
}

/// Whether the green expression `node` has a `/` or `%` whose operands
/// may both be constants: in a `BIN_EXPR`, none of the operands up to its
/// divisor is [`green_unknown`], as [`fold`] folds them from the left.
fn green_constant_division(node: &rowan::GreenNodeData) -> bool {
    let binary = syntax_kind(node.kind()) == SyntaxKind::BIN_EXPR;
    let (mut known, mut division) = (true, false);
    for child in node.children() {
        match child {
            NodeOrToken::Token(t) => {
                if !syntax_kind(t.kind()).is_trivia() {
                    division = matches!(
                        syntax_kind(t.kind()),
                        SyntaxKind::SLASH | SyntaxKind::PERCENT
                    );
                }
            }
            NodeOrToken::Node(n) => {
                if green_constant_division(n) {
                    return true;
                }
                if binary {
                    known &= !green_unknown(n);
                    if division && known {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// The value of `expr`, an expression node, if GNU ld works it out as it
/// parses it (see [`parse_time_value`]). A symbol, `.` or a call other
/// than `MIN`, `MAX` and `LOG2CEIL` anywhere in it leaves it unknown, as
/// [`fold`] has it; that is looked for in the green tree first, which
/// makes no node handles.
fn constant_value(expr: &SyntaxNode) -> Option<u64> {
    if green_unknown(&expr.green()) {
        return None;
    }
    fold(expr, &mut Vec::new())
}

/// Whether the green expression `node` holds a name, `.` or a call other
/// than `MIN`, `MAX` and `LOG2CEIL`, which GNU ld does not fold as it
/// parses: then its value is not known there.
fn green_unknown(node: &rowan::GreenNodeData) -> bool {
    match syntax_kind(node.kind()) {
        SyntaxKind::NAME_REF | SyntaxKind::DOT_EXPR => true,
        SyntaxKind::CALL_EXPR => {
            let folded = node.children().find_map(|c| match c {
                NodeOrToken::Token(t) if syntax_kind(t.kind()) == SyntaxKind::IDENT => {
                    Some(matches!(t.text(), "MIN" | "MAX" | "LOG2CEIL"))
                }
                _ => None,
            });
            folded != Some(true)
                || node.children().any(|c| match c {
                    NodeOrToken::Node(n) => green_unknown(n),
                    NodeOrToken::Token(_) => false,
                })
        }
        _ => node.children().any(|c| match c {
            NodeOrToken::Node(n) => green_unknown(n),
            NodeOrToken::Token(_) => false,
        }),
    }
}

/// The kind of a green node or token.
fn syntax_kind(kind: rowan::SyntaxKind) -> SyntaxKind {
    <syntax::LinkerScriptLang as rowan::Language>::kind_from_raw(kind)
}

/// The value of `expr`, an expression node, if GNU ld works it out as it
/// parses it, and the divisions in it that it stops or crashes at, pushed
/// to `out`.
fn fold(expr: &SyntaxNode, out: &mut Vec<Diagnostic>) -> Option<u64> {
    fold_by(expr, |node, operands| parse_time_value(node, operands, out))
}

/// The value of `expr`, an expression node, as `value_of` works out the
/// value of each expression node in it from those of its operands, in
/// order: bottom-up, in one walk, whatever the depth of `expr`.
fn fold_by(
    expr: &SyntaxNode,
    mut value_of: impl FnMut(&SyntaxNode, &[Option<u64>]) -> Option<u64>,
) -> Option<u64> {
    // The values of the operands of the expressions being walked, and for
    // each of them where its operands start.
    let mut values: Vec<Option<u64>> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for event in expr.preorder() {
        match event {
            WalkEvent::Enter(node) => {
                if is_expression(node.kind()) {
                    starts.push(values.len());
                }
            }
            WalkEvent::Leave(node) => {
                if !is_expression(node.kind()) {
                    continue;
                }
                let start = starts.pop().unwrap_or(0);
                let value = value_of(&node, &values[start..]);
                values.truncate(start);
                values.push(value);
            }
        }
    }
    values.pop().flatten()
}

/// The value of `node`, an expression node whose operands, in order, have
/// the values `operands`, if GNU ld works it out as it parses it: a
/// number, or `+ - ~ !`, a binary operator, `?:`, `MIN`, `MAX` or
/// `LOG2CEIL` on such values. ld leaves anything else, such as a symbol,
/// `.`, `ABSOLUTE`, `ALIGN` or `DEFINED`, to when it evaluates the
/// expression, and with it the operators around it (checked with GNU ld
/// 2.42, in branches of `?:` never taken). The divisions it stops or
/// crashes at are pushed to `out`.
fn parse_time_value(
    node: &SyntaxNode,
    operands: &[Option<u64>],
    out: &mut Vec<Diagnostic>,
) -> Option<u64> {
    use SyntaxKind::*;
    let op = || {
        node.children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .find(|t| !t.kind().is_trivia())
    };
    match (node.kind(), operands) {
        (LITERAL, []) => {
            let token = node.first_token()?;
            let text = token.text();
            if token.kind() != NUMBER {
                return None;
            }
            parse_number(text).or_else(|| ld_number_value(text))
        }
        (PAREN_EXPR, &[value]) => value,
        (PREFIX_EXPR, &[value]) => {
            let value = value?;
            match op()?.kind() {
                PLUS => Some(value),
                MINUS => Some(value.wrapping_neg()),
                TILDE => Some(!value),
                BANG => Some(u64::from(value == 0)),
                _ => None,
            }
        }
        (TERNARY_EXPR, &[condition, then, other]) => {
            let (condition, then, other) = (condition?, then?, other?);
            Some(if condition != 0 { then } else { other })
        }
        (BIN_EXPR, [lhs, rhs @ ..]) => {
            let bin = BinExpr::cast(node.clone())?;
            let ops = bin.ops();
            if ops.len() != rhs.len() || ops.iter().any(|(_, rhs)| rhs.is_none()) {
                return None;
            }
            let mut value = *lhs;
            for ((op, rhs_node), &divisor) in ops.iter().zip(rhs) {
                let (Some(dividend), Some(divisor)) = (value, divisor) else {
                    value = None;
                    continue;
                };
                let division = matches!(op.kind(), SLASH | PERCENT);
                let message = if division && divisor == 0 {
                    format!(
                        "GNU ld works out this constant division as it reads the script, \
                         wherever it is, and stops with \"{} by zero\"",
                        op.text()
                    )
                } else if division && dividend == 1 << 63 && divisor == u64::MAX {
                    "GNU ld works out this constant division as it reads the script, \
                     wherever it is, and crashes: the quotient of -0x8000000000000000 by -1 \
                     does not fit in 64 bits"
                        .to_string()
                } else {
                    value = eval::binary(op.kind(), dividend, divisor);
                    continue;
                };
                let end = rhs_node
                    .as_ref()
                    .map_or(op.text_range().end(), |rhs| rhs.syntax().text_range().end());
                out.push(Diagnostic {
                    range: TextRange::new(op.text_range().start(), end),
                    severity: Severity::Error,
                    code: "constant-division",
                    message,
                });
                value = None;
            }
            value
        }
        (CALL_EXPR, args) => {
            let name = node.first_token()?;
            match (name.text(), args) {
                ("MIN", &[a, b]) => Some(a?.min(b?)),
                ("MAX", &[a, b]) => Some(a?.max(b?)),
                ("LOG2CEIL", &[x]) => {
                    let x = x?;
                    Some(if x <= 1 {
                        0
                    } else {
                        u64::from(64 - (x - 1).leading_zeros())
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// A number of the literal `node` that is not a valid 64-bit value. GNU ld
/// reads some of them anyway, as [`ld_number_value`] says, which is a
/// warning; the others are a syntax error for ld. Digits in names and
/// patterns, such as `2ndfile.o`, are no numbers.
fn number(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
    // The message of `ASSERT`, such as `a/2x`, is a name for ld.
    if node
        .first_token()
        .is_none_or(|t| t.kind() != SyntaxKind::NUMBER)
    {
        return;
    }
    let tokens = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::NUMBER);
    for token in tokens {
        let text = token.text();
        if parse_number(text).is_some() {
            continue;
        }
        let (severity, message) = match ld_number_value(text) {
            Some(value) => {
                let value = if value < 10 {
                    value.to_string()
                } else {
                    format!("{value:#x}")
                };
                (
                    Severity::Warning,
                    format!("`{text}` is not a valid number; ld reads it as {value}"),
                )
            }
            None => (
                Severity::Error,
                format!("`{text}` is not a number; ld stops with a syntax error"),
            ),
        };
        out.push(Diagnostic {
            range: token.text_range(),
            severity,
            code: "invalid-number",
            message,
        });
    }
}

/// The value that GNU ld (2.42) gives the number token `text` if it reads
/// the whole token as one number. Its lexer takes `digits` or `0x
/// hexdigits`, optionally followed by `K` or `M`, and reads them with
/// `strtoul` in base 0 (so a leading `0` means octal); it takes `$
/// hexdigits`, optionally followed by `K` or `M`, read in base 16; and it
/// takes `hexdigits` followed by one of `h x o b d` (in either case), read
/// with `strtoul` in the base of that letter. `strtoul` stops at the first
/// digit that is invalid in the base, so `08` is 0, and gives the largest
/// value on overflow; the scaling by `K` or `M` wraps.
fn ld_number_value(text: &str) -> Option<u64> {
    if let Some(hex) = text.strip_prefix('$') {
        let (digits, scale) = match hex.as_bytes().last()? {
            b'K' | b'k' => (&hex[..hex.len() - 1], 1 << 10),
            b'M' | b'm' => (&hex[..hex.len() - 1], 1 << 20),
            _ => (hex, 1),
        };
        let hex_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit());
        return hex_digits.then(|| strtoul(digits, 16).wrapping_mul(scale));
    }
    let (body, scale) = match text.as_bytes().last()? {
        b'K' | b'k' => (&text[..text.len() - 1], 1 << 10),
        b'M' | b'm' => (&text[..text.len() - 1], 1 << 20),
        _ => (text, 1),
    };
    let plain = match strip_hex_prefix(body) {
        Some(digits) => !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()),
        None => !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit()),
    };
    if plain {
        return Some(strtoul(body, 0).wrapping_mul(scale));
    }
    let (digits, suffix) = text.split_at(text.len() - 1);
    let base = match suffix {
        "h" | "H" | "x" | "X" => 16,
        "o" | "O" => 8,
        "b" | "B" => 2,
        "d" | "D" => 10,
        _ => return None,
    };
    let hex_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit());
    hex_digits.then(|| strtoul(text, base))
}

fn strip_hex_prefix(text: &str) -> Option<&str> {
    text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
}

/// C's `strtoul` on `text` in `base` (0: decided by a `0x` or `0` prefix),
/// for text that starts with a digit: the value of the digits up to the
/// first one invalid in the base, or the largest value on overflow.
fn strtoul(text: &str, base: u32) -> u64 {
    let (digits, base) = match (base, strip_hex_prefix(text)) {
        (0 | 16, Some(hex)) => (hex, 16),
        (0, None) if text.starts_with('0') => (text, 8),
        (0, None) => (text, 10),
        (base, _) => (text, base),
    };
    let mut value: u64 = 0;
    for digit in digits.chars().map_while(|c| c.to_digit(base)) {
        value = value
            .checked_mul(u64::from(base))
            .and_then(|v| v.checked_add(u64::from(digit)))
            .unwrap_or(u64::MAX);
    }
    value
}

/// Finds [`node_covering`] one range after another in a tree, keeping the
/// nodes that hold the range found last, from the root down: the search
/// for the next range goes up from there as far as needed, and down again.
/// A search from the root goes as deep as the node it finds, and the uses
/// of names in a `DEFINED(c) ? c : ...` chain are as deep as the chain is
/// long; for ranges in text order, the searches from one to the next walk
/// each edge of the tree at most twice in all. What exempts a use of a
/// name from a definition there (see [`is_exempt_symbol`]), and whether
/// they are in a file list (see [`in_file_list`]), is kept along these
/// nodes, so that no use looks at all the nodes around it either.
struct Covering<'a> {
    root: &'a SyntaxNode,
    /// The nodes from the root down to the one found last, each with the
    /// names that its parent guards in it (see [`guarded_in`]).
    path: Vec<(SyntaxNode, Vec<String>)>,
    /// How many nodes of `path` are [`is_exempting`].
    exempting: usize,
    /// How many nodes of `path` are [`is_file_list`].
    file_lists: usize,
    /// The names that nodes of `path` guard, with how many guard each.
    guarded: HashMap<String, usize>,
}

impl<'a> Covering<'a> {
    fn new(root: &'a SyntaxNode) -> Self {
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
    fn node(&mut self, range: TextRange) -> Option<SyntaxNode> {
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
    /// that node or one around it [`is_exempting`], or guards `name` in
    /// it.
    fn exempts(&self, name: &str) -> bool {
        self.exempting > 0 || self.guarded.contains_key(name)
    }

    /// Whether the node found last is in the files of an `INPUT` or
    /// `GROUP` list: it or one around it [`is_file_list`].
    fn in_file_list(&self) -> bool {
        self.file_lists > 0
    }

    fn innermost(&self) -> &SyntaxNode {
        &self.path.last().expect("the root is always there").0
    }

    fn push(&mut self, node: SyntaxNode) {
        let guarded = self
            .path
            .last()
            .map_or_else(Vec::new, |(parent, _)| guarded_in(parent, &node));
        for name in &guarded {
            *self.guarded.entry(name.clone()).or_default() += 1;
        }
        self.exempting += usize::from(is_exempting(&node));
        self.file_lists += usize::from(is_file_list(&node));
        self.path.push((node, guarded));
    }

    fn pop(&mut self) {
        let (node, guarded) = self.path.pop().expect("a node to pop");
        self.exempting -= usize::from(is_exempting(&node));
        self.file_lists -= usize::from(is_file_list(&node));
        for name in guarded {
            let count = self.guarded.get_mut(&name).expect("pushed");
            *count -= 1;
            if *count == 0 {
                self.guarded.remove(&name);
            }
        }
    }
}

/// The names that `parent` guards in its child `child`: if it is a `?:`,
/// those that [`is_guarded_by_defined`] in `child` as a branch of it. They
/// are among the names given to `DEFINED` in its condition.
fn guarded_in(parent: &SyntaxNode, child: &SyntaxNode) -> Vec<String> {
    let Some(t) = TernaryExpr::cast(parent.clone()) else {
        return Vec::new();
    };
    let truth = if t.then_branch().is_some_and(|e| e.syntax() == child) {
        true
    } else if t.else_branch().is_some_and(|e| e.syntax() == child) {
        false
    } else {
        return Vec::new();
    };
    let Some(condition) = t.condition() else {
        return Vec::new();
    };
    let mut names: Vec<String> = condition
        .syntax()
        .descendants()
        .filter_map(CallExpr::cast)
        .filter(|c| c.func_name() == "DEFINED")
        .flat_map(|c| c.args().collect::<Vec<_>>())
        .filter_map(|arg| match arg {
            Expr::NameRef(n) => Some(n.text()),
            _ => None,
        })
        .collect();
    names.sort();
    names.dedup();
    names.retain(|name| implies_defined(&condition, name, truth));
    names
}

/// The innermost node covering `range`.
pub(crate) fn node_covering(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let element = root.covering_element(range);
    match element.as_node() {
        Some(node) => Some(node.clone()),
        None => element.as_token()?.parent(),
    }
}
