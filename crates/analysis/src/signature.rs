//! Signature help: the documented form of the call around the cursor, of a
//! function, command or section keyword, and the argument the cursor is in.

use syntax::ast::{AstNode, CallExpr};
use syntax::{NodeOrToken, SyntaxKind, SyntaxNode};

use crate::completion::{child_token, is_inside};
use crate::docs;
use crate::tree::left_token_at;
use crate::{Analysis, FileId, TextRange, TextSize};

use SyntaxKind::*;

/// A form of a call and the argument at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    /// The form, as `ALIGN(exp, align)`.
    pub label: String,
    /// The range of each parameter in `label`.
    pub params: Vec<TextRange>,
    /// The index of the argument the cursor is in. It is past the last
    /// parameter when more arguments are written than any form takes,
    /// except in a list of any length (ending in `...`), where it stays on
    /// the `...`.
    pub active_param: u32,
    /// The documentation of the keyword.
    pub doc: String,
}

/// Nodes made of a keyword and its parenthesized arguments. Other calls
/// hold their arguments in an `ARG_LIST` node.
const KEYWORD_CALLS: &[SyntaxKind] = &[
    AT_LMA,
    ALIGN_SPEC,
    SUBALIGN_SPEC,
    DATA_CMD,
    FILL_CMD,
    KEEP,
    SORT_SPEC,
    EXCLUDE_FILE,
    INPUT_SECTION_FLAGS,
    PROVIDE,
];

/// The signature help of the innermost call whose parentheses hold the
/// cursor at `offset` in `file`; `None` outside of calls, in a call of an
/// undocumented name and in comments.
pub fn signature_help(an: &Analysis, file: FileId, offset: TextSize) -> Option<SignatureHelp> {
    let root = an.parse(file).syntax_node();
    if offset == TextSize::from(0) || offset > root.text_range().end() {
        return None;
    }
    let mut token = left_token_at(&root, offset)?;
    if token.kind() == COMMENT && is_inside(&token, offset) {
        return None;
    }
    while token.kind().is_trivia() {
        token = token.prev_token()?;
    }
    let (keyword, args) = token
        .parent_ancestors()
        .find_map(|node| call_around(&node, offset))?;
    let doc = docs::lookup(&keyword)?;
    let forms: Vec<Form> = doc
        .signature
        .lines()
        .filter_map(|line| Form::parse(line, &keyword))
        .collect();
    // In `INPUT` and `GROUP`, GNU ld reads a comma written right after a
    // file name as part of the name, but it still ends an argument as
    // written.
    let mut commas = 0usize;
    for child in args.children_with_tokens() {
        match child {
            NodeOrToken::Token(t) if t.kind() == COMMA && t.text_range().end() <= offset => {
                commas += 1;
            }
            NodeOrToken::Node(n) if n.kind() == NAME => {
                commas += n
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| t.kind() == COMMA && t.text_range().end() <= offset)
                    .count();
            }
            _ => {}
        }
    }
    let form = forms
        .iter()
        .find(|f| f.params.len() > commas)
        .or_else(|| forms.iter().max_by_key(|f| f.params.len()))?;
    let mut active = commas;
    let any_length = form
        .params
        .last()
        .is_some_and(|&p| form.label[p].ends_with("..."));
    if any_length {
        active = active.min(form.params.len() - 1);
    }
    Some(SignatureHelp {
        label: form.label.to_string(),
        params: form.params.clone(),
        active_param: u32::try_from(active).unwrap_or(u32::MAX),
        doc: doc.doc.to_string(),
    })
}

/// The keyword and the node holding the parenthesized arguments, if `node`
/// is a call whose parentheses hold the cursor at `offset`.
fn call_around(node: &SyntaxNode, offset: TextSize) -> Option<(String, SyntaxNode)> {
    let call = if node.kind() == ARG_LIST {
        node.parent()?
    } else if KEYWORD_CALLS.contains(&node.kind()) {
        node.clone()
    } else {
        return None;
    };
    let keyword = if let Some(expr) = CallExpr::cast(call.clone()) {
        expr.func_name()
    } else {
        child_token(&call, IDENT)?.text().to_string()
    };
    let opened = child_token(node, L_PAREN).is_some_and(|t| t.text_range().end() <= offset);
    let closed = child_token(node, R_PAREN).is_some_and(|t| t.text_range().end() <= offset);
    (opened && !closed).then(|| (keyword, node.clone()))
}

/// A line of a keyword's signature written as a call, as `ALIGN(exp, align)`.
struct Form<'a> {
    label: &'a str,
    /// The range of each comma-separated parameter in `label`.
    params: Vec<TextRange>,
}

impl<'a> Form<'a> {
    /// `line` as a form of a call of `keyword`; `None` if it is written
    /// otherwise, as `AT>region`.
    fn parse(line: &'a str, keyword: &str) -> Option<Form<'a>> {
        let rest = line.strip_prefix(keyword)?;
        if !rest.starts_with('(') || !line.ends_with(')') {
            return None;
        }
        let inner_start = keyword.len() + 1;
        let inner = &line[inner_start..line.len() - 1];
        let mut params = Vec::new();
        let mut start = inner_start;
        for part in inner.split(',') {
            let trimmed = part.trim_start();
            let param_start = start + (part.len() - trimmed.len());
            let param_end = param_start + trimmed.trim_end().len();
            if param_end > param_start {
                params.push(TextRange::new(text_size(param_start), text_size(param_end)));
            }
            start += part.len() + 1;
        }
        Some(Form {
            label: line,
            params,
        })
    }
}

fn text_size(n: usize) -> TextSize {
    TextSize::try_from(n).expect("signature fits in a TextSize")
}
