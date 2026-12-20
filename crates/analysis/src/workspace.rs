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

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use syntax::ast::{AstNode, IncludeCmd, Name};
use syntax::{Parse, SyntaxNode, TextRange};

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
}

struct File {
    text: String,
    parse: Parse,
    from_disk: bool,
    includes: Vec<Include>,
    /// The `SEARCH_DIR`s of the file, made absolute against its directory
    /// if it is.
    search_dirs: Vec<PathBuf>,
}

struct Include {
    /// The path as written, without quotes.
    path: String,
    /// The range of the path as written.
    range: TextRange,
    target: Option<FileId>,
}

impl File {
    fn new(path: &Path, text: String, from_disk: bool) -> File {
        let parse = syntax::parse(&text);
        let root = parse.syntax_node();
        let dir = parent_dir(path);
        let includes = root
            .descendants()
            .filter_map(IncludeCmd::cast)
            .filter_map(|cmd| cmd.syntax().children().find_map(Name::cast))
            .map(|name| Include {
                path: name.text(),
                range: name.syntax().text_range(),
                target: None,
            })
            .collect();
        let search_dirs = root
            .descendants()
            .flat_map(|node: SyntaxNode| command_args(&node, "SEARCH_DIR"))
            .map(|name| normalize(&dir.join(name.text())))
            .collect();
        File {
            text,
            parse,
            from_disk,
            includes,
            search_dirs,
        }
    }
}

impl Workspace {
    pub(crate) fn set_file(&mut self, path: PathBuf, text: String) -> FileId {
        let id = self.intern(normalize(&path));
        let file = File::new(&self.paths[index(id)], text, false);
        self.files[index(id)] = Some(file);
        self.resolve_includes();
        id
    }

    pub(crate) fn remove_file(&mut self, id: FileId) {
        if let Some(slot) = self.files.get_mut(index(id)) {
            *slot = None;
            self.resolve_includes();
        }
    }

    pub(crate) fn path(&self, id: FileId) -> &Path {
        &self.paths[index(id)]
    }

    /// The text of a loaded file; empty for a removed one.
    pub(crate) fn text(&self, id: FileId) -> &str {
        self.file(id).map_or("", |f| &f.text)
    }

    /// The syntax tree of a loaded file; that of an empty file for a
    /// removed one.
    pub(crate) fn parse(&self, id: FileId) -> &Parse {
        static EMPTY: OnceLock<Parse> = OnceLock::new();
        match self.file(id) {
            Some(f) => &f.parse,
            None => EMPTY.get_or_init(|| syntax::parse("")),
        }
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
    /// disk as needed, and drops files read from disk that are no longer
    /// reachable.
    fn resolve_includes(&mut self) {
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
        for (i, slot) in self.files.iter_mut().enumerate() {
            let from_disk = slot.as_ref().is_some_and(|f| f.from_disk);
            if from_disk && !reached.contains(&FileId(i as u32)) {
                *slot = None;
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
        candidates.into_iter().find_map(|c| self.load(c))
    }

    /// The loaded file at `path` (normalized), else the file read from disk
    /// there, if it is a regular file that can be read.
    fn load(&mut self, path: PathBuf) -> Option<FileId> {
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
        self.files[index(id)] = Some(File::new(&self.paths[index(id)], text, true));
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
