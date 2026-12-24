//! The semantic model: where symbols, memory regions, output sections,
//! segments and version nodes are defined and used.

use std::fmt;

use syntax::ast::{
    Assignment, AstNode, CallExpr, Expr, MemoryRegion, Name, NameRef, OutputSection,
    OverlaySection, Phdr, RegionAlias, VersionNode,
};
use syntax::{Parse, SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::tree::right_token_at;
use crate::{Analysis, FileId};

/// What a name stands for.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DefKind {
    Symbol,
    /// A `MEMORY` region or a `REGION_ALIAS` of one.
    Region,
    /// An output section, also one in an `OVERLAY`.
    Section,
    /// A segment of `PHDRS`.
    Phdr,
    VersionNode,
}

/// A definition of a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Def {
    pub kind: DefKind,
    /// The name without the quotes of a quoted name.
    pub name: String,
    pub file: FileId,
    /// The range of the name as written (with the quotes of a quoted name).
    pub name_range: TextRange,
    /// The whole definition, e.g. a memory region line or an assignment
    /// with its `PROVIDE(...)` and `;`.
    pub full_range: TextRange,
    /// Whether it is a compound assignment, as `x += 1`, which reads the
    /// symbol it assigns: GNU ld stops there unless something else defines
    /// the symbol.
    pub compound: bool,
}

/// A use of a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    /// The kind of definition the name refers to.
    pub kind: DefKind,
    /// The name without the quotes of a quoted name.
    pub name: String,
    pub file: FileId,
    /// The range of the name as written.
    pub range: TextRange,
}

/// The definitions and uses of names in a set of files, each in document
/// order, file after file. Only [`Analysis::model`](crate::Analysis::model)
/// makes one, and none changes once made.
pub struct Model {
    defs: Vec<Def>,
    refs: Vec<Ref>,
    /// The indices of `defs`, sorted by kind and name, and those of one
    /// name in the order of `defs`.
    by_name: Vec<usize>,
}

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Model")
            .field("defs", &self.defs)
            .field("refs", &self.refs)
            .finish()
    }
}

impl Model {
    pub(crate) fn build<'a>(files: impl IntoIterator<Item = (FileId, &'a Parse)>) -> Model {
        let mut model = Model {
            defs: Vec::new(),
            refs: Vec::new(),
            by_name: Vec::new(),
        };
        for (file, parse) in files {
            Collector {
                file,
                model: &mut model,
                section_type: None,
            }
            .collect(&parse.syntax_node());
        }
        let mut by_name: Vec<usize> = (0..model.defs.len()).collect();
        // Stable, so that the indices of one name stay in order.
        by_name.sort_by_key(|&i| model.key(i));
        model.by_name = by_name;
        model
    }

    /// What `by_name` is sorted by.
    fn key(&self, i: usize) -> (u8, &str) {
        (self.defs[i].kind as u8, self.defs[i].name.as_str())
    }

    /// The definitions, in document order, file after file.
    pub fn defs(&self) -> &[Def] {
        &self.defs
    }

    /// The uses of names, in document order, file after file.
    pub fn refs(&self) -> &[Ref] {
        &self.refs
    }

    pub(crate) fn into_defs(self) -> Vec<Def> {
        self.defs
    }

    /// The definitions of `name` as a `kind`, in the order of `defs`.
    pub fn defs_named<'a>(
        &'a self,
        kind: DefKind,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Def> + 'a {
        let wanted = (kind as u8, name);
        let by_name = &self.by_name;
        let start = by_name.partition_point(|&i| self.key(i) < wanted);
        let len = by_name[start..].partition_point(|&i| self.key(i) == wanted);
        by_name[start..start + len]
            .iter()
            .map(move |&i| &self.defs[i])
    }

    /// The definition whose name is at `offset` in `file`, the end of the
    /// name included.
    pub fn def_at(&self, file: FileId, offset: TextSize) -> Option<&Def> {
        self.defs
            .iter()
            .find(|d| d.file == file && d.name_range.contains_inclusive(offset))
    }

    /// The use of a name at `offset` in `file`, the end of the name included.
    pub fn ref_at(&self, file: FileId, offset: TextSize) -> Option<&Ref> {
        self.refs
            .iter()
            .find(|r| r.file == file && r.range.contains_inclusive(offset))
    }
}

/// The names given as arguments to the command `keyword`, as in
/// `ENTRY(main)`, if `node` is that command.
pub(crate) fn command_args(node: &SyntaxNode, keyword: &str) -> Vec<Name> {
    let is_command = node.kind() == SyntaxKind::COMMAND
        && node.first_token().is_some_and(|t| t.text() == keyword);
    if !is_command {
        return Vec::new();
    }
    node.children()
        .filter(|n| n.kind() == SyntaxKind::ARG_LIST)
        .flat_map(|list| list.children().filter_map(Name::cast))
        .collect()
}

/// The node that defines `def`: the innermost one around its name that
/// defines a name, such as the `ASSIGNMENT` of a symbol, the
/// `MEMORY_REGION` or `REGION_ALIAS_CMD` of a region and the
/// `OUTPUT_SECTION` or `OVERLAY_SECTION` of a section.
pub(crate) fn defining_node(an: &Analysis, def: &Def) -> Option<SyntaxNode> {
    use SyntaxKind::*;
    let root = an.parse(def.file).syntax_node();
    let token = right_token_at(&root, def.name_range.start())?;
    token.parent_ancestors().find(|n| {
        matches!(
            n.kind(),
            ASSIGNMENT
                | MEMORY_REGION
                | REGION_ALIAS_CMD
                | OUTPUT_SECTION
                | OVERLAY_SECTION
                | PHDR
                | VERSION_NODE
        )
    })
}

/// The assignment that defines the symbol `def`.
pub(crate) fn assignment_of(an: &Analysis, def: &Def) -> Option<Assignment> {
    defining_node(an, def).and_then(Assignment::cast)
}

struct Collector<'a> {
    file: FileId,
    model: &'a mut Model,
    /// The last section type met, as in `(TYPE = SHT_PROGBITS)`. They do
    /// not nest, and the names in one come after it in the walk, so this
    /// tells whether a name is in one without walking up from the name
    /// through an expression of any depth.
    section_type: Option<TextRange>,
}

impl Collector<'_> {
    fn collect(&mut self, root: &SyntaxNode) {
        use SyntaxKind::*;
        for node in root.descendants() {
            match node.kind() {
                MEMORY_REGION => {
                    let name = MemoryRegion::cast(node.clone()).and_then(|r| r.name());
                    self.def(DefKind::Region, name, &node);
                }
                OUTPUT_SECTION => {
                    let name = OutputSection::cast(node.clone()).and_then(|s| s.name());
                    self.def(DefKind::Section, name, &node);
                }
                OVERLAY_SECTION => {
                    let name = OverlaySection::cast(node.clone()).and_then(|s| s.name());
                    self.def(DefKind::Section, name, &node);
                }
                PHDR => {
                    let name = Phdr::cast(node.clone()).and_then(|p| p.name());
                    self.def(DefKind::Phdr, name, &node);
                }
                VERSION_NODE => {
                    let name = VersionNode::cast(node.clone()).and_then(|v| v.name());
                    self.def(DefKind::VersionNode, name, &node);
                }
                ASSIGNMENT => self.assignment(&node),
                REGION_ALIAS_CMD => {
                    let Some(alias) = RegionAlias::cast(node.clone()) else {
                        continue;
                    };
                    self.def(DefKind::Region, alias.alias(), &node);
                    if let Some(region) = alias.region() {
                        self.reference(DefKind::Region, region.text(), region.syntax());
                    }
                }
                COMMAND => {
                    for (keyword, kind) in [
                        ("ENTRY", DefKind::Symbol),
                        ("EXTERN", DefKind::Symbol),
                        ("NOCROSSREFS", DefKind::Section),
                        ("NOCROSSREFS_TO", DefKind::Section),
                    ] {
                        for name in command_args(&node, keyword) {
                            self.reference(kind, name.text(), name.syntax());
                        }
                    }
                }
                INSERT_CMD => {
                    for name in node.children().filter_map(Name::cast) {
                        self.reference(DefKind::Section, name.text(), name.syntax());
                    }
                }
                SECTION_TYPE => self.section_type = Some(node.text_range()),
                NAME_REF => {
                    let in_section_type = self
                        .section_type
                        .is_some_and(|r| r.contains_range(node.text_range()));
                    if let Some(kind) = name_ref_kind(&node, in_section_type) {
                        let name = NameRef::cast(node.clone()).map(|n| n.text());
                        self.reference(kind, name.unwrap_or_default(), &node);
                    }
                }
                _ => {}
            }
        }
    }

    /// The target of `sym = expr`, `PROVIDE(sym = expr)` and the like.
    fn assignment(&mut self, node: &SyntaxNode) {
        let Some(assignment) = Assignment::cast(node.clone()) else {
            return;
        };
        let Some(target) = assignment.target() else {
            return;
        };
        let full = match node.parent() {
            Some(p) if p.kind() == SyntaxKind::PROVIDE => p,
            _ => node.clone(),
        };
        let compound = assignment
            .op()
            .is_some_and(|op| op.kind() != SyntaxKind::EQ);
        self.push_def(
            DefKind::Symbol,
            target.text(),
            target.syntax().text_range(),
            full.text_range(),
        );
        if let Some(def) = self.model.defs.last_mut() {
            def.compound = compound;
        }
    }

    fn def(&mut self, kind: DefKind, name: Option<Name>, full: &SyntaxNode) {
        if let Some(name) = name {
            self.push_def(
                kind,
                name.text(),
                name.syntax().text_range(),
                full.text_range(),
            );
        }
    }

    fn push_def(
        &mut self,
        kind: DefKind,
        name: String,
        name_range: TextRange,
        full_range: TextRange,
    ) {
        if name.is_empty() {
            return;
        }
        self.model.defs.push(Def {
            kind,
            name,
            file: self.file,
            name_range,
            full_range,
            compound: false,
        });
    }

    fn reference(&mut self, kind: DefKind, name: String, node: &SyntaxNode) {
        if name.is_empty() {
            return;
        }
        self.model.refs.push(Ref {
            kind,
            name,
            file: self.file,
            range: node.text_range(),
        });
    }
}

/// What the argument of the builtin function `func` names, for the
/// functions whose argument is a memory region or an output section, as in
/// `ORIGIN(RAM)` and `SIZEOF(.text)`.
pub(crate) fn name_arg_kind(func: &str) -> Option<DefKind> {
    match func {
        "ORIGIN" | "LENGTH" => Some(DefKind::Region),
        "ADDR" | "SIZEOF" | "LOADADDR" | "ALIGNOF" => Some(DefKind::Section),
        _ => None,
    }
}

/// What a `NAME_REF` refers to, from where it is; `None` if it is no use
/// of a defined name (an assignment target, a keyword argument such as
/// `MAXPAGESIZE` in `CONSTANT(...)`, a section type such as `SHT_PROGBITS`
/// when `in_section_type`, as the [`Collector`] tells).
fn name_ref_kind(name_ref: &SyntaxNode, in_section_type: bool) -> Option<DefKind> {
    use SyntaxKind::*;
    let parent = name_ref.parent()?;
    match parent.kind() {
        REGION_REF | LMA_REGION_REF => return Some(DefKind::Region),
        // `:NONE` places a section in no segment.
        PHDR_REF => {
            let none = NameRef::cast(name_ref.clone()).is_some_and(|n| n.text() == "NONE");
            return (!none).then_some(DefKind::Phdr);
        }
        VERSION_NODE => return Some(DefKind::VersionNode),
        ASSIGNMENT => {
            let target = Assignment::cast(parent.clone()).and_then(|a| a.target());
            if target.is_some_and(|t| t.syntax() == name_ref) {
                return None;
            }
        }
        ARG_LIST => {
            if let Some(call) = parent.parent().and_then(CallExpr::cast) {
                let func = call.func_name();
                if let Some(kind) = name_arg_kind(&func) {
                    return Some(kind);
                }
                match func.as_str() {
                    "CONSTANT" => return None,
                    // The segment name, as in `SEGMENT_START(text , 0x400000)`.
                    "SEGMENT_START"
                        if parent
                            .children()
                            .find_map(Expr::cast)
                            .is_some_and(|first| first.syntax() == name_ref) =>
                    {
                        return None
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    // `.` alone is a `DOT_EXPR`, no `NAME_REF`.
    let text = name_ref.text();
    if text == "SIZEOF_HEADERS" || in_section_type {
        return None;
    }
    Some(DefKind::Symbol)
}
