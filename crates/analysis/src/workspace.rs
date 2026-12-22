//! The files of an analysis and the `INCLUDE` graph between them.
//!
//! Files come from the client (`set_file`) or, when an `INCLUDE` names a
//! file the client did not give, from disk. The include graph is rebuilt
//! whenever a file is set or removed: each file given by the client is a
//! root, and every file reachable from a root through `INCLUDE`s is kept;
//! files read from disk that are no longer reachable are dropped.
//!
//! `INCLUDE path` is looked up, in this order, relative to the directory of
//! the including file, then in that file's `SEARCH_DIR`s, then in those of
//! the root it was reached from. A relative `SEARCH_DIR` is relative to the
//! directory of the file that names it.
//!
//! GNU ld reads an included file as the inside of the block the `INCLUDE`
//! is in, so each file is parsed in the context of the `INCLUDE`s that name
//! it; see [`Workspace::update_kinds`].

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use syntax::ast::{AstNode, IncludeCmd, Name};
use syntax::{FragmentKind, NodeOrToken, Parse, SyntaxKind, SyntaxNode, TextRange};

use crate::model::command_args;
use crate::FileId;

#[derive(Default)]
pub(crate) struct Workspace {
    /// The path of every file id ever handed out, by id.
    paths: Vec<PathBuf>,
    ids: HashMap<PathBuf, FileId>,
    /// The loaded files by id; `None` for removed or dropped ones.
    files: Vec<Option<File>>,
    /// For each file, the files that include it.
    includers: HashMap<FileId, Vec<FileId>>,
    /// The files whose tree changed in the change being made: the file
    /// set or removed, and files read from disk, dropped or parsed in
    /// another context.
    changed: HashSet<FileId>,
}

struct File {
    text: String,
    from_disk: bool,
    /// What the file is parsed as.
    kind: FragmentKind,
    /// The syntax tree of the file parsed as `kind`.
    parse: Parse,
    /// The trees of the file parsed as other kinds before, kept for when
    /// its context changes back.
    other_parses: HashMap<FragmentKind, Parse>,
    /// The `INCLUDE`s in `parse`.
    includes: Vec<Include>,
    /// The `SEARCH_DIR`s in `parse`, made absolute against the directory of
    /// the file if it is.
    search_dirs: Vec<PathBuf>,
}

struct Include {
    /// The path as written, without quotes.
    path: String,
    /// The range of the path as written.
    range: TextRange,
    /// What the included file is read as here.
    context: FragmentKind,
    target: Option<FileId>,
}

impl File {
    fn new(path: &Path, text: String, from_disk: bool, kind: FragmentKind) -> File {
        let parse = syntax::parse_fragment(&text, kind);
        let mut file = File {
            text,
            from_disk,
            kind,
            parse,
            other_parses: HashMap::new(),
            includes: Vec::new(),
            search_dirs: Vec::new(),
        };
        file.index(path);
        file
    }

    /// Makes the file parsed as `kind`, parsing it anew unless it was
    /// parsed so before, and reads its `INCLUDE`s (with no targets) and
    /// `SEARCH_DIR`s again.
    fn set_kind(&mut self, path: &Path, kind: FragmentKind) {
        if kind == self.kind {
            return;
        }
        let parse = match self.other_parses.remove(&kind) {
            Some(parse) => parse,
            None => syntax::parse_fragment(&self.text, kind),
        };
        let old = std::mem::replace(&mut self.parse, parse);
        self.other_parses.insert(self.kind, old);
        self.kind = kind;
        self.index(path);
    }

    /// What the file is parsed as when no `INCLUDE` names it: a script,
    /// unless it has syntax errors as one, does not start with the keyword
    /// of a top-level command (statements such as `INCLUDE` and `PROVIDE`
    /// aside), and parses without errors as the inside of
    /// a `MEMORY` block, a `SECTIONS` block or an output section (tried in
    /// this order) with something in it found only there (see
    /// [`holds_block_content`]). Such a file is most likely included in
    /// that block by a script that is not open; a half-typed script such as
    /// `SECTIONS` or `SE` is not.
    fn standalone_kind(&mut self) -> FragmentKind {
        use FragmentKind::*;
        let script = self.parse_as(Script);
        if script.errors().is_empty() || starts_with_command(&script.syntax_node()) {
            return Script;
        }
        [MemoryBody, SectionsBody, OutputSectionBody]
            .into_iter()
            .find(|&kind| {
                let parse = self.parse_as(kind);
                parse.errors().is_empty() && holds_block_content(parse, kind)
            })
            .unwrap_or(Script)
    }

    /// The tree of the file parsed as `kind`; one other than `self.kind`
    /// is kept in `other_parses`.
    fn parse_as(&mut self, kind: FragmentKind) -> &Parse {
        if kind == self.kind {
            return &self.parse;
        }
        self.other_parses
            .entry(kind)
            .or_insert_with(|| syntax::parse_fragment(&self.text, kind))
    }

    /// Reads the `INCLUDE`s and `SEARCH_DIR`s from `parse`, in one walk
    /// over the tree.
    fn index(&mut self, path: &Path) {
        let dir = parent_dir(path);
        self.includes.clear();
        self.search_dirs.clear();
        for node in include_and_search_dir_commands(&self.parse.syntax_node()) {
            if let Some(cmd) = IncludeCmd::cast(node.clone()) {
                if let Some(name) = cmd.syntax().children().find_map(Name::cast) {
                    self.includes.push(Include {
                        path: name.text(),
                        range: name.syntax().text_range(),
                        context: include_context(cmd.syntax(), self.kind),
                        target: None,
                    });
                }
            }
            for name in command_args(&node, "SEARCH_DIR") {
                self.search_dirs.push(normalize(&dir.join(name.text())));
            }
        }
    }
}

/// The `INCLUDE` commands and the `SEARCH_DIR` commands (`COMMAND` nodes
/// whose first token is `SEARCH_DIR`) of the tree `root`, in preorder,
/// `root` included. They are found in the green tree, which makes no
/// handle for each node it walks, as `SyntaxNode::descendants` does; a
/// handle is made for each command found, from the root down.
pub(crate) fn include_and_search_dir_commands(root: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut found = Vec::new();
    let is_search_dir = |node: &SyntaxNode| {
        node.kind() == SyntaxKind::COMMAND
            && node.first_token().is_some_and(|t| t.text() == "SEARCH_DIR")
    };
    if root.kind() == SyntaxKind::INCLUDE_CMD || is_search_dir(root) {
        found.push(root.clone());
    }
    let green = root.green();
    // The ranges of the nodes from below the root down to the one being
    // walked, and the children left to walk of each node from the root
    // down, with where the next of them starts.
    let mut path: Vec<TextRange> = Vec::new();
    let mut stack = vec![(green.children(), root.text_range().start())];
    while let Some((children, start)) = stack.last_mut() {
        let Some(child) = children.next() else {
            stack.pop();
            path.pop();
            continue;
        };
        let range = TextRange::at(*start, child.text_len());
        *start = range.end();
        let NodeOrToken::Node(node) = child else {
            continue;
        };
        path.push(range);
        stack.push((node.children(), range.start()));
        let wanted = if node.kind() == SyntaxKind::INCLUDE_CMD.into() {
            true
        } else if node.kind() == SyntaxKind::COMMAND.into() {
            // The first token, as `SyntaxNode::first_token` finds it.
            let mut first = node;
            let text = loop {
                match first.children().next() {
                    Some(NodeOrToken::Node(child)) => first = child,
                    Some(NodeOrToken::Token(token)) => break Some(token.text()),
                    None => break None,
                }
            };
            text == Some("SEARCH_DIR")
        } else {
            false
        };
        if wanted {
            // Each range of the path is that of a child of the node before,
            // which no other child holds: none of them is empty.
            let mut found_node = root.clone();
            for &range in &path {
                found_node = match found_node.child_or_token_at_range(range) {
                    Some(NodeOrToken::Node(child)) => child,
                    _ => unreachable!("the path is one of nodes of the tree"),
                };
            }
            found.push(found_node);
        }
    }
    found
}

/// Statements written the same at the top level, directly in `SECTIONS`
/// and in output section bodies, which a fragment may start with.
pub(crate) const BLOCK_STATEMENTS: &[&str] =
    &["PROVIDE", "PROVIDE_HIDDEN", "HIDDEN", "ASSERT", "INCLUDE"];

/// Whether the first token of `root`, comments aside, is the keyword of a
/// top-level command, such as `SECTIONS` or `ENTRY`, other than one of
/// [`BLOCK_STATEMENTS`].
fn starts_with_command(root: &SyntaxNode) -> bool {
    root.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
        .is_some_and(|t| {
            t.kind() == SyntaxKind::IDENT
                && syntax::is_top_level_keyword(t.text())
                && !BLOCK_STATEMENTS.contains(&t.text())
        })
}

/// Whether `parse`, a file parsed as the inside of a block of `kind`, holds
/// something found only there: a memory region; an output section or an
/// `OVERLAY`; an input section description with its sections, `KEEP`, a
/// data or `FILL` command, or a sorting keyword. A file name alone does
/// not count, as any half-typed word reads as one, nor do the file names
/// that GNU ld reads where an assignment such as `x=ALIGN(4);` was meant.
fn holds_block_content(parse: &Parse, kind: FragmentKind) -> bool {
    use SyntaxKind::*;
    let misread = |node: &SyntaxNode| {
        parse
            .assignments_read_as_files()
            .iter()
            .any(|run| run.contains_range(node.text_range()))
    };
    parse.syntax_node().descendants().any(|node| match kind {
        FragmentKind::Script => true,
        FragmentKind::MemoryBody => node.kind() == MEMORY_REGION,
        FragmentKind::SectionsBody => matches!(node.kind(), OUTPUT_SECTION | OVERLAY_CMD),
        FragmentKind::OutputSectionBody => match node.kind() {
            INPUT_SECTION => {
                node.children().any(|c| c.kind() == SECTION_PATTERN_LIST) && !misread(&node)
            }
            KEEP | DATA_CMD | FILL_CMD | SORT_SPEC => true,
            _ => false,
        },
    })
}

/// What a file included by `include` is read as: the inside of the block
/// around `include`, or, outside of any, what the file of `include` is
/// read as (`file_kind`).
fn include_context(include: &SyntaxNode, file_kind: FragmentKind) -> FragmentKind {
    include
        .ancestors()
        .find_map(|node| match node.kind() {
            SyntaxKind::MEMORY_CMD => Some(FragmentKind::MemoryBody),
            SyntaxKind::SECTIONS_CMD => Some(FragmentKind::SectionsBody),
            SyntaxKind::SECTION_BODY => Some(FragmentKind::OutputSectionBody),
            _ => None,
        })
        .unwrap_or(file_kind)
}

impl Workspace {
    /// Sets the text of the file at `path`. Returns its id, and the files
    /// whose include closure or the trees in it may have changed (see
    /// [`Workspace::affected`]).
    pub(crate) fn set_file(&mut self, path: PathBuf, text: String) -> (FileId, HashSet<FileId>) {
        let id = self.intern(normalize(&path));
        let before = self.edges();
        // Most likely the file is still included where it was.
        let kind = self.kind(id);
        let file = File::new(&self.paths[index(id)], text, false, kind);
        self.files[index(id)] = Some(file);
        self.changed.insert(id);
        self.resolve_includes();
        (id, self.affected(before))
    }

    /// Forgets the text given for `id`. Returns the files whose include
    /// closure or the trees in it may have changed (see
    /// [`Workspace::affected`]).
    pub(crate) fn remove_file(&mut self, id: FileId) -> HashSet<FileId> {
        let before = self.edges();
        match self.files.get_mut(index(id)) {
            Some(slot) => *slot = None,
            None => return HashSet::new(),
        }
        self.changed.insert(id);
        self.resolve_includes();
        self.affected(before)
    }

    /// The include edges, as (includer, included file) pairs.
    fn edges(&self) -> Vec<(FileId, FileId)> {
        self.includers
            .iter()
            .flat_map(|(&target, includers)| includers.iter().map(move |&from| (from, target)))
            .collect()
    }

    /// The files connected through `INCLUDE`s, before the change (`before`
    /// holds the edges then) or after it, to a file whose tree changed
    /// (`self.changed`, which this empties).
    ///
    /// The include closure of a file holds only files connected to it, and
    /// only the trees of the files of the closure make its model. Unless a
    /// tree changed, an `INCLUDE` names another file only if a file
    /// appeared or went where it is looked up, and that file is one whose
    /// tree changed. So the closure of a file and the trees in it stay the
    /// same unless it is connected to such a file by the edges before or
    /// after the change. Both count, mixed: when an `INCLUDE` names a new
    /// file, the one it named before is connected to the new one only
    /// through the includer, by an edge before and one after.
    fn affected(&mut self, before: Vec<(FileId, FileId)>) -> HashSet<FileId> {
        let mut neighbours: HashMap<FileId, Vec<FileId>> = HashMap::new();
        for (from, to) in before.into_iter().chain(self.edges()) {
            neighbours.entry(from).or_default().push(to);
            neighbours.entry(to).or_default().push(from);
        }
        let mut affected = std::mem::take(&mut self.changed);
        let mut stack: Vec<FileId> = affected.iter().copied().collect();
        while let Some(f) = stack.pop() {
            for &next in neighbours.get(&f).into_iter().flatten() {
                if affected.insert(next) {
                    stack.push(next);
                }
            }
        }
        affected
    }

    /// The loaded files, in id order.
    pub(crate) fn files(&self) -> Vec<FileId> {
        (0..self.files.len())
            .filter(|&i| self.files[i].is_some())
            .map(|i| FileId(i as u32))
            .collect()
    }

    pub(crate) fn path(&self, id: FileId) -> &Path {
        &self.paths[index(id)]
    }

    /// The text of a loaded file; empty for a removed one.
    pub(crate) fn text(&self, id: FileId) -> &str {
        self.file(id).map_or("", |f| &f.text)
    }

    /// The syntax tree of a loaded file, parsed as [`Workspace::kind`];
    /// that of an empty file for a removed one.
    pub(crate) fn parse(&self, id: FileId) -> &Parse {
        static EMPTY: OnceLock<Parse> = OnceLock::new();
        match self.file(id) {
            Some(f) => &f.parse,
            None => EMPTY.get_or_init(|| syntax::parse("")),
        }
    }

    /// What a loaded file is parsed as; a removed one is a script.
    pub(crate) fn kind(&self, id: FileId) -> FragmentKind {
        self.file(id).map_or(FragmentKind::Script, |f| f.kind)
    }

    /// The loaded file at `path`.
    pub(crate) fn file_for_path(&self, path: &Path) -> Option<FileId> {
        let id = *self.ids.get(&normalize(path))?;
        self.file(id).is_some().then_some(id)
    }

    /// `id` first, then, in id order, every file that includes `id`
    /// (directly or not) and every file that one of these or `id` includes
    /// (directly or not). Two scripts that include the same file are not
    /// in each other's closure.
    pub(crate) fn include_closure(&self, id: FileId) -> Vec<FileId> {
        let mut includers = HashSet::from([id]);
        let mut stack = vec![id];
        while let Some(f) = stack.pop() {
            for &includer in self.includers.get(&f).into_iter().flatten() {
                if includers.insert(includer) {
                    stack.push(includer);
                }
            }
        }
        let mut seen = includers.clone();
        let mut stack: Vec<FileId> = includers.into_iter().collect();
        while let Some(f) = stack.pop() {
            let included = self
                .file(f)
                .into_iter()
                .flat_map(|file| file.includes.iter().filter_map(|i| i.target));
            for target in included {
                if seen.insert(target) {
                    stack.push(target);
                }
            }
        }
        let mut others: Vec<FileId> = seen.into_iter().filter(|&f| f != id).collect();
        others.sort_by_key(|f| f.0);
        let mut closure = vec![id];
        closure.extend(others);
        closure
    }

    /// The files whose `INCLUDE`s name `id`.
    pub(crate) fn includers(&self, id: FileId) -> &[FileId] {
        self.includers.get(&id).map_or(&[], Vec::as_slice)
    }

    /// A file that an `INCLUDE` of `id` names but that is parsed as
    /// something other than what this `INCLUDE` reads it as, because
    /// another `INCLUDE` decides its context.
    pub(crate) fn include_read_otherwise(&self, id: FileId) -> Option<FileId> {
        self.file(id)?
            .includes
            .iter()
            .find_map(|i| i.target.filter(|&t| self.kind(t) != i.context))
    }

    /// The `INCLUDE`s of `id` that name a file found, in document order:
    /// the range of the path of each, and the file.
    pub(crate) fn resolved_includes(&self, id: FileId) -> Vec<(TextRange, FileId)> {
        self.file(id)
            .into_iter()
            .flat_map(|f| &f.includes)
            .filter_map(|i| Some((i.range, i.target?)))
            .collect()
    }

    /// The `INCLUDE`s of `id` that name no file found: the range and text
    /// of each path.
    pub(crate) fn unresolved_includes(&self, id: FileId) -> Vec<(TextRange, String)> {
        self.file(id)
            .into_iter()
            .flat_map(|f| &f.includes)
            .filter(|i| i.target.is_none())
            .map(|i| (i.range, i.path.clone()))
            .collect()
    }

    fn file(&self, id: FileId) -> Option<&File> {
        self.files.get(index(id))?.as_ref()
    }

    fn intern(&mut self, path: PathBuf) -> FileId {
        if let Some(&id) = self.ids.get(&path) {
            return id;
        }
        let id = FileId(u32::try_from(self.paths.len()).expect("too many files"));
        self.paths.push(path.clone());
        self.files.push(None);
        self.ids.insert(path, id);
        id
    }

    /// Resolves every `INCLUDE` reachable from a root, reading files from
    /// disk as needed, parses each file in its context, and drops files
    /// read from disk that are no longer reachable.
    fn resolve_includes(&mut self) {
        let mut reached = self.resolve_targets();
        // A file parsed in a new context can have other `INCLUDE`s, or the
        // same ones in other blocks, so this repeats until the contexts
        // settle. Each round settles at least the next level of nesting,
        // unless contexts go round an include cycle; the bound stops that.
        for _ in 0..=self.files.len() {
            if !self.update_kinds(&reached) {
                break;
            }
            reached = self.resolve_targets();
        }
        for (i, slot) in self.files.iter_mut().enumerate() {
            let from_disk = slot.as_ref().is_some_and(|f| f.from_disk);
            if from_disk && !reached.contains(&FileId(i as u32)) {
                *slot = None;
                self.changed.insert(FileId(i as u32));
            }
        }
        self.includers.clear();
        for (i, file) in self.files.iter().enumerate() {
            for target in file
                .iter()
                .flat_map(|f| &f.includes)
                .filter_map(|i| i.target)
            {
                self.includers
                    .entry(target)
                    .or_default()
                    .push(FileId(i as u32));
            }
        }
    }

    /// Sets the target of every `INCLUDE` reachable from a root, reading
    /// files from disk as needed. Returns the files reached.
    fn resolve_targets(&mut self) -> HashSet<FileId> {
        for file in self.files.iter_mut().flatten() {
            for include in &mut file.includes {
                include.target = None;
            }
        }
        let roots: Vec<FileId> = (0..self.files.len())
            .map(|i| FileId(i as u32))
            .filter(|&id| self.file(id).is_some_and(|f| !f.from_disk))
            .collect();
        let mut reached: HashSet<FileId> = roots.iter().copied().collect();
        for &root in &roots {
            let root_dirs = self.file(root).map(|f| f.search_dirs.clone());
            let root_dirs = root_dirs.unwrap_or_default();
            let mut seen = HashSet::from([root]);
            let mut stack = vec![root];
            while let Some(from) = stack.pop() {
                let count = self.file(from).map_or(0, |f| f.includes.len());
                for i in 0..count {
                    // A file reached from several roots keeps the first
                    // target found for an include.
                    let target = match self.include(from, i).target {
                        Some(target) => Some(target),
                        None => {
                            let target = self.resolve(from, i, &root_dirs);
                            self.include_mut(from, i).target = target;
                            target
                        }
                    };
                    if let Some(target) = target {
                        reached.insert(target);
                        if seen.insert(target) {
                            stack.push(target);
                        }
                    }
                }
            }
        }
        reached
    }

    /// Parses each `reached` file in the context of the `INCLUDE`s that name
    /// it: the first of them, in the file with the lowest id. So all of them
    /// decide when they agree, and the file with the lowest id when they do
    /// not. A file that no `INCLUDE` names is parsed as its
    /// [`File::standalone_kind`]. Files not reached are about to be dropped
    /// and are left alone. Returns whether a file got a new context; its
    /// `INCLUDE`s then need resolving again.
    fn update_kinds(&mut self, reached: &HashSet<FileId>) -> bool {
        let mut kinds: HashMap<FileId, FragmentKind> = HashMap::new();
        for include in self.files.iter().flatten().flat_map(|f| &f.includes) {
            if let Some(target) = include.target {
                kinds.entry(target).or_insert(include.context);
            }
        }
        let mut changed = false;
        for (i, slot) in self.files.iter_mut().enumerate() {
            let id = FileId(i as u32);
            let Some(file) = slot else { continue };
            if !reached.contains(&id) {
                continue;
            }
            let kind = match kinds.get(&id) {
                Some(&kind) => kind,
                None => file.standalone_kind(),
            };
            if kind != file.kind {
                file.set_kind(&self.paths[i], kind);
                self.changed.insert(id);
                changed = true;
            }
        }
        changed
    }

    fn include(&self, file: FileId, i: usize) -> &Include {
        &self.file(file).expect("file is loaded").includes[i]
    }

    fn include_mut(&mut self, file: FileId, i: usize) -> &mut Include {
        let file = self.files[index(file)].as_mut().expect("file is loaded");
        &mut file.includes[i]
    }

    /// The file that include `i` of `from` names, looked up next to `from`,
    /// in its search dirs, then in `root_dirs`.
    fn resolve(&mut self, from: FileId, i: usize, root_dirs: &[PathBuf]) -> Option<FileId> {
        let file = self.file(from)?;
        let rel = Path::new(&file.includes[i].path);
        let dir = parent_dir(self.path(from));
        let mut candidates: Vec<PathBuf> = Vec::new();
        for dir in std::iter::once(dir.as_path())
            .chain(file.search_dirs.iter().map(PathBuf::as_path))
            .chain(root_dirs.iter().map(PathBuf::as_path))
        {
            let candidate = normalize(&dir.join(rel));
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        let context = file.includes[i].context;
        candidates.into_iter().find_map(|c| self.load(c, context))
    }

    /// The loaded file at `path` (normalized), else the file read from disk
    /// there, if it is a regular file that can be read; this one is parsed
    /// as `kind`.
    fn load(&mut self, path: PathBuf, kind: FragmentKind) -> Option<FileId> {
        if let Some(&id) = self.ids.get(&path) {
            if self.file(id).is_some() {
                return Some(id);
            }
        }
        // Not a device or FIFO, which could block or never end.
        if !fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let id = self.intern(path);
        self.files[index(id)] = Some(File::new(&self.paths[index(id)], text, true, kind));
        self.changed.insert(id);
        Some(id)
    }
}

fn index(id: FileId) -> usize {
    id.0 as usize
}

fn parent_dir(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// `path` with `.` components removed and `..` applied lexically, without
/// looking at the file system (symlinks are not resolved).
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                // `/..` is `/`.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}
