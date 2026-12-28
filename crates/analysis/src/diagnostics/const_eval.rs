//! Constant expression folding, parse-time and eval-time division-by-zero /
//! signed-overflow diagnostics, and numeric literal validation matching GNU
//! ld (2.42).

use syntax::ast::{AstNode, BinExpr, CallExpr, NameRef};
use syntax::{NodeOrToken, SyntaxKind, SyntaxNode, TextRange, WalkEvent};

use crate::tree::{is_expression, kind_of, node_covering};
use crate::{eval, parse_number};

use super::sections::{is_phdr_qualifier, Evaluated};
use super::{CheckContext, Diagnostic, Severity};

/// The most expression nodes times page sizes that
/// [`eval_time_divisions`] works out values for across a file.
pub(super) const EVAL_TIME_BUDGET: usize = 1 << 16;

/// Whether `kind` is that of an expression node that may hold a division.
pub(super) fn may_divide(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        PAREN_EXPR | PREFIX_EXPR | BIN_EXPR | TERNARY_EXPR | CALL_EXPR
    )
}

/// Whether `node`, an expression node, is a whole expression: no operand
/// of an operator or argument of a function.
pub(super) fn is_whole_expression(node: &SyntaxNode) -> bool {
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
pub(super) fn constant_divisions(
    expr: &SyntaxNode,
    ctx: &mut CheckContext,
    out: &mut Vec<Diagnostic>,
) {
    // Most expressions have no division at all; looking at the green tree
    // makes no node handles.
    let green = expr.green();
    if !green_division(&green) {
        return;
    }
    let mut parse_time = Vec::new();
    if green_division_info(&green).0 {
        fold(expr, &mut parse_time);
    }
    if green_unsure_divisor(&green) {
        eval_time_divisions(expr, &parse_time, ctx, out);
    }
    out.append(&mut parse_time);
}

/// Whether the green expression `node` has a `/` or `%` operator.
fn green_division(node: &rowan::GreenNodeData) -> bool {
    node.children().any(|child| match child {
        NodeOrToken::Token(t) => {
            matches!(kind_of(t.kind()), SyntaxKind::SLASH | SyntaxKind::PERCENT)
        }
        NodeOrToken::Node(n) => green_division(n),
    })
}

/// Whether the green expression `node` has a `/` or `%` whose divisor is
/// other than a safe literal (neither `0` nor `-1`/`u64::MAX`): only such a
/// divisor may divide by 0 or overflow `i64::MIN / -1` where GNU ld
/// evaluates it (see [`eval_time_divisions`]).
fn green_unsure_divisor(node: &rowan::GreenNodeData) -> bool {
    let mut division = false;
    for child in node.children() {
        match child {
            NodeOrToken::Token(t) => {
                let kind = kind_of(t.kind());
                if !kind.is_trivia() {
                    division = matches!(kind, SyntaxKind::SLASH | SyntaxKind::PERCENT);
                }
            }
            NodeOrToken::Node(n) => {
                if division && !green_safe_divisor(n) || green_unsure_divisor(n) {
                    return true;
                }
                division = false;
            }
        }
    }
    false
}

/// Whether the green node `node` is a numeric literal whose value is
/// neither `0` nor `u64::MAX` (`-1`, which can SIGFPE on `i64::MIN / -1`).
fn green_safe_divisor(node: &rowan::GreenNodeData) -> bool {
    if kind_of(node.kind()) != SyntaxKind::LITERAL {
        return false;
    }
    let mut tokens = node.children().filter_map(NodeOrToken::into_token);
    tokens.next().is_some_and(|t| {
        kind_of(t.kind()) == SyntaxKind::NUMBER
            && parse_number(t.text())
                .or_else(|| ld_number_value(t.text()))
                .is_some_and(|value| value != 0 && value != u64::MAX)
    })
}

/// Whether the green expression `node` names `constant` (unquoted or as a
/// quoted `STRING`) in a `CONSTANT(...)` or `DEFINED(...)`.
fn green_names_constant(node: &rowan::GreenNodeData, constant: &str) -> bool {
    node.children().any(|child| match child {
        NodeOrToken::Token(t) => match kind_of(t.kind()) {
            SyntaxKind::IDENT => t.text() == constant,
            SyntaxKind::STRING => t.text().trim_matches('"') == constant,
            _ => false,
        },
        NodeOrToken::Node(n) => green_names_constant(n, constant),
    })
}

/// How a `/` or `%` fails in GNU ld 2.42.
#[derive(Copy, Clone, PartialEq, Eq)]
enum DivisionFailure {
    Zero,
    /// `i64::MIN / -1` or `i64::MIN % -1` (SIGFPE).
    Overflow,
}

/// Whether `op` with `dividend` and `divisor` fails in GNU ld 2.42: either
/// a zero divisor (whatever the dividend) or `i64::MIN / -1` / `i64::MIN % -1`.
fn division_failure(
    op: SyntaxKind,
    dividend: Option<u64>,
    divisor: Option<u64>,
) -> Option<DivisionFailure> {
    if !matches!(op, SyntaxKind::SLASH | SyntaxKind::PERCENT) {
        return None;
    }
    let divisor = divisor?;
    if divisor == 0 {
        Some(DivisionFailure::Zero)
    } else if dividend == Some(1 << 63) && divisor == u64::MAX {
        Some(DivisionFailure::Overflow)
    } else {
        None
    }
}

/// The divisions of `expr`, a whole expression, beyond those that GNU ld
/// works out as it reads the script (`parse_time`, reported there), whose
/// divisor is 0 (or whose quotient is `i64::MIN / -1`) whatever the input
/// files and the command line, where ld evaluates them: it stops there with
/// "/ by zero" or crashes with SIGFPE (checked with GNU ld 2.42). Such a
/// divisor is made of numbers, `ABSOLUTE(...)` of them and
/// `CONSTANT(MAXPAGESIZE)` and `CONSTANT(COMMONPAGESIZE)`, which fail for
/// every page size (a power of two, which `-z max-page-size` and `-z
/// common-page-size` may set); what a zero divisor divides may be anything,
/// as in `y / 0`. In a `PROVIDE`, a branch of `?:` that ld may not take, or
/// an attribute of an output section that ld uses only for some inputs (see
/// [`CheckContext::evaluated_by_ld`]), that is a Warning. ld works out the
/// `AT(...)` and `FLAGS(...)` of a segment without stopping at a division.
///
/// A `DEFINED(y)` is 0 where ld evaluates it unless something defines `y`
/// before: an input file or a `--defsym` given before the script, or the
/// script. So a division that fails where every `DEFINED(...)` is 0 is a
/// Warning too, where the script assigns none of their names (and has no
/// unseen included file, which may).
fn eval_time_divisions(
    expr: &SyntaxNode,
    parse_time: &[Diagnostic],
    ctx: &mut CheckContext,
    out: &mut Vec<Diagnostic>,
) {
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
    let cost = nodes.saturating_mul(max.len() * common.len());
    if cost > ctx.eval_time_budget {
        return;
    }
    ctx.eval_time_budget -= cost;
    // The failing divisions for every page size, where `DEFINED(...)` is
    // `defined`, ignoring divisions inside untaken ternary branches.
    let failures_for = |defined: Option<u64>| {
        let mut failing: Option<Vec<(TextRange, SyntaxKind, DivisionFailure)>> = None;
        for &max in &max {
            for &common in &common {
                let found = eval_time_fold(expr, (max, common, defined));
                failing = Some(match failing {
                    None => found,
                    Some(before) => before.into_iter().filter(|d| found.contains(d)).collect(),
                });
                if failing.as_ref().is_some_and(Vec::is_empty) {
                    return Vec::new();
                }
            }
        }
        failing.unwrap_or_default()
    };
    let whatever = failures_for(None);
    let defined = green_names_constant(&green, "DEFINED")
        .then(|| defined_names(expr))
        .filter(|names| !names.is_empty() && !ctx.script_may_define(names));
    if let Some(names) = &defined {
        if cost <= ctx.eval_time_budget {
            ctx.eval_time_budget -= cost;
            let mut unless_defined = failures_for(Some(0));
            unless_defined.retain(|d| !whatever.contains(d));
            let names = names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(" or ");
            for (range, op, failure) in unless_defined {
                let Some(division) = node_covering(expr, range) else {
                    continue;
                };
                if in_segment_attribute(&division) {
                    continue;
                }
                let op = if op == SyntaxKind::PERCENT { "%" } else { "/" };
                let when = match ctx.evaluated_by_ld(&division) {
                    (Evaluated::Never, _) => continue,
                    (Evaluated::Maybe, "") => " if it evaluates this".to_string(),
                    (_, when) => format!(" where it evaluates this{when}"),
                };
                let message = match failure {
                    DivisionFailure::Zero => format!(
                        "the divisor is 0 unless {names} is defined before this, by an input \
                         file or a `--defsym` given before the script: GNU ld stops with \
                         \"{op} by zero\"{when}"
                    ),
                    DivisionFailure::Overflow => format!(
                        "the quotient of -0x8000000000000000 by -1 does not fit in 64 bits \
                         unless {names} is defined before this, by an input file or a \
                         `--defsym` given before the script: GNU ld crashes{when}"
                    ),
                };
                out.push(Diagnostic {
                    range,
                    severity: Severity::Warning,
                    code: "constant-division",
                    message,
                });
            }
        }
    }
    for (range, op, failure) in whatever {
        if parse_time.iter().any(|d| d.range.start() == range.start()) {
            continue;
        }
        let Some(division) = node_covering(expr, range) else {
            continue;
        };
        if in_segment_attribute(&division) {
            continue;
        }
        let op = if op == SyntaxKind::PERCENT { "%" } else { "/" };
        let (evaluated, when) = ctx.evaluated_by_ld(&division);
        let (severity, message) = match (evaluated, failure) {
            (Evaluated::Never, _) => continue,
            (Evaluated::Maybe, DivisionFailure::Zero) => (
                Severity::Warning,
                format!(
                    "the divisor is 0 whatever the input files: GNU ld stops with \"{op} by \
                     zero\" if it evaluates this{when}"
                ),
            ),
            (Evaluated::Surely, DivisionFailure::Zero) => (
                Severity::Error,
                format!(
                    "the divisor is 0 whatever the input files: GNU ld stops with \"{op} by \
                     zero\" where it evaluates this"
                ),
            ),
            (Evaluated::Maybe, DivisionFailure::Overflow) => (
                Severity::Warning,
                format!(
                    "the quotient of -0x8000000000000000 by -1 does not fit in 64 bits: \
                     GNU ld crashes if it evaluates this{when}"
                ),
            ),
            (Evaluated::Surely, DivisionFailure::Overflow) => (
                Severity::Error,
                "the quotient of -0x8000000000000000 by -1 does not fit in 64 bits: \
                 GNU ld crashes where it evaluates this"
                    .to_string(),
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

/// Evaluates `expr` bottom-up under `env = (max_page, common_page, defined)`,
/// collecting failing divisions while dropping any inside untaken branches of
/// `?:` whose condition evaluates to a known value under `env`.
fn eval_time_fold(
    expr: &SyntaxNode,
    env: (u64, u64, Option<u64>),
) -> Vec<(TextRange, SyntaxKind, DivisionFailure)> {
    let mut values: Vec<(Option<u64>, usize)> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    let mut divs: Vec<(TextRange, SyntaxKind, DivisionFailure)> = Vec::new();
    let mut operands_buf: Vec<Option<u64>> = Vec::new();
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
                let slice = &values[start..];
                let node_div_start = slice.first().map_or(divs.len(), |&(_, d)| d);
                let value = if node.kind() == SyntaxKind::TERNARY_EXPR && slice.len() == 3 {
                    let (cond_val, _) = slice[0];
                    let (then_val, then_start) = slice[1];
                    let (else_val, else_start) = slice[2];
                    let else_end = divs.len();
                    match cond_val {
                        Some(c) if c != 0 => {
                            divs.truncate(else_start);
                            then_val
                        }
                        Some(0) => {
                            let else_len = else_end - else_start;
                            divs.copy_within(else_start..else_end, then_start);
                            divs.truncate(then_start + else_len);
                            else_val
                        }
                        _ => None,
                    }
                } else {
                    operands_buf.clear();
                    operands_buf.extend(slice.iter().map(|&(v, _)| v));
                    eval_time_value(&node, &operands_buf, env, &mut divs)
                };
                values.truncate(start);
                values.push((value, node_div_start));
            }
        }
    }
    divs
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

/// Whether `node` is in the `AT(...)` or `FLAGS(...)` qualifier of a segment
/// of `PHDRS`, which GNU ld works out without stopping at a division by zero
/// or an `ASSERT` that fails (checked with GNU ld 2.42).
fn in_segment_attribute(node: &SyntaxNode) -> bool {
    node.ancestors().any(|n| is_phdr_qualifier(&n))
}

/// The value of `node`, an expression node whose operands, in order, have
/// the values `operands`, where GNU ld evaluates it, if that is the same
/// whatever the input files, with `pages` the values of
/// `CONSTANT(MAXPAGESIZE)` and `CONSTANT(COMMONPAGESIZE)`: as
/// [`parse_time_value`] has it, and `ABSOLUTE(...)` of such a value,
/// those constants, and the branch of `?:` that a known condition takes.
/// Failing divisions (by 0 or `i64::MIN / -1`) are pushed to `failing`.
fn eval_time_value(
    node: &SyntaxNode,
    operands: &[Option<u64>],
    (max_page, common_page, defined): (u64, u64, Option<u64>),
    failing: &mut Vec<(TextRange, SyntaxKind, DivisionFailure)>,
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
                if let Some(failure) = division_failure(op.kind(), value, divisor) {
                    if let Some(rhs) = rhs_node {
                        let end = rhs.syntax().text_range().end();
                        failing.push((
                            TextRange::new(op.text_range().start(), end),
                            op.kind(),
                            failure,
                        ));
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
                        .find_map(NameRef::cast)?;
                    match arg.text().as_str() {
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

/// Returns `(has_constant_division, unknown)` for the green expression `node`
/// in a single bottom-up pass (eliminating quadratic re-walks):
/// - `has_constant_division`: whether `node` has a `/` or `%` whose operands
///   up to its divisor are all parse-time constants.
/// - `unknown`: whether `node` holds a name, `.` or a call other than `MIN`,
///   `MAX` and `LOG2CEIL`, which GNU ld does not fold as it parses.
fn green_division_info(node: &rowan::GreenNodeData) -> (bool, bool) {
    match kind_of(node.kind()) {
        SyntaxKind::NAME_REF | SyntaxKind::DOT_EXPR => (false, true),
        SyntaxKind::CALL_EXPR => {
            let mut folded = false;
            let mut has_div = false;
            let mut unknown = false;
            for child in node.children() {
                match child {
                    NodeOrToken::Token(t) if kind_of(t.kind()) == SyntaxKind::IDENT => {
                        folded = matches!(t.text(), "MIN" | "MAX" | "LOG2CEIL");
                    }
                    NodeOrToken::Node(n) => {
                        let (d, u) = green_division_info(n);
                        has_div |= d;
                        unknown |= u;
                    }
                    _ => {}
                }
            }
            (has_div, !folded || unknown)
        }
        SyntaxKind::BIN_EXPR => {
            let mut has_div = false;
            let mut unknown = false;
            let mut prefix_known = true;
            let mut division = false;
            for child in node.children() {
                match child {
                    NodeOrToken::Token(t) => {
                        let k = kind_of(t.kind());
                        if !k.is_trivia() {
                            division = matches!(k, SyntaxKind::SLASH | SyntaxKind::PERCENT);
                        }
                    }
                    NodeOrToken::Node(n) => {
                        let (d, u) = green_division_info(n);
                        has_div |= d;
                        unknown |= u;
                        prefix_known &= !u;
                        if division && prefix_known {
                            has_div = true;
                        }
                    }
                }
            }
            (has_div, unknown)
        }
        _ => {
            let mut has_div = false;
            let mut unknown = false;
            for child in node.children() {
                if let NodeOrToken::Node(n) = child {
                    let (d, u) = green_division_info(n);
                    has_div |= d;
                    unknown |= u;
                }
            }
            (has_div, unknown)
        }
    }
}

/// The value of `expr`, an expression node, if GNU ld works it out as it
/// parses it (see [`parse_time_value`]). A symbol, `.` or a call other
/// than `MIN`, `MAX` and `LOG2CEIL` anywhere in it leaves it unknown, as
/// [`fold`] has it; that is looked for in the green tree first, which
/// makes no node handles.
pub(super) fn constant_value(expr: &SyntaxNode) -> Option<u64> {
    if green_division_info(&expr.green()).1 {
        return None;
    }
    fold(expr, &mut Vec::new())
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
pub(super) fn fold_by(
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
pub(super) fn parse_time_value(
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
                let message = match division_failure(op.kind(), Some(dividend), Some(divisor)) {
                    Some(DivisionFailure::Zero) => format!(
                        "GNU ld works out this constant division as it reads the script, \
                         wherever it is, and stops with \"{} by zero\"",
                        op.text()
                    ),
                    Some(DivisionFailure::Overflow) => {
                        "GNU ld works out this constant division as it reads the script, \
                         wherever it is, and crashes: the quotient of -0x8000000000000000 by -1 \
                         does not fit in 64 bits"
                            .to_string()
                    }
                    None => {
                        value = eval::binary(op.kind(), dividend, divisor);
                        continue;
                    }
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
pub(super) fn number(node: &SyntaxNode, out: &mut Vec<Diagnostic>) {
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
