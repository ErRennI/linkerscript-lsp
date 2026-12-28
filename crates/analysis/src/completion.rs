//! Completion candidates at a cursor position: keywords for the block the
//! cursor is in, and the names defined in the file's include closure where
//! one is expected.
//!
//! The context is read from the last token before the cursor and its
//! ancestors in the syntax tree, as the parser left them for half-typed
//! text (with error nodes, unclosed blocks and the end of the file).

use std::collections::HashSet;

use syntax::ast::{Assignment, AstNode, CallExpr, RegionAlias};
use syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use crate::code_actions::is_bare_name;
use crate::docs::{self, DocKind};
use crate::model::name_arg_kind;
use crate::tree::left_token_at;
use crate::workspace::BLOCK_STATEMENTS;
use crate::{Analysis, DefKind, FileId, FragmentKind, TextRange, TextSize};

use SyntaxKind::*;

/// What a [`CompletionItem`] stands for.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Keyword,
    Function,
    Region,
    Section,
    Symbol,
    Phdr,
    Snippet,
}

/// A candidate to insert at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// What the item is shown and filtered as: a keyword, or a name
    /// without the quotes it may need.
    pub label: String,
    pub kind: CompletionKind,
    /// A short description, such as the signature of a keyword.
    pub detail: Option<String>,
    /// What to insert instead of the label, in LSP snippet syntax (`$1`,
    /// `${1:name}`, `$0`); `None` to insert the label.
    pub insert_snippet: Option<String>,
}

const MEMORY_SNIPPET: &str =
    "MEMORY\n{\n\t${1:FLASH} (rx) : ORIGIN = ${2:0x08000000}, LENGTH = ${3:512K}\n}";
const SECTIONS_SNIPPET: &str = "SECTIONS\n{\n\t$0\n}";
const INPUT_SECTION_SNIPPET: &str = "*(${1:.text*})";

/// Commands of the top level, besides `MEMORY` and `SECTIONS`, which are
/// offered as snippets.
const TOP_LEVEL_KEYWORDS: &[&str] = &[
    "ENTRY",
    "INCLUDE",
    "INPUT",
    "GROUP",
    "OUTPUT",
    "SEARCH_DIR",
    "STARTUP",
    "OUTPUT_FORMAT",
    "OUTPUT_ARCH",
    "TARGET",
    "REGION_ALIAS",
    "EXTERN",
    "FORCE_COMMON_ALLOCATION",
    "INHIBIT_COMMON_ALLOCATION",
    "FORCE_GROUP_ALLOCATION",
    "INSERT",
    "NOCROSSREFS",
    "NOCROSSREFS_TO",
    "LD_FEATURE",
    "PHDRS",
    "VERSION",
    "PROVIDE",
    "PROVIDE_HIDDEN",
    "HIDDEN",
    "ASSERT",
];

/// Keywords directly in `SECTIONS`, besides the statements.
const SECTIONS_KEYWORDS: &[&str] = &["OVERLAY", "/DISCARD/", "ENTRY"];

/// Keywords of output section bodies, besides the statements.
const BODY_KEYWORDS: &[&str] = &[
    "KEEP",
    "SORT",
    "SORT_BY_NAME",
    "SORT_BY_ALIGNMENT",
    "SORT_BY_INIT_PRIORITY",
    "SORT_NONE",
    "REVERSE",
    "EXCLUDE_FILE",
    "INPUT_SECTION_FLAGS",
    "BYTE",
    "SHORT",
    "LONG",
    "QUAD",
    "SQUAD",
    "FILL",
    "CREATE_OBJECT_SYMBOLS",
    "CONSTRUCTORS",
    "ASCIZ",
    "LINKER_VERSION",
];

/// Section types offered in the parentheses after an output section name.
const SECTION_TYPES: &[&str] = &[
    "NOLOAD", "DSECT", "COPY", "INFO", "OVERLAY", "READONLY", "TYPE",
];

/// The names `CONSTANT(...)` takes.
pub(crate) const CONSTANT_NAMES: &[&str] = &["MAXPAGESIZE", "COMMONPAGESIZE"];

/// Tokens that can end an item of a block, such as `;` or the `)` of
/// `KEEP(...)`, as opposed to tokens that something must follow, such as
/// `:` or `=`.
const ITEM_END: &[SyntaxKind] = &[
    SEMICOLON, COMMA, R_CURLY, R_PAREN, R_BRACK, IDENT, NUMBER, STRING, STAR, QUESTION,
];

/// What may be written at the cursor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Context {
    /// A command at the top level of a script.
    TopLevel,
    /// An item directly in `SECTIONS`.
    SectionsItem,
    /// An item of an output section body.
    BodyItem,
    Region,
    Section,
    Symbol,
    Phdr,
    /// A section type, as in `.bss (NOLOAD) :`.
    SectionType,
    /// An operand of an expression.
    Expr,
    /// The name in `CONSTANT(...)`.
    ConstantName,
}

/// The name being typed at `offset` in `file`, which an accepted item
/// replaces: all of the name, as GNU ld reads it there, that holds the
/// character before `offset`, so that no part of it or of its quotes is
/// left over. So `RAM-` is one name after `>`, but not in an expression,
/// where `y/` is one. It stays within the line of `offset` (as LSP asks of
/// a completion edit), and is empty at `offset` without a name.
pub fn completion_word(an: &Analysis, file: FileId, offset: TextSize) -> TextRange {
    let text = an.file_text(file);
    let at = usize::from(offset);
    if at > text.len() || !text.is_char_boundary(at) {
        let mut clamped = at.min(text.len());
        while !text.is_char_boundary(clamped) {
            clamped -= 1;
        }
        return TextRange::empty(TextSize::from(clamped as u32));
    }
    let line_start = text[..at].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let line_end = text[at..].find(['\n', '\r']).map_or(text.len(), |i| at + i);
    // Offsets of the text fit in `u32`, as those of the name do.
    let (line_start, line_end) = (
        TextSize::from(line_start as u32),
        TextSize::from(line_end as u32),
    );
    // A string being typed: from its `"` to the end of the line.
    if let Some(quote) = open_quote_on_line(an, file, offset) {
        return TextRange::new(quote, line_end.max(offset));
    }
    let root = an.parse(file).syntax_node();
    let Some(name) = Name::at(&root, offset) else {
        return TextRange::empty(offset);
    };
    let range = name.range();
    TextRange::new(
        range.start().max(line_start),
        range.end().min(line_end).max(offset),
    )
}

/// The start of the `"` before `offset` on its line that no `"` follows in
/// the file, if there is one: a string being typed. ld skips such a `"`,
/// and the parser does (see [`syntax::Parse::invalid_chars`]), but what
/// follows it on its line is taken to be in the string, where nothing is
/// completed. (There is one such `"` at most, the last of the file.)
fn open_quote_on_line(an: &Analysis, file: FileId, offset: TextSize) -> Option<TextSize> {
    let text = an.file_text(file);
    let at = usize::from(offset);
    if at > text.len() || !text.is_char_boundary(at) {
        return None;
    }
    let quote = an
        .parse(file)
        .invalid_chars()
        .iter()
        .find(|range| text[**range].starts_with('"'))?
        .start();
    let between = &text[usize::from(quote)..usize::from(offset.max(quote))];
    (quote < offset && !between.contains(['\n', '\r'])).then_some(quote)
}

/// A name as GNU ld reads it where it is written: its first and last
/// tokens. The parser has joined them in the lexer mode of that place,
/// into a name or pattern node.
struct Name {
    first: SyntaxToken,
    last: SyntaxToken,
}

impl Name {
    /// The name that holds the character before `offset`. A word that is
    /// part of no name node, such as a keyword, counts as a name.
    fn at(root: &SyntaxNode, offset: TextSize) -> Option<Name> {
        if offset == TextSize::from(0) || offset > root.text_range().end() {
            return None;
        }
        let token = left_token_at(root, offset)?;
        if token.kind().is_trivia() {
            return None;
        }
        let parent = token.parent()?;
        if matches!(
            parent.kind(),
            NAME | NAME_REF | FILE_PATTERN | SECTION_PATTERN
        ) {
            return Some(Name {
                first: parent.first_token()?,
                last: parent.last_token()?,
            });
        }
        matches!(token.kind(), IDENT | STRING).then(|| Name {
            first: token.clone(),
            last: token,
        })
    }

    fn range(&self) -> TextRange {
        TextRange::new(
            self.first.text_range().start(),
            self.last.text_range().end(),
        )
    }
}

/// The completion candidates at `offset` in `file`, deduplicated and
/// sorted by label. Empty inside a comment, a string or a number, and
/// where nothing is known to fit.
pub fn completions(an: &Analysis, file: FileId, offset: TextSize) -> Vec<CompletionItem> {
    let text = an.file_text(file);
    let at = usize::from(offset);
    if at > text.len() || !text.is_char_boundary(at) {
        return Vec::new();
    }
    if open_quote_on_line(an, file, offset).is_some() {
        return Vec::new();
    }
    let root = an.parse(file).syntax_node();
    let Some(cursor) = Cursor::at(&root, offset) else {
        return Vec::new();
    };
    let Some(context) = context(&cursor, &root, an.fragment_kind(file)) else {
        return Vec::new();
    };
    let names = |kind: DefKind, item_kind: CompletionKind| -> Vec<CompletionItem> {
        an.model(file)
            .defs()
            .iter()
            .filter(|d| d.kind == kind && !(kind == DefKind::Section && d.name == "/DISCARD/"))
            .map(|d| name_item(kind, item_kind, &d.name))
            .collect()
    };
    let items = match context {
        Context::TopLevel => {
            let mut items = keywords(TOP_LEVEL_KEYWORDS);
            items.push(snippet("MEMORY", MEMORY_SNIPPET));
            items.push(snippet("SECTIONS", SECTIONS_SNIPPET));
            items
        }
        Context::SectionsItem => [keywords(SECTIONS_KEYWORDS), keywords(BLOCK_STATEMENTS)].concat(),
        Context::BodyItem => {
            let mut items = [keywords(BODY_KEYWORDS), keywords(BLOCK_STATEMENTS)].concat();
            items.push(CompletionItem {
                label: "*(...)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("input section description".to_string()),
                insert_snippet: Some(INPUT_SECTION_SNIPPET.to_string()),
            });
            items
        }
        Context::Region => {
            let self_alias = cursor
                .prev
                .as_ref()
                .and_then(|t| t.parent_ancestors().find(|n| n.kind() == REGION_ALIAS_CMD))
                .and_then(RegionAlias::cast)
                .and_then(|a| a.alias())
                .map(|n| n.text());
            let mut items = names(DefKind::Region, CompletionKind::Region);
            if let Some(alias) = self_alias {
                items.retain(|i| i.label != alias);
            }
            items
        }
        Context::Section => names(DefKind::Section, CompletionKind::Section),
        Context::Symbol => names(DefKind::Symbol, CompletionKind::Symbol),
        Context::Phdr => names(DefKind::Phdr, CompletionKind::Phdr),
        Context::SectionType => keywords(SECTION_TYPES),
        Context::Expr => {
            let mut items: Vec<_> = docs::all()
                .iter()
                .filter(|d| d.kind == DocKind::Function)
                .map(|d| CompletionItem {
                    label: d.name.to_string(),
                    kind: CompletionKind::Function,
                    detail: Some(d.signature.to_string()),
                    insert_snippet: None,
                })
                .collect();
            items.push(CompletionItem {
                label: ".".to_string(),
                kind: CompletionKind::Symbol,
                detail: Some("location counter".to_string()),
                insert_snippet: None,
            });
            items.extend(names(DefKind::Symbol, CompletionKind::Symbol));
            items
        }
        Context::ConstantName => keywords(CONSTANT_NAMES),
    };
    let mut items = dedup_and_sort(items);
    // In an expression, ld reads on through a `/` or `~` written right
    // after a name: `y/` is no division, and only what completes that name
    // is offered. (In a quoted name, as `"y/z"`, they are no such thing.)
    if context == Context::Expr {
        let typed =
            &an.file_text(file)[TextRange::new(completion_word(an, file, offset).start(), offset)];
        if typed.contains(['/', '~']) && !typed.starts_with('"') {
            items.retain(|i| i.label.starts_with(typed));
        }
    }
    items
}

/// The tokens around the cursor.
struct Cursor {
    offset: TextSize,
    /// The name being typed, which the cursor is in or right after.
    word: Option<Name>,
    /// The last token before the word, or before the cursor without one,
    /// trivia skipped.
    prev: Option<SyntaxToken>,
}

impl Cursor {
    /// `None` inside a comment, a string or a number, where nothing is
    /// completed.
    fn at(root: &SyntaxNode, offset: TextSize) -> Option<Cursor> {
        if offset > root.text_range().end() {
            return None;
        }
        // The token holding the character before the cursor.
        let left = if offset == TextSize::from(0) {
            None
        } else {
            left_token_at(root, offset)
        };
        if let Some(token) = &left {
            if matches!(token.kind(), COMMENT | STRING) && is_inside(token, offset) {
                return None;
            }
        }
        let word = Name::at(root, offset);
        let before = match &word {
            Some(name) => name.first.prev_token(),
            // A number that is no part of a name.
            None if left.as_ref().is_some_and(|t| t.kind() == NUMBER) => return None,
            None => left,
        };
        Some(Cursor {
            offset,
            word,
            prev: skip_trivia(before, SyntaxToken::prev_token),
        })
    }

    /// The first token after the cursor and the word, trivia skipped.
    fn next(&self) -> Option<SyntaxToken> {
        let from = self
            .word
            .as_ref()
            .map(|name| &name.last)
            .or(self.prev.as_ref())?;
        skip_trivia(from.next_token(), SyntaxToken::next_token)
    }
}

/// Whether the cursor at `offset` is inside `token`, which holds the
/// character before it: before its end, or at the end of a comment left
/// unclosed. A `#` comment is closed only by the end of its line, which is
/// not part of it. (A string is always closed; see [`open_quote_on_line`].)
pub(crate) fn is_inside(token: &SyntaxToken, offset: TextSize) -> bool {
    let text = token.text();
    let closed = match token.kind() {
        COMMENT => text.starts_with("/*") && text.len() >= 4 && text.ends_with("*/"),
        _ => true,
    };
    offset < token.text_range().end() || !closed
}

/// `token`, or the first token that is no trivia in the direction of `step`.
fn skip_trivia(
    mut token: Option<SyntaxToken>,
    step: fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> Option<SyntaxToken> {
    while let Some(t) = &token {
        if !t.kind().is_trivia() {
            break;
        }
        token = step(t);
    }
    token
}

fn context(cursor: &Cursor, root: &SyntaxNode, fragment: FragmentKind) -> Option<Context> {
    let Some(prev) = &cursor.prev else {
        return block_items(root, fragment);
    };
    let parent = prev.parent()?;
    match (prev.kind(), parent.kind()) {
        (GT, REGION_REF | LMA_REGION_REF) => return Some(Context::Region),
        (COLON, PHDR_REF) => return Some(Context::Phdr),
        (L_PAREN, SECTION_TYPE) => return Some(Context::SectionType),
        (L_PAREN, PAREN_EXPR) if starts_section_address(&parent) => {
            return Some(Context::SectionType)
        }
        (IDENT, INSERT_CMD) if matches!(prev.text(), "AFTER" | "BEFORE") => {
            return Some(Context::Section)
        }
        _ => {}
    }
    if parent.kind() == NAME {
        if let Some(list) = parent.parent().filter(|n| n.kind() == ARG_LIST) {
            if let Some(cmd) = list.parent().filter(|n| n.kind() == COMMAND) {
                if let Some(kw) = cmd.first_token() {
                    match kw.text() {
                        "EXTERN" => return Some(Context::Symbol),
                        "NOCROSSREFS" | "NOCROSSREFS_TO" => return Some(Context::Section),
                        _ => {}
                    }
                }
            }
        }
    }
    if let Some(context) = operand_context(prev, &parent) {
        return Some(context);
    }
    let block = prev
        .parent_ancestors()
        .find(|n| encloses(n, cursor.offset))?;
    let context = block_items(&block, fragment)?;
    at_item_start(&block, prev, cursor).then_some(context)
}

/// Whether `paren`, a parenthesized expression, starts the address of an
/// output section, as in `.bss (`, where a section type such as
/// `(NOLOAD)` is more likely being typed.
fn starts_section_address(paren: &SyntaxNode) -> bool {
    paren.parent().is_some_and(|addr| {
        addr.kind() == SECTION_ADDR
            && addr.first_child().as_ref() == Some(paren)
            && addr.parent().is_some_and(|s| s.kind() == OUTPUT_SECTION)
    })
}

/// The context after `prev`, a token of `parent`, if an operand of an
/// expression follows it, as after `=`, `+` or the `(` of `ALIGN(`.
fn operand_context(prev: &SyntaxToken, parent: &SyntaxNode) -> Option<Context> {
    let kind = prev.kind();
    let is_operand = match parent.kind() {
        ASSIGNMENT => Assignment::cast(parent.clone())
            .and_then(|a| a.op())
            .is_some_and(|op| op == *prev),
        ORIGIN_SPEC | LENGTH_SPEC | FILL_EXPR => kind == EQ,
        // Their only tokens are operators.
        BIN_EXPR | PREFIX_EXPR => true,
        TERNARY_EXPR => matches!(kind, QUESTION | COLON),
        PAREN_EXPR | AT_LMA | ALIGN_SPEC | SUBALIGN_SPEC | DATA_CMD | FILL_CMD => kind == L_PAREN,
        ARG_LIST if matches!(kind, L_PAREN | COMMA) => return argument_context(prev, parent),
        _ => false,
    };
    is_operand.then_some(Context::Expr)
}

/// The context after `prev`, the `(` or a `,` of the argument list `list`.
fn argument_context(prev: &SyntaxToken, list: &SyntaxNode) -> Option<Context> {
    let owner = list.parent()?;
    let idx = list
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == COMMA && t.text_range().end() <= prev.text_range().end())
        .count();
    match owner.kind() {
        CALL_EXPR => {
            let func = CallExpr::cast(owner)?.func_name();
            match name_arg_kind(&func) {
                Some(DefKind::Region) => (idx == 0).then_some(Context::Region),
                Some(_) => (idx == 0).then_some(Context::Section),
                None => match func.as_str() {
                    "CONSTANT" => (idx == 0).then_some(Context::ConstantName),
                    "DEFINED" => (idx == 0).then_some(Context::Symbol),
                    "SEGMENT_START" => (idx == 1).then_some(Context::Expr),
                    // The message of `ASSERT(exp, message)`.
                    "ASSERT" => (idx == 0).then_some(Context::Expr),
                    _ => {
                        let max_args = docs::lookup(&func).map_or(u8::MAX, |d| d.max_args);
                        (idx < usize::from(max_args)).then_some(Context::Expr)
                    }
                },
            }
        }
        ASSERT_CMD => (idx == 0).then_some(Context::Expr),
        REGION_ALIAS_CMD => (idx == 1).then_some(Context::Region),
        COMMAND => match owner.first_token()?.text() {
            "ENTRY" => (idx == 0).then_some(Context::Symbol),
            "EXTERN" => Some(Context::Symbol),
            "NOCROSSREFS" | "NOCROSSREFS_TO" => Some(Context::Section),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `node` is a block whose items the cursor at `offset` is among:
/// the root, or a block whose `{` is before the cursor and whose `}`, if
/// any, is not.
fn encloses(node: &SyntaxNode, offset: TextSize) -> bool {
    match node.kind() {
        SCRIPT => true,
        SECTIONS_CMD | SECTION_BODY | MEMORY_CMD | PHDRS_CMD | VERSION_CMD | OVERLAY_CMD => {
            let before =
                |kind| child_token(node, kind).is_some_and(|t| t.text_range().end() <= offset);
            before(L_CURLY) && !before(R_CURLY)
        }
        _ => false,
    }
}

/// What may start an item of `block`; `None` for blocks whose items are
/// not completed (`MEMORY`, `PHDRS`, `VERSION`, `OVERLAY`).
fn block_items(block: &SyntaxNode, fragment: FragmentKind) -> Option<Context> {
    match block.kind() {
        SCRIPT => match fragment {
            FragmentKind::Script => Some(Context::TopLevel),
            FragmentKind::MemoryBody => None,
            FragmentKind::SectionsBody => Some(Context::SectionsItem),
            FragmentKind::OutputSectionBody => Some(Context::BodyItem),
        },
        SECTIONS_CMD => Some(Context::SectionsItem),
        SECTION_BODY => Some(Context::BodyItem),
        _ => None,
    }
}

/// Whether a new item of `block` may start at the cursor, `prev` being
/// the last token before it in `block`: after the block's `{`, a `;`, or
/// the end of a finished item.
fn at_item_start(block: &SyntaxNode, prev: &SyntaxToken, cursor: &Cursor) -> bool {
    if prev.parent().as_ref() == Some(block) {
        return matches!(prev.kind(), L_CURLY | SEMICOLON | COMMA);
    }
    let Some(item) = prev
        .parent_ancestors()
        .find(|n| n.parent().as_ref() == Some(block))
    else {
        return false;
    };
    // The item may go on after the cursor, or be what is being typed.
    let in_item = |t: &SyntaxToken| t.parent_ancestors().any(|n| n == item);
    let goes_on = cursor
        .word
        .as_ref()
        .is_some_and(|name| in_item(&name.first))
        || cursor.next().is_some_and(|t| in_item(&t));
    !goes_on && finishes(&item, prev)
}

/// Whether `prev`, the last token of `item` before the cursor, ends it:
/// it closes every bracket opened around it, and nothing the item needs
/// is missing.
fn finishes(item: &SyntaxNode, prev: &SyntaxToken) -> bool {
    if !ITEM_END.contains(&prev.kind()) {
        return false;
    }
    for node in prev.parent_ancestors() {
        if has_unclosed_bracket(&node) {
            return false;
        }
        if node == *item {
            break;
        }
    }
    let has_child = |kind| item.children().any(|n| n.kind() == kind);
    match item.kind() {
        MEMORY_CMD | SECTIONS_CMD | PHDRS_CMD | VERSION_CMD | OVERLAY_CMD => {
            child_token(item, R_CURLY).is_some()
        }
        OUTPUT_SECTION | OVERLAY_SECTION => has_child(SECTION_BODY),
        ASSIGNMENT | PROVIDE => matches!(prev.kind(), SEMICOLON | COMMA),
        ASSERT_CMD | REGION_ALIAS_CMD => has_child(ARG_LIST),
        COMMAND => {
            let takes_args = item
                .first_token()
                .and_then(|kw| docs::lookup(kw.text()))
                .is_some_and(|d| d.max_args > 0);
            has_child(ARG_LIST) || !takes_args
        }
        INCLUDE_CMD | INSERT_CMD => has_child(NAME),
        _ => true,
    }
}

/// Whether `node` has a `(` or a `{` of its own without its `)` or `}`.
fn has_unclosed_bracket(node: &SyntaxNode) -> bool {
    [(L_PAREN, R_PAREN), (L_CURLY, R_CURLY)]
        .into_iter()
        .any(|(open, close)| {
            child_token(node, open).is_some() && child_token(node, close).is_none()
        })
}

/// The first token of `kind` directly in `node`.
pub(crate) fn child_token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

fn keywords(names: &[&str]) -> Vec<CompletionItem> {
    names
        .iter()
        .map(|&name| CompletionItem {
            label: name.to_string(),
            kind: CompletionKind::Keyword,
            detail: docs::lookup(name).map(|d| d.signature.to_string()),
            insert_snippet: None,
        })
        .collect()
}

/// The snippet `body` for the block command `name`.
fn snippet(name: &str, body: &str) -> CompletionItem {
    CompletionItem {
        label: name.to_string(),
        kind: CompletionKind::Snippet,
        detail: docs::lookup(name).map(|d| d.signature.to_string()),
        insert_snippet: Some(body.to_string()),
    }
}

/// An item for the name of a `def`, quoted when inserted if ld would not
/// read it bare where it is offered: `RAM-2` is a region name after `>`,
/// but `a-b` is a subtraction in an expression, and `BBB` a number.
fn name_item(def: DefKind, kind: CompletionKind, name: &str) -> CompletionItem {
    CompletionItem {
        label: name.to_string(),
        kind,
        detail: None,
        insert_snippet: (!is_bare_name(def, name)).then(|| format!("\"{}\"", escape_snippet(name))),
    }
}

/// `text` as literal text of an LSP snippet.
fn escape_snippet(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '$' | '}') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// `items` without repeated (kind, label) pairs, sorted by label.
fn dedup_and_sort(items: Vec<CompletionItem>) -> Vec<CompletionItem> {
    let mut seen = HashSet::new();
    let mut items: Vec<_> = items
        .into_iter()
        .filter(|i| seen.insert((i.kind, i.label.clone())))
        .collect();
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}
