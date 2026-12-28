//! The stack of GNU ld's parser. ld 2.42 reads a script with a bison
//! parser whose stack holds 10 000 states at most, and stops with "memory
//! exhausted" where a script nests deeper than that: past 2 497 links of a
//! `?:` chain at the top level, 4 995 levels of `ABSOLUTE(`, 2 496 of
//! `extern "C++"` in a version node, or 3 329 of `AS_NEEDED(` in `GROUP`,
//! for some. How many states each level takes depends on the rule ld
//! reads it with, and on what is around it, so this module works out, as
//! ld's parser does, how many states it holds at each token of the
//! constructs that nest: expressions, version nodes, file lists, and the
//! right-recursive lists of `NOCROSSREFS` and of a segment's qualifiers.
//!
//! The heights are counted from the start of each construct. The states
//! below it, which the context of the construct puts on the stack, were
//! measured with GNU ld 2.42 for each context (they are in the budgets
//! below: the most states a construct can add there). In a file that ld
//! reads through `INCLUDE`, the `INCLUDE` and its context hold states too,
//! which the file does not tell: there the server reports what a script
//! given on its own makes ld exhaust, and ld can stop a few levels earlier.

use syntax::{NodeOrToken, SyntaxElement, SyntaxKind, SyntaxNode, TextRange};

use crate::tree::is_expression;

/// The shortest text of a construct that can take ld's parser past its
/// stack. ld pushes a state for each token, which takes a byte at least,
/// and for a few empty rules, each in a rule of several bytes more, so a
/// construct holds fewer states than it has bytes; and every construct can
/// add more than 9 900 states to the stack.
const SHORTEST: u32 = 9_000;

/// The most states an expression can add to the stack, counted from its
/// start, where its context is not known: the largest of the budgets
/// below, so that no error is reported that ld does not give.
const MOST: u32 = 9_992;

/// The first token of the script in `root` at which GNU ld's parser runs
/// out of stack, if any. ld stops there, so there is one at most.
pub(crate) fn overflow(root: &SyntaxNode) -> Option<TextRange> {
    if root.text_range().len() < SHORTEST.into() {
        return None;
    }
    // In document order, the nodes long enough to matter.
    let mut nodes = vec![root.clone()];
    while let Some(node) = nodes.pop() {
        let found = match node.kind() {
            kind if is_expression(kind) => expression(&node, 0, expression_budget(&node)),
            SyntaxKind::VERSION_CMD => version(&node),
            SyntaxKind::COMMAND => match command_name(&node).as_deref() {
                Some("INPUT") => file_list(&node, 3),
                Some("GROUP") => file_list(&node, 4),
                Some("NOCROSSREFS" | "NOCROSSREFS_TO") => nocrossrefs(&node),
                _ => descend(&node, &mut nodes),
            },
            SyntaxKind::PHDR => phdr(&node),
            SyntaxKind::MEMORY_REGION => memory_region(&node),
            _ => descend(&node, &mut nodes),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Queues the children of `node` long enough to matter, in document
/// order; nothing is found in `node` itself.
fn descend(node: &SyntaxNode, nodes: &mut Vec<SyntaxNode>) -> Option<TextRange> {
    let start = nodes.len();
    nodes.extend(
        node.children()
            .filter(|c| c.text_range().len() >= SHORTEST.into()),
    );
    nodes[start..].reverse();
    None
}

/// The children of `node` that ld reads as symbols: its tokens but
/// trivia, and its nodes.
fn symbols(node: &SyntaxNode) -> impl Iterator<Item = SyntaxElement> {
    node.children_with_tokens()
        .filter(|e| !e.kind().is_trivia())
}

/// Whether ld reads `node` as one token, or the parser has not got into
/// it (an error node).
fn is_leaf(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(kind, LITERAL | NAME_REF | DOT_EXPR | NAME | ERROR_NODE)
}

/// The functions whose name argument ld reads with `paren_script_name`,
/// whose rule holds one state more, before its `(`.
const SCRIPT_NAME_FUNCTIONS: &[&str] =
    &["ALIGNOF", "SIZEOF", "ADDR", "LOADADDR", "ORIGIN", "LENGTH"];

/// What is left to visit of an expression.
enum Step {
    /// An element at index `i` of a rule that starts at height `h`, with
    /// `h + i`: a token is shifted one higher, and a node starts there.
    Element(SyntaxElement, u32),
    /// The state of an empty rule, at the height, which ld pushes after
    /// the token of the range, before it reads the next one (a mid-rule
    /// action, which ld reduces without looking ahead).
    Empty(TextRange, u32),
}

/// The first token of the expression `expr`, which starts with `base`
/// states on the stack, that takes ld's parser past `budget` states.
fn expression(expr: &SyntaxNode, base: u32, budget: u32) -> Option<TextRange> {
    // Mostly the tree is narrow, so the stack of steps is short.
    let mut todo = vec![Step::Element(NodeOrToken::Node(expr.clone()), base)];
    let mut row = Vec::new();
    while let Some(step) = todo.pop() {
        let (node, height) = match step {
            Step::Empty(range, height) => {
                if height > budget {
                    return Some(range);
                }
                continue;
            }
            Step::Element(NodeOrToken::Token(token), height) => {
                if height + 1 > budget {
                    return Some(token.text_range());
                }
                continue;
            }
            Step::Element(NodeOrToken::Node(node), height) => (node, height),
        };
        if is_leaf(node.kind()) || !is_expression(node.kind()) {
            if height + 1 > budget {
                return Some(node.text_range());
            }
            continue;
        }
        let mut index = 0;
        let push = |e: SyntaxElement, row: &mut Vec<Step>, index: &mut u32| {
            row.push(Step::Element(e, height + *index));
            *index += 1;
        };
        // The range of the token ld has read last, before an empty rule.
        let last = |row: &[Step]| match row.last() {
            Some(Step::Element(e, _)) => e.text_range(),
            Some(Step::Empty(range, _)) => *range,
            None => node.text_range(),
        };
        if node.kind() == SyntaxKind::CALL_EXPR {
            let name = node.first_token().map(|t| t.text().to_string());
            let name = name.as_deref().unwrap_or_default();
            let segment = name == "SEGMENT_START";
            for e in symbols(&node) {
                let NodeOrToken::Node(args) = e else {
                    push(e, &mut row, &mut index);
                    continue;
                };
                if args.kind() != SyntaxKind::ARG_LIST {
                    push(NodeOrToken::Node(args), &mut row, &mut index);
                    continue;
                }
                // The mid-rule action before the `(` of a function with a
                // name argument, and that after the name of a segment.
                if segment || SCRIPT_NAME_FUNCTIONS.contains(&name) {
                    index += 1;
                    row.push(Step::Empty(last(&row), height + index));
                }
                let mut nodes = 0;
                for a in symbols(&args) {
                    if segment && nodes == 1 && a.kind() == SyntaxKind::COMMA {
                        index += 1;
                        row.push(Step::Empty(last(&row), height + index));
                    }
                    nodes += u32::from(a.as_node().is_some());
                    push(a, &mut row, &mut index);
                }
            }
        } else if node.kind() == SyntaxKind::BIN_EXPR {
            // A chain of operators of one precedence is one node, which ld
            // reads left to right, reducing as it goes: each operator
            // after the first operand, and each operand after it.
            for (i, e) in symbols(&node).enumerate() {
                let at = match i {
                    0 => 0,
                    _ if i % 2 == 1 => 1,
                    _ => 2,
                };
                row.push(Step::Element(e, height + at));
            }
        } else {
            for e in symbols(&node) {
                push(e, &mut row, &mut index);
            }
        }
        todo.extend(row.drain(..).rev());
    }
    None
}

/// The most states the outermost expression `expr` can add to the stack
/// of ld's parser where it is, counted from its start (measured with GNU
/// ld 2.42); [`MOST`] where the context is not known.
fn expression_budget(expr: &SyntaxNode) -> u32 {
    use SyntaxKind::*;
    let Some(parent) = expr.parent() else {
        return MOST;
    };
    match parent.kind() {
        ASSIGNMENT => statement_budget(&parent, 9_992, 9_989, 9_978, 9_975),
        ARG_LIST => match parent.parent() {
            Some(cmd) if cmd.kind() == ASSERT_CMD => {
                statement_budget(&cmd, 9_992, 9_989, 9_978, 9_975)
            }
            _ => MOST,
        },
        DATA_CMD | FILL_CMD => statement_budget(&parent, MOST, MOST, 9_978, 9_975),
        SECTION_ADDR => {
            // `BLOCK(align)` after `BIND(addr)` sits on four states more
            // (`BIND`, `(`, `exp`, `)`), as measured with GNU ld 2.42.
            if parent.first_child().as_ref() != Some(expr) {
                9_986
            } else {
                9_990
            }
        }
        SECTION_TYPE => 9_987,
        AT_LMA => match parent.parent().map(|p| p.kind()) {
            Some(OVERLAY_CMD) => 9_986,
            _ => 9_987,
        },
        ALIGN_SPEC => 9_986,
        SUBALIGN_SPEC => match parent.parent().map(|p| p.kind()) {
            Some(OVERLAY_CMD) => 9_985,
            _ => 9_984,
        },
        FILL_EXPR => match parent.parent().map(|p| p.kind()) {
            Some(OUTPUT_SECTION) => 9_974,
            Some(OVERLAY_SECTION) => 9_973,
            Some(OVERLAY_CMD) => 9_976,
            _ => MOST,
        },
        _ => MOST,
    }
}

/// The budget of an expression in the statement `stmt`, an assignment, an
/// `ASSERT` or a data or fill command, which is `top` at the top level,
/// `sections` in `SECTIONS`, `body` in the body of an output section and
/// `overlay` in that of a section of an `OVERLAY`. In a `PROVIDE`, the
/// rule holds two states more; the first statement of a body one less,
/// since ld reads it with another rule than the next ones.
fn statement_budget(stmt: &SyntaxNode, top: u32, sections: u32, body: u32, overlay: u32) -> u32 {
    use SyntaxKind::*;
    let mut stmt = stmt.clone();
    let mut provide = 0;
    if let Some(p) = stmt.parent().filter(|p| p.kind() == PROVIDE) {
        stmt = p;
        provide = 2;
    }
    let Some(context) = stmt.parent() else {
        return MOST;
    };
    let budget = match context.kind() {
        SCRIPT => top,
        SECTIONS_CMD => sections,
        SECTION_BODY => {
            let first = u32::from(first_in_body(&stmt));
            match context.parent().map(|p| p.kind()) {
                Some(OUTPUT_SECTION) => body + first,
                Some(OVERLAY_SECTION) => overlay + first,
                _ => return MOST,
            }
        }
        _ => return MOST,
    };
    budget.min(MOST) - provide
}

/// Whether `stmt` is the first statement of its body: nothing but `{`
/// comes before it (a lone `;` is a statement for ld).
fn first_in_body(stmt: &SyntaxNode) -> bool {
    let mut prev = stmt.prev_sibling_or_token();
    while let Some(e) = prev {
        if e.kind() == SyntaxKind::L_CURLY {
            return true;
        }
        if !e.kind().is_trivia() {
            return false;
        }
        prev = e.prev_sibling_or_token();
    }
    true
}

/// The name of the command `node`.
fn command_name(node: &SyntaxNode) -> Option<String> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::IDENT)
        .map(|t| t.text().to_string())
}

/// What is left to visit of a construct, in document order, with the
/// height its first state is pushed at.
enum Visit {
    /// A token, or a node ld reads as one, shifted at the height.
    Symbol(TextRange, u32),
    /// A scope of a version node or `extern` block, whose list of patterns
    /// starts at the height (after its label, if it may have one).
    Scope(SyntaxNode, u32, bool),
    /// An `extern` block that is item `.2` (from 0) of the list at `.1`.
    Extern(SyntaxNode, u32, u32),
    /// The list of files of `INPUT`, `GROUP` or `AS_NEEDED`, at the height.
    Files(SyntaxNode, u32),
}

/// The first symbol of `todo`, and of what it holds, visited in document
/// order, that ld shifts past `budget` states.
fn visit(mut todo: Vec<Visit>, budget: u32) -> Option<TextRange> {
    let mut row = Vec::new();
    while let Some(next) = todo.pop() {
        row.clear();
        match next {
            Visit::Symbol(range, height) => {
                if height > budget {
                    return Some(range);
                }
            }
            Visit::Scope(scope, base, labels) => {
                // A label (`global:`) takes two states. Then the first
                // item of the list is read at its start, and the next ones
                // after two states: the list before them and its `;`.
                let mut list = base;
                let mut items = 0;
                for e in symbols(&scope) {
                    let item = list + 2 * u32::from(items > 0);
                    match e {
                        NodeOrToken::Token(t) => {
                            let height = match t.kind() {
                                SyntaxKind::IDENT if labels && items == 0 => {
                                    list += 2;
                                    list - 1
                                }
                                SyntaxKind::COLON if labels && items == 0 => list,
                                _ => list + 2,
                            };
                            row.push(Visit::Symbol(t.text_range(), height));
                        }
                        NodeOrToken::Node(n) if n.kind() == SyntaxKind::VERSION_EXTERN => {
                            row.push(Visit::Extern(n, list, items));
                            items += 1;
                        }
                        NodeOrToken::Node(n) => {
                            row.push(Visit::Symbol(n.text_range(), item + 1));
                            items += 1;
                        }
                    }
                }
            }
            Visit::Extern(block, list, item) => {
                // `extern`, its language, its `{` and a mid-rule action;
                // its `}` comes after its list and an optional `;`, and the
                // `;` after it is that of the list it is in.
                let item = list + 2 * u32::from(item > 0);
                let inner = item + 4;
                let mut index = 0;
                for e in symbols(&block) {
                    match e {
                        NodeOrToken::Node(s) if s.kind() == SyntaxKind::VERSION_SCOPE => {
                            row.push(Visit::Scope(s, inner, false));
                        }
                        NodeOrToken::Node(n) => row.push(Visit::Symbol(n.text_range(), inner)),
                        NodeOrToken::Token(t) => {
                            let height = match t.kind() {
                                SyntaxKind::R_CURLY => inner + 3,
                                SyntaxKind::SEMICOLON => list + 2,
                                _ => {
                                    index += 1;
                                    item + index
                                }
                            };
                            row.push(Visit::Symbol(t.text_range(), height));
                            if t.kind() == SyntaxKind::L_CURLY {
                                // The mid-rule action, which ld reduces
                                // before it reads on.
                                row.push(Visit::Symbol(t.text_range(), inner));
                            }
                        }
                    }
                }
            }
            Visit::Files(args, list) => {
                // The first file is read at the start of the list, and the
                // next ones after the list, and its comma if there is one.
                // `AS_NEEDED`, its `(` and a mid-rule action come before
                // its own list, and its `)` after that list.
                let mut items = 0;
                let mut comma = false;
                for e in symbols(&args) {
                    let item = list + u32::from(items > 0) + u32::from(comma);
                    match e {
                        NodeOrToken::Token(t) => match t.kind() {
                            SyntaxKind::L_PAREN | SyntaxKind::R_PAREN => {}
                            SyntaxKind::COMMA => {
                                comma = true;
                                row.push(Visit::Symbol(t.text_range(), list + 2));
                            }
                            _ => {
                                items += 1;
                                comma = false;
                                row.push(Visit::Symbol(t.text_range(), item + 1));
                            }
                        },
                        NodeOrToken::Node(n) if n.kind() == SyntaxKind::COMMAND => {
                            items += 1;
                            comma = false;
                            for x in symbols(&n) {
                                match x {
                                    NodeOrToken::Node(inner)
                                        if inner.kind() == SyntaxKind::ARG_LIST =>
                                    {
                                        let close = inner
                                            .last_token()
                                            .filter(|t| t.kind() == SyntaxKind::R_PAREN)
                                            .map(|t| t.text_range());
                                        if let Some(open) = inner
                                            .first_token()
                                            .filter(|t| t.kind() == SyntaxKind::L_PAREN)
                                        {
                                            // The `(` and the mid-rule
                                            // action after it.
                                            row.push(Visit::Symbol(open.text_range(), item + 2));
                                            row.push(Visit::Symbol(open.text_range(), item + 3));
                                        }
                                        row.push(Visit::Files(inner, item + 3));
                                        if let Some(close) = close {
                                            row.push(Visit::Symbol(close, item + 5));
                                        }
                                    }
                                    x => row.push(Visit::Symbol(x.text_range(), item + 1)),
                                }
                            }
                        }
                        NodeOrToken::Node(n) => {
                            items += 1;
                            comma = false;
                            row.push(Visit::Symbol(n.text_range(), item + 1));
                        }
                    }
                }
            }
        }
        todo.extend(row.drain(..).rev());
    }
    None
}

/// The first token of a version script, `VERSION { ... }`, past ld's
/// stack. The heights count from the start of each version node: ld reads
/// the first node with another rule than the next ones, which hold a state
/// more. A node starts with its name, if it has one, and its `{`; its
/// second scope (`local:` after `global:`) comes after four states: the
/// first label and `:`, its patterns and their `;`.
fn version(cmd: &SyntaxNode) -> Option<TextRange> {
    const BUDGET: u32 = 9_992;
    let mut todo = Vec::new();
    let mut first = true;
    for node in cmd
        .children()
        .filter(|n| n.kind() == SyntaxKind::VERSION_NODE)
    {
        let base = u32::from(!first);
        first = false;
        if node.text_range().len() < SHORTEST.into() {
            continue;
        }
        let mut height = base;
        let mut scopes = 0;
        for e in symbols(&node) {
            match e {
                NodeOrToken::Node(scope) if scope.kind() == SyntaxKind::VERSION_SCOPE => {
                    let at = height + 4 * u32::from(scopes > 0);
                    scopes += 1;
                    todo.push(Visit::Scope(scope, at, true));
                }
                // The name and the `{`.
                e if scopes == 0 => {
                    height += 1;
                    todo.push(Visit::Symbol(e.text_range(), height));
                }
                // The end of the node, low on the stack.
                _ => {}
            }
        }
    }
    todo.reverse();
    visit(todo, BUDGET)
}

/// The first file of `INPUT(...)` or `GROUP(...)` past ld's stack. The
/// list starts `list` states from the start of the command: `INPUT`, `(`
/// and a mid-rule action; `GROUP` has one more before its `(`.
fn file_list(cmd: &SyntaxNode, list: u32) -> Option<TextRange> {
    const BUDGET: u32 = 9_995;
    let args = cmd.children().find(|n| n.kind() == SyntaxKind::ARG_LIST)?;
    visit(vec![Visit::Files(args, list)], BUDGET)
}

/// The first name of `NOCROSSREFS(...)` past ld's stack. Its list is
/// right-recursive: each name, and each comma that is no part of a name
/// (ld reads `.a,` as one name), stays on the stack until the list ends,
/// where an empty rule takes one more state as ld reads the `)`.
fn nocrossrefs(cmd: &SyntaxNode) -> Option<TextRange> {
    const BUDGET: u32 = 9_995;
    let args = cmd.children().find(|n| n.kind() == SyntaxKind::ARG_LIST)?;
    // `NOCROSSREFS` and `(`.
    let mut height = 2;
    let mut close = args.text_range();
    for e in symbols(&args) {
        match e.kind() {
            SyntaxKind::L_PAREN => continue,
            SyntaxKind::R_PAREN => {
                close = e.text_range();
                continue;
            }
            _ => {}
        }
        height += 1;
        if height > BUDGET {
            return Some(e.text_range());
        }
    }
    (height + 1 > BUDGET).then_some(close)
}

/// The first token of a segment of `PHDRS` past ld's stack: its name, a
/// mid-rule action and its type, then its qualifiers, a right-recursive
/// list, which ends with an empty rule. A name with no value (`FILEHDR`)
/// stays on the stack with its empty value, which ld reduces as it reads
/// the next token, two states; so does a name with a value in parentheses
/// (`FLAGS(...)`) once read. `AT(...)` stays with four.
fn phdr(node: &SyntaxNode) -> Option<TextRange> {
    const BUDGET: u32 = 9_992;
    let mut elements = symbols(node).skip(1).peekable();
    let mut height = 2;
    // The type.
    match elements.next()? {
        NodeOrToken::Node(n) => {
            if let Some(found) = expression(&n, height, BUDGET) {
                return Some(found);
            }
        }
        NodeOrToken::Token(t) if t.kind() == SyntaxKind::SEMICOLON => return None,
        NodeOrToken::Token(t) => {
            if height + 1 > BUDGET {
                return Some(t.text_range());
            }
        }
    }
    height += 1;
    while let Some(e) = elements.next() {
        // The token ld reads next, as it reduces an empty rule.
        let next = elements
            .peek()
            .map_or(node.text_range(), |n| n.text_range());
        match &e {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::SEMICOLON => {
                return (height + 1 > BUDGET).then(|| t.text_range());
            }
            NodeOrToken::Token(t) => {
                if height + 1 > BUDGET {
                    return Some(t.text_range());
                }
                if height + 2 > BUDGET {
                    return Some(next);
                }
                height += 2;
            }
            NodeOrToken::Node(n) => {
                if let Some(found) = expression(n, height, BUDGET) {
                    return Some(found);
                }
                let at = n.first_token().is_some_and(|t| t.text() == "AT");
                height += if at { 4 } else { 2 };
            }
        }
    }
    (height + 1 > BUDGET).then(|| node.text_range())
}

/// The heights of the expressions of a memory region, whose rule ld
/// reads the first region with, and the next ones after two states more:
/// the list before and an optional comma.
fn memory_region(region: &SyntaxNode) -> Option<TextRange> {
    let mut prev = region.prev_sibling();
    let mut later = false;
    while let Some(p) = prev {
        if p.kind() == SyntaxKind::MEMORY_REGION {
            later = true;
            break;
        }
        prev = p.prev_sibling();
    }
    let less = 2 * u32::from(later);
    for spec in region.children() {
        let budget = match spec.kind() {
            SyntaxKind::ORIGIN_SPEC => 9_986,
            SyntaxKind::LENGTH_SPEC => 9_984,
            _ => continue,
        };
        if let Some(expr) = spec.children().find(|c| is_expression(c.kind())) {
            if let Some(found) = expression(&expr, 0, budget - less) {
                return Some(found);
            }
        }
    }
    None
}
