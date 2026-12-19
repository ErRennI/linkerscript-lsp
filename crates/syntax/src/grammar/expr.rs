//! Expressions.

use crate::parser::Parser;
use crate::SyntaxKind::*;

/// Placeholder until the expression grammar lands: a single name or number.
pub(crate) fn expr(p: &mut Parser) {
    if !p.eat(IDENT) && !p.eat(NUMBER) {
        p.err_recover("expected an expression", &[COMMA, R_PAREN]);
    }
}
