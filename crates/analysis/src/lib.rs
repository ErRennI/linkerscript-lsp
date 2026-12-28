//! Semantic analysis of GNU ld linker scripts, independent of LSP types.
//!
//! Positions are byte offsets ([`TextSize`]) into the text of a file.

mod code_actions;
mod completion;
mod diagnostics;
pub mod docs;
mod eval;
mod folding;
mod format;
mod hover;
mod inlay;
pub mod known_symbols;
mod ld_stack;
mod model;
mod navigation;
mod semantic_tokens;
mod signature;
mod symbols;
mod tree;
mod workspace;

#[cfg(test)]
mod test_utils;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

pub use code_actions::{code_actions, code_actions_for, CodeAction, FileEdit};
pub use completion::{completion_word, completions, CompletionItem, CompletionKind};
pub use diagnostics::{diagnostics, Diagnostic, Severity};
pub use eval::{eval, parse_number, region_bounds};
pub use folding::folding_ranges;
pub use format::format;
pub use hover::{hover, HoverResult};
pub use inlay::{inlay_hints, InlayHint};
pub use model::{Def, DefKind, Model, Ref};
pub use navigation::{
    document_highlights, document_links, goto_definition, prepare_rename, references, rename,
};
pub use semantic_tokens::{semantic_tokens, TokenType};
pub use signature::{signature_help, SignatureHelp};
pub use symbols::{document_symbols, workspace_symbols, DocumentSymbol, SymbolKind};
pub use syntax::{FragmentKind, TextRange, TextSize};

use syntax::Parse;
use workspace::Workspace;

/// The stack size of the thread to run the analysis on. The syntax tree
/// of a script nests as deep as its expressions (up to the parser's limit
/// of 5 000 levels, `?:` chains included), and
/// the parser and features recurse through it: in a debug build, 5 000
/// levels of parentheses take about 4 MiB of stack, more than a main thread
/// (1 MiB on Windows) or a test thread (2 MiB) has. Only the part of the
/// stack in use takes memory.
pub const ANALYSIS_STACK_SIZE: usize = 256 * 1024 * 1024;

/// A file of an [`Analysis`]. A path keeps its id for the lifetime of the
/// analysis, also after the file is removed.
#[derive(Copy, Clone, Eq, Hash, PartialEq, Debug)]
pub struct FileId(u32);

/// A range in a file.
#[derive(Copy, Clone, Eq, Hash, PartialEq, Debug)]
pub struct FileRange {
    pub file: FileId,
    pub range: TextRange,
}

/// The files of a workspace and what is known about them.
#[derive(Default)]
pub struct Analysis {
    workspace: Workspace,
    /// The models asked for since the last change that may have changed
    /// them.
    models: Mutex<Models>,
    /// The files whose results may have changed since
    /// [`Analysis::take_changed`] last ran.
    changed: HashSet<FileId>,
    /// The root directories of the workspace, normalized; none if they are
    /// not known.
    workspace_roots: Vec<PathBuf>,
}

#[derive(Default)]
struct Models {
    /// The model of each file.
    of_file: HashMap<FileId, Arc<Model>>,
    /// The model of each include closure, in id order. Files with the same
    /// closure, such as the files of an include chain, share its model.
    of_closure: HashMap<Vec<FileId>, Arc<Model>>,
}

impl Analysis {
    /// Sets the text of the file at `path`, adding it if it is new. The
    /// same path (after lexical normalization) always gets the same id.
    pub fn set_file(&mut self, path: PathBuf, text: String) -> FileId {
        let (id, affected) = self.workspace.set_file(path, text);
        self.invalidate(affected);
        id
    }

    /// Sets the root directories of the workspace. A quick fix edits a file
    /// other than the one it is asked for only if the file is in one of
    /// them; with none, the roots are not known, and it may edit any file.
    pub fn set_workspace_roots(&mut self, roots: Vec<PathBuf>) {
        self.workspace_roots = roots
            .iter()
            .map(|root| workspace::normalize(root))
            .collect();
    }

    /// Whether `file` is in a root directory of the workspace, or the roots
    /// are not known.
    pub(crate) fn in_workspace(&self, file: FileId) -> bool {
        let path = self.file_path(file);
        self.workspace_roots.is_empty() || self.workspace_roots.iter().any(|r| path.starts_with(r))
    }

    /// Forgets the text given for `file`. If another file still includes
    /// it, it is read from disk again.
    pub fn remove_file(&mut self, file: FileId) {
        let affected = self.workspace.remove_file(file);
        self.invalidate(affected);
    }

    /// Reloads files read from disk (for `INCLUDE`s), or drops them if they
    /// were removed, and retries unresolved `INCLUDE`s, without touching
    /// open buffers given by [`Analysis::set_file`]. When `paths` is empty,
    /// every disk-backed file is reloaded and unresolved `INCLUDE`s are
    /// retried; when non-empty, matching disk-backed files are reloaded or
    /// removed, and unresolved `INCLUDE`s are retried if any path is not
    /// loaded yet.
    pub fn reload_disk_files(&mut self, paths: &[PathBuf]) {
        let affected = self.workspace.reload_disk_files(paths);
        self.invalidate(affected);
    }

    /// The files whose results (diagnostics, the model of their include
    /// closure, what they are parsed as, ...) may have changed since this
    /// was last called: those connected through `INCLUDE`s to a file that
    /// was set or removed, before or after the change. Other files give
    /// the same results as before.
    pub fn take_changed(&mut self) -> HashSet<FileId> {
        std::mem::take(&mut self.changed)
    }

    /// The loaded files, in id order.
    pub fn files(&self) -> Vec<FileId> {
        self.workspace.files()
    }

    pub fn file_path(&self, file: FileId) -> &Path {
        self.workspace.path(file)
    }

    /// The text of `file`; empty if it was removed.
    pub fn file_text(&self, file: FileId) -> &str {
        self.workspace.text(file)
    }

    /// The syntax tree of `file`, parsed as [`Analysis::fragment_kind`];
    /// that of an empty file if it was removed.
    pub fn parse(&self, file: FileId) -> &Parse {
        self.workspace.parse(file)
    }

    /// What `file` is parsed as: the inside of the block that includes it,
    /// as GNU ld reads it. When `INCLUDE`s in different blocks name it, the
    /// first one in the file with the lowest id decides. A file that no
    /// `INCLUDE` names is a script, unless it has syntax errors as one,
    /// does not start with the keyword of a top-level command other than
    /// `INCLUDE`, `PROVIDE`, `PROVIDE_HIDDEN`, `HIDDEN` and `ASSERT`
    /// (allowed in blocks too), and parses without
    /// errors as the inside of a `MEMORY` block, a `SECTIONS` block or an
    /// output section (tried in this order), holding something found only
    /// there (a memory region; an output section or `OVERLAY`; an input
    /// section description with its sections, `KEEP`, a data or `FILL`
    /// command, or a sorting keyword): then it is most likely included
    /// there, and is parsed so. A removed file is a script.
    pub fn fragment_kind(&self, file: FileId) -> FragmentKind {
        self.workspace.kind(file)
    }

    /// The file at `path`, if it is loaded: given by `set_file` or read
    /// from disk for an `INCLUDE`.
    pub fn file_for_path(&self, path: &Path) -> Option<FileId> {
        self.workspace.file_for_path(path)
    }

    /// `file` first, then, in id order, every file that includes `file`
    /// (directly or not) and every file that one of these or `file`
    /// includes (directly or not). Two scripts that include the same file
    /// are not in each other's closure.
    pub fn include_closure(&self, file: FileId) -> Vec<FileId> {
        self.workspace.include_closure(file)
    }

    /// The `INCLUDE`s of `file` whose file was not found: the range of
    /// each path as written, and the path without quotes.
    pub fn unresolved_includes(&self, file: FileId) -> Vec<(TextRange, String)> {
        self.workspace.unresolved_includes(file)
    }

    /// The `INCLUDE`s of `file` that name a file found, in document order:
    /// where the path of each starts, and the file it names.
    pub(crate) fn resolved_includes(&self, file: FileId) -> Vec<(TextRange, FileId)> {
        self.workspace.resolved_includes(file)
    }

    /// The files whose `INCLUDE`s name `file`.
    pub(crate) fn includers(&self, file: FileId) -> &[FileId] {
        self.workspace.includers(file)
    }

    /// A file that an `INCLUDE` of `file` names but that is parsed in
    /// another context than this `INCLUDE`'s, as another `INCLUDE` decides
    /// (see [`Analysis::fragment_kind`]).
    pub(crate) fn include_read_otherwise(&self, file: FileId) -> Option<FileId> {
        self.workspace.include_read_otherwise(file)
    }

    /// The definitions and uses of names in the include closure of `file`.
    pub fn model(&self, file: FileId) -> Arc<Model> {
        let mut models = self.models.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(model) = models.of_file.get(&file) {
            return Arc::clone(model);
        }
        // Files in id order, so that definitions keep a stable order.
        let mut closure = self.include_closure(file);
        closure.sort_by_key(|f| f.0);
        let model = match models.of_closure.get(&closure) {
            Some(model) => Arc::clone(model),
            None => {
                let model = Arc::new(Model::build(closure.iter().map(|&f| (f, self.parse(f)))));
                models.of_closure.insert(closure, Arc::clone(&model));
                model
            }
        };
        models.of_file.insert(file, Arc::clone(&model));
        model
    }

    /// Forgets the models of `files`, and those of closures that hold one
    /// of them, and adds `files` to those changed.
    fn invalidate(&mut self, files: HashSet<FileId>) {
        let models = self
            .models
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        models.of_file.retain(|file, _| !files.contains(file));
        models
            .of_closure
            .retain(|closure, _| !closure.iter().any(|file| files.contains(file)));
        self.changed.extend(files);
    }
}
