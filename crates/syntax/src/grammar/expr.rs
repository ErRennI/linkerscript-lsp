//! Expressions, parsed with a Pratt parser. Precedence follows C, as in GNU ld.

use crate::lexer::LexMode;
use crate::parser::{CompletedMarker, Parser, MAX_DEPTH};
use crate::SyntaxKind::{self, *};

/// Parses an expression, reporting "expected an expression" if none starts
/// here. Where commands are lexed, the expression is lexed as GNU ld lexes
/// expressions (in [`LexMode::Expression`]), and what follows it as before;
/// an expression in another one is lexed with it. (Lists lexed in a mode of
/// their own hold no expressions.)
pub(crate) fn expr(p: &mut Parser) {
    p.expression(|p| {
        if p.lex_mode() != LexMode::Script {
            expr_bp(p, 0);
            return;
        }
        // A name that ld reads in its SCRIPT state, as the first word of an
        // address, stays lexed as there, where `[` and `]` go on with it;
        // what follows it is lexed as an expression (see `operand`).
        if !p.at_script_name() {
            p.relex(LexMode::Expression);
        }
        expr_bp(p, 0);
        // ld reads the token after the expression in its EXPRESSION state
        // too, which skips `[` and `]` before it, as in `.t ALIGN(4) [ :`:
        // they stay skipped.
        p.relex_after_trivia(LexMode::Script);
    });
}

/// The type of a segment in `PHDRS`, an expression of GNU ld's EXPRESSION
/// state, as [`expr`] parses it, except that a name alone there, also
/// quoted or in parentheses, as `"PT_LOAD"` or `(PT_LOAD)`, names a type
/// and no symbol: it is a `LITERAL`, in a `PAREN_EXPR` for each pair of
/// parentheses.
pub(crate) fn segment_type(p: &mut Parser) {
    p.expression(|p| {
        p.relex(LexMode::Expression);
        match parens_around_a_name(p) {
            Some(parens) => name_in_parens(p, parens),
            None => {
                expr_bp(p, 0);
            }
        }
        p.relex_after_trivia(LexMode::Script);
    });
}

/// How many pairs of parentheses are around the name here, if the
/// expression here is a name alone: one that no operator follows. Capped at
/// [`MAX_DEPTH`] so deeply nested input falls through to [`expr_bp`] without
/// tripping `STEP_LIMIT` or forcing unbounded lookahead.
fn parens_around_a_name(p: &Parser) -> Option<usize> {
    let limit = MAX_DEPTH as usize;
    let parens = p.kind_run(0, L_PAREN, limit + 1);
    if parens > limit {
        return None;
    }
    let mut n = parens;
    match p.nth(n) {
        STRING => n += 1,
        IDENT if p.nth(n + 1) != L_PAREN && p.nth_text(n) != "." => {
            n += 1;
            n += p.joined_run(n, EXPRESSION_NAME_TOKENS);
        }
        _ => return None,
    }
    if parens > 0 && p.kind_run(n, R_PAREN, parens) < parens {
        return None;
    }
    n += parens;
    (!infix_at(p, n) && p.nth(n) != QUESTION).then_some(parens)
}

/// A name in `parens` pairs of parentheses, which [`parens_around_a_name`]
/// found, as a `LITERAL` in `PAREN_EXPR`s. Each pair is a level of nesting,
/// as in [`expr`]; past the deepest, the rest is skipped.
fn name_in_parens(p: &mut Parser, parens: usize) {
    if !p.enter() {
        skip_too_deep(p);
        return;
    }
    let mut open = Vec::new();
    let mut too_deep = false;
    while open.len() < parens {
        if !p.enter() {
            too_deep = true;
            break;
        }
        open.push(p.start());
        p.bump(L_PAREN);
    }
    if too_deep {
        skip_too_deep(p);
    } else {
        let m = p.start();
        p.bump_any();
        while p.at_any(EXPRESSION_NAME_TOKENS) && p.at_joined() {
            p.bump_any();
        }
        m.complete(p, LITERAL);
    }
    while let Some(m) = open.pop() {
        p.expect(R_PAREN);
        m.complete(p, PAREN_EXPR);
        p.leave();
    }
    p.leave();
}

/// Tokens that go on with a name in an expression when written right after
/// it, as [`LexMode::Expression`] lexes it: `y/2`, `a~b` and `./2` are
/// symbols for GNU ld, and `y/` is the symbol of `y/*2`.
const EXPRESSION_NAME_TOKENS: &[SyntaxKind] = &[IDENT, NUMBER, SLASH, TILDE];

/// The target of an assignment, the next `len` tokens (a quoted name, or
/// a name written without spaces), as a `NAME_REF`, or `.` alone as a
/// `DOT_EXPR`. GNU ld reads it with the characters of file names, so `a-b`
/// and `y/2` are targets, and in section bodies with those of patterns.
pub(crate) fn target(p: &mut Parser, len: usize) {
    let keywords = if p.in_section_body() {
        super::WILD_KEYWORDS
    } else {
        super::SCRIPT_KEYWORDS
    };
    super::keyword_as_name(p, |_| len, keywords);
    let m = p.start();
    let dot = len <= 1 && p.at(IDENT) && p.current_text() == ".";
    for _ in 0..len.max(1) {
        p.bump_any();
    }
    m.complete(p, if dot { DOT_EXPR } else { NAME_REF });
}

/// A quoted name, `.` alone as a `DOT_EXPR`, or a name read on through the
/// tokens of [`super::SCRIPT_NAME_TOKENS`], as a `NAME_REF`.
fn script_name_ref(p: &mut Parser) -> CompletedMarker {
    if p.at(STRING) || super::script_name_len(p, 0) == 1 {
        return name_ref(p);
    }
    let m = p.start();
    super::script_name(p);
    m.complete(p, NAME_REF)
}

/// The first argument of a function of [`SCRIPT_NAME_FUNCTIONS`]: a name,
/// which GNU ld reads in its SCRIPT state, where `[` starts none and is
/// skipped before it, and `[` and `]` go on with it (`SIZEOF(.t[1])`).
/// Anything else is an error, and is read as an expression. What follows
/// is lexed as expressions are.
///
/// The name of `SEGMENT_START` goes on through `:`, `=` and `,` for ld,
/// which then wants a `,`: `a,` is the name in `SEGMENT_START(a, 0)`.
fn script_name_arg_ref(p: &mut Parser, segment: bool) {
    p.relex(LexMode::Script);
    super::skip_what_script_skips(p);
    if p.at(STRING) {
        name_ref(p);
    } else if super::at_state_name_start(p, LexMode::Script)
        || (p.at(IDENT) && super::at_command_start(p))
    {
        let short = super::script_name_len(p, 0);
        let ld = if segment {
            super::ld_script_name_len(p, 0)
        } else {
            short
        };
        super::keyword_as_name(p, |_| short, super::SCRIPT_KEYWORDS);
        if let Some(comma) = (short..ld).find(|&n| p.nth(n) == COMMA) {
            super::glued_name_error(p, ld, comma, "a segment");
            script_name_ref(p);
        } else if ld > short {
            let m = p.start();
            for _ in 0..ld {
                p.bump_any();
            }
            m.complete(p, NAME_REF);
        } else {
            script_name_ref(p);
        }
    } else {
        p.error("expected a name");
        expr(p);
    }
    p.relex(LexMode::Expression);
}

/// Functions whose first argument GNU ld reads as a name with the
/// characters of file names, so that `ORIGIN(RAM-2)` names the region
/// `RAM-2`.
const SCRIPT_NAME_FUNCTIONS: &[&str] = &[
    "ORIGIN",
    "LENGTH",
    "ADDR",
    "SIZEOF",
    "LOADADDR",
    "ALIGNOF",
    "SEGMENT_START",
];

/// The argument of `DEFINED` or `CONSTANT`: a name, which GNU ld reads in
/// its EXPRESSION state (see [`EXPRESSION_NAME_TOKENS`]). Anything else is
/// an error, and is read as an expression.
fn expression_name_arg_ref(p: &mut Parser) {
    if p.at(STRING) {
        name_ref(p);
    } else if p.at(IDENT)
        && (super::at_state_name_start(p, LexMode::Expression) || super::at_command_start(p))
    {
        expression_keyword_as_name(p);
        name_ref(p);
    } else {
        p.error("expected a name");
        expr(p);
    }
}

/// Whether a binary operator is the `n`-th token ahead.
pub(crate) fn infix_at(p: &Parser, n: usize) -> bool {
    infix_bp(p.nth(n)).is_some()
}

/// The message of `ASSERT(exp, message)`, as a `LITERAL`: it names no
/// symbol. GNU ld reads it as one name of its EXPRESSION state (its grammar
/// is `ASSERT '(' exp ',' NAME ')'`): a quoted string, `/DISCARD/`, or a
/// name such as `stack_overflow` or `a/2` (see [`EXPRESSION_NAME_TOKENS`]).
/// It stops with a syntax error at anything else, as at the `-` of `a-b`,
/// which the parser reports where the `)` is expected.
pub(crate) fn assert_message(p: &mut Parser) {
    let commands = p.lex_mode() == LexMode::Script;
    if commands {
        p.relex(LexMode::Expression);
    }
    let m = p.start();
    if at_discard_name(p) {
        for _ in 0..3 {
            p.bump_any();
        }
    } else if p.at(IDENT) {
        expression_keyword_as_name(p);
        p.bump(IDENT);
        while p.at_any(EXPRESSION_NAME_TOKENS) && p.at_joined() {
            p.bump_any();
        }
    } else if !p.eat(STRING) {
        p.error("expected a message: a name or a quoted string");
    }
    m.complete(p, LITERAL);
    if commands {
        p.relex(LexMode::Script);
    }
}

/// Reports the current word, if it is alone and one that GNU ld's
/// EXPRESSION state reads as a keyword where it wants a name, as the
/// message of `ASSERT` or the name of `DEFINED`: one of
/// [`super::EXPRESSION_KEYWORDS`], or `SIZEOF_HEADERS`.
pub(crate) fn expression_keyword_as_name(p: &mut Parser) {
    let alone =
        |p: &Parser| usize::from(!(p.nth_joined(1) && EXPRESSION_NAME_TOKENS.contains(&p.nth(1))));
    if p.at_kw("SIZEOF_HEADERS") {
        super::keyword_as_name(p, alone, &["SIZEOF_HEADERS"]);
    } else {
        super::keyword_as_name(p, alone, super::EXPRESSION_KEYWORDS);
    }
}

/// Whether `/DISCARD/` starts here as a token of GNU ld's EXPRESSION state
/// (whether or not another name token follows it, as in `EXTERN(/DISCARD/x)`).
pub(super) fn at_discard_token(p: &Parser) -> bool {
    p.at(SLASH)
        && p.nth(1) == IDENT
        && p.nth_text(1) == "DISCARD"
        && p.nth_joined(1)
        && p.nth(2) == SLASH
        && p.nth_joined(2)
}

/// Whether `/DISCARD/` is here, lexed as [`LexMode::Expression`] lexes
/// it, which GNU ld's EXPRESSION state reads as a name of its own: not
/// glued to more of a name, as in `/DISCARD/x`.
fn at_discard_name(p: &Parser) -> bool {
    at_discard_token(p) && !(p.nth_joined(3) && EXPRESSION_NAME_TOKENS.contains(&p.nth(3)))
}

/// Binding power of a binary operator; higher binds tighter. All of them
/// are left-associative.
fn infix_bp(kind: SyntaxKind) -> Option<u8> {
    Some(match kind {
        PIPE2 => 1,
        AMP2 => 2,
        PIPE => 3,
        CARET => 4,
        AMP => 5,
        EQ2 | NEQ => 6,
        LT | LTEQ | GT | GTEQ => 7,
        SHL | SHR => 8,
        PLUS | MINUS => 9,
        STAR | SLASH | PERCENT => 10,
        _ => return None,
    })
}

/// Parses operators binding at least as tightly as `min_bp`. The ternary
/// operator has binding power 0 and associates to the right.
fn expr_bp(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    if !p.enter() {
        skip_too_deep(p);
        return None;
    }
    let lhs = expr_bp_inner(p, min_bp);
    p.leave();
    lhs
}

/// Past the nesting limit: skips the rest of the expression (or of the
/// nested section patterns), keeping brackets balanced, in one `ERROR_NODE`
/// (the error is already reported). The `:` of a `?:` link skipped is
/// skipped with it, so that the rest of a long chain is skipped flat.
pub(super) fn skip_too_deep(p: &mut Parser) {
    let m = p.start();
    let mut depth = 0u32;
    // The `?` skipped out of parentheses whose `:` has not been.
    let mut open_links = 0u32;
    loop {
        match p.current() {
            EOF | SEMICOLON | R_CURLY => break,
            _ if super::at_command_start(p) => break,
            L_PAREN => depth += 1,
            R_PAREN if depth == 0 => break,
            R_PAREN => depth -= 1,
            QUESTION if depth == 0 => open_links += 1,
            COLON if depth == 0 && open_links > 0 => open_links -= 1,
            COMMA | COLON if depth == 0 => break,
            _ => {}
        }
        p.bump_any();
    }
    m.complete(p, ERROR_NODE);
}

fn expr_bp_inner(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    let mut lhs = Some(binary(p, min_bp.max(1))?);
    if min_bp == 0 {
        // A right-associative `?:` chain is parsed in a loop, with the
        // enclosing ternaries completed last, so that its length costs no
        // stack in the parser. Each link nests one level deeper in the
        // tree, where every pass over it recurses: it is one level of
        // nesting (see `Parser::enter`), its then branch included, and past
        // the limit the rest of the chain is skipped.
        let mut open = Vec::new();
        while p.at(QUESTION) {
            if !p.enter() {
                skip_too_deep(p);
                break;
            }
            let m = lhs.take().expect("lhs present").precede(p);
            p.bump(QUESTION);
            expr_bp_inner(p, 0);
            let has_else = p.expect(COLON);
            open.push(m);
            if !has_else {
                break;
            }
            match binary(p, 1) {
                Some(next) => lhs = Some(next),
                None => break,
            }
        }
        while let Some(m) = open.pop() {
            lhs = Some(m.complete(p, TERNARY_EXPR));
            p.leave();
        }
    }
    lhs
}

/// Binary operators binding at least as tightly as `min_bp`. A run of
/// operators of one binding power, such as `a - b + c`, is one `BIN_EXPR`
/// holding all of their operands, applied from left to right: a long chain
/// costs neither stack nor depth in the tree. The loop takes each binding
/// power at most once, from the highest down, as an operator binding more
/// tightly than the run is taken by the operand before it.
fn binary(p: &mut Parser, min_bp: u8) -> Option<CompletedMarker> {
    let mut lhs = operand(p)?;
    while let Some(bp) = infix_here(p).filter(|&bp| bp >= min_bp) {
        let m = lhs.precede(p);
        while infix_here(p) == Some(bp) {
            p.bump_any();
            expr_bp(p, bp + 1);
        }
        lhs = m.complete(p, BIN_EXPR);
    }
    Some(lhs)
}

/// The binding power of the binary operator here, if one is here. GNU ld
/// reads `/DISCARD/` as one token even in an expression, which it ends, as
/// in `=0x90 /DISCARD/ : { ... }` after the fill pattern of a section.
fn infix_here(p: &Parser) -> Option<u8> {
    if at_discard_token(p) {
        return None;
    }
    infix_bp(p.current())
}

/// Prefix operators and an atom; `None` after reporting a missing operand.
fn operand(p: &mut Parser) -> Option<CompletedMarker> {
    // A name of ld's SCRIPT state, as the first word of an address.
    // Its tokens are lexed as there, and what follows it as an expression.
    if let Some((len, slash)) = p.take_script_name() {
        let m = p.start();
        for _ in 0..len {
            p.bump_any();
        }
        if slash {
            p.relex_on_with_name();
            p.bump(SLASH);
        } else if p.lex_mode() == LexMode::Script {
            p.relex(LexMode::Expression);
        }
        return Some(m.complete(p, NAME_REF));
    }
    // Prefix operators are collected in a loop so that a long run of them
    // costs no stack.
    let mut prefixes = Vec::new();
    let mut too_deep = false;
    while p.at_any(&[MINUS, PLUS, BANG, TILDE]) {
        if !p.enter() {
            too_deep = true;
            skip_too_deep(p);
            break;
        }
        prefixes.push(p.start());
        p.bump_any();
    }
    let mut result = if too_deep { None } else { atom(p) };
    while let Some(m) = prefixes.pop() {
        result = Some(m.complete(p, PREFIX_EXPR));
        p.leave();
    }
    result
}

fn atom(p: &mut Parser) -> Option<CompletedMarker> {
    // Where the next output section starts on a line of its own, the
    // expression was left unfinished at the end of the line before, as in
    // `} =` or `AT(`, unless it is the address of a section, which GNU ld
    // reads on into what looks like that start, or the section starts
    // later on the line, after the expression, as in `} =` and
    // `fill .b : {` on the next line. (A line that starts with a keyword,
    // as `CONSTANT(MAXPAGESIZE) .b : {` does, is no such start.)
    if !p.in_section_address()
        && super::at_section_line(p)
        && !super::section_header_after(p, 1, true)
    {
        p.error("expected an expression");
        return None;
    }
    match p.current() {
        NUMBER => {
            let m = p.start();
            p.bump_any();
            Some(m.complete(p, LITERAL))
        }
        // GNU ld reads a quoted string in an expression as a name.
        STRING => Some(name_ref(p)),
        L_PAREN => {
            let m = p.start();
            p.bump(L_PAREN);
            p.parenthesized(expr);
            p.expect(R_PAREN);
            Some(m.complete(p, PAREN_EXPR))
        }
        // `ASSERT(expr, "msg")` is a function in expression position, as in
        // `. = ASSERT(...);`; a top-level `ASSERT` is a command instead.
        IDENT if p.current_text() == "ASSERT" && p.nth(1) == L_PAREN => Some(call_expr(p)),
        // A command keyword here means the expression was left unfinished.
        IDENT if !super::at_command_start_in_expression(p) => Some(
            if p.nth(1) == L_PAREN
                && (p.at_script_call() || !super::sections::section_type_follows(p))
            {
                call_expr(p)
            } else {
                // An expression that the text ends in, as `ALIGN` being
                // typed, has its error at the end.
                let alone = |p: &Parser| {
                    let glued = p.nth_joined(1) && EXPRESSION_NAME_TOKENS.contains(&p.nth(1));
                    usize::from(!glued && p.nth(1) != EOF)
                };
                super::keyword_as_name(p, alone, super::EXPRESSION_KEYWORDS);
                name_ref(p)
            },
        ),
        _ => {
            p.err_recover("expected an expression", &[COMMA, COLON, R_PAREN]);
            None
        }
    }
}

/// `.` alone as a `DOT_EXPR`, any other name as a `NAME_REF`: a quoted
/// string, or an identifier and the tokens of [`EXPRESSION_NAME_TOKENS`]
/// written right after it.
fn name_ref(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    let (ident, dot) = (p.at(IDENT), p.current_text() == ".");
    p.bump_any();
    let mut glued = false;
    while ident && p.at_any(EXPRESSION_NAME_TOKENS) && p.at_joined() {
        p.bump_any();
        glued = true;
    }
    m.complete(p, if dot && !glued { DOT_EXPR } else { NAME_REF })
}

/// The calls of a `BIND(addr)` address of an output section, with
/// `BLOCK(align)` after it or not; see `sections::bind_address`.
pub(crate) fn bind_calls(p: &mut Parser) {
    p.expression(|p| {
        p.relex(LexMode::Expression);
        call_expr(p);
        if p.at_kw("BLOCK") && p.nth(1) == L_PAREN {
            call_expr(p);
        }
        p.relex_after_trivia(LexMode::Script);
    });
}

/// `FUNC(arg, ...)`. Name arguments such as `.text` or `MAXPAGESIZE` come
/// out as `NAME_REF`s, the message of `ASSERT` as a `LITERAL`.
fn call_expr(p: &mut Parser) -> CompletedMarker {
    let m = p.start();
    let assert = p.current_text() == "ASSERT";
    let expression_name_arg = matches!(p.current_text(), "DEFINED" | "CONSTANT");
    let segment = p.current_text() == "SEGMENT_START";
    // `o (RAM)` as the first word of an address is `ORIGIN (RAM)`.
    let script_name_arg = SCRIPT_NAME_FUNCTIONS.contains(&p.current_text()) || p.at_script_call();
    p.bump(IDENT);
    let args = p.start();
    if p.expect(L_PAREN) {
        if !p.at(R_PAREN) {
            p.parenthesized(|p| {
                let mut index = 0;
                loop {
                    if assert && index == 1 {
                        assert_message(p);
                    } else if script_name_arg && index == 0 {
                        script_name_arg_ref(p, segment);
                    } else if expression_name_arg && index == 0 {
                        expression_name_arg_ref(p);
                    } else {
                        expr(p);
                    }
                    if !p.eat(COMMA) {
                        break;
                    }
                    index += 1;
                }
            });
        }
        p.expect(R_PAREN);
    }
    args.complete(p, ARG_LIST);
    m.complete(p, CALL_EXPR)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kinds of the tokens of `text` after parsing an expression at its
    /// start.
    fn kinds_after_expr(text: &str) -> Vec<SyntaxKind> {
        let mut p = Parser::new(text);
        expr(&mut p);
        assert_eq!(p.lex_mode(), LexMode::Script, "{text:?}");
        let (_, tokens, _, _) = p.finish();
        tokens.iter().map(|t| t.kind).collect()
    }

    #[test]
    fn what_follows_an_expression_is_lexed_as_before() {
        // The expression is lexed as GNU ld lexes expressions, where `/`
        // goes on with a name; what follows it, as commands are, where a
        // comment opens after a name and a space.
        assert_eq!(
            kinds_after_expr("y/2 a/* c */"),
            [IDENT, SLASH, NUMBER, WHITESPACE, IDENT, COMMENT]
        );
        assert_eq!(
            kinds_after_expr("(y/2) a/* c */"),
            [L_PAREN, IDENT, SLASH, NUMBER, R_PAREN, WHITESPACE, IDENT, COMMENT]
        );
    }
}
