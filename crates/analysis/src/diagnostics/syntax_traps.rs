//! Lexical and syntax-level traps where GNU ld reads script text in a
//! surprising way: invalid characters, skipped tokens in file lists, glued
//! commas, unknown `INPUT_SECTION_FLAGS`, assignments read as input file
//! names, and top-level command keywords read as input file names.

use std::ops::Range;

use syntax::{NodeOrToken, SyntaxElement, SyntaxKind, SyntaxNode, TextRange};

use crate::tree::{kind_of, right_token_at};

use super::{Covering, Diagnostic, Severity};

/// The warning for `chars`, characters at `range` that start no token.
/// GNU ld (2.42) skips them, warning "ignoring invalid character" for each
/// byte, and goes on reading the script; in the file list of `INPUT` or
/// `GROUP` (`in_file_list`), it skips them with no warning, but prints
/// them.
pub(super) fn invalid_chars(chars: &str, range: TextRange, in_file_list: bool) -> Diagnostic {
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
pub(super) fn skipped_in_file_list(node: &SyntaxNode) -> Vec<Diagnostic> {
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
pub(super) fn in_file_list(covering: &mut Covering, range: TextRange) -> bool {
    covering.node(range).is_some() && covering.in_file_list()
}

/// Whether `node` is the argument list of `INPUT` or `GROUP`.
pub(super) fn is_file_list(node: &SyntaxNode) -> bool {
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
pub(super) fn glued_comma(node: &SyntaxNode) -> Option<Diagnostic> {
    // Most patterns have no comma: they are told apart by their tokens,
    // before their text is made.
    let before = node
        .prev_sibling_or_token()
        .filter(|e| e.kind() == SyntaxKind::COMMA);
    let first = node.first_token()?;
    let last = node.last_token()?;
    let file = node.kind() == SyntaxKind::FILE_PATTERN;
    let led = file && first.kind() == SyntaxKind::COMMA;
    if first.kind() == SyntaxKind::STRING || (before.is_none() && first == last && !led) {
        return None;
    }
    if before.is_none() && !has_comma_outside_brackets(node) {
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
    let message = if name.contains(',') {
        format!(
            "ld reads `{text}` as one pattern, the comma included, {effect}; \
             separate the patterns with spaces, as ld has no comma here"
        )
    } else {
        format!(
            "ld reads `{text}` as one pattern, which matches no `{name}` {what}, {effect}; \
             separate the patterns with spaces, as ld has no comma here"
        )
    };
    Some(warning(message))
}

/// Whether `node`, a pattern node, contains a comma outside `[...]` character
/// classes and outside quoted `STRING` tokens, inspected in the green tree.
fn has_comma_outside_brackets(node: &SyntaxNode) -> bool {
    let green = node.green();
    let mut in_bracket = false;
    for child in green.children() {
        let Some(token) = child.into_token() else {
            continue;
        };
        let kind = kind_of(token.kind());
        if kind == SyntaxKind::STRING {
            continue;
        }
        if kind == SyntaxKind::COMMA {
            if !in_bracket {
                return true;
            }
            continue;
        }
        for b in token.text().bytes() {
            match b {
                b'[' => in_bracket = true,
                b']' => in_bracket = false,
                b',' if !in_bracket => return true,
                _ => {}
            }
        }
    }
    false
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
pub(super) fn unknown_section_flags(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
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
pub(super) fn assignment_as_file(
    covering: &mut Covering,
    written: &str,
    range: TextRange,
    ended: bool,
) -> Diagnostic {
    let op = assignment_operator(written).map_or("=", |at| &written[at]);
    let what = if multiple_input_sections(covering, range) {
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

/// Whether `range` covers more than one `INPUT_SECTION` node, inspecting only
/// the direct siblings overlapping `range` rather than all descendants of the
/// enclosing `SECTION_BODY`.
fn multiple_input_sections(covering: &mut Covering, range: TextRange) -> bool {
    if range.is_empty() {
        return false;
    }
    let Some(node) = covering.node(range) else {
        return false;
    };
    if node.kind() == SyntaxKind::INPUT_SECTION
        || node
            .ancestors()
            .any(|a| a.kind() == SyntaxKind::INPUT_SECTION)
    {
        return false;
    }
    let Some(token) = right_token_at(&node, range.start()) else {
        return false;
    };
    let mut cur: Option<SyntaxElement> = token
        .parent_ancestors()
        .find(|a| a.parent().as_ref() == Some(&node))
        .map(NodeOrToken::Node)
        .or_else(|| {
            if token.parent().as_ref() == Some(&node) {
                Some(NodeOrToken::Token(token))
            } else {
                None
            }
        });
    let mut count = 0usize;
    while let Some(elem) = cur {
        if elem.text_range().start() >= range.end() {
            break;
        }
        if let NodeOrToken::Node(child) = &elem {
            if child.kind() == SyntaxKind::INPUT_SECTION && range.contains_range(child.text_range())
            {
                count += 1;
                if count > 1 {
                    return true;
                }
            }
        }
        cur = elem.next_sibling_or_token();
    }
    false
}

/// The Warning for `node`, the pattern of the files of input sections,
/// if it is the keyword of a command, as in `ENTRY(.text)`: GNU ld (2.42)
/// takes no command in a section body but `ASSERT`, `INCLUDE` and the
/// `PROVIDE`s, so that it reads the keyword as the name of a file there,
/// and stops with "cannot find ENTRY" unless there is such a file.
pub(super) fn command_as_file(node: &SyntaxNode) -> Option<Diagnostic> {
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

/// Whether `target` is contained in any range of `ranges` (which must be
/// sorted and non-overlapping, as `Parse::assignments_read_as_files()` is).
pub(super) fn contained_in_any_range(ranges: &[TextRange], target: TextRange) -> bool {
    let idx = ranges.partition_point(|r| r.start() <= target.start());
    idx > 0 && ranges[idx - 1].contains_range(target)
}
