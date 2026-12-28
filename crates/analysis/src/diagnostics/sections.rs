//! Output section, segment (`PHDR`), and statement diagnostics: expression
//! evaluation reachability (`Evaluated`), section constraints and lifecycle
//! (`kept`, `made`, `subaligned`), nonconstant segment types / fills /
//! alignments, `/DISCARD/` statements, `.` in dropped sections, `PROVIDE`
//! of `.`, and unconditionally failing `ASSERT`s.

use syntax::ast::{Assignment, AstNode, CallExpr, TernaryExpr};
use syntax::{NodeOrToken, SyntaxKind, SyntaxNode, TextRange};

use crate::tree::{is_expression, kind_of};

use super::const_eval::{constant_value, fold_by, is_whole_expression, parse_time_value};
use super::script_order::self_region_alias;
use super::{CheckContext, Diagnostic, Severity};

/// Whether GNU ld evaluates an expression node.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Evaluated {
    Surely,
    /// It is in a branch of `?:` whose condition ld works out only as it
    /// evaluates it, or in a `PROVIDE` or `PROVIDE_HIDDEN`, which ld
    /// evaluates only if the symbol is used.
    Maybe,
    /// It is in a branch of `?:` that a constant condition never takes.
    Never,
}

impl CheckContext {
    /// Whether GNU ld evaluates the expression node `node`: wherever it is,
    /// but in a branch of `?:` or a `PROVIDE` (checked with GNU ld 2.42).
    /// Memoizes ancestor results so repeated queries in deep ternary chains
    /// walk each edge at most once.
    pub(super) fn evaluated(&mut self, node: &SyntaxNode) -> Evaluated {
        let key = |n: &SyntaxNode| (n.kind(), n.text_range());
        if let Some(&cached) = self.evaluated_cache.get(&key(node)) {
            return cached;
        }
        let mut chain = vec![node.clone()];
        let mut base = Evaluated::Surely;
        for parent in node.ancestors().skip(1) {
            if let Some(&cached) = self.evaluated_cache.get(&key(&parent)) {
                base = cached;
                break;
            }
            chain.push(parent);
        }
        let mut cur = base;
        if let Some(top) = chain.last() {
            if let Some(parent) = top.parent() {
                cur = self.step_evaluated(cur, &parent, top);
            }
            self.evaluated_cache.insert(key(top), cur);
        }
        for pair in chain.windows(2).rev() {
            let (child, parent) = (&pair[0], &pair[1]);
            cur = self.step_evaluated(cur, parent, child);
            self.evaluated_cache.insert(key(child), cur);
        }
        cur
    }

    fn step_evaluated(
        &mut self,
        parent_eval: Evaluated,
        parent: &SyntaxNode,
        child: &SyntaxNode,
    ) -> Evaluated {
        if parent_eval == Evaluated::Never {
            return Evaluated::Never;
        }
        match parent.kind() {
            SyntaxKind::TERNARY_EXPR => {
                let ternary = TernaryExpr::cast(parent.clone());
                let condition = ternary.as_ref().and_then(TernaryExpr::condition);
                if condition.as_ref().is_some_and(|c| c.syntax() == child) {
                    return parent_eval;
                }
                let then = ternary.as_ref().and_then(TernaryExpr::then_branch);
                let in_then = then.is_some_and(|t| t.syntax() == child);
                match condition.and_then(|c| self.ternary_cond(c.syntax())) {
                    Some(value) if (value != 0) != in_then => Evaluated::Never,
                    Some(_) => parent_eval,
                    None => Evaluated::Maybe,
                }
            }
            SyntaxKind::PROVIDE => {
                let keyword = parent
                    .children_with_tokens()
                    .filter_map(NodeOrToken::into_token)
                    .find(|t| !t.kind().is_trivia());
                if keyword.is_none_or(|k| k.text() != "HIDDEN") {
                    Evaluated::Maybe
                } else {
                    parent_eval
                }
            }
            _ => parent_eval,
        }
    }

    /// The parse-time constant value of a `TERNARY_EXPR` condition, folding
    /// the enclosing whole expression once to populate all ternary conditions
    /// inside it in O(N) total time.
    fn ternary_cond(&mut self, cond: &SyntaxNode) -> Option<u64> {
        let range = cond.text_range();
        if let Some(&cached) = self.ternary_conds.get(&range) {
            return cached;
        }
        let mut whole = cond.clone();
        while !is_whole_expression(&whole) {
            let Some(parent) = whole.parent() else {
                break;
            };
            whole = parent;
        }
        let mut scratch = Vec::new();
        fold_by(&whole, |n, operands| {
            let value = parse_time_value(n, operands, &mut scratch);
            scratch.clear();
            if n.kind() == SyntaxKind::TERNARY_EXPR {
                if let Some(c) = TernaryExpr::cast(n.clone()).and_then(|t| t.condition()) {
                    self.ternary_conds
                        .insert(c.syntax().text_range(), operands.first().copied().flatten());
                }
            }
            value
        });
        self.ternary_conds.get(&range).copied().flatten()
    }

    /// Whether GNU ld evaluates the expression node `node` where it is, with
    /// what decides it where ld may not: as [`CheckContext::evaluated`] has
    /// it, and in the attributes of an output section or overlay only where
    /// ld uses them (see [`attribute_evaluated`]).
    pub(super) fn evaluated_by_ld(&mut self, node: &SyntaxNode) -> (Evaluated, &'static str) {
        let (section, when) = attribute_evaluated(node).unwrap_or((Evaluated::Surely, ""));
        match (self.evaluated(node), section) {
            (Evaluated::Never, _) | (_, Evaluated::Never) => (Evaluated::Never, ""),
            (Evaluated::Maybe, _) => (Evaluated::Maybe, ""),
            (Evaluated::Surely, section) => (section, when),
        }
    }
}

/// Whether `node`, a `CALL_EXPR`, is an `AT(...)` or `FLAGS(...)` qualifier
/// of a `PHDR`, as opposed to the segment-type expression (the first
/// non-trivia element after `NAME`).
pub(super) fn is_phdr_qualifier(node: &SyntaxNode) -> bool {
    if node.kind() != SyntaxKind::CALL_EXPR {
        return false;
    }
    let Some(phdr) = node.parent().filter(|p| p.kind() == SyntaxKind::PHDR) else {
        return false;
    };
    let segment_type = phdr
        .children_with_tokens()
        .skip_while(|e| e.kind() != SyntaxKind::NAME)
        .skip(1)
        .find(|e| !e.kind().is_trivia());
    segment_type.as_ref().and_then(NodeOrToken::as_node) != Some(node)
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
pub(super) fn segment_type(phdr: &SyntaxNode, ctx: &mut CheckContext) -> Option<Diagnostic> {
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
    let nonconstant = nonconstant_part(&expr, ctx)?;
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
fn nonconstant_part(expr: &SyntaxNode, ctx: &mut CheckContext) -> Option<SyntaxNode> {
    nonconstant_in(expr, true, ctx)
}

/// The first part of `expr` that [`nonconstant_part`] finds, symbols
/// counted only if `symbols`, `SIZEOF_HEADERS` always: where GNU ld works
/// out the alignment of an output section, it knows the symbols that the
/// script defines, before or after it.
fn nonconstant_in(expr: &SyntaxNode, symbols: bool, ctx: &mut CheckContext) -> Option<SyntaxNode> {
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
        nonconstant && matches!(ctx.evaluated(n), Evaluated::Surely)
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
fn nonconstant_fill(node: &SyntaxNode, ctx: &mut CheckContext) -> Option<Diagnostic> {
    let expr = node.children().find(|c| is_expression(c.kind()))?;
    let nonconstant = nonconstant_part(&expr, ctx)?;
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
fn nonconstant_alignment(node: &SyntaxNode, ctx: &mut CheckContext) -> Option<Diagnostic> {
    let section = node
        .parent()
        .filter(|p| p.kind() == SyntaxKind::OUTPUT_SECTION)?;
    let expr = node.children().find(|c| is_expression(c.kind()))?;
    let nonconstant = nonconstant_in(&expr, false, ctx)?;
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
            .filter(|n| kind_of(n.kind()) == SyntaxKind::SECTION_CONSTRAINT)
    }) else {
        return Constraint::None;
    };
    let word = node
        .children()
        .find_map(|c| c.into_token().filter(|t| !kind_of(t.kind()).is_trivia()));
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
        NodeOrToken::Node(n) if kind_of(n.kind()) == SyntaxKind::NAME => Some(n),
        _ => None,
    });
    name.is_some_and(|name| match u32::from(name.text_len()) {
        9 => name.to_string() == "/DISCARD/",
        11 => name.to_string() == "\"/DISCARD/\"",
        _ => false,
    })
}

/// Whether GNU ld 2.42 evaluates the `TYPE = expr` of the output section
/// `section`: never for `/DISCARD/` or where its constraint drops it;
/// otherwise where the body emits explicit data (`BYTE`/`SHORT`/`LONG`/
/// `QUAD`/`SQUAD`/`ASCIZ`) — `Surely` if kept, `Maybe` if its constraint
/// may drop it — or `Maybe` if the body has an `INCLUDE` that may emit
/// data; `Never` otherwise (even when input sections are placed in it).
fn section_type_evaluated(section: &SyntaxNode) -> Evaluated {
    use SyntaxKind::*;
    if names_discard(section) {
        return Evaluated::Never;
    }
    let kept = kept(section);
    if matches!(kept, Evaluated::Never) {
        return Evaluated::Never;
    }
    let Some(body) = body_of(section) else {
        return Evaluated::Never;
    };
    let mut has_include = false;
    for child in body.children() {
        match child.kind() {
            DATA_CMD | ASCIZ_CMD => return kept,
            INCLUDE_CMD => has_include = true,
            _ => {}
        }
    }
    if has_include {
        Evaluated::Maybe
    } else {
        Evaluated::Never
    }
}

/// Where GNU ld evaluates `node`, an expression node, if it is in the
/// address, `TYPE = expr`, `AT(...)`, `ALIGN(...)` or `SUBALIGN(...)` of an
/// output section or in the address, `AT(...)` or `SUBALIGN(...)` of an
/// overlay: the address where the constraint of the section keeps it
/// ([`kept`]), `TYPE = expr` where the body emits explicit data
/// ([`section_type_evaluated`]), `AT(...)` and `ALIGN(...)` where ld makes
/// the section ([`made`]), `SUBALIGN(...)` where it places an input section
/// in it ([`subaligned`]), and an overlay's address or `AT(...)` only when
/// the overlay has at least one `OVERLAY_SECTION`. With what decides it, to
/// tell where ld may not.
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
        (SECTION_TYPE, OUTPUT_SECTION) => Some((
            section_type_evaluated(&statement),
            ", which it does where it emits data in the output section",
        )),
        (AT_LMA | ALIGN_SPEC, OUTPUT_SECTION) => Some((
            made(&statement),
            ", which it does where it makes the output section",
        )),
        (SECTION_ADDR | AT_LMA, OVERLAY_CMD) => {
            let has_section = statement.children().any(|c| c.kind() == OVERLAY_SECTION);
            Some((
                if has_section {
                    Evaluated::Surely
                } else {
                    Evaluated::Never
                },
                "",
            ))
        }
        (SUBALIGN_SPEC, OUTPUT_SECTION | OVERLAY_CMD) => Some((
            subaligned(&statement),
            ", which it does where it places an input section in the output section",
        )),
        _ => None,
    }
}

/// The Error for `node`, an `ASSERT` statement or call, if its condition
/// is 0 whatever the input files, where GNU ld surely checks it: ld stops
/// there with its message (checked with GNU ld 2.42). It checks it only
/// in its last pass over the script (see [`checked_in_last_pass`]).
fn failing_assert(node: &SyntaxNode, ctx: &mut CheckContext) -> Option<Diagnostic> {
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
        || !matches!(ctx.evaluated(node), Evaluated::Surely)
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
    let assignment = node.children().find_map(Assignment::cast)?;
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
        node.children().find_map(Assignment::cast)
    } else {
        Assignment::cast(node.clone())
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
        || !Assignment::cast(node.clone())?.target_is_dot()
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

/// The Errors that `node` alone makes, a statement, an attribute of an
/// output section or an `ASSERT` call, which GNU ld stops at whatever the
/// rest of the script: a fill or an alignment that ld cannot work out, a
/// statement in `/DISCARD/`, a `PROVIDE` of `.`, a self-referencing
/// `REGION_ALIAS`, or an `ASSERT` whose condition is 0.
pub(super) fn statement_errors(
    node: &SyntaxNode,
    ctx: &mut CheckContext,
    out: &mut Vec<Diagnostic>,
) {
    match node.kind() {
        SyntaxKind::CALL_EXPR => out.extend(failing_assert(node, ctx)),
        SyntaxKind::ASSERT_CMD => {
            out.extend(failing_assert(node, ctx));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::PROVIDE => {
            out.extend(provided_dot(node));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::REGION_ALIAS_CMD => out.extend(self_region_alias(node)),
        SyntaxKind::FILL_CMD | SyntaxKind::FILL_EXPR => {
            out.extend(nonconstant_fill(node, ctx));
            out.extend(discarded_statement(node));
        }
        SyntaxKind::ALIGN_SPEC => out.extend(nonconstant_alignment(node, ctx)),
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
