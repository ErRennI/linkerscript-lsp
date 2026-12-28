//! Evaluation of constant expressions: numbers, arithmetic, memory region
//! bounds and symbols with a constant value.
//!
//! The evaluator never guesses: anything it cannot know (the location
//! counter, section addresses, `DEFINED`, symbols assigned more than once,
//! overflow, division by zero) gives `None`.

use std::collections::HashMap;
use std::sync::Arc;

use syntax::ast::{AstNode, BinExpr, CallExpr, Expr, MemoryRegion, RegionAlias};
use syntax::SyntaxKind;

use crate::model::{assignment_of, defining_node};
use crate::{Analysis, DefKind, FileId, Model};

/// How many symbols and regions may be followed one after the other.
const MAX_DEPTH: u32 = 32;
/// How many `REGION_ALIAS`es may be followed one after the other.
const MAX_ALIAS_HOPS: u32 = 8;
/// Total AST descent depth across symbol and region hops: allows the parser's
/// 5 000-level nesting plus shallow symbol hops, while preventing a chain of
/// deeply nested symbols from overflowing the stack.
const MAX_RECURSION: u32 = 5_120;

/// The value of a numeric literal as GNU ld reads it, or `None` if it is
/// not a valid number or does not fit in 64 bits.
///
/// Accepted forms (`K`/`M`, also in lower case, multiply by 1024 and
/// 1024²):
/// - `0x` or `0X` and hexadecimal digits, optionally followed by `K`/`M`;
/// - a leading `0` and octal digits (`0`, `00`, `017`), optionally
///   followed by `K`/`M`;
/// - decimal digits (not starting with `0`), optionally followed by `K`/`M`;
/// - digits and a base suffix: `h` or `x` hexadecimal (`1Fh`, `1Fx`), `o`
///   octal, `b` binary, `d` decimal; no `K`/`M` after it. In expressions
///   the digits may start with a hexadecimal letter (`ABh`);
/// - `$` and hexadecimal digits, optionally followed by `K`/`M` (`$1f`).
///
/// Nothing else is accepted: no sign, `_`, `0b` prefix or fractions.
pub fn parse_number(text: &str) -> Option<u64> {
    if let Some(hex) = text.strip_prefix('$') {
        let (digits, scale) = split_scale(hex);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(digits, 16).ok()?.checked_mul(scale);
    }
    let bytes = text.as_bytes();
    if !bytes.first()?.is_ascii_digit() {
        // Hexadecimal digits and a base suffix, as `ABh`.
        let radix = suffix_radix(*bytes.last()?).filter(|_| bytes.len() > 1)?;
        let body = &text[..text.len() - 1];
        if !body
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && char::from(b).is_digit(radix))
        {
            return None;
        }
        return u64::from_str_radix(body, radix).ok();
    }
    let last = *bytes.last()?;
    let (body, radix, scale) =
        if let Some(hex) = text.strip_prefix("0x").or(text.strip_prefix("0X")) {
            let (digits, scale) = split_scale(hex);
            (digits, 16, scale)
        } else if let Some(radix) = suffix_radix(last).filter(|_| bytes.len() > 1) {
            (&text[..text.len() - 1], radix, 1)
        } else {
            let (digits, scale) = split_scale(text);
            let radix = if digits.len() > 1 && digits.starts_with('0') {
                8
            } else {
                10
            };
            (digits, radix, scale)
        };
    if body.is_empty() || !body.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let value = u64::from_str_radix(body, radix).ok()?;
    value.checked_mul(scale)
}

/// A shift count as the low bits the hardware uses; the mask makes the
/// conversion lossless.
fn shift_count(count: u64) -> u32 {
    (count & 63) as u32
}

/// `value` read as a signed number, as ld reads both sides of `/` and
/// `%`. Comparisons and `>>` are unsigned in ld.
fn signed(value: u64) -> i64 {
    value as i64
}

fn unsigned(value: i64) -> u64 {
    value as u64
}

fn suffix_radix(c: u8) -> Option<u32> {
    match c {
        b'h' | b'H' | b'x' | b'X' => Some(16),
        b'o' | b'O' => Some(8),
        b'b' | b'B' => Some(2),
        b'd' | b'D' => Some(10),
        _ => None,
    }
}

/// The digits of `text` without a trailing `K`/`M`, and its scale.
fn split_scale(text: &str) -> (&str, u64) {
    match text.as_bytes().last() {
        Some(b'K' | b'k') => (&text[..text.len() - 1], 1 << 10),
        Some(b'M' | b'm') => (&text[..text.len() - 1], 1 << 20),
        _ => (text, 1),
    }
}

/// The value of `expr`, which is in `file`, if it can be known without
/// running the linker.
pub fn eval(analysis: &Analysis, file: FileId, expr: &Expr) -> Option<u64> {
    Evaluator::new(analysis, file).eval(expr)
}

/// The value of the symbol `name` as seen from `file`, if it has a single,
/// plain definition `name = expr` whose value can be known.
pub(crate) fn symbol_value(analysis: &Analysis, file: FileId, name: &str) -> Option<u64> {
    Evaluator::new(analysis, file).symbol(name)
}

/// The origin and length of the memory region (or region alias) `name`
/// as seen from `file`; `None` unless both are known.
pub fn region_bounds(analysis: &Analysis, file: FileId, name: &str) -> Option<(u64, u64)> {
    let mut evaluator = Evaluator::new(analysis, file);
    let origin = evaluator.region_value(name, Bound::Origin)?;
    let length = evaluator.region_value(name, Bound::Length)?;
    Some((origin, length))
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum Bound {
    Origin,
    Length,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Symbol(String),
    Region(String, Bound),
}

pub(crate) struct Evaluator<'a> {
    analysis: &'a Analysis,
    model: Arc<Model>,
    depth: u32,
    recursion: u32,
    /// The value of what was looked up. An entry is `None` while it is
    /// being evaluated, so that a cycle gives `None`.
    cache: HashMap<Key, Option<u64>>,
}

impl<'a> Evaluator<'a> {
    pub(crate) fn new(analysis: &'a Analysis, file: FileId) -> Self {
        Evaluator {
            analysis,
            model: analysis.model(file),
            depth: 0,
            recursion: 0,
            cache: HashMap::new(),
        }
    }

    pub(crate) fn eval(&mut self, expr: &Expr) -> Option<u64> {
        if self.recursion >= MAX_RECURSION {
            return None;
        }
        self.recursion += 1;
        let value = self.eval_inner(expr);
        self.recursion -= 1;
        value
    }

    fn eval_inner(&mut self, expr: &Expr) -> Option<u64> {
        match expr {
            Expr::Literal(lit) => parse_number(&lit.text()),
            Expr::Paren(p) => self.eval(&p.inner()?),
            Expr::Prefix(p) => {
                let value = self.eval(&p.operand()?)?;
                match p.op()?.kind() {
                    SyntaxKind::PLUS => Some(value),
                    SyntaxKind::MINUS => Some(value.wrapping_neg()),
                    SyntaxKind::TILDE => Some(!value),
                    SyntaxKind::BANG => Some(u64::from(value == 0)),
                    _ => None,
                }
            }
            Expr::Ternary(t) => {
                if self.eval(&t.condition()?)? != 0 {
                    self.eval(&t.then_branch()?)
                } else {
                    self.eval(&t.else_branch()?)
                }
            }
            Expr::Bin(b) => self.binary(b),
            Expr::Call(call) => self.call(call),
            Expr::NameRef(name) => self.symbol(&name.text()),
            // The location counter changes along the script.
            Expr::Dot(_) => None,
        }
    }

    /// The value of a chain of operators, applied from left to right.
    fn binary(&mut self, b: &BinExpr) -> Option<u64> {
        let mut value = self.eval(&b.lhs()?);
        for (op, rhs) in b.ops() {
            value = self.apply(op.kind(), value, rhs.as_ref()?);
        }
        value
    }

    /// `lhs op rhs`, where `lhs` may be unknown.
    fn apply(&mut self, op: SyntaxKind, lhs: Option<u64>, rhs: &Expr) -> Option<u64> {
        use SyntaxKind::*;
        // `&&` and `||` are decided by the left side alone in some cases.
        match (op, lhs) {
            (AMP2, Some(0)) => return Some(0),
            (PIPE2, Some(l)) if l != 0 => return Some(1),
            _ => {}
        }
        let lhs = lhs?;
        let rhs = self.eval(rhs)?;
        binary(op, lhs, rhs)
    }

    fn call(&mut self, call: &CallExpr) -> Option<u64> {
        let args: Vec<Expr> = call.args().collect();
        match (call.func_name().as_str(), args.as_slice()) {
            ("ORIGIN", [arg]) => self.region_value(&region_name(arg)?, Bound::Origin),
            ("LENGTH", [arg]) => self.region_value(&region_name(arg)?, Bound::Length),
            ("ABSOLUTE", [x]) => self.eval(x),
            // The address of an output section in the syntax of SunOS's
            // linker, `.text BIND(0x4000) : {`.
            ("BIND", [addr]) => self.eval(addr),
            ("MIN", [a, b]) => Some(self.eval(a)?.min(self.eval(b)?)),
            ("MAX", [a, b]) => Some(self.eval(a)?.max(self.eval(b)?)),
            ("LOG2CEIL", [x]) => {
                let x = self.eval(x)?;
                Some(if x <= 1 {
                    0
                } else {
                    u64::from(64 - (x - 1).leading_zeros())
                })
            }
            ("ALIGN", [x, align]) => {
                let (x, align) = (self.eval(x)?, self.eval(align)?);
                // ld returns `x` unchanged for a zero alignment.
                if align == 0 {
                    return Some(x);
                }
                Some(
                    x.wrapping_add(align - 1)
                        .wrapping_div(align)
                        .wrapping_mul(align),
                )
            }
            _ => None,
        }
    }

    /// The value of a symbol with a single, plain definition `name = expr`.
    fn symbol(&mut self, name: &str) -> Option<u64> {
        let key = Key::Symbol(name.to_string());
        if let Some(&known) = self.cache.get(&key) {
            return known;
        }
        self.cache.insert(key.clone(), None);
        let model = Arc::clone(&self.model);
        let value = (|| {
            let def = single(model.defs_named(DefKind::Symbol, name))?;
            let assignment = assignment_of(self.analysis, def)?;
            if assignment.op()?.kind() != SyntaxKind::EQ {
                return None;
            }
            let value = assignment.value()?;
            self.nested(|this| this.eval(&value))
        })();
        self.cache.insert(key, value);
        value
    }

    fn region_value(&mut self, name: &str, bound: Bound) -> Option<u64> {
        let key = Key::Region(name.to_string(), bound);
        if let Some(&known) = self.cache.get(&key) {
            return known;
        }
        self.cache.insert(key.clone(), None);
        let value = self
            .region_expr(name, bound)
            .and_then(|expr| self.nested(|this| this.eval(&expr)));
        self.cache.insert(key, value);
        value
    }

    /// The expression giving `bound` of the region `name`, following
    /// aliases.
    fn region_expr(&mut self, name: &str, bound: Bound) -> Option<Expr> {
        let model = Arc::clone(&self.model);
        let mut name = name.to_string();
        for _ in 0..=MAX_ALIAS_HOPS {
            let def = single(model.defs_named(DefKind::Region, &name))?;
            let node = defining_node(self.analysis, def)?;
            if let Some(region) = MemoryRegion::cast(node.clone()) {
                let expr = match bound {
                    Bound::Origin => region.origin(),
                    Bound::Length => region.length(),
                }?;
                return Some(expr);
            }
            name = RegionAlias::cast(node)?.region()?.text();
        }
        None
    }

    /// Runs `f` one level deeper; `None` beyond [`MAX_DEPTH`].
    fn nested(&mut self, f: impl FnOnce(&mut Self) -> Option<u64>) -> Option<u64> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let value = f(self);
        self.depth -= 1;
        value
    }
}

/// `lhs op rhs` for a binary operator `op` of GNU ld, both sides known;
/// `None` for a division by zero.
pub(crate) fn binary(op: SyntaxKind, lhs: u64, rhs: u64) -> Option<u64> {
    use SyntaxKind::*;
    match op {
        PLUS => Some(lhs.wrapping_add(rhs)),
        MINUS => Some(lhs.wrapping_sub(rhs)),
        STAR => Some(lhs.wrapping_mul(rhs)),
        // Signed, as in ld. ld itself crashes on a zero divisor and on
        // the quotient of the smallest value by -1; here only the
        // zero divisor is unknown.
        SLASH => (rhs != 0).then(|| unsigned(signed(lhs).wrapping_div(signed(rhs)))),
        PERCENT => (rhs != 0).then(|| unsigned(signed(lhs).wrapping_rem(signed(rhs)))),
        // ld shifts at run time on a 64-bit value, so the hardware
        // masks the count to its low six bits.
        SHL => Some(lhs.wrapping_shl(shift_count(rhs))),
        SHR => Some(lhs.wrapping_shr(shift_count(rhs))),
        AMP => Some(lhs & rhs),
        PIPE => Some(lhs | rhs),
        CARET => Some(lhs ^ rhs),
        AMP2 => Some(u64::from(lhs != 0 && rhs != 0)),
        PIPE2 => Some(u64::from(lhs != 0 || rhs != 0)),
        EQ2 => Some(u64::from(lhs == rhs)),
        NEQ => Some(u64::from(lhs != rhs)),
        LT => Some(u64::from(lhs < rhs)),
        GT => Some(u64::from(lhs > rhs)),
        LTEQ => Some(u64::from(lhs <= rhs)),
        GTEQ => Some(u64::from(lhs >= rhs)),
        _ => None,
    }
}

/// The only item of `items`.
fn single<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

/// The region named by an argument of `ORIGIN`/`LENGTH`, which may be
/// quoted.
fn region_name(arg: &Expr) -> Option<String> {
    match arg {
        Expr::NameRef(n) => Some(n.text()),
        _ => None,
    }
}
