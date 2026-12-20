//! Formatting of a whole file.
//!
//! The text inside each block is indented by 4 spaces, with each statement,
//! input section description, memory region and the like on a line of its
//! own and `{` on the line it follows. Binary operators, `=` and the `:` of
//! a section are surrounded by one space, a `,` is followed by one; there
//! is none inside parentheses. At most one blank line is kept, none at the
//! start or end of a block. Comments are kept where they are: a comment on
//! a line of its own stays so, indented like its block, and a comment after
//! code stays on that line; their text is not changed. Where a comment ends
//! a line inside a statement, the statement goes on one level deeper on the
//! next line.
//!
//! Spaces are never added inside names and patterns, nor removed where
//! that would change how the text is read: `foo.o/*c*/` is one pattern, and
//! `a /*c*/` a name and a comment.

use syntax::{SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};

use crate::{Analysis, FileId};

use SyntaxKind::*;

const INDENT: &str = "    ";

/// The text of `file` formatted, or `None` if it has syntax errors. Lines
/// end with `\r\n` if all of those of `file` do, and with `\n` otherwise.
pub fn format(an: &Analysis, file: FileId) -> Option<String> {
    let parse = an.parse(file);
    if !parse.errors().is_empty() {
        return None;
    }
    let mut collector = Collector::default();
    collector.root(&parse.syntax_node());
    let text = an.file_text(file);
    let crlf = text.contains('\n') && text.matches('\n').count() == text.matches("\r\n").count();
    Some(print(&collector.pieces, if crlf { "\r\n" } else { "\n" }))
}

/// Nodes written as they are: names and patterns, whose tokens are read as
/// one word because they are written without spaces between them.
fn is_verbatim(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        NAME | NAME_REF | FILE_PATTERN | SECTION_PATTERN | VERSION_PATTERN
    )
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

/// What is written: a token, or a node written as it is.
enum Code {
    Token(SyntaxToken),
    Node(SyntaxNode),
}

impl Code {
    fn text(&self) -> String {
        match self {
            Code::Token(t) => t.text().to_string(),
            Code::Node(n) => n.text().to_string(),
        }
    }

    fn first_kind(&self) -> SyntaxKind {
        match self {
            Code::Token(t) => t.kind(),
            Code::Node(n) => n.first_token().map_or(EOF, |t| t.kind()),
        }
    }

    fn last_kind(&self) -> SyntaxKind {
        match self {
            Code::Token(t) => t.kind(),
            Code::Node(n) => n.last_token().map_or(EOF, |t| t.kind()),
        }
    }

    fn token(&self) -> Option<&SyntaxToken> {
        match self {
            Code::Token(t) => Some(t),
            Code::Node(_) => None,
        }
    }
}

enum Piece {
    Code {
        code: Code,
        /// Line breaks before it in the input.
        newlines_before: usize,
        /// `Some(depth)` if it starts a line indented `depth` times: the
        /// first token of an item, or the `}` of a block.
        line: Option<usize>,
        /// The indentation of its line if it starts one only because a
        /// comment ends the line before.
        continuation: usize,
    },
    Comment {
        token: SyntaxToken,
        newlines_before: usize,
        /// Its indentation on a line of its own.
        depth: usize,
    },
}

impl Piece {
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
}

/// Reads the tree into pieces in text order, recording where lines must
/// start and how deep they are indented.
#[derive(Default)]
struct Collector {
    pieces: Vec<Piece>,
    /// Line breaks in the whitespace since the last piece.
    newlines: usize,
    /// The indentation of the line that the next code piece starts.
    line: Option<usize>,
}

impl Collector {
    /// The root: the items of a script, or of the block the file is
    /// included in, with no braces around them.
    fn root(&mut self, root: &SyntaxNode) {
        self.items(&mut root.children_with_tokens(), 0, false);
    }

    /// `node`, which starts on a line indented `depth` times.
    fn node(&mut self, node: &SyntaxNode, depth: usize) {
        if is_verbatim(node.kind()) {
            self.code(Code::Node(node.clone()), depth + 1);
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
                _ => self.code(Code::Token(token), depth + 1),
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
                break;
            }
        }
        let first_inside = self.pieces.len();
        if let Some(close) = self.items(&mut children, depth + 1, true) {
            // `{}` stays on one line when there is nothing inside.
            if self.pieces.len() > first_inside {
                self.line = Some(depth);
            }
            self.code(Code::Token(close), depth + 1);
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
                element if after_item && matches!(element.kind(), SEMICOLON | COMMA) => {
                    self.element(element, depth)
                }
                element => {
                    self.line = Some(depth);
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

    fn comment(&mut self, token: SyntaxToken, depth: usize) {
        self.pieces.push(Piece::Comment {
            token,
            newlines_before: std::mem::take(&mut self.newlines),
            depth,
        });
    }

    fn code(&mut self, code: Code, continuation: usize) {
        self.pieces.push(Piece::Code {
            code,
            newlines_before: std::mem::take(&mut self.newlines),
            line: self.line.take(),
            continuation,
        });
    }
}

/// Writes the pieces with the spaces and line breaks between them.
fn print(pieces: &[Piece], newline: &str) -> String {
    let mut out = Printer {
        out: String::new(),
        newline,
        line_has_code: false,
    };
    let mut last_code: Option<&Code> = None;
    for (i, piece) in pieces.iter().enumerate() {
        let prev = i.checked_sub(1).map(|i| &pieces[i]);
        let after_open =
            matches!(prev, Some(Piece::Code { code, .. }) if code.last_kind() == L_CURLY);
        let after_comment = matches!(prev, Some(Piece::Comment { .. }));
        let blank = piece.newlines_before() >= 2 && !after_open;
        match piece {
            Piece::Comment { token, depth, .. } => {
                if prev.is_none() || piece.newlines_before() > 0 {
                    out.start_line(prev.is_some(), blank, *depth);
                } else {
                    out.out.push(' ');
                }
                out.out.push_str(token.text());
            }
            Piece::Code {
                code,
                newlines_before,
                line,
                continuation,
            } => {
                let close = code.first_kind() == R_CURLY;
                match *line {
                    // Code written after a comment that has a line of its
                    // own stays after it.
                    Some(_)
                        if after_comment
                            && !out.line_has_code
                            && *newlines_before == 0
                            && !close =>
                    {
                        out.out.push(' ');
                    }
                    Some(depth) => out.start_line(prev.is_some(), blank && !close, depth),
                    None if after_comment && *newlines_before > 0 => {
                        out.start_line(true, false, *continuation);
                    }
                    None if after_comment => {
                        if !matches!(code.first_kind(), R_PAREN | COMMA | SEMICOLON) {
                            out.out.push(' ');
                        }
                    }
                    None => {
                        if last_code.is_some_and(|last| space_between(last, code)) {
                            out.out.push(' ');
                        }
                    }
                }
                out.out.push_str(&code.text());
                out.line_has_code = true;
                last_code = Some(code);
            }
        }
    }
    if !out.out.is_empty() {
        out.out.push_str(newline);
    }
    out.out
}

struct Printer<'a> {
    out: String,
    newline: &'a str,
    /// Whether code has been written on the current line.
    line_has_code: bool,
}

impl Printer<'_> {
    /// Ends the current line, unless nothing has been written yet, adding
    /// a blank line if `blank`, and indents the next one `depth` times.
    fn start_line(&mut self, after_text: bool, blank: bool, depth: usize) {
        if after_text {
            self.out.push_str(self.newline);
            if blank {
                self.out.push_str(self.newline);
            }
        }
        for _ in 0..depth {
            self.out.push_str(INDENT);
        }
        self.line_has_code = false;
    }
}

/// Whether one space separates `prev` and `next`, written on one line with
/// nothing between them. Written without a space are `(` and what follows
/// it, what precedes `)`, `,`, `;` and an argument list, a prefix operator
/// and its operand, `!` in flags and memory attributes, `global:`, and `>`,
/// `AT>` and `:` before a name. Joining these never changes how the text is
/// read: no operator is made of a bracket or separator and another token,
/// nor of a prefix operator and the first token of an operand (never `=`),
/// and the parser glues none of these tokens to a name or pattern.
fn space_between(prev: &Code, next: &Code) -> bool {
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
            (MINUS | BANG | TILDE, Some(PREFIX_EXPR))
            | (BANG, Some(INPUT_SECTION_FLAGS | MEMORY_ATTRS))
            | (GT, Some(REGION_REF | LMA_REGION_REF))
            | (COLON, Some(PHDR_REF)) => return false,
            _ => {}
        }
    }
    true
}
