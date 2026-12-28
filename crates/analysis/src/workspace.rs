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
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use syntax::ast::{AstNode, IncludeCmd, Name};
use syntax::{FragmentKind, Parse, SyntaxKind, SyntaxNode, TextRange};

use crate::model::command_args;
use crate::tree::{first_token_text, kind_of, nodes_where};
use crate::FileId;

/// The largest file read from disk for an `INCLUDE` (16 MiB): keeps an
/// `INCLUDE` of a huge file from exhausting memory or overflowing `TextSize`.
const MAX_DISK_FILE_BYTES: u64 = 16 * 1024 * 1024;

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
        if let Some(script) = self.cached_parse(FragmentKind::Script) {
            if read_standalone_as(script, FragmentKind::Script) {
                return FragmentKind::Script;
            }
        } else {
            let script = syntax::parse_fragment(&self.text, FragmentKind::Script);
            if read_standalone_as(&script, FragmentKind::Script) {
                self.other_parses.insert(FragmentKind::Script, script);
                return FragmentKind::Script;
            }
        }
        for &kind in &STANDALONE_KINDS[1..] {
            if let Some(parse) = self.cached_parse(kind) {
                if read_standalone_as(parse, kind) {
                    return kind;
                }
                continue;
            }
            let parse = syntax::parse_fragment(&self.text, kind);
            if read_standalone_as(&parse, kind) {
                // Keep only the winning parse so `set_kind` reuses it without
                // reparsing; failed speculative parses are discarded.
                self.other_parses.insert(kind, parse);
                return kind;
            }
        }
        FragmentKind::Script
    }

    /// The already-built tree of the file as `kind`, if any.
    fn cached_parse(&self, kind: FragmentKind) -> Option<&Parse> {
        if kind == self.kind {
            Some(&self.parse)
        } else {
            self.other_parses.get(&kind)
        }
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

/// The kinds a file that no `INCLUDE` names may be parsed as, in the order
/// they are tried (see `File::standalone_kind`).
const STANDALONE_KINDS: [FragmentKind; 4] = [
    FragmentKind::Script,
    FragmentKind::MemoryBody,
    FragmentKind::SectionsBody,
    FragmentKind::OutputSectionBody,
];

/// Whether a file that no `INCLUDE` names, whose tree as `kind` is
/// `parse`, is parsed as `kind`, the kinds before it in
/// [`STANDALONE_KINDS`] aside: as a script, if it has no syntax errors as
/// one, starts with a top-level command, or contains a top-level block
/// (`SECTIONS`, `MEMORY`, `PHDRS`, `VERSION`); as the inside of a block, if
/// it has none so and holds something found only there.
fn read_standalone_as(parse: &Parse, kind: FragmentKind) -> bool {
    if kind == FragmentKind::Script {
        if parse.errors().is_empty() {
            return true;
        }
        let root = parse.syntax_node();
        starts_with_command(&root) || has_top_level_only_command(&root)
    } else {
        parse.errors().is_empty() && holds_block_content(parse, kind)
    }
}

/// Whether `root` (parsed as a script) contains a top-level-only command
/// (`SECTIONS`, `MEMORY`, `PHDRS`, `VERSION`, `REGION_ALIAS`, `INSERT`, or
/// any `COMMAND` other than `ENTRY`), which cannot appear inside any
/// fragment block.
fn has_top_level_only_command(root: &SyntaxNode) -> bool {
    root.green().children().any(|child| {
        child
            .as_node()
            .is_some_and(|node| match kind_of(node.kind()) {
                SyntaxKind::SECTIONS_CMD
                | SyntaxKind::MEMORY_CMD
                | SyntaxKind::PHDRS_CMD
                | SyntaxKind::VERSION_CMD
                | SyntaxKind::REGION_ALIAS_CMD
                | SyntaxKind::INSERT_CMD => true,
                SyntaxKind::COMMAND => first_token_text(node) != Some("ENTRY"),
                _ => false,
            })
    })
}

/// The tree of `text` as a file that no `INCLUDE` names is parsed (see
/// `File::standalone_kind`).
pub(crate) fn standalone_parse(text: &str) -> Parse {
    let script = syntax::parse_fragment(text, FragmentKind::Script);
    if read_standalone_as(&script, FragmentKind::Script) {
        return script;
    }
    STANDALONE_KINDS[1..]
        .iter()
        .map(|&kind| (kind, syntax::parse_fragment(text, kind)))
        .find(|(kind, parse)| read_standalone_as(parse, *kind))
        .map_or(script, |(_, parse)| parse)
}

/// The `INCLUDE` commands and the `SEARCH_DIR` commands (`COMMAND` nodes
/// whose first token is `SEARCH_DIR`) of the tree `root`, in preorder,
/// `root` included, found in the green tree (see [`nodes_where`]). Both
/// hold their keyword, so none is empty.
pub(crate) fn include_and_search_dir_commands(root: &SyntaxNode) -> Vec<SyntaxNode> {
    nodes_where(root, |node| match kind_of(node.kind()) {
        SyntaxKind::INCLUDE_CMD => true,
        SyntaxKind::COMMAND => first_token_text(node) == Some("SEARCH_DIR"),
        _ => false,
    })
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
/// data, string or `FILL` command, `CREATE_OBJECT_SYMBOLS`, `CONSTRUCTORS`,
/// `LINKER_VERSION`, or a sorting keyword. A file name alone does
/// not count, as any half-typed word reads as one, nor do the file names
/// that GNU ld reads where an assignment such as `x=ALIGN(4);` was meant.
fn holds_block_content(parse: &Parse, kind: FragmentKind) -> bool {
    use SyntaxKind::*;
    let misread = |node: &SyntaxNode| {
        let runs = parse.assignments_read_as_files();
        let target = node.text_range();
        let idx = runs.partition_point(|r| r.start() <= target.start());
        idx > 0 && runs[idx - 1].contains_range(target)
    };
    parse.syntax_node().descendants().any(|node| match kind {
        FragmentKind::Script => true,
        FragmentKind::MemoryBody => node.kind() == MEMORY_REGION,
        FragmentKind::SectionsBody => matches!(node.kind(), OUTPUT_SECTION | OVERLAY_CMD),
        FragmentKind::OutputSectionBody => match node.kind() {
            INPUT_SECTION => {
                node.children().any(|c| c.kind() == SECTION_PATTERN_LIST) && !misread(&node)
            }
            KEEP
            | DATA_CMD
            | ASCIZ_CMD
            | FILL_CMD
            | SORT_SPEC
            | CREATE_OBJECT_SYMBOLS
            | CONSTRUCTORS
            | LINKER_VERSION => true,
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
        // Capture previous state if this was already an open buffer so common
        // keystrokes that do not alter `INCLUDE`s or `SEARCH_DIR`s avoid
        // clearing targets or re-statting the filesystem.
        let prev_open = self.file(id).filter(|f| !f.from_disk).map(|old| {
            let includes: Vec<(String, FragmentKind, Option<FileId>)> = old
                .includes
                .iter()
                .map(|inc| (inc.path.clone(), inc.context, inc.target))
                .collect();
            (old.kind, includes, old.search_dirs.clone())
        });
        let kind = prev_open.as_ref().map_or(self.kind(id), |(k, _, _)| *k);
        let mut file = File::new(&self.paths[index(id)], text, false, kind);
        if let Some((_, old_includes, old_search_dirs)) = prev_open {
            if self.includers(id).is_empty() {
                let new_kind = file.standalone_kind();
                if new_kind != file.kind {
                    file.set_kind(&self.paths[index(id)], new_kind);
                }
            }
            let same_includes = file.includes.len() == old_includes.len()
                && file
                    .includes
                    .iter()
                    .zip(&old_includes)
                    .all(|(inc, (p, ctx, _))| inc.path == *p && inc.context == *ctx);
            let same_search_dirs = file.search_dirs == old_search_dirs;
            if same_includes && same_search_dirs {
                for (inc, (_, _, target)) in file.includes.iter_mut().zip(old_includes) {
                    inc.target = target;
                }
                self.files[index(id)] = Some(file);
                self.changed.insert(id);
                return (id, self.affected(before));
            }
            let mut dirty = if same_search_dirs {
                HashSet::from([id])
            } else {
                self.reachable_from(&HashSet::from([id]))
            };
            dirty.insert(id);
            self.files[index(id)] = Some(file);
            self.changed.insert(id);
            self.resolve_includes_with(false, dirty, false);
            return (id, self.affected(before));
        }
        self.files[index(id)] = Some(file);
        self.changed.insert(id);
        self.resolve_includes_with(true, HashSet::new(), false);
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
        self.resolve_includes_with(true, HashSet::new(), false);
        self.affected(before)
    }

    /// Reloads disk-backed files (`from_disk == true`), dropping any that
    /// disappeared on disk, and retries unresolved `INCLUDE`s. Open client
    /// buffers (`from_disk == false`) are never modified.
    ///
    /// When `paths` is empty, every disk-backed file is checked and all
    /// unresolved `INCLUDE`s are retried. When `paths` is non-empty, only
    /// matching disk-backed files are reloaded/removed, and unresolved
    /// `INCLUDE`s are retried if any given path is not currently loaded.
    pub(crate) fn reload_disk_files(&mut self, paths: &[PathBuf]) -> HashSet<FileId> {
        let before = self.edges();
        let mut dirty = HashSet::new();
        let mut any_removed = false;
        let mut retry_unresolved = false;

        if paths.is_empty() {
            retry_unresolved = true;
            let disk_ids: Vec<FileId> = (0..self.files.len())
                .filter(|&i| self.files[i].as_ref().is_some_and(|f| f.from_disk))
                .map(|i| FileId(i as u32))
                .collect();
            for id in disk_ids {
                self.reload_one_disk_file(id, &mut dirty, &mut any_removed);
            }
        } else {
            for raw in paths {
                let path = normalize(raw);
                match self.ids.get(&path).copied() {
                    Some(id) if self.file(id).is_some() => {
                        if self.file(id).is_some_and(|f| f.from_disk) {
                            self.reload_one_disk_file(id, &mut dirty, &mut any_removed);
                        }
                    }
                    _ => {
                        retry_unresolved = true;
                    }
                }
            }
            if !any_removed && !retry_unresolved && dirty.is_empty() {
                return HashSet::new();
            }
        }

        self.resolve_includes_with(any_removed, dirty, retry_unresolved);
        self.affected(before)
    }

    /// Reloads the single disk-backed file `id` from disk, updating `dirty`
    /// and `any_removed` if its content changed or it disappeared.
    fn reload_one_disk_file(
        &mut self,
        id: FileId,
        dirty: &mut HashSet<FileId>,
        any_removed: &mut bool,
    ) {
        let path = self.paths[index(id)].clone();
        match read_disk_file(&path) {
            Some(new_text) => {
                let Some(old) = self.file(id) else { return };
                if old.text == new_text {
                    return;
                }
                let old_kind = old.kind;
                let old_search_dirs = old.search_dirs.clone();
                let new_file = File::new(&path, new_text, true, old_kind);
                if new_file.search_dirs != old_search_dirs {
                    dirty.extend(self.reachable_from(&HashSet::from([id])));
                }
                dirty.insert(id);
                self.files[index(id)] = Some(new_file);
                self.changed.insert(id);
            }
            None => {
                self.files[index(id)] = None;
                self.changed.insert(id);
                *any_removed = true;
            }
        }
    }

    /// All files reachable from `seeds` by following currently resolved
    /// `INCLUDE` edges, `seeds` included.
    fn reachable_from(&self, seeds: &HashSet<FileId>) -> HashSet<FileId> {
        let mut seen = seeds.clone();
        let mut stack: Vec<FileId> = seeds.iter().copied().collect();
        while let Some(f) = stack.pop() {
            let targets = self
                .file(f)
                .into_iter()
                .flat_map(|file| file.includes.iter().filter_map(|i| i.target));
            for target in targets {
                if seen.insert(target) {
                    stack.push(target);
                }
            }
        }
        seen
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

    /// Resolves `INCLUDE`s reachable from a root, reading files from disk as
    /// needed, parses each file in its context, and drops files read from
    /// disk that are no longer reachable.
    fn resolve_includes_with(
        &mut self,
        clear_all: bool,
        mut dirty: HashSet<FileId>,
        retry_unresolved: bool,
    ) {
        let mut reached = self.resolve_targets(clear_all, &dirty, retry_unresolved);
        // A file parsed in a new context can have other `INCLUDE`s, or the
        // same ones in other blocks, so this repeats until the contexts
        // settle. The bound checks the current `self.files.len()` each round
        // so files newly loaded from disk do not cut the fixpoint short.
        let mut rounds = 0;
        while rounds <= self.files.len() {
            let kind_changed = self.update_kinds(&reached);
            if kind_changed.is_empty() {
                break;
            }
            dirty = self.reachable_from(&kind_changed);
            reached = self.resolve_targets(false, &dirty, retry_unresolved);
            rounds += 1;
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

    /// Sets the target of `INCLUDE`s reachable from a root, accumulating
    /// transitive `SEARCH_DIR`s along each include chain. Only files in
    /// `dirty` (or all files if `clear_all`) have existing targets cleared;
    /// unresolved `INCLUDE`s of unaffected files are only retried when
    /// `retry_unresolved` is set or new search dirs reach them. Returns the
    /// files reached.
    fn resolve_targets(
        &mut self,
        clear_all: bool,
        dirty: &HashSet<FileId>,
        retry_unresolved: bool,
    ) -> HashSet<FileId> {
        if clear_all {
            for file in self.files.iter_mut().flatten() {
                for include in &mut file.includes {
                    include.target = None;
                }
            }
        } else {
            for &id in dirty {
                if let Some(file) = self.files.get_mut(index(id)).and_then(Option::as_mut) {
                    for include in &mut file.includes {
                        include.target = None;
                    }
                }
            }
        }
        let mut resolve_set = dirty.clone();
        let roots: Vec<FileId> = (0..self.files.len())
            .map(|i| FileId(i as u32))
            .filter(|&id| self.file(id).is_some_and(|f| !f.from_disk))
            .collect();
        let mut reached: HashSet<FileId> = roots.iter().copied().collect();
        let mut tried_dirs: HashMap<FileId, HashSet<PathBuf>> = HashMap::new();
        for &root in &roots {
            let mut seen = HashSet::from([root]);
            let mut stack: Vec<(FileId, Vec<PathBuf>)> = vec![(root, Vec::new())];
            while let Some((from, inherited)) = stack.pop() {
                let count = self.file(from).map_or(0, |f| f.includes.len());
                let may_resolve = clear_all || retry_unresolved || resolve_set.contains(&from);
                let mut child_dirs: Option<Vec<PathBuf>> = None;
                for i in 0..count {
                    // A file reached from several roots keeps the first
                    // valid target found for an include.
                    let existing = self
                        .include(from, i)
                        .target
                        .filter(|&t| self.file(t).is_some());
                    let target = match existing {
                        Some(target) => Some(target),
                        None if may_resolve => {
                            let resolved = self.resolve(from, i, &inherited);
                            let target = resolved.map(|(id, newly_loaded)| {
                                if newly_loaded {
                                    resolve_set.insert(id);
                                }
                                id
                            });
                            self.include_mut(from, i).target = target;
                            target
                        }
                        None => {
                            self.include_mut(from, i).target = None;
                            None
                        }
                    };
                    if let Some(target) = target {
                        reached.insert(target);
                        let dirs = child_dirs.get_or_insert_with(|| {
                            let mut dirs = self
                                .file(from)
                                .map(|f| f.search_dirs.clone())
                                .unwrap_or_default();
                            for d in &inherited {
                                if !dirs.contains(d) {
                                    dirs.push(d.clone());
                                }
                            }
                            dirs
                        });
                        let entry = tried_dirs.entry(target).or_default();
                        let mut added_dir = false;
                        for d in dirs.iter() {
                            if entry.insert(d.clone()) {
                                added_dir = true;
                            }
                        }
                        if seen.insert(target) {
                            if added_dir
                                && self.file(target).is_some_and(|f| {
                                    f.includes.iter().any(|inc| inc.target.is_none())
                                })
                            {
                                resolve_set.insert(target);
                            }
                            stack.push((target, dirs.clone()));
                        } else if added_dir
                            && self
                                .file(target)
                                .is_some_and(|f| f.includes.iter().any(|inc| inc.target.is_none()))
                        {
                            resolve_set.insert(target);
                            stack.push((target, dirs.clone()));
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
    /// and are left alone. Returns the files that got a new context; their
    /// `INCLUDE`s then need resolving again.
    fn update_kinds(&mut self, reached: &HashSet<FileId>) -> HashSet<FileId> {
        let mut kinds: HashMap<FileId, FragmentKind> = HashMap::new();
        for include in self.files.iter().flatten().flat_map(|f| &f.includes) {
            if let Some(target) = include.target {
                kinds.entry(target).or_insert(include.context);
            }
        }
        let mut changed = HashSet::new();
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
                changed.insert(id);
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
    /// in its search dirs, then in `inherited_dirs` accumulated along the
    /// include chain.
    fn resolve(
        &mut self,
        from: FileId,
        i: usize,
        inherited_dirs: &[PathBuf],
    ) -> Option<(FileId, bool)> {
        let file = self.file(from)?;
        let rel = Path::new(&file.includes[i].path);
        let dir = parent_dir(self.path(from));
        let mut candidates: Vec<PathBuf> = Vec::new();
        for dir in std::iter::once(dir.as_path())
            .chain(file.search_dirs.iter().map(PathBuf::as_path))
            .chain(inherited_dirs.iter().map(PathBuf::as_path))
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
    /// there if `path` is absolute and names a regular file within
    /// [`MAX_DISK_FILE_BYTES`]; this one is parsed as `kind`. Returns
    /// `(id, newly_loaded)`.
    fn load(&mut self, path: PathBuf, kind: FragmentKind) -> Option<(FileId, bool)> {
        if let Some(&id) = self.ids.get(&path) {
            if self.file(id).is_some() {
                return Some((id, false));
            }
        }
        // Never resolve non-absolute/virtual paths against the server's CWD.
        if !path.is_absolute() {
            return None;
        }
        let text = read_disk_file(&path)?;
        let id = self.intern(path);
        self.files[index(id)] = Some(File::new(&self.paths[index(id)], text, true, kind));
        self.changed.insert(id);
        Some((id, true))
    }
}

/// Reads `path` from disk if it is a regular file no larger than
/// [`MAX_DISK_FILE_BYTES`]. Checks metadata before opening (so a FIFO cannot
/// block `open`) and re-checks the opened handle's metadata (closing the
/// TOCTOU gap) while capping the read to `MAX_DISK_FILE_BYTES + 1`.
fn read_disk_file(path: &Path) -> Option<String> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_DISK_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_DISK_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_DISK_FILE_BYTES {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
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
