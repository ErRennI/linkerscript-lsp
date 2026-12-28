//! Undefined name diagnostics: symbols, memory regions, segments (`PHDRS`),
//! output sections, glued operators in names, `DEFINED(...)` guards, and
//! unseen-definition notes for incomplete include closures.

use std::cell::OnceCell;
use std::collections::HashSet;

use syntax::ast::{Assignment, AstNode, CallExpr, Expr, Name, NameRef, TernaryExpr};
use syntax::{SyntaxKind, SyntaxNode};

use crate::known_symbols::lookup_known;
use crate::{Analysis, DefKind, FileId, FragmentKind, Model, Ref};

use super::{file_name, Covering, Diagnostic, Severity};

/// Uses in `file` of regions, segments, sections and symbols that the include
/// closure of `file` does not define. `exempting` holds the nodes of the
/// file whose names need no definition.
pub(super) fn undefined_names(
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
    for def in model
        .defs()
        .iter()
        .filter(|d| d.file == file && d.kind == DefKind::Symbol && d.compound)
    {
        if defined(DefKind::Symbol, &def.name) || lookup_known(&def.name).is_some() {
            continue;
        }
        let op = covering
            .node(def.full_range)
            .and_then(|node| {
                if node.kind() == SyntaxKind::PROVIDE {
                    node.children().find_map(Assignment::cast)
                } else {
                    Assignment::cast(node)
                }
            })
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
                        .find_map(NameRef::cast)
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
    let closes_comment = star_after
        && match (after[1..].find("*/"), after[1..].find("/*")) {
            (Some(close), Some(open)) => close < open,
            (Some(_), None) => true,
            (None, _) => false,
        };
    match glued {
        Some('/') if closes_comment => (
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
pub(super) enum RegionUse {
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
pub(super) fn region_use(covering: &mut Covering, r: &Ref) -> RegionUse {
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
pub(super) fn is_exempting(node: &SyntaxNode) -> bool {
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
pub(super) struct Exempting {
    nodes: Vec<SyntaxNode>,
    /// The names written in `nodes`, once asked for.
    names: OnceCell<HashSet<String>>,
}

impl Exempting {
    /// Adds `node` if it is [`is_exempting`].
    pub(super) fn add(&mut self, node: SyntaxNode) {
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

/// The names that `parent` guards in its child `child`: if it is a `?:`,
/// those that [`is_guarded_by_defined`] in `child` as a branch of it. They
/// are among the names given to `DEFINED` in its condition.
pub(super) fn guarded_in(parent: &SyntaxNode, child: &SyntaxNode) -> Vec<String> {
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
