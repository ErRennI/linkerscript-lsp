//! Formatting of a whole file.
//!
//! The text inside each block is indented by 4 spaces, with each statement,
//! input section description, memory region and the like on a line of its
//! own and `{` on the line it follows. Binary operators, `=` and the `:` of
//! a section are surrounded by one space, a `,` is followed by one; there
//! is none inside parentheses. At most one blank line is kept, none at the
//! start or end of a block. Comments are kept where they are: a comment on
//! a line of its own stays so, indented like its block, and a comment after
//! code stays on that line; their text is not changed, line endings
//! included. Where a comment ends a line inside a statement, the statement
//! goes on one level deeper on the next line; where that puts the `{` of a
//! block on a line of its own, the items of the block go one level deeper
//! than that line, and its `}` under the `{`. A `#` comment always ends its
//! line, as it runs to the end of the line in the input. Lines end as most
//! line breaks between the tokens of the input do (see [`line_ending`]).
//!
//! Spaces are never added inside names and patterns, nor removed where
//! that would change how the text is read: `foo.o/*c*/` is one pattern, and
//! `a /*c*/` a name and a comment. GNU ld reads names further than this
//! crate's lexer does (see [`NameChars`]): `.text,` and `x=1` are names to
//! ld outside expressions, and `x/y` is a symbol in expressions. Where a
//! character that would continue such a name follows one, the formatter
//! keeps the space between them, or its absence, as written; it only turns
//! a space into a line break or back. So it does after a comment written
//! right after such a name, which ld reads as no comment (see
//! [`Piece::name`]),
//! and after the first word of the address of an output section, which ld
//! reads as a name (see [`Collector::starts_section_address`]). What
//! follows a pattern that ends in `/*`, and a `:` that follows a quoted
//! name, stay right after them where so written: apart, the `/*` would
//! open a comment, and the name and `:` start an output section.

use syntax::{
    ast::{AstNode, CallExpr},
    NodeOrToken, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize,
};

use crate::{Analysis, FileId};

use SyntaxKind::*;

pub(crate) const INDENT: &str = "    ";

/// The text of `file` formatted, or `None` if it has syntax errors or
/// invalid characters (which GNU ld skips like whitespace, and which would
/// be moved or lost), other than a byte order mark at its start, which
/// stays there. Lines end with `\r\n` or `\n`, as most line breaks
/// between the tokens of `file` do, the first of them on a tie.
pub fn format(an: &Analysis, file: FileId) -> Option<String> {
    let parse = an.parse(file);
    let text = an.file_text(file);
    if !parse.errors().is_empty() {
        return None;
    }
    let bom = match parse.invalid_chars() {
        [] => "",
        [range] if range.start() == 0.into() && &text[*range] == "\u{feff}" => &text[*range],
        _ => return None,
    };
    let mut collector = Collector {
        text,
        pieces: Vec::new(),
        newlines: 0,
        line: None,
        one_line: parse.assignments_read_as_files().to_vec(),
        in_expression: false,
        address: None,
    };
    let root = parse.syntax_node();
    collector.root(&root);
    let newline = line_ending(&root);
    Some(format!("{bom}{}", print(&collector.pieces, newline)))
}

/// The line ending of most of the line breaks between the tokens of
/// `root`: `\r\n` or a lone `\n`, the one that comes first on a tie, and
/// `\n` where there is none. A `\r` alone ends no line, for GNU ld (which
/// counts lines by `\n`) as for the lexer. The line breaks in comments and
/// strings are their own, which formatting keeps: counting them would
/// make the formatted text, where blank lines are dropped, end its lines
/// otherwise.
fn line_ending(root: &SyntaxNode) -> &'static str {
    let (mut crlf, mut lf) = (0usize, 0usize);
    let mut first = None;
    // The tokens in text order, read from the green tree, which makes no
    // node or token handle for each.
    let green = root.green();
    let mut stack = vec![green.children()];
    let whitespace = std::iter::from_fn(|| loop {
        match stack.last_mut()?.next() {
            None => {
                stack.pop();
            }
            Some(NodeOrToken::Node(node)) => stack.push(node.children()),
            Some(NodeOrToken::Token(token)) if token.kind() == WHITESPACE.into() => {
                return Some(token);
            }
            Some(NodeOrToken::Token(_)) => {}
        }
    });
    for token in whitespace {
        let text = token.text();
        let both = text.matches("\r\n").count();
        crlf += both;
        lf += text.matches('\n').count() - both;
        if first.is_none() {
            if let Some(i) = text.find('\n') {
                first = Some(text[..i].ends_with('\r'));
            }
        }
    }
    let use_crlf = match crlf.cmp(&lf) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => first == Some(true),
    };
    if use_crlf {
        "\r\n"
    } else {
        "\n"
    }
}

/// Nodes written as they are: names and patterns, whose tokens are read as
/// one word because they are written without spaces between them.
fn is_verbatim(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        NAME | NAME_REF | FILE_PATTERN | SECTION_PATTERN | VERSION_PATTERN
    )
}

/// A `LITERAL` of more than one token, such as the message `/DISCARD/`
/// or `a/2` of an `ASSERT`, which GNU ld reads as one name: it is written
/// as it is.
fn is_glued_literal(node: &SyntaxNode) -> bool {
    node.kind() == LITERAL && node.first_token() != node.last_token()
}

/// Nodes whose `{ }` hold items, each on a line of its own.
fn is_block(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        MEMORY_CMD
            | SECTIONS_CMD
            | PHDRS_CMD
            | VERSION_CMD
            | SECTION_BODY
            | OVERLAY_CMD
            | VERSION_NODE
            | VERSION_EXTERN
    )
}

/// What is written: a token, or a node written as it is, with what is
/// asked of it, found once.
struct Code<'a> {
    element: SyntaxElement,
    /// Its text, a slice of the text of the file.
    text: &'a str,
    range: TextRange,
    /// The kinds of its first and last tokens (`EOF` for none).
    first_kind: SyntaxKind,
    last_kind: SyntaxKind,
}

impl<'a> Code<'a> {
    /// `element` of the tree of `file_text`.
    fn new(element: SyntaxElement, file_text: &'a str) -> Code<'a> {
        let range = element.text_range();
        let (first_kind, last_kind) = match &element {
            NodeOrToken::Token(t) => (t.kind(), t.kind()),
            NodeOrToken::Node(n) => (
                n.first_token().map_or(EOF, |t| t.kind()),
                n.last_token().map_or(EOF, |t| t.kind()),
            ),
        };
        Code {
            element,
            text: &file_text[range],
            range,
            first_kind,
            last_kind,
        }
    }

    fn text(&self) -> &'a str {
        self.text
    }

    fn first_kind(&self) -> SyntaxKind {
        self.first_kind
    }

    fn last_kind(&self) -> SyntaxKind {
        self.last_kind
    }

    fn token(&self) -> Option<&SyntaxToken> {
        self.element.as_token()
    }

    fn range(&self) -> TextRange {
        self.range
    }
}

/// Where the first word of the address of an output section starts, for
/// the address `node` if it is one (a `SECTION_ADDR` of an output section,
/// not of an `OVERLAY`), as in `.text base-2 : {`. See
/// [`Collector::starts_section_address`].
fn section_address_start(node: &SyntaxNode) -> Option<TextSize> {
    if node.parent().is_none_or(|p| p.kind() != OUTPUT_SECTION) {
        return None;
    }
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
        .map(|first| first.text_range().start())
}

/// An expression node. The target of an assignment, the text of `ASCIZ`,
/// and the names after `>`, `AT>` and `:` and of a version node are no
/// expressions to GNU ld.
fn is_expression(node: &SyntaxNode) -> bool {
    match node.kind() {
        BIN_EXPR | PREFIX_EXPR | TERNARY_EXPR | PAREN_EXPR | CALL_EXPR => true,
        LITERAL => node.parent().is_none_or(|p| p.kind() != ASCIZ_CMD),
        NAME_REF | DOT_EXPR => match node.parent() {
            Some(parent) if parent.kind() == ASSIGNMENT => {
                parent.first_child().as_ref() != Some(node)
            }
            Some(parent) => !matches!(
                parent.kind(),
                REGION_REF | LMA_REGION_REF | PHDR_REF | VERSION_NODE
            ),
            None => false,
        },
        _ => false,
    }
}

/// The characters with which GNU ld (2.42, `ldlex.l`) goes on reading a
/// name: a name ends only at a character not in its set.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum NameChars {
    /// A name outside expressions, such as a file or section name, a
    /// pattern, a memory region or the target of an assignment: `.text,`
    /// and `x=1` are names.
    Name,
    /// A symbol in an expression: `x/y` and `./2` are symbols, but `x-1`
    /// is a subtraction.
    Symbol,
}

impl NameChars {
    fn contains(self, c: char) -> bool {
        let others = match self {
            NameChars::Name => "_./\\$~-+:[],=&!<>*?^",
            NameChars::Symbol => "_./\\$~",
        };
        c.is_ascii_alphanumeric() || others.contains(c)
    }
}

/// Tokens that GNU ld reads alone, with or without spaces around them,
/// unless written right after a name that goes on through them: `>`,
/// `AT>` and `:` before a region or segment, `:` of an output section,
/// memory region or overlay, `=` before an origin, length or fill pattern,
/// and `global:` and `local:` (checked with GNU ld 2.42).
fn read_alone(token: &SyntaxToken) -> bool {
    let parent = token.parent().map(|p| p.kind());
    matches!(
        (token.kind(), parent),
        (GT, Some(REGION_REF | LMA_REGION_REF))
            | (IDENT, Some(LMA_REGION_REF | VERSION_SCOPE))
            | (
                COLON,
                Some(PHDR_REF | VERSION_SCOPE | OUTPUT_SECTION | MEMORY_REGION | OVERLAY_CMD)
            )
            | (EQ, Some(ORIGIN_SPEC | LENGTH_SPEC | FILL_EXPR))
    )
}

enum Piece<'a> {
    Code {
        code: Code<'a>,
        /// Line breaks before it in the input.
        newlines_before: usize,
        /// `Some(depth)` if it starts a line indented `depth` times: the
        /// first token of an item, or the `}` of a block.
        line: Option<usize>,
        /// The indentation of its line if it starts one only because a
        /// comment ends the line before.
        continuation: usize,
        /// Whether it is part of an expression.
        in_expression: bool,
        /// The name that GNU ld reads through its end, if any: a character
        /// of this set written right after it would be part of the name.
        name: Option<NameChars>,
        /// Whether it is the `{` or the `}` of a block.
        brace: Option<Brace>,
        /// Whether it stays right after the piece before it, as written,
        /// where they would be read otherwise with a space or a line break
        /// between them.
        joined: bool,
    },
    Comment {
        token: SyntaxToken,
        newlines_before: usize,
        /// Its indentation on a line of its own.
        depth: usize,
        /// The name that GNU ld reads through its end, if it is written
        /// right after a name: ld reads no comment there, but a `/` that
        /// goes on with the name (see [`Piece::name`]).
        name: Option<NameChars>,
        /// Whether it stays right after the piece before it, as written.
        joined: bool,
    },
}

/// The braces of a block, whose items are indented one level deeper than
/// the line of its `{`.
#[derive(Clone, Copy)]
enum Brace {
    /// The `{` of a block whose items are this many levels deep where it
    /// is on the line that the block's item starts.
    Open(usize),
    Close,
}

impl Piece<'_> {
    fn newlines_before(&self) -> usize {
        match self {
            Piece::Code {
                newlines_before, ..
            }
            | Piece::Comment {
                newlines_before, ..
            } => *newlines_before,
        }
    }

    fn range(&self) -> TextRange {
        match self {
            Piece::Code { code, .. } => code.range(),
            Piece::Comment { token, .. } => token.text_range(),
        }
    }

    /// The name that GNU ld reads through the end of the piece, if any: a
    /// character of this set written right after it would be part of the
    /// name. A comment written right after such a name is one for this
    /// crate's lexer where it lexes in another of ld's states than ld (as
    /// in `x-1/*c*/ = 1;`, which is an assignment to `x-1/*c*/` in a
    /// section body and a syntax error at the top level), but none for ld,
    /// whose names go on through `/` in every state: the comment stays
    /// glued to the name, and what follows it is kept glued or apart as
    /// written, as after a name.
    fn name(&self) -> Option<NameChars> {
        match self {
            Piece::Code { name, .. } | Piece::Comment { name, .. } => *name,
        }
    }

    /// Whether ld would read the name of this piece on into `text`
    /// written right after it.
    fn name_goes_on_into(&self, text: &str) -> bool {
        self.name()
            .is_some_and(|name| text.starts_with(|c| name.contains(c)))
    }
}

/// Reads the tree into pieces in text order, recording where lines must
/// start and how deep they are indented.
struct Collector<'a> {
    /// The text of the file, which the tree holds.
    text: &'a str,
    pieces: Vec<Piece<'a>>,
    /// Line breaks in the whitespace since the last piece.
    newlines: usize,
    /// The indentation of the line that the next code piece starts.
    line: Option<usize>,
    /// Runs of items that stay on one line: the file names that GNU ld
    /// reads where an assignment such as `x =1;` was meant.
    one_line: Vec<TextRange>,
    /// Whether the node being read, or a node around it, is an expression,
    /// which GNU ld reads with the rules of expressions: then so is each
    /// piece in it. Kept as the tree is read, so that no piece looks at
    /// the nodes around it, as deep as an expression nests.
    in_expression: bool,
    /// For the innermost `SECTION_ADDR` around the node being read, if any,
    /// where the first word of the address of an output section starts
    /// (see [`section_address_start`]).
    address: Option<Option<TextSize>>,
}

impl<'a> Collector<'a> {
    /// The root: the items of a script, or of the block the file is
    /// included in, with no braces around them.
    fn root(&mut self, root: &SyntaxNode) {
        self.items(&mut root.children_with_tokens(), 0, false);
    }

    /// `node`, which starts on a line indented `depth` times.
    fn node(&mut self, node: &SyntaxNode, depth: usize) {
        let in_expression = self.in_expression;
        self.in_expression = in_expression || is_expression(node);
        let address = self.address;
        if node.kind() == SECTION_ADDR {
            self.address = Some(section_address_start(node));
        }
        self.node_inside(node, depth);
        self.in_expression = in_expression;
        self.address = address;
    }

    /// [`Collector::node`], with the state of the node set.
    fn node_inside(&mut self, node: &SyntaxNode, depth: usize) {
        if is_verbatim(node.kind()) || is_glued_literal(node) {
            self.code(node.clone().into(), depth + 1);
        } else if is_block(node.kind()) {
            self.block(node, depth);
        } else if node.kind() == VERSION_SCOPE {
            self.version_scope(node, depth);
        } else {
            for element in node.children_with_tokens() {
                self.element(element, depth);
            }
        }
    }

    /// An element on a line of an item at `depth`; a comment or token that
    /// starts a line here is indented one level deeper.
    fn element(&mut self, element: SyntaxElement, depth: usize) {
        match element {
            SyntaxElement::Node(node) => self.node(&node, depth),
            SyntaxElement::Token(token) => match token.kind() {
                WHITESPACE => self.whitespace(&token),
                COMMENT => self.comment(token, depth + 1),
                // A byte order mark, which `format` writes first.
                ERROR => {}
                _ => self.code(token.into(), depth + 1),
            },
        }
    }

    /// A block command or body: the part before `{` and after `}` on the
    /// lines of the item at `depth`, the items in between one level deeper.
    fn block(&mut self, node: &SyntaxNode, depth: usize) {
        let mut children = node.children_with_tokens();
        for element in children.by_ref() {
            let open = element.kind() == L_CURLY;
            self.element(element, depth);
            if open {
                self.mark_brace(Brace::Open(depth + 1));
                break;
            }
        }
        let first_inside = self.pieces.len();
        if let Some(close) = self.items(&mut children, depth + 1, true) {
            // `{}` stays on one line when there is nothing inside.
            if self.pieces.len() > first_inside {
                self.line = Some(depth);
            }
            self.code(close.into(), depth + 1);
            self.mark_brace(Brace::Close);
        }
        for element in children {
            self.element(element, depth);
        }
    }

    /// `global:` and the patterns under it, one level deeper; without a
    /// label, only the patterns.
    fn version_scope(&mut self, node: &SyntaxNode, depth: usize) {
        let mut children = node.children_with_tokens();
        let labeled = node
            .children_with_tokens()
            .find(|e| !e.kind().is_trivia())
            .is_some_and(|e| e.kind() == IDENT);
        if !labeled {
            self.items(&mut children, depth, false);
            return;
        }
        for element in children.by_ref() {
            let colon = element.kind() == COLON;
            self.element(element, depth);
            if colon {
                break;
            }
        }
        self.items(&mut children, depth + 1, false);
    }

    /// Items at `depth`, each starting a line, up to the `}` that closes
    /// them if `closed`, which is returned. A `;` or `,` after an item
    /// stays on its line.
    fn items(
        &mut self,
        children: &mut impl Iterator<Item = SyntaxElement>,
        depth: usize,
        closed: bool,
    ) -> Option<SyntaxToken> {
        let mut after_item = false;
        for element in children {
            match element {
                SyntaxElement::Token(token) if closed && token.kind() == R_CURLY => {
                    return Some(token)
                }
                SyntaxElement::Token(token) if token.kind() == WHITESPACE => {
                    self.whitespace(&token)
                }
                SyntaxElement::Token(token) if token.kind() == COMMENT => {
                    self.comment(token, depth)
                }
                // A byte order mark, which `format` writes first.
                SyntaxElement::Token(token) if token.kind() == ERROR => {}
                element if after_item && matches!(element.kind(), SEMICOLON | COMMA) => {
                    self.element(element, depth)
                }
                element => {
                    let start = element.text_range().start();
                    let idx = self.one_line.partition_point(|run| run.end() <= start);
                    let continues_run = self
                        .one_line
                        .get(idx)
                        .is_some_and(|run| run.start() < start && start < run.end());
                    if !continues_run {
                        self.line = Some(depth);
                    }
                    after_item = true;
                    self.element(element, depth);
                }
            }
        }
        None
    }

    fn whitespace(&mut self, token: &SyntaxToken) {
        self.newlines += token.text().matches('\n').count();
    }

    /// Whether `code` starts with a `:` written right after a quoted name,
    /// as the pattern `:KEEP` of `"q":KEEP` in a section body. Written
    /// apart, they would start an output section, which ends a body or a
    /// list of patterns left unclosed; GNU ld reads them alike either way.
    fn colon_after_quoted_name(&self, code: &Code<'_>) -> bool {
        let after_string = matches!(
            self.pieces.last(),
            Some(Piece::Code { code, .. }) if code.last_kind() == STRING
        );
        code.first_kind() == COLON && after_string && self.follows_last_piece(code.range())
    }

    /// Whether `range` starts where the last piece ends.
    fn follows_last_piece(&self, range: TextRange) -> bool {
        self.pieces
            .last()
            .is_some_and(|last| last.range().end() == range.start())
    }

    /// Whether a piece at `range` is written right after one that ends in
    /// `/*`, as the comment after the pattern `d/*` of `d/*#c`. With a
    /// space or a line break after it, that `/*` would open a comment.
    fn after_open_glob(&self, range: TextRange) -> bool {
        let open_glob = matches!(
            self.pieces.last(),
            Some(Piece::Code { code, .. }) if code.text().ends_with("/*")
        );
        open_glob && self.follows_last_piece(range)
    }

    fn comment(&mut self, token: SyntaxToken, depth: usize) {
        let name = self
            .pieces
            .last()
            .filter(|last| last.name_goes_on_into(token.text()))
            .and_then(Piece::name)
            .filter(|_| self.follows_last_piece(token.text_range()));
        let joined = name.is_some() || self.after_open_glob(token.text_range());
        self.pieces.push(Piece::Comment {
            token,
            newlines_before: std::mem::take(&mut self.newlines),
            depth,
            name,
            joined,
        });
    }

    fn code(&mut self, element: SyntaxElement, continuation: usize) {
        let code = Code::new(element, self.text);
        let in_expression = self.in_expression;
        let name = self.name_through(&code, in_expression);
        let joined = self.colon_after_quoted_name(&code) || self.after_open_glob(code.range());
        self.pieces.push(Piece::Code {
            code,
            newlines_before: std::mem::take(&mut self.newlines),
            line: self.line.take(),
            continuation,
            in_expression,
            name,
            brace: None,
            joined,
        });
    }

    /// Marks the code piece just pushed as a brace of a block.
    fn mark_brace(&mut self, brace: Brace) {
        if let Some(Piece::Code { brace: mark, .. }) = self.pieces.last_mut() {
            *mark = Some(brace);
        }
    }

    /// Whether `code`, a piece of the node being read, starts the address
    /// of an output section, as `base` in `.text base-2 : {`. GNU ld reads
    /// this first word before it reads the rest as an expression (it is
    /// the lookahead of its parser), with the rules of names where it
    /// starts with a letter or one of `_ . $ \ / ~`: `base-2`, `~b-2` and
    /// `$1000-2` are symbols there, and `base:` a name. A number, or an
    /// operator such as the `+` of `+0x10`, is read alike either way
    /// (checked with GNU ld 2.42).
    fn starts_section_address(&self, code: &Code<'_>) -> bool {
        self.address
            .flatten()
            .is_some_and(|start| start == code.range().start())
    }

    /// The name that GNU ld reads through the end of `code`, which is to be
    /// pushed after the pieces so far.
    fn name_through(&self, code: &Code<'_>, in_expression: bool) -> Option<NameChars> {
        let text = code.text();
        let (first, last) = (text.chars().next()?, text.chars().last()?);
        // Written right after a name that goes on through it.
        if let Some(name) = self.pieces.last().and_then(Piece::name) {
            if self.follows_last_piece(code.range()) && text.chars().all(|c| name.contains(c)) {
                return Some(name);
            }
        }
        let last_code = self.pieces.iter().rev().find_map(|piece| match piece {
            Piece::Code { in_expression, .. } => Some(*in_expression),
            Piece::Comment { .. } => None,
        });
        // The first word of an output section's address, if ld reads it as
        // a name.
        let address_name = || {
            (first.is_ascii_alphabetic() || "_.$\\/~".contains(first))
                && self.starts_section_address(code)
        };
        if in_expression && !address_name() && !script_name_argument(code) {
            // A symbol starts with a letter, `_`, `.`, `\` or `$`.
            let starts_symbol = first.is_ascii_alphabetic() || "_.\\$".contains(first);
            return (starts_symbol && NameChars::Symbol.contains(last))
                .then_some(NameChars::Symbol);
        }
        // ld reads the token after an expression with the rules of
        // expressions, so a `,` or `:` there is read alone.
        let after_expression = last_code == Some(true);
        if (after_expression && matches!(code.first_kind(), COMMA | COLON))
            || code.token().is_some_and(read_alone)
        {
            return None;
        }
        NameChars::Name.contains(last).then_some(NameChars::Name)
    }
}

/// Whether `code` is in the first argument of `ADDR`, `SEGMENT_START` and
/// the other functions whose name argument GNU ld reads as it reads names
/// in commands, where `text,` and `.,` are one name (see `syntax`'s
/// grammar).
fn script_name_argument(code: &Code<'_>) -> bool {
    let name = match &code.element {
        NodeOrToken::Token(token) => token.parent(),
        NodeOrToken::Node(node) => Some(node.clone()),
    };
    let Some(name) = name else {
        return false;
    };
    let Some(list) = name
        .parent()
        .filter(|_| matches!(name.kind(), NAME_REF | DOT_EXPR))
    else {
        return false;
    };
    let Some(call) = list.parent().and_then(CallExpr::cast) else {
        return false;
    };
    let func = call.func_name();
    (func == "SEGMENT_START" || crate::model::name_arg_kind(&func).is_some())
        && list.first_child().as_ref() == Some(&name)
}

/// Writes the pieces with the spaces and line breaks between them.
fn print(pieces: &[Piece<'_>], newline: &str) -> String {
    let mut out = Printer {
        out: String::new(),
        newline,
        line_has_code: false,
        line_depth: 0,
        deeper: Vec::new(),
    };
    let mut last_code: Option<&Code<'_>> = None;
    for (i, piece) in pieces.iter().enumerate() {
        let prev = i.checked_sub(1).map(|i| &pieces[i]);
        let after_open =
            matches!(prev, Some(Piece::Code { code, .. }) if code.last_kind() == L_CURLY);
        let after_comment = matches!(prev, Some(Piece::Comment { .. }));
        let blank = piece.newlines_before() >= 2 && !after_open;
        match piece {
            Piece::Comment {
                token,
                depth,
                joined,
                ..
            } => {
                if prev.is_none() || piece.newlines_before() > 0 {
                    out.start_line(prev.is_some(), blank, *depth);
                } else if !joined {
                    out.out.push(' ');
                }
                out.out.push_str(comment_text(token));
            }
            Piece::Code {
                code,
                newlines_before,
                line,
                continuation,
                brace,
                joined,
                ..
            } => {
                let close = code.first_kind() == R_CURLY;
                // `Some(joined)` where GNU ld would read a name of the
                // previous piece on into this one if they were joined:
                // then they stay joined, or apart, as written.
                let kept = prev
                    .filter(|prev| prev.name_goes_on_into(code.text()))
                    .map(|prev| prev.range().end() == code.range().start());
                match (*line, kept) {
                    _ if *joined => {}
                    (_, Some(true)) => {}
                    // Code written after a comment that has a line of its
                    // own stays after it.
                    (Some(_), _)
                        if after_comment
                            && !out.line_has_code
                            && *newlines_before == 0
                            && !close =>
                    {
                        out.out.push(' ');
                    }
                    (Some(depth), _) => out.start_line(prev.is_some(), blank && !close, depth),
                    (None, Some(false)) => out.out.push(' '),
                    (None, None) if after_comment && *newlines_before > 0 => {
                        out.start_line(true, false, *continuation);
                    }
                    (None, None) if after_comment => {
                        if !matches!(code.first_kind(), R_PAREN | COMMA | SEMICOLON) {
                            out.out.push(' ');
                        }
                    }
                    (None, None) => {
                        if last_code.is_some_and(|last| space_between(last, code)) {
                            out.out.push(' ');
                        }
                    }
                }
                out.out.push_str(code.text());
                out.line_has_code = true;
                last_code = Some(code);
                match brace {
                    // The items go one level deeper than the line of `{`,
                    // which a comment may have put on a line of its own.
                    Some(Brace::Open(depth)) => {
                        let deeper = (out.line_depth + 1).saturating_sub(*depth);
                        out.deeper.push(deeper);
                    }
                    Some(Brace::Close) => {
                        out.deeper.pop();
                    }
                    None => {}
                }
            }
        }
    }
    if !out.out.is_empty() {
        out.out.push_str(newline);
    }
    out.out
}

/// The text of a comment as written. A `#` comment is written without the
/// `\r`s that end it, as in `\r\r\n`, which belong to the end of its line:
/// written before a `\n`, the last of them would end the line instead.
fn comment_text(token: &SyntaxToken) -> &str {
    let text = token.text();
    if text.starts_with('#') {
        text.trim_end_matches('\r')
    } else {
        text
    }
}

struct Printer<'a> {
    out: String,
    newline: &'a str,
    /// Whether code has been written on the current line.
    line_has_code: bool,
    /// How many levels the current line is indented.
    line_depth: usize,
    /// For each block being written, how many levels deeper than their
    /// depth its lines are indented, because a comment put its `{` on a
    /// line of its own.
    deeper: Vec<usize>,
}

impl Printer<'_> {
    /// Ends the current line, unless nothing has been written yet, adding
    /// a blank line if `blank`, and indents the next one `depth` times,
    /// and as many more as the blocks it is in are indented deeper.
    fn start_line(&mut self, after_text: bool, blank: bool, depth: usize) {
        if after_text {
            self.out.push_str(self.newline);
            if blank {
                self.out.push_str(self.newline);
            }
        }
        self.line_depth = depth + self.deeper.last().copied().unwrap_or(0);
        for _ in 0..self.line_depth {
            self.out.push_str(INDENT);
        }
        self.line_has_code = false;
    }
}

/// Whether one space separates `prev` and `next`, written on one line with
/// nothing between them, where GNU ld would not read a name of `prev` on
/// into `next` (that case keeps the spacing as written; see `print`).
/// Written without a space are `(` and what follows it, what precedes `)`,
/// `,`, `;` and an argument list, a prefix operator and its operand, `!` in
/// flags and memory attributes, `global:`, and `>`, `AT>` and `:` before a
/// name. Joining these does not change how this crate's lexer and parser
/// read the text: no operator is made of a bracket or separator and another
/// token, nor of a prefix operator and the first token of an operand
/// (never `=`), and the parser glues none of these tokens to a name.
fn space_between(prev: &Code<'_>, next: &Code<'_>) -> bool {
    let (after, before) = (prev.last_kind(), next.first_kind());
    if matches!(before, R_PAREN | COMMA | SEMICOLON) || after == L_PAREN {
        return false;
    }
    if after == L_CURLY && before == R_CURLY {
        return false;
    }
    if let Some(next) = next.token() {
        let parent = next.parent();
        match (before, parent.as_ref().map(|p| p.kind())) {
            // `ALIGN(4)`, `ENTRY(main)`, `*(.text)`, `SORT(*)(.text)`.
            (L_PAREN, Some(ARG_LIST | SECTION_PATTERN_LIST)) => return false,
            // `KEEP(...)`, `PROVIDE(...)`, `AT(...)` and the like, where
            // the keyword and `(` are tokens of the same node.
            (L_PAREN, _) if after == IDENT && prev.token().and_then(|t| t.parent()) == parent => {
                return false
            }
            // `(rw!x)`, `global:`, `AT>region`.
            (BANG, Some(MEMORY_ATTRS))
            | (COLON, Some(VERSION_SCOPE))
            | (GT, Some(LMA_REGION_REF)) => return false,
            _ => {}
        }
    }
    if let Some(prev) = prev.token() {
        match (after, prev.parent().map(|p| p.kind())) {
            // `-x`, `!x`, `~x`; `!SHF_WRITE`, `(rw!x)`; `>region`,
            // `AT>region`, `:phdr`.
            (MINUS | PLUS | BANG | TILDE, Some(PREFIX_EXPR))
            | (BANG, Some(INPUT_SECTION_FLAGS | MEMORY_ATTRS))
            | (GT, Some(REGION_REF | LMA_REGION_REF))
            | (COLON, Some(PHDR_REF)) => return false,
            _ => {}
        }
    }
    true
}
