//! Builtin function call diagnostics: unknown functions, wrong argument
//! counts, `BIND(...)` placement, and unknown `CONSTANT(...)` names.

use syntax::ast::{AstNode, CallExpr, Expr};
use syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use crate::docs::{self, DocKind};

use super::sections::{is_phdr_qualifier, Evaluated};
use super::{CheckContext, Diagnostic, Severity};

/// A call, `node`, of a function that does not exist, or with a wrong
/// number of arguments. The count is not checked where the call has a
/// syntax error. `AT(...)` and `FLAGS(...)` qualifiers of a segment are no
/// function calls.
pub(super) fn call(node: &SyntaxNode, ctx: &mut CheckContext, out: &mut Vec<Diagnostic>) {
    if is_phdr_qualifier(node) {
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
    if ctx.has_error_in(range) {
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
            out.extend(unknown_constant(&call, ctx));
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

/// The diagnostic for `CONSTANT(name)`, `call`, where GNU ld knows no
/// constant `name`: it knows `MAXPAGESIZE` and `COMMONPAGESIZE`, and stops
/// with "unknown constant" where it evaluates any other. It evaluates it
/// wherever it is, which is an Error, but in a branch of `?:`, in a
/// `PROVIDE` or in an attribute of an output section that ld uses only for
/// some inputs, where it may not, which is a Warning (see
/// [`CheckContext::evaluated_by_ld`]; checked with GNU ld 2.42).
fn unknown_constant(call: &CallExpr, ctx: &mut CheckContext) -> Option<Diagnostic> {
    let Expr::NameRef(arg) = call.args().next()? else {
        return None;
    };
    let name = arg.text();
    if crate::completion::CONSTANT_NAMES.contains(&name.as_str()) {
        return None;
    }
    let known = "it knows `MAXPAGESIZE` and `COMMONPAGESIZE`";
    let (evaluated, when) = ctx.evaluated_by_ld(call.syntax());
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
