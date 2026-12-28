//! Typed wrappers over the untyped syntax tree.
//!
//! Every wrapper is a thin handle on a [`SyntaxNode`]; accessors return
//! `None` (or an empty iterator) for parts that are missing in broken code.

use crate::{SyntaxKind, SyntaxNode, SyntaxToken};

/// A typed view of a node of one particular kind.
pub trait AstNode: Sized {
    fn cast(node: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;
}

macro_rules! ast_node {
    ($(#[$meta:meta])* $name:ident, $kind:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name(SyntaxNode);

        impl AstNode for $name {
            fn cast(node: SyntaxNode) -> Option<Self> {
                (node.kind() == SyntaxKind::$kind).then(|| Self(node))
            }

            fn syntax(&self) -> &SyntaxNode {
                &self.0
            }
        }
    };
}

fn children<N: AstNode>(node: &SyntaxNode) -> impl Iterator<Item = N> {
    node.children().filter_map(N::cast)
}

fn child<N: AstNode>(node: &SyntaxNode) -> Option<N> {
    children(node).next()
}

/// The text of a quoted string without its quotes.
fn unquote(text: &str) -> &str {
    let text = text.strip_prefix('"').unwrap_or(text);
    text.strip_suffix('"').unwrap_or(text)
}

/// The text of a `NAME` or a single-token node, unquoted if it is a string.
fn name_text(node: &SyntaxNode) -> String {
    match node.first_token() {
        Some(t) if t.kind() == SyntaxKind::STRING => unquote(t.text()).to_string(),
        // A token that spans the node is all its text: taken as it is,
        // without the walk over the tokens of the node that `SyntaxText`
        // makes.
        Some(t) if t.text_range() == node.text_range() => t.text().to_string(),
        _ => node.text().to_string(),
    }
}

ast_node!(
    /// The root node.
    Script,
    SCRIPT
);
ast_node!(MemoryCmd, MEMORY_CMD);
ast_node!(SectionsCmd, SECTIONS_CMD);
ast_node!(PhdrsCmd, PHDRS_CMD);
ast_node!(VersionCmd, VERSION_CMD);
ast_node!(MemoryRegion, MEMORY_REGION);
ast_node!(
    /// A section of a `SECTIONS` block (not an `OVERLAY` member).
    OutputSection,
    OUTPUT_SECTION
);
ast_node!(SectionBody, SECTION_BODY);
ast_node!(Overlay, OVERLAY_CMD);
ast_node!(
    /// A member of an `OVERLAY`.
    OverlaySection,
    OVERLAY_SECTION
);
ast_node!(Phdr, PHDR);
ast_node!(VersionNode, VERSION_NODE);
ast_node!(
    /// `lhs op rhs;`, possibly wrapped in a [`Provide`].
    Assignment,
    ASSIGNMENT
);
ast_node!(
    /// `PROVIDE(...)`, `PROVIDE_HIDDEN(...)` or `HIDDEN(...)`.
    Provide,
    PROVIDE
);
ast_node!(IncludeCmd, INCLUDE_CMD);
ast_node!(RegionAlias, REGION_ALIAS_CMD);
ast_node!(
    /// `>region`.
    RegionRef,
    REGION_REF
);
ast_node!(
    /// `AT>region`.
    LmaRegionRef,
    LMA_REGION_REF
);
ast_node!(
    /// `:phdr`.
    PhdrRef,
    PHDR_REF
);
ast_node!(
    /// A defining occurrence of a name.
    Name,
    NAME
);
ast_node!(
    /// A use of a symbol or section name.
    NameRef,
    NAME_REF
);
ast_node!(Literal, LITERAL);
ast_node!(DotExpr, DOT_EXPR);
ast_node!(BinExpr, BIN_EXPR);
ast_node!(PrefixExpr, PREFIX_EXPR);
ast_node!(TernaryExpr, TERNARY_EXPR);
ast_node!(ParenExpr, PAREN_EXPR);
ast_node!(CallExpr, CALL_EXPR);

/// A top-level command or statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Assignment(Assignment),
    Provide(Provide),
    Include(IncludeCmd),
    RegionAlias(RegionAlias),
    Memory(MemoryCmd),
    Sections(SectionsCmd),
    Phdrs(PhdrsCmd),
    Version(VersionCmd),
    /// Any other command, such as `ENTRY(...)` or `ASSERT(...)`.
    Other(SyntaxNode),
}

impl Item {
    fn cast(node: SyntaxNode) -> Option<Item> {
        use SyntaxKind::*;
        Some(match node.kind() {
            ASSIGNMENT => Item::Assignment(Assignment(node)),
            PROVIDE => Item::Provide(Provide(node)),
            INCLUDE_CMD => Item::Include(IncludeCmd(node)),
            REGION_ALIAS_CMD => Item::RegionAlias(RegionAlias(node)),
            MEMORY_CMD => Item::Memory(MemoryCmd(node)),
            SECTIONS_CMD => Item::Sections(SectionsCmd(node)),
            PHDRS_CMD => Item::Phdrs(PhdrsCmd(node)),
            VERSION_CMD => Item::Version(VersionCmd(node)),
            COMMAND | ASSERT_CMD | INSERT_CMD => Item::Other(node),
            _ => return None,
        })
    }
}

impl Script {
    /// The top-level commands and statements, in order.
    pub fn items(&self) -> impl Iterator<Item = Item> {
        self.0.children().filter_map(Item::cast)
    }

    /// Every memory region of every `MEMORY` block (or directly in a
    /// `MEMORY` fragment).
    pub fn memory_regions(&self) -> impl Iterator<Item = MemoryRegion> {
        self.block_items(SyntaxKind::MEMORY_CMD)
    }

    /// Every output section of every `SECTIONS` block (or directly in a
    /// `SECTIONS` fragment). `OVERLAY` members are not included; see
    /// [`Overlay::sections`].
    pub fn output_sections(&self) -> impl Iterator<Item = OutputSection> {
        self.block_items(SyntaxKind::SECTIONS_CMD)
    }

    pub fn phdrs(&self) -> impl Iterator<Item = Phdr> {
        self.block_items(SyntaxKind::PHDRS_CMD)
    }

    pub fn version_nodes(&self) -> impl Iterator<Item = VersionNode> {
        self.block_items(SyntaxKind::VERSION_CMD)
    }

    fn block_items<N: AstNode>(&self, block: SyntaxKind) -> impl Iterator<Item = N> {
        self.0.children().flat_map(move |node| {
            let direct = N::cast(node.clone()).into_iter();
            let nested = (node.kind() == block)
                .then(|| node.children().filter_map(N::cast))
                .into_iter()
                .flatten();
            direct.chain(nested)
        })
    }
}

impl MemoryRegion {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The attribute letters without the parentheses, e.g. `rx!w`.
    pub fn attrs(&self) -> Option<String> {
        let attrs = self
            .0
            .children()
            .find(|n| n.kind() == SyntaxKind::MEMORY_ATTRS)?;
        let mut out = String::new();
        for element in attrs.children_with_tokens() {
            if let Some(t) = element.into_token() {
                if !t.kind().is_trivia()
                    && !matches!(t.kind(), SyntaxKind::L_PAREN | SyntaxKind::R_PAREN)
                {
                    out.push_str(t.text());
                }
            }
        }
        Some(out)
    }

    pub fn origin(&self) -> Option<Expr> {
        self.spec_expr(SyntaxKind::ORIGIN_SPEC)
    }

    pub fn length(&self) -> Option<Expr> {
        self.spec_expr(SyntaxKind::LENGTH_SPEC)
    }

    fn spec_expr(&self, kind: SyntaxKind) -> Option<Expr> {
        let spec = self.0.children().find(|n| n.kind() == kind)?;
        child(&spec)
    }
}

impl OutputSection {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The memory region after `>`.
    pub fn region(&self) -> Option<NameRef> {
        child::<RegionRef>(&self.0)?.name_ref()
    }

    /// The memory region after `AT>`.
    pub fn lma_region(&self) -> Option<NameRef> {
        child::<LmaRegionRef>(&self.0)?.name_ref()
    }

    /// The segments named after `:`.
    pub fn phdrs(&self) -> impl Iterator<Item = NameRef> {
        children::<PhdrRef>(&self.0).filter_map(|p| p.name_ref())
    }

    pub fn body(&self) -> Option<SectionBody> {
        child(&self.0)
    }
}

impl Overlay {
    pub fn sections(&self) -> impl Iterator<Item = OverlaySection> {
        children(&self.0)
    }
}

impl OverlaySection {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    pub fn body(&self) -> Option<SectionBody> {
        child(&self.0)
    }
}

impl Phdr {
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }
}

impl VersionNode {
    /// The version tag; absent for an anonymous node.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The version this one inherits from.
    pub fn dependency(&self) -> Option<NameRef> {
        child(&self.0)
    }
}

/// Whether `kind` is an assignment operator, `=`, `+=`, ...
fn is_assign_op(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        EQ | PLUS_EQ
            | MINUS_EQ
            | STAR_EQ
            | SLASH_EQ
            | SHL_EQ
            | SHR_EQ
            | AMP_EQ
            | PIPE_EQ
            | CARET_EQ
    )
}

impl Assignment {
    /// The assigned symbol; `None` for `.` (see [`Assignment::target_is_dot`])
    /// or a missing target.
    pub fn target(&self) -> Option<NameRef> {
        match self.lhs() {
            Some(Expr::NameRef(n)) => Some(n),
            _ => None,
        }
    }

    pub fn target_is_dot(&self) -> bool {
        matches!(self.lhs(), Some(Expr::Dot(_)))
    }

    /// The expression before the operator, in one pass over the children
    /// up to the operator.
    fn lhs(&self) -> Option<Expr> {
        let mut lhs = None;
        for child in self.0.children_with_tokens() {
            match child {
                rowan::NodeOrToken::Token(t) if is_assign_op(t.kind()) => return lhs,
                rowan::NodeOrToken::Node(n) if lhs.is_none() => lhs = Expr::cast(n),
                _ => {}
            }
        }
        None
    }

    /// The assignment operator, `=`, `+=`, ...
    pub fn op(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| is_assign_op(t.kind()))
    }

    /// The assigned expression (the one after the target).
    pub fn value(&self) -> Option<Expr> {
        expr_after(&self.0, &self.op()?)
    }

    /// `PROVIDE(...)` or `PROVIDE_HIDDEN(...)`.
    pub fn is_provide(&self) -> bool {
        self.provide_token()
            .is_some_and(|t| matches!(t.text(), "PROVIDE" | "PROVIDE_HIDDEN"))
    }

    /// `HIDDEN(...)` or `PROVIDE_HIDDEN(...)`.
    pub fn is_hidden(&self) -> bool {
        self.provide_token()
            .is_some_and(|t| matches!(t.text(), "HIDDEN" | "PROVIDE_HIDDEN"))
    }

    fn provide_token(&self) -> Option<SyntaxToken> {
        let provide = Provide::cast(self.0.parent()?)?;
        let t = provide.0.first_token()?;
        (t.kind() == SyntaxKind::IDENT).then_some(t)
    }
}

impl Provide {
    pub fn keyword(&self) -> Option<String> {
        let t = self.0.first_token()?;
        (t.kind() == SyntaxKind::IDENT).then(|| t.text().to_string())
    }

    pub fn assignment(&self) -> Option<Assignment> {
        child(&self.0)
    }
}

impl IncludeCmd {
    /// The included file name, without quotes.
    pub fn path(&self) -> Option<String> {
        child::<Name>(&self.0).map(|n| n.text())
    }
}

impl RegionAlias {
    /// The first argument: the new name.
    pub fn alias(&self) -> Option<Name> {
        let list = self.arg_list()?;
        let mut alias = None;
        for child in list.children_with_tokens() {
            match child {
                rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMA => break,
                rowan::NodeOrToken::Node(n) if alias.is_none() => alias = Name::cast(n),
                _ => {}
            }
        }
        alias
    }

    /// The second argument: the region it stands for.
    pub fn region(&self) -> Option<Name> {
        let list = self.arg_list()?;
        let mut after_comma = false;
        for child in list.children_with_tokens() {
            match child {
                rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMA => {
                    after_comma = true;
                }
                rowan::NodeOrToken::Node(n) if after_comma => {
                    if let Some(name) = Name::cast(n) {
                        return Some(name);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn arg_list(&self) -> Option<SyntaxNode> {
        self.0.children().find(|n| n.kind() == SyntaxKind::ARG_LIST)
    }
}

macro_rules! name_ref_wrapper {
    ($name:ident) => {
        impl $name {
            pub fn name_ref(&self) -> Option<NameRef> {
                child(&self.0)
            }
        }
    };
}
name_ref_wrapper!(RegionRef);
name_ref_wrapper!(LmaRegionRef);
name_ref_wrapper!(PhdrRef);

impl Name {
    /// The name, with the quotes of a string removed.
    pub fn text(&self) -> String {
        name_text(&self.0)
    }
}

impl NameRef {
    pub fn text(&self) -> String {
        name_text(&self.0)
    }
}

impl Literal {
    /// The raw text, e.g. `0x10` or `"msg"` (with quotes).
    pub fn text(&self) -> String {
        self.0.text().to_string()
    }

    /// The value of a string literal without quotes.
    pub fn string_value(&self) -> Option<String> {
        let t = self.0.first_token()?;
        (t.kind() == SyntaxKind::STRING).then(|| unquote(t.text()).to_string())
    }
}

/// A chain of binary operators of one precedence and their operands, as
/// `a - b + c`. They apply from left to right: `(a - b) + c`.
impl BinExpr {
    /// The first operand.
    pub fn lhs(&self) -> Option<Expr> {
        let op = self.op()?;
        self.0
            .children()
            .take_while(|n| n.text_range().end() <= op.text_range().start())
            .find_map(Expr::cast)
    }

    /// The operand after the first operator.
    pub fn rhs(&self) -> Option<Expr> {
        expr_after(&self.0, &self.op()?)
    }

    /// The first operator.
    pub fn op(&self) -> Option<SyntaxToken> {
        operator(&self.0)
    }

    /// Every operator, in order, with the operand after it (`None` where
    /// it is missing).
    pub fn ops(&self) -> Vec<(SyntaxToken, Option<Expr>)> {
        let mut ops: Vec<(SyntaxToken, Option<Expr>)> = Vec::new();
        for element in self.0.children_with_tokens() {
            match element {
                rowan::NodeOrToken::Token(t) if !t.kind().is_trivia() => ops.push((t, None)),
                rowan::NodeOrToken::Node(n) => {
                    if let Some((_, operand @ None)) = ops.last_mut() {
                        *operand = Expr::cast(n);
                    }
                }
                rowan::NodeOrToken::Token(_) => {}
            }
        }
        ops
    }
}

impl PrefixExpr {
    pub fn op(&self) -> Option<SyntaxToken> {
        operator(&self.0)
    }

    pub fn operand(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl TernaryExpr {
    pub fn condition(&self) -> Option<Expr> {
        let q = self.token(SyntaxKind::QUESTION)?;
        self.0
            .children()
            .take_while(|n| n.text_range().end() <= q.text_range().start())
            .find_map(Expr::cast)
    }

    pub fn then_branch(&self) -> Option<Expr> {
        let q = self.token(SyntaxKind::QUESTION)?;
        let colon = self.token(SyntaxKind::COLON);
        self.0
            .children()
            .filter(|n| n.text_range().start() >= q.text_range().end())
            .take_while(|n| {
                colon
                    .as_ref()
                    .is_none_or(|c| n.text_range().end() <= c.text_range().start())
            })
            .find_map(Expr::cast)
    }

    pub fn else_branch(&self) -> Option<Expr> {
        expr_after(&self.0, &self.token(SyntaxKind::COLON)?)
    }

    fn token(&self, kind: SyntaxKind) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == kind)
    }
}

impl ParenExpr {
    pub fn inner(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl CallExpr {
    /// The function called, as GNU ld reads its name: `ORIGIN` for `o` and
    /// `org`, and `LENGTH` for `l` and `len`, where they are the first word
    /// of an output section's address, as in `.text o(RAM) :` (GNU ld 2.42
    /// reads that word in its SCRIPT state, where these are keywords).
    pub fn func_name(&self) -> String {
        let Some(token) = self.0.first_token() else {
            return String::new();
        };
        let name = token.text();
        match name {
            "o" | "org" if self.starts_section_address() => "ORIGIN".to_string(),
            "l" | "len" if self.starts_section_address() => "LENGTH".to_string(),
            _ => name.to_string(),
        }
    }

    /// Whether the call is the first word of an output section's address.
    fn starts_section_address(&self) -> bool {
        let start = self.0.text_range().start();
        self.0
            .ancestors()
            .skip(1)
            .take_while(|n| n.text_range().start() == start)
            .find(|n| !matches!(n.kind(), SyntaxKind::BIN_EXPR | SyntaxKind::TERNARY_EXPR))
            .is_some_and(|n| {
                n.kind() == SyntaxKind::SECTION_ADDR
                    && n.parent()
                        .is_some_and(|s| s.kind() == SyntaxKind::OUTPUT_SECTION)
            })
    }

    pub fn args(&self) -> impl Iterator<Item = Expr> {
        self.0
            .children()
            .find(|n| n.kind() == SyntaxKind::ARG_LIST)
            .into_iter()
            .flat_map(|list| list.children().filter_map(Expr::cast))
    }
}

/// The first expression child of `node` that starts after `token`.
fn expr_after(node: &SyntaxNode, token: &SyntaxToken) -> Option<Expr> {
    node.children()
        .filter(|n| n.text_range().start() >= token.text_range().end())
        .find_map(Expr::cast)
}

/// The first non-trivia token directly under `node`: the operator of a
/// binary or prefix expression.
fn operator(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
}

/// An expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Bin(BinExpr),
    Prefix(PrefixExpr),
    Ternary(TernaryExpr),
    Paren(ParenExpr),
    Call(CallExpr),
    NameRef(NameRef),
    Literal(Literal),
    /// The location counter `.`.
    Dot(DotExpr),
}

impl AstNode for Expr {
    fn cast(node: SyntaxNode) -> Option<Self> {
        use SyntaxKind::*;
        Some(match node.kind() {
            BIN_EXPR => Expr::Bin(BinExpr(node)),
            PREFIX_EXPR => Expr::Prefix(PrefixExpr(node)),
            TERNARY_EXPR => Expr::Ternary(TernaryExpr(node)),
            PAREN_EXPR => Expr::Paren(ParenExpr(node)),
            CALL_EXPR => Expr::Call(CallExpr(node)),
            NAME_REF => Expr::NameRef(NameRef(node)),
            LITERAL => Expr::Literal(Literal(node)),
            DOT_EXPR => Expr::Dot(DotExpr(node)),
            _ => return None,
        })
    }

    fn syntax(&self) -> &SyntaxNode {
        match self {
            Expr::Bin(n) => n.syntax(),
            Expr::Prefix(n) => n.syntax(),
            Expr::Ternary(n) => n.syntax(),
            Expr::Paren(n) => n.syntax(),
            Expr::Call(n) => n.syntax(),
            Expr::NameRef(n) => n.syntax(),
            Expr::Literal(n) => n.syntax(),
            Expr::Dot(n) => n.syntax(),
        }
    }
}
