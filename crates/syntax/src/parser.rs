//! Event-based parser infrastructure in the style of rust-analyzer.
//!
//! The grammar drives a [`Parser`] over the non-trivia tokens and records
//! [`Event`]s; [`build_tree`] then replays them into a lossless `rowan` tree,
//! attaching whitespace and comments automatically.

use std::cell::Cell;

use rowan::{GreenNode, GreenNodeBuilder, TextRange, TextSize};

use crate::lexer::{Token, OPERATORS};
use crate::SyntaxKind::{self, *};
use crate::{grammar, SyntaxError};

/// A step of the parse, replayed by [`build_tree`].
#[derive(Debug)]
pub(crate) enum Event {
    /// Opens a node; `kind` is filled in when its [`Marker`] is completed.
    Start {
        kind: Option<SyntaxKind>,
        /// Index of the `Start` event of a node that wraps this one; see
        /// [`CompletedMarker::precede`].
        forward_parent: Option<usize>,
    },
    Finish,
    /// Consumes the next non-trivia token.
    Token,
    Error(SyntaxError),
}

/// Lookahead steps without consuming a token before the parser is
/// considered stuck in a loop (checked in debug builds only).
const STEP_LIMIT: u32 = 10_000;

/// Maximum nesting of parentheses, calls and similar recursive constructs.
const MAX_DEPTH: u32 = 256;

pub(crate) struct Parser<'t> {
    text: &'t str,
    /// Non-trivia tokens with their ranges in `text`.
    tokens: Vec<(SyntaxKind, TextRange)>,
    pos: usize,
    events: Vec<Event>,
    steps: Cell<u32>,
    /// Current nesting of recursive constructs; see [`Parser::enter`].
    depth: u32,
    depth_error_reported: bool,
    /// Whether an error has been reported at the end of the input; see
    /// [`Parser::error`].
    eof_error_reported: bool,
    /// The error reported last; see [`Parser::push_error`].
    last_error: Option<SyntaxError>,
}

impl<'t> Parser<'t> {
    pub(crate) fn new(text: &'t str, lexed: &[Token]) -> Self {
        let mut tokens = Vec::new();
        let mut offset = TextSize::from(0);
        for token in lexed {
            let range = TextRange::at(offset, token.len);
            offset = range.end();
            if !token.kind.is_trivia() {
                tokens.push((token.kind, range));
            }
        }
        Parser {
            text,
            tokens,
            pos: 0,
            events: Vec::new(),
            steps: Cell::new(0),
            depth: 0,
            depth_error_reported: false,
            eof_error_reported: false,
            last_error: None,
        }
    }

    /// Enters one level of a recursive construct. Returns `false` (after
    /// reporting it once) when nesting is too deep to recurse further, so
    /// that no input can overflow the stack. Every `true` must be paired
    /// with [`Parser::leave`].
    pub(crate) fn enter(&mut self) -> bool {
        if self.depth >= MAX_DEPTH {
            if !self.depth_error_reported {
                self.depth_error_reported = true;
                self.error("nesting is too deep");
            }
            return false;
        }
        self.depth += 1;
        true
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }

    pub(crate) fn finish(self) -> Vec<Event> {
        self.events
    }

    /// Kind of the `n`-th token ahead (`EOF` past the end).
    pub(crate) fn nth(&self, n: usize) -> SyntaxKind {
        let steps = self.steps.get();
        debug_assert!(steps < STEP_LIMIT, "the parser seems stuck");
        self.steps.set(steps + 1);
        self.tokens.get(self.pos + n).map_or(EOF, |&(kind, _)| kind)
    }

    pub(crate) fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    pub(crate) fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    pub(crate) fn at_any(&self, kinds: &[SyntaxKind]) -> bool {
        kinds.contains(&self.current())
    }

    /// Text of the current token (empty at `EOF`).
    pub(crate) fn current_text(&self) -> &'t str {
        self.nth_text(0)
    }

    /// Text of the `n`-th token ahead (empty past the end).
    pub(crate) fn nth_text(&self, n: usize) -> &'t str {
        self.tokens
            .get(self.pos + n)
            .map_or("", |&(_, range)| &self.text[range])
    }

    /// Whether the current token is the identifier `kw`. Keywords are
    /// case-sensitive, as in GNU ld.
    pub(crate) fn at_kw(&self, kw: &str) -> bool {
        self.at(IDENT) && self.current_text() == kw
    }

    /// Whether the current token directly follows the previous one, with no
    /// whitespace or comment in between.
    pub(crate) fn at_joined(&self) -> bool {
        self.nth_joined(0)
    }

    /// Whether the `n`-th token ahead directly follows the token before it,
    /// with no whitespace or comment in between.
    pub(crate) fn nth_joined(&self, n: usize) -> bool {
        let i = self.pos + n;
        match (self.tokens.get(i.wrapping_sub(1)), self.tokens.get(i)) {
            (Some((_, prev)), Some((_, cur))) => prev.end() == cur.start(),
            _ => false,
        }
    }

    /// Consumes the current token, which must be `kind`.
    pub(crate) fn bump(&mut self, kind: SyntaxKind) {
        assert!(
            self.at(kind),
            "expected {kind:?}, found {:?}",
            self.current()
        );
        self.bump_any();
    }

    /// Consumes the current token, if any.
    pub(crate) fn bump_any(&mut self) {
        if self.at(EOF) {
            return;
        }
        self.events.push(Event::Token);
        self.pos += 1;
        self.steps.set(0);
    }

    pub(crate) fn eat(&mut self, kind: SyntaxKind) -> bool {
        if !self.at(kind) {
            return false;
        }
        self.bump_any();
        true
    }

    /// Consumes `kind`, or reports "expected `kind`" without consuming.
    pub(crate) fn expect(&mut self, kind: SyntaxKind) -> bool {
        if self.eat(kind) {
            return true;
        }
        self.error(&format!("expected {}", describe(kind)));
        false
    }

    /// Reports a missing construct, as an empty range right after the
    /// previous token. At the end of the input only the first such error is
    /// kept: every construct still open there, such as the blocks around
    /// `*(.text`, is unfinished for the same reason.
    pub(crate) fn error(&mut self, message: &str) {
        if self.at(EOF) {
            if self.eof_error_reported {
                return;
            }
            self.eof_error_reported = true;
        }
        let offset = self
            .tokens
            .get(self.pos.wrapping_sub(1))
            .map_or(TextSize::from(0), |&(_, range)| range.end());
        self.push_error(message, TextRange::empty(offset));
    }

    /// Reports `message` at the current token, without consuming it.
    pub(crate) fn error_at_current(&mut self, message: &str) {
        match self.tokens.get(self.pos) {
            Some(&(_, range)) => self.push_error(message, range),
            None => self.error(message),
        }
    }

    /// Reports the current token as unexpected and wraps it in an `ERROR_NODE`.
    pub(crate) fn err_and_bump(&mut self, message: &str) {
        if self.at(EOF) {
            self.error(message);
            return;
        }
        let range = self.tokens[self.pos].1;
        let m = self.start();
        self.push_error(message, range);
        self.bump_any();
        m.complete(self, ERROR_NODE);
    }

    /// Reports `message` and skips to the next recovery point, wrapping the
    /// skipped tokens in one `ERROR_NODE`. Recovery points are `EOF`, `;`,
    /// `}`, the start of a top-level command and any kind in `stop`. A `{`
    /// met while skipping is skipped together with its matching `}` (only a
    /// command start or `EOF` interrupts that), so braces stay balanced.
    /// Reports without consuming anything when already at a recovery point.
    pub(crate) fn err_recover(&mut self, message: &str, stop: &[SyntaxKind]) {
        self.recover(Some(message), stop);
    }

    /// Like [`Parser::err_recover`], for an error reported already.
    pub(crate) fn skip_recover(&mut self, stop: &[SyntaxKind]) {
        self.recover(None, stop);
    }

    fn recover(&mut self, message: Option<&str>, stop: &[SyntaxKind]) {
        let at_recovery_point = |p: &Parser| {
            p.at_any(&[EOF, SEMICOLON, R_CURLY]) || p.at_any(stop) || grammar::at_command_start(p)
        };
        if at_recovery_point(self) {
            if let Some(message) = message {
                self.error(message);
            }
            return;
        }
        let first = self.pos;
        let m = self.start();
        let mut depth = 0u32;
        loop {
            match self.current() {
                EOF => break,
                _ if grammar::at_command_start(self) => break,
                _ if depth == 0 && at_recovery_point(self) => break,
                L_CURLY => depth += 1,
                R_CURLY => depth -= 1,
                _ => {}
            }
            self.bump_any();
        }
        if let Some(message) = message {
            let range = TextRange::new(
                self.tokens[first].1.start(),
                self.tokens[self.pos - 1].1.end(),
            );
            self.push_error(message, range);
        }
        m.complete(self, ERROR_NODE);
    }

    /// Records an error, unless it repeats the previous one: nested blocks
    /// left unclosed before the same token each miss their `}` there, and
    /// one report is enough.
    fn push_error(&mut self, message: &str, range: TextRange) {
        let error = SyntaxError {
            message: message.to_string(),
            range,
        };
        if self.last_error.as_ref() == Some(&error) {
            return;
        }
        self.last_error = Some(error.clone());
        self.events.push(Event::Error(error));
    }

    /// Opens a node at the current position; see [`Marker::complete`].
    pub(crate) fn start(&mut self) -> Marker {
        let pos = self.events.len();
        self.events.push(Event::Start {
            kind: None,
            forward_parent: None,
        });
        Marker { pos }
    }
}

/// An opened node that must be completed with its kind.
#[must_use = "a marker must be completed"]
pub(crate) struct Marker {
    pos: usize,
}

impl Marker {
    /// Closes the node, which spans everything consumed since it was opened.
    pub(crate) fn complete(self, p: &mut Parser, kind: SyntaxKind) -> CompletedMarker {
        if let Event::Start { kind: slot, .. } = &mut p.events[self.pos] {
            *slot = Some(kind);
        }
        p.events.push(Event::Finish);
        CompletedMarker { pos: self.pos }
    }
}

/// A node that has been closed; it can still gain a parent.
#[derive(Clone, Copy)]
pub(crate) struct CompletedMarker {
    pos: usize,
}

impl CompletedMarker {
    /// Opens a new node that will become the parent of this one, spanning
    /// it and everything consumed until the new marker is completed. This
    /// lets a Pratt parser wrap an already parsed left operand.
    pub(crate) fn precede(self, p: &mut Parser) -> Marker {
        let new = p.start();
        if let Event::Start { forward_parent, .. } = &mut p.events[self.pos] {
            *forward_parent = Some(new.pos);
        }
        new
    }
}

/// Human-readable name of a token kind for error messages.
fn describe(kind: SyntaxKind) -> String {
    match kind {
        IDENT => "a name".to_string(),
        NUMBER => "a number".to_string(),
        STRING => "a string".to_string(),
        _ => match OPERATORS.iter().find(|&&(_, k)| k == kind) {
            Some((text, _)) => format!("`{text}`"),
            None => format!("{kind:?}"),
        },
    }
}

/// A tree built by [`build_tree`], with what was found in its tokens.
pub(crate) struct Built {
    pub(crate) green: GreenNode,
    pub(crate) errors: Vec<SyntaxError>,
    /// The ranges of the `ERROR` tokens, in order.
    pub(crate) invalid_chars: Vec<TextRange>,
}

/// Replays `events` over all of `tokens` (trivia included) into a lossless
/// green tree. Trivia before a node is attached to its parent. Unterminated
/// comments and strings are reported here, once per token.
pub(crate) fn build_tree(text: &str, tokens: &[Token], events: Vec<Event>) -> Built {
    let mut sink = Sink {
        text,
        tokens,
        pos: 0,
        offset: TextSize::from(0),
        builder: GreenNodeBuilder::new(),
        errors: Vec::new(),
        invalid_chars: Vec::new(),
    };
    let mut depth = 0usize;
    let mut events = events;
    // The kinds of the nodes a `Start` opens, innermost first; kept across
    // events so as not to allocate for each node.
    let mut kinds: Vec<SyntaxKind> = Vec::new();
    for i in 0..events.len() {
        let event = std::mem::replace(
            &mut events[i],
            Event::Start {
                kind: None,
                forward_parent: None,
            },
        );
        match event {
            Event::Start {
                kind,
                forward_parent,
            } => {
                // Follow the chain of wrapping nodes; they open outermost first.
                // A marker that was never completed (a grammar bug) adds no node.
                kinds.clear();
                kinds.extend(kind);
                let mut next = forward_parent;
                while let Some(j) = next {
                    let Event::Start {
                        kind,
                        forward_parent,
                    } = std::mem::replace(
                        &mut events[j],
                        Event::Start {
                            kind: None,
                            forward_parent: None,
                        },
                    )
                    else {
                        unreachable!("forward parent is a Start event");
                    };
                    kinds.extend(kind);
                    next = forward_parent;
                }
                // The root starts before any token, so leading trivia ends up inside it.
                if depth > 0 && !kinds.is_empty() {
                    sink.eat_trivia();
                }
                for &kind in kinds.iter().rev() {
                    sink.builder.start_node(kind.into());
                    depth += 1;
                }
            }
            Event::Finish => {
                depth -= 1;
                if depth == 0 {
                    // Trailing trivia (and anything the grammar left) belongs to the root.
                    while sink.pos < tokens.len() {
                        sink.token();
                    }
                }
                sink.builder.finish_node();
            }
            Event::Token => {
                sink.eat_trivia();
                sink.token();
            }
            Event::Error(error) => sink.errors.push(error),
        }
    }
    let mut errors = sink.errors;
    errors.sort_by_key(|e| e.range.start());
    Built {
        green: sink.builder.finish(),
        errors,
        invalid_chars: sink.invalid_chars,
    }
}

struct Sink<'a> {
    text: &'a str,
    tokens: &'a [Token],
    pos: usize,
    offset: TextSize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<SyntaxError>,
    invalid_chars: Vec<TextRange>,
}

impl Sink<'_> {
    fn eat_trivia(&mut self) {
        while self
            .tokens
            .get(self.pos)
            .is_some_and(|t| t.kind.is_trivia())
        {
            self.token();
        }
    }

    fn token(&mut self) {
        let Token { kind, len } = self.tokens[self.pos];
        let range = TextRange::at(self.offset, len);
        let text = &self.text[range];
        let unterminated = match kind {
            // A `#` comment ends at the end of the line.
            COMMENT => text.starts_with("/*") && !(text.len() >= 4 && text.ends_with("*/")),
            STRING => !(text.len() >= 2 && text.ends_with('"')),
            ERROR => {
                self.invalid_chars.push(range);
                false
            }
            _ => false,
        };
        if unterminated {
            let what = if kind == COMMENT { "comment" } else { "string" };
            self.errors.push(SyntaxError {
                message: format!("unterminated {what}"),
                range,
            });
        }
        self.builder.token(kind.into(), text);
        self.pos += 1;
        self.offset = range.end();
    }
}
