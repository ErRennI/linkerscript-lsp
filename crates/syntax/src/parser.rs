//! Event-based parser infrastructure in the style of rust-analyzer.
//!
//! The grammar drives a [`Parser`] over the non-trivia tokens and records
//! [`Event`]s; [`build_tree`] then replays them into a lossless `rowan` tree,
//! attaching whitespace and comments automatically.
//!
//! The parser lexes the text as it goes, in the [`LexMode`] the grammar
//! selects for what comes next, as GNU ld's parser switches the state of its
//! lexer; see [`Parser::relex`] and [`Parser::relex_until_close`].

use std::cell::{Cell, RefCell};

use rowan::{GreenNode, TextRange, TextSize};

use crate::green::GreenBuilder;
use crate::lexer::{next_token, Before, LexMode, Token, OPERATORS};
use crate::SyntaxKind::{self, *};
use crate::{grammar, SyntaxError};

/// A step of the parse, replayed by [`build_tree`].
#[derive(Debug)]
pub(crate) enum Event {
    /// Opens a node; `kind` is filled in when its [`Marker`] is completed.
    Start {
        kind: Option<SyntaxKind>,
        /// Index of the `Start` event of a node that wraps this one, or `0`
        /// when none (event `0` is always the root `SCRIPT` and never a
        /// forward parent); see [`CompletedMarker::precede`].
        forward_parent: u32,
    },
    Finish,
    /// Consumes the next non-trivia token.
    Token,
}

const _: () = assert!(std::mem::size_of::<Event>() <= 8);

/// Lookahead steps without consuming a token (or leaving a level open
/// since the last one; see [`Parser::leave`]) before the parser is
/// considered stuck in a loop (checked in debug builds only).
const STEP_LIMIT: u32 = 10_000;

/// The deepest nesting of parentheses, calls and similar recursive
/// constructs: so many levels of one of them parse (such as parentheses in
/// an expression, links of a `?:` chain, or `SORT(` or `extern "C++" {`),
/// and one more is an error. GNU ld 2.42 takes up to 9 990 levels of
/// parentheses, but past this limit one error is reported, so that the
/// stack the parser and the features need stays bounded (about 4 MiB here
/// in a debug build, well within `analysis::ANALYSIS_STACK_SIZE`).
pub(crate) const MAX_DEPTH: u32 = 5_000;

/// A non-trivia token, with the modes the lexer goes on in after it.
#[derive(Clone, Copy)]
struct Lexeme {
    kind: SyntaxKind,
    /// The mode outside of a list lexed in a mode of its own.
    mode: LexMode,
    /// The mode of the list being lexed up to the `)` that closes it, if
    /// the token is in one (and is not that `)`).
    list: Option<LexMode>,
    /// The `(` of that list still open after the token.
    list_depth: u32,
    range: TextRange,
}

/// How far the parser has got; see [`Parser::progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Progress {
    consumed: usize,
    /// The offset of the next token, or the end of the text.
    next: usize,
}

/// The tokens of the text, lexed on demand in the modes the parser asks for.
struct Lexer<'t> {
    text: &'t str,
    /// Every token lexed so far, trivia included: the leaves of the tree.
    all: Vec<Token>,
    /// Where the next token starts: the end of the last one of `all`.
    end: usize,
    /// The non-trivia tokens of `all`.
    tokens: Vec<Lexeme>,
    before: Before,
    /// The mode outside of `list`.
    mode: LexMode,
    /// The mode of a list lexed up to the `)` that closes it, and the `(`
    /// of the list still open; see [`Parser::relex_until_close`].
    list: Option<(LexMode, u32)>,
    /// An offset that [`Lexer::rewind`] never forgets text before, so that
    /// the trivia before it stay as they are lexed, for good, also where
    /// they come after the last token it keeps. It is set by
    /// [`Parser::relex_after_trivia`] (to the start of the current token)
    /// and [`Parser::skip_as_invalid`] (to the end of what it skips); an
    /// offset before the end of the last token kept has no effect.
    kept: usize,
}

impl Lexer<'_> {
    /// Lexes the next token; `false` at the end of the text.
    fn lex_next(&mut self) -> bool {
        if self.end >= self.text.len() {
            return false;
        }
        let mode = self.list.map_or(self.mode, |(mode, _)| mode);
        let (kind, len) = next_token(&self.text[self.end..], &mut self.before, mode);
        let len = TextSize::try_from(len).expect("token length fits in u32");
        let range = TextRange::at(
            TextSize::try_from(self.end).expect("offset fits in u32"),
            len,
        );
        self.all.push(Token { kind, len });
        self.end = usize::from(range.end());
        if kind.is_trivia() {
            return true;
        }
        if let Some((_, depth)) = &mut self.list {
            match kind {
                L_PAREN => *depth += 1,
                R_PAREN if *depth == 0 => self.list = None,
                R_PAREN => *depth -= 1,
                _ => {}
            }
        }
        self.tokens.push(Lexeme {
            kind,
            mode: self.mode,
            list: self.list.map(|(mode, _)| mode),
            list_depth: self.list.map_or(0, |(_, depth)| depth),
            range,
        });
        true
    }

    /// The `i`-th non-trivia token, lexing up to it if need be.
    fn get(&mut self, i: usize) -> Option<Lexeme> {
        while self.tokens.len() <= i {
            if !self.lex_next() {
                return None;
            }
        }
        Some(self.tokens[i])
    }

    /// Forgets every token after the first `pos` non-trivia tokens, trivia
    /// included (but those kept after them; see [`Lexer::kept`]), and goes
    /// back to the modes the lexer was in right after them, so that what
    /// follows them is lexed again. The caller may change the modes, then
    /// calls [`Lexer::resume`].
    fn rewind(&mut self, pos: usize) {
        self.tokens.truncate(pos);
        let end = match self.tokens.last() {
            Some(last) => {
                self.mode = last.mode;
                self.list = last.list.map(|mode| (mode, last.list_depth));
                usize::from(last.range.end())
            }
            None => {
                self.list = None;
                0
            }
        };
        let end = end.max(self.kept);
        while self.end > end {
            let token = self.all.pop().expect("tokens cover the text lexed");
            self.end -= usize::from(token.len);
        }
    }

    /// Gets ready to lex on after [`Lexer::rewind`], in the modes set now,
    /// which become the modes recorded after the last token kept, so that
    /// rewinding to it again goes on in them. A name that token is part of
    /// goes on in the mode that applies, unless trivia kept after it end
    /// the name.
    fn resume(&mut self) {
        let mode = self.list.map_or(self.mode, |(mode, _)| mode);
        let (before, end) = match self.tokens.last_mut() {
            Some(last) => {
                last.mode = self.mode;
                last.list = self.list.map(|(mode, _)| mode);
                last.list_depth = self.list.map_or(0, |(_, depth)| depth);
                (
                    Before::after(last.kind, mode),
                    usize::from(last.range.end()),
                )
            }
            None => (Before::default(), 0),
        };
        self.before = match self.all.last() {
            Some(trivia) if self.end > end => Before::after(trivia.kind, mode),
            _ => before,
        };
    }
}

pub(crate) struct Parser<'t> {
    text: &'t str,
    lexer: RefCell<Lexer<'t>>,
    /// The number of non-trivia tokens consumed.
    pos: usize,
    events: Vec<Event>,
    steps: Cell<u32>,
    /// Current nesting of recursive constructs; see [`Parser::enter`].
    depth: u32,
    /// Whether an expression is being parsed; see [`Parser::expression`].
    in_expression: bool,
    /// The lowest `depth` since a token was last consumed; see
    /// [`Parser::leave`].
    shallowest: u32,
    depth_error_reported: bool,
    /// Whether an error has been reported at the end of the input; see
    /// [`Parser::error`].
    eof_error_reported: bool,
    /// The token where an error has been reported last at the start of an
    /// output section on a line of its own; see [`Parser::error`].
    section_line_error: Option<usize>,
    /// Whether the parser is in the address of an output section or
    /// `OVERLAY`, out of any parentheses in it; see
    /// [`Parser::section_address`].
    in_section_address: bool,
    /// Where a name of GNU ld's SCRIPT state starts that the expression
    /// parser reads as one name, its tokens, and whether a `/` goes on with
    /// it; see [`Parser::script_name_at`].
    script_name: Option<(usize, usize, bool)>,
    /// Where a call starts that GNU ld reads in its SCRIPT state; see
    /// [`Parser::script_call_at`].
    script_call: Option<usize>,
    /// Whether the parser is in a section body; see
    /// [`Parser::section_body`].
    in_section_body: bool,
    /// Syntax errors reported during parsing; see [`Parser::push_error`].
    errors: Vec<SyntaxError>,
    /// See [`Parser::note_assignment_read_as_files`].
    assignments_read_as_files: Vec<TextRange>,
}

impl<'t> Parser<'t> {
    /// A parser at the start of `text`, lexing it in [`LexMode::Script`].
    ///
    /// The vectors start as large as scripts most often need, so that they
    /// rarely grow: in real scripts, a token for every 2.5 to 4 bytes, one
    /// that is no trivia for every 4 to 6, and an event for every 1.6 to 2.5.
    pub(crate) fn new(text: &'t str) -> Self {
        Parser {
            text,
            lexer: RefCell::new(Lexer {
                text,
                all: Vec::with_capacity(text.len() / 2),
                end: 0,
                tokens: Vec::with_capacity(text.len() / 4),
                before: Before::default(),
                mode: LexMode::Script,
                list: None,
                kept: 0,
            }),
            pos: 0,
            events: Vec::with_capacity(text.len() * 2 / 3),
            steps: Cell::new(0),
            depth: 0,
            in_expression: false,
            shallowest: 0,
            depth_error_reported: false,
            eof_error_reported: false,
            section_line_error: None,
            in_section_address: false,
            script_name: None,
            script_call: None,
            in_section_body: false,
            errors: Vec::new(),
            assignments_read_as_files: Vec::new(),
        }
    }

    /// Lexes the text from the current token onwards (the trivia before it
    /// included, but those kept by [`Parser::relex_after_trivia`]) in
    /// `mode`, forgetting how it was lexed before. A list being lexed up to
    /// its `)` (see [`Parser::relex_until_close`]) still ends there.
    pub(crate) fn relex(&mut self, mode: LexMode) {
        let lexer = self.lexer.get_mut();
        lexer.rewind(self.pos);
        match &mut lexer.list {
            Some((list_mode, _)) => *list_mode = mode,
            None => lexer.mode = mode,
        }
        lexer.resume();
    }

    /// Like [`Parser::relex`] in [`LexMode::Expression`], where the text
    /// goes on with the name that the last token is part of: GNU ld reads
    /// the `/` of `x/* 2` on with `x`, as the first word of an address.
    pub(crate) fn relex_on_with_name(&mut self) {
        self.relex(LexMode::Expression);
        let lexer = self.lexer.get_mut();
        lexer.before = lexer.before.in_name();
    }

    /// Like [`Parser::relex`], keeping the trivia before the current token
    /// as they are lexed now, for good: the text is lexed in `mode` from
    /// the current token on. GNU ld skips characters that start no token in
    /// the state it is in, and they stay skipped where they start a token
    /// in `mode`, as `|` in a section body does in commands.
    pub(crate) fn relex_after_trivia(&mut self, mode: LexMode) {
        let lexer = self.lexer.get_mut();
        lexer.kept = match lexer.get(self.pos) {
            Some(token) => usize::from(token.range.start()),
            None => lexer.end,
        };
        self.relex(mode);
    }

    /// Lexes the first `len` bytes of the text from the current token on as
    /// characters that start no token, one `ERROR` token (trivia), for
    /// good, and the text after them in the mode the current token is
    /// lexed in. GNU ld skips characters that start no token in the state
    /// it is in, such as `|` where it reads commands, which starts an
    /// operator in expressions.
    pub(crate) fn skip_as_invalid(&mut self, len: usize) {
        let lexer = self.lexer.get_mut();
        let Some(token) = lexer.get(self.pos) else {
            return;
        };
        let start = usize::from(token.range.start());
        debug_assert!(0 < len && start + len <= self.text.len());
        // Rewinding keeps the trivia before the token, up to `start`.
        lexer.kept = start;
        lexer.rewind(self.pos);
        lexer.all.push(Token {
            kind: ERROR,
            len: TextSize::try_from(len).expect("token length fits in u32"),
        });
        lexer.end = start + len;
        lexer.kept = lexer.end;
        lexer.resume();
    }

    /// The mode the current token is lexed in.
    pub(crate) fn lex_mode(&self) -> LexMode {
        let lexer = self.lexer.borrow();
        match self.pos.checked_sub(1) {
            Some(last) => {
                let last = lexer.tokens[last];
                last.list.unwrap_or(last.mode)
            }
            None => lexer.list.map_or(lexer.mode, |(mode, _)| mode),
        }
    }

    /// Like [`Parser::relex`], up to and including the `)` that closes the
    /// list the parser is in, right after its `(`: after that `)`, the
    /// text is lexed in the mode of the enclosing context again. Such lists
    /// do not nest. The list must be ended with [`ListLexing::end`], also
    /// when it is left unclosed.
    pub(crate) fn relex_until_close(&mut self, mode: LexMode) -> ListLexing {
        let lexer = self.lexer.get_mut();
        lexer.rewind(self.pos);
        debug_assert!(lexer.list.is_none(), "lists lexed in a mode do not nest");
        lexer.list = Some((mode, 0));
        lexer.resume();
        ListLexing { start: self.pos }
    }

    /// Enters one level of a recursive construct. Returns `false` (after
    /// reporting it once) when nesting is too deep to recurse further, so
    /// that the nesting the parser recurses through, and that of the tree,
    /// stays bounded. Each link of a `?:` chain enters a level too: the
    /// parser takes a chain in a loop, but each link nests one level deeper
    /// in the tree. Every `true` must be paired with [`Parser::leave`].
    pub(crate) fn enter(&mut self) -> bool {
        // The outermost level of an expression is the expression itself,
        // not nesting; see `Parser::expression`.
        let limit = MAX_DEPTH + u32::from(self.in_expression);
        if self.depth >= limit {
            if !self.depth_error_reported {
                self.depth_error_reported = true;
                self.error("nesting is too deep");
            }
            return false;
        }
        self.depth += 1;
        true
    }

    /// Parses an expression with `parse`. Each of its levels enters one
    /// (see [`Parser::enter`]), the outermost one too; but that one is the
    /// expression itself, as an output section is around `SORT(`, so
    /// the limit allows one more level inside an expression than elsewhere:
    /// [`MAX_DEPTH`] levels of parentheses. No other recursive construct
    /// holds an expression, or is held in one.
    /// GNU ld reads it in its EXPRESSION state, also in a section body, so
    /// that [`Parser::in_section_body`] is `false` in it.
    pub(crate) fn expression(&mut self, parse: impl FnOnce(&mut Self)) {
        let outermost = !self.in_expression;
        self.in_expression = true;
        let body = std::mem::replace(&mut self.in_section_body, false);
        parse(self);
        self.in_section_body = body;
        if outermost {
            self.in_expression = false;
        }
    }

    /// Parses the items of a section body with `parse`. GNU ld reads them
    /// in its WILD state, also the keywords of the commands there, which
    /// [`Parser::in_section_body`] tells.
    pub(crate) fn section_body(&mut self, parse: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.in_section_body, true);
        parse(self);
        self.in_section_body = outer;
    }

    /// Whether the parser is in the items of a section body, out of any
    /// expression in them; see [`Parser::section_body`].
    pub(crate) fn in_section_body(&self) -> bool {
        self.in_section_body
    }

    /// Parses the address of an output section or `OVERLAY` with `parse`.
    /// Out of parentheses, GNU ld reads on through a line break in it, also
    /// into what looks like the start of the next output section, as in
    /// `.a 0x100 +` and `SIZEOF(.x) : {` on the next line: see
    /// [`Parser::in_section_address`].
    pub(crate) fn section_address(&mut self, parse: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.in_section_address, true);
        parse(self);
        self.in_section_address = outer;
    }

    /// Parses what is in the parentheses of an expression with `parse`, as
    /// the arguments of a call: see [`Parser::section_address`].
    pub(crate) fn parenthesized(&mut self, parse: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.in_section_address, false);
        parse(self);
        self.in_section_address = outer;
    }

    /// Whether the parser is in the address of an output section or
    /// `OVERLAY`, out of any parentheses in it; see
    /// [`Parser::section_address`].
    pub(crate) fn in_section_address(&self) -> bool {
        self.in_section_address
    }

    /// Makes the expression parser read the next `len` tokens as one name,
    /// if an operand starts with them: GNU ld reads them as one name of its
    /// SCRIPT state, as it does the first word of an output section's
    /// address, such as `base+0x10` or `x[1]`. They stay lexed as they are,
    /// and the text after them is lexed as an expression, but for the `/`
    /// right after them if `slash`, which goes on with the name (as in
    /// `x/* 2`, which is `x/` times 2).
    pub(crate) fn script_name_at(&mut self, len: usize, slash: bool) {
        self.script_name = Some((self.pos, len, slash));
    }

    /// Makes the expression parser read the name here and the `(` after it
    /// as the start of a call, whatever follows: GNU ld reads `o`, `org`,
    /// `l` and `len` as `ORIGIN` and `LENGTH` in its SCRIPT state, as it
    /// does the first word of an output section's address, so that in
    /// `.text o (NOLOAD) :`, `(NOLOAD)` names a region.
    pub(crate) fn script_call_at(&mut self) {
        self.script_call = Some(self.pos);
    }

    /// Whether [`Parser::script_call_at`] set a call to start here.
    pub(crate) fn at_script_call(&self) -> bool {
        self.script_call == Some(self.pos)
    }

    /// Whether the name that [`Parser::script_name_at`] set starts here.
    pub(crate) fn at_script_name(&self) -> bool {
        self.script_name.is_some_and(|(at, ..)| at == self.pos)
    }

    /// The tokens of the name that [`Parser::script_name_at`] set, if it
    /// starts here, and whether a `/` goes on with it; it is then cleared.
    pub(crate) fn take_script_name(&mut self) -> Option<(usize, bool)> {
        match self.script_name.take() {
            Some((at, len, slash)) if at == self.pos => Some((len, slash)),
            Some(other) if other.0 > self.pos => {
                self.script_name = Some(other);
                None
            }
            _ => None,
        }
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
        // Leaving a level that was open when the last token was consumed is
        // progress, made at most once per level: the levels left unclosed
        // before the same token, thousands of them, each look ahead a few
        // tokens as they end, and that is no loop.
        if self.depth < self.shallowest {
            self.shallowest = self.depth;
            self.steps.set(0);
        }
    }

    /// The events of the parse, every token of the text, the parser errors,
    /// and the ranges given to [`Parser::note_assignment_read_as_files`].
    pub(crate) fn finish(self) -> (Vec<Event>, Vec<Token>, Vec<SyntaxError>, Vec<TextRange>) {
        let mut lexer = self.lexer.into_inner();
        while lexer.lex_next() {}
        (
            self.events,
            lexer.all,
            self.errors,
            self.assignments_read_as_files,
        )
    }

    /// The number of tokens consumed so far.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// How far the parser has got: the tokens consumed, and where the next
    /// one starts, after the trivia before it (trivia kept by
    /// [`Parser::relex_after_trivia`] move it on). See
    /// [`Parser::ensure_progress`].
    pub(crate) fn progress(&self) -> Progress {
        Progress {
            consumed: self.pos,
            next: self.text.len() - self.nth_rest(0).len(),
        }
    }

    /// Makes sure that the parser has got on since `before` (a
    /// [`Parser::progress`]), in a loop that goes on up to what ends it:
    /// each round must consume a token or skip trivia, or the loop would
    /// never end. A round that does neither is a bug, which fails an
    /// assertion in debug builds; in others, the current token is skipped
    /// with an error, so that the loop goes on all the same.
    pub(crate) fn ensure_progress(&mut self, before: Progress) {
        let progress = self.progress();
        debug_assert!(progress > before, "the parser did not get on");
        if progress <= before {
            self.err_and_bump("unexpected token");
        }
    }

    /// The range of the tokens consumed since the parser was at `start`
    /// (a [`Parser::position`]), if any were.
    pub(crate) fn range_since(&self, start: usize) -> Option<TextRange> {
        (start < self.pos)
            .then(|| TextRange::new(self.range(start).start(), self.range(self.pos - 1).end()))
    }

    /// Records `range` as a place where a section body holds what reads as
    /// an assignment in commands, which GNU ld reads as input file names.
    pub(crate) fn note_assignment_read_as_files(&mut self, range: TextRange) {
        self.assignments_read_as_files.push(range);
    }

    /// The kind and range of the `i`-th non-trivia token.
    fn token(&self, i: usize) -> Option<(SyntaxKind, TextRange)> {
        self.lexer
            .borrow_mut()
            .get(i)
            .map(|token| (token.kind, token.range))
    }

    /// Kind of the `n`-th token ahead (`EOF` past the end).
    pub(crate) fn nth(&self, n: usize) -> SyntaxKind {
        let steps = self.steps.get();
        debug_assert!(steps < STEP_LIMIT, "the parser seems stuck");
        self.steps.set(steps + 1);
        self.token(self.pos + n).map_or(EOF, |(kind, _)| kind)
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
        self.token(self.pos + n)
            .map_or("", |(_, range)| &self.text[range])
    }

    /// The text from the start of the `n`-th token ahead to the end of the
    /// input, trivia included (empty past the end).
    pub(crate) fn nth_rest(&self, n: usize) -> &'t str {
        self.token(self.pos + n)
            .map_or("", |(_, range)| &self.text[usize::from(range.start())..])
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

    /// How many tokens from the `n`-th ahead on are of `kinds`, each
    /// written right after the token before it: the rest of a name whose
    /// tokens are glued. A scan that only goes forward ends, however long
    /// the name is, so it counts as one step of lookahead (see
    /// [`STEP_LIMIT`]).
    pub(crate) fn joined_run(&self, n: usize, kinds: &[SyntaxKind]) -> usize {
        self.nth(n);
        let mut len = 0;
        while self
            .token(self.pos + n + len)
            .is_some_and(|(kind, _)| kinds.contains(&kind))
            && self.nth_joined(n + len)
        {
            len += 1;
        }
        len
    }

    /// How many consecutive tokens from the `n`-th ahead on have kind
    /// `kind`, up to `limit`. Counts as one step of lookahead (see
    /// [`STEP_LIMIT`]).
    pub(crate) fn kind_run(&self, n: usize, kind: SyntaxKind, limit: usize) -> usize {
        self.nth(n);
        let mut len = 0;
        while len < limit
            && self
                .token(self.pos + n + len)
                .is_some_and(|(k, _)| k == kind)
        {
            len += 1;
        }
        len
    }

    pub(crate) fn nth_joined(&self, n: usize) -> bool {
        let i = self.pos + n;
        if i == 0 {
            return false;
        }
        let mut lexer = self.lexer.borrow_mut();
        match (lexer.get(i), lexer.get(i - 1)) {
            (Some(cur), Some(prev)) => prev.range.end() == cur.range.start(),
            _ => false,
        }
    }

    /// Whether a line break comes between the `n`-th token ahead and the
    /// token before it (in a comment, too).
    pub(crate) fn nth_on_new_line(&self, n: usize) -> bool {
        let i = self.pos + n;
        if i == 0 {
            return false;
        }
        let mut lexer = self.lexer.borrow_mut();
        match (lexer.get(i), lexer.get(i - 1)) {
            (Some(cur), Some(prev)) => {
                self.text[TextRange::new(prev.range.end(), cur.range.start())].contains('\n')
            }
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
        self.shallowest = self.depth;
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
    /// `*(.text`, is unfinished for the same reason. So is every construct
    /// still open where the next output section starts on a line of its own
    /// (see [`grammar::at_section_line`]), as after `*(.text` at the end of
    /// the line before: only the first error there is kept.
    pub(crate) fn error(&mut self, message: &str) {
        if self.at(EOF) {
            if self.eof_error_reported {
                return;
            }
            self.eof_error_reported = true;
        } else if grammar::at_section_line(self) {
            if self.section_line_error == Some(self.pos) {
                return;
            }
            self.section_line_error = Some(self.pos);
        }
        let offset = self
            .pos
            .checked_sub(1)
            .and_then(|i| self.token(i))
            .map_or(TextSize::from(0), |(_, range)| range.end());
        self.push_error(message, TextRange::empty(offset));
    }

    /// Reports `message` over the next `n` tokens (at least one), without
    /// consuming them.
    pub(crate) fn error_at_next(&mut self, n: usize, message: &str) {
        let last = self.pos + n.max(1) - 1;
        match (self.token(self.pos), self.token(last)) {
            (Some((_, first)), Some((_, last))) => {
                self.push_error(message, TextRange::new(first.start(), last.end()));
            }
            _ => self.error(message),
        }
    }

    /// The text at `range`, which must be in the text parsed.
    pub(crate) fn text_at(&self, range: TextRange) -> &'t str {
        &self.text[range]
    }

    /// Reports an error at the `n`-th token ahead.
    pub(crate) fn error_at_nth(&mut self, n: usize, message: &str) {
        match self.token(self.pos + n) {
            Some((_, range)) => self.push_error(message, range),
            None => self.error(message),
        }
    }

    /// The text of the next `n` tokens (at least one) and what lies
    /// between them (empty past the end).
    pub(crate) fn next_text(&self, n: usize) -> &'t str {
        let last = self.pos + n.max(1) - 1;
        match (self.token(self.pos), self.token(last)) {
            (Some((_, first)), Some((_, last))) => {
                &self.text[TextRange::new(first.start(), last.end())]
            }
            _ => "",
        }
    }

    /// Reports `message` at the current token, without consuming it.
    /// Reports `message` over `range`, text the parser has read already.
    pub(crate) fn error_at_range(&mut self, message: &str, range: TextRange) {
        self.push_error(message, range);
    }

    pub(crate) fn error_at_current(&mut self, message: &str) {
        match self.token(self.pos) {
            Some((_, range)) => self.push_error(message, range),
            None => self.error(message),
        }
    }

    /// Reports the current token as unexpected and wraps it in an `ERROR_NODE`.
    pub(crate) fn err_and_bump(&mut self, message: &str) {
        if self.at(EOF) {
            self.error(message);
            return;
        }
        let range = self.range(self.pos);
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
            let range = TextRange::new(self.range(first).start(), self.range(self.pos - 1).end());
            self.push_error(message, range);
        }
        m.complete(self, ERROR_NODE);
    }

    /// The range of the `i`-th non-trivia token, which has been lexed.
    fn range(&self, i: usize) -> TextRange {
        self.token(i).expect("the token has been lexed").1
    }

    /// Records an error, unless it repeats the previous one: nested blocks
    /// left unclosed before the same token each miss their `}` there, and
    /// one report is enough.
    fn push_error(&mut self, message: &str, range: TextRange) {
        if self
            .errors
            .last()
            .is_some_and(|last| last.range == range && last.message == message)
        {
            return;
        }
        self.errors.push(SyntaxError {
            message: message.to_string(),
            range,
        });
    }

    /// Opens a node at the current position; see [`Marker::complete`].
    pub(crate) fn start(&mut self) -> Marker {
        let pos = self.events.len();
        self.events.push(Event::Start {
            kind: None,
            forward_parent: 0,
        });
        Marker { pos }
    }
}

/// A list lexed in a mode of its own, from [`Parser::relex_until_close`].
#[must_use = "a list lexed in a mode must be ended"]
pub(crate) struct ListLexing {
    /// The number of tokens consumed before the list's contents.
    start: usize,
}

impl ListLexing {
    /// Ends the list where the parser is, after its `)` or where the list
    /// was left unclosed: if the lexer has not left the list's mode right
    /// after the last token consumed, the text from there on is lexed in
    /// the mode of the enclosing context.
    pub(crate) fn end(self, p: &mut Parser) {
        let lexer = p.lexer.get_mut();
        // The `(` before the list was lexed before the list's mode applied.
        let in_list = p.pos == self.start || lexer.tokens[p.pos - 1].list.is_some();
        if in_list {
            lexer.rewind(p.pos);
            lexer.list = None;
            lexer.resume();
        }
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
            debug_assert_eq!(
                *forward_parent, 0,
                "CompletedMarker::precede called more than once"
            );
            *forward_parent = u32::try_from(new.pos).expect("event count fits in u32");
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
pub(crate) fn build_tree(
    text: &str,
    tokens: &[Token],
    events: Vec<Event>,
    errors: Vec<SyntaxError>,
) -> Built {
    let mut sink = Sink {
        text,
        tokens,
        pos: 0,
        offset: TextSize::from(0),
        builder: GreenBuilder::new(),
        errors,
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
                forward_parent: 0,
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
                while next != 0 {
                    let j = next as usize;
                    let Event::Start {
                        kind,
                        forward_parent,
                    } = std::mem::replace(
                        &mut events[j],
                        Event::Start {
                            kind: None,
                            forward_parent: 0,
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
    builder: GreenBuilder<'a>,
    errors: Vec<SyntaxError>,
    invalid_chars: Vec<TextRange>,
}

impl<'a> Sink<'a> {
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
        let text: &'a str = self.text;
        let text = &text[range];
        let unterminated = match kind {
            // A `#` comment ends at the end of the line. (A `"` that no
            // `"` follows starts no token; see `lexer::string`.)
            COMMENT => text.starts_with("/*") && !(text.len() >= 4 && text.ends_with("*/")),
            ERROR => {
                self.invalid_chars.push(range);
                false
            }
            _ => false,
        };
        if unterminated {
            self.errors.push(SyntaxError {
                message: "unterminated comment".to_string(),
                range,
            });
        }
        self.builder.token(kind.into(), text);
        self.pos += 1;
        self.offset = range.end();
    }
}
