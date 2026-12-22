//! Fixtures for tests: script texts with an optional `$0` cursor marker.

use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::{Analysis, FileId, TextSize};

const CURSOR: &str = "$0";

/// An analysis of `text` as the file `/fixture/main.ld`, and the offset of
/// the `$0` marker (removed from the text), or 0 without one.
pub(crate) fn fixture(text: &str) -> (Analysis, FileId, TextSize) {
    let (text, cursor) = extract_cursor(text);
    let mut analysis = Analysis::default();
    let file = analysis.set_file(PathBuf::from("/fixture/main.ld"), text);
    (analysis, file, cursor.unwrap_or_default())
}

/// An analysis of several files, each introduced by a `//- /path` line:
/// `//- /a.ld` starts the file `/fixture/a.ld`. Returns the file holding
/// the `$0` marker (removed from the text), or else the first file.
pub(crate) fn multi_fixture(text: &str) -> (Analysis, FileId) {
    let (analysis, file, _) = build_multi(text);
    (analysis, file)
}

/// Like [`multi_fixture`], also returning the offset of the `$0` marker,
/// which must be present.
pub(crate) fn multi_fixture_with_cursor(text: &str) -> (Analysis, FileId, TextSize) {
    let (analysis, file, cursor) = build_multi(text);
    (analysis, file, cursor.expect("fixture has no `$0` marker"))
}

fn build_multi(text: &str) -> (Analysis, FileId, Option<TextSize>) {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in text.split_inclusive('\n') {
        if let Some(path) = line.strip_prefix("//- ") {
            let path = path.trim();
            assert!(
                path.starts_with('/'),
                "fixture path {path:?} is not absolute"
            );
            files.push((format!("/fixture{path}"), String::new()));
        } else {
            let (_, file_text) = files
                .last_mut()
                .expect("fixture does not start with a `//- /path` line");
            file_text.push_str(line);
        }
    }
    let mut analysis = Analysis::default();
    let mut first = None;
    let mut marked = None;
    for (path, file_text) in files {
        let (file_text, cursor) = extract_cursor(&file_text);
        let file = analysis.set_file(PathBuf::from(path), file_text);
        first.get_or_insert(file);
        if let Some(cursor) = cursor {
            assert!(marked.is_none(), "fixture has more than one `$0` marker");
            marked = Some((file, cursor));
        }
    }
    match marked {
        Some((file, cursor)) => (analysis, file, Some(cursor)),
        None => (analysis, first.expect("fixture has no files"), None),
    }
}

fn extract_cursor(text: &str) -> (String, Option<TextSize>) {
    let Some(offset) = text.find(CURSOR) else {
        return (text.to_string(), None);
    };
    let mut text = text.to_string();
    text.replace_range(offset..offset + CURSOR.len(), "");
    assert!(
        !text.contains(CURSOR),
        "fixture file has more than one `$0` marker"
    );
    let offset = TextSize::try_from(offset).expect("fixture fits in a TextSize");
    (text, Some(offset))
}

/// The name and text of each file of the syntax crate's test corpus of
/// real-world scripts, in name order.
pub(crate) fn corpus() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/tests/corpus");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("readable corpus entry").path())
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "the corpus is empty");
    paths
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned();
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (name, text)
        })
        .collect()
}

/// GNU ld with an object to link scripts with, in a directory of its own
/// that is removed when dropped, and `nm` and `size` to read the links.
pub(crate) struct Ld {
    dir: PathBuf,
    /// The links made so far, each in a directory of its own.
    links: Cell<usize>,
}

impl Ld {
    /// GNU ld with the object that `as` assembles from `source`, for the
    /// test `test`; `None`, after a note, if `ld` is not GNU ld, `nm` or
    /// `size` does not run, or `as` cannot assemble the object.
    pub(crate) fn new(test: &str, source: &str) -> Option<Ld> {
        let version = |program: &str| {
            Command::new(program)
                .arg("--version")
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|out| out.status.success())
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        if !version("ld").is_some_and(|v| v.contains("GNU ld")) {
            eprintln!("skipped: GNU ld is not on the PATH");
            return None;
        }
        if version("nm").is_none() || version("size").is_none() {
            eprintln!("skipped: `nm` or `size` is not on the PATH");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("analysis-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temporary directory");
        let ld = Ld {
            dir,
            links: Cell::new(0),
        };
        let assembled = Command::new("as")
            .arg("-o")
            .arg(ld.dir.join("t.o"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok_and(|mut child| {
                let written = child
                    .stdin
                    .take()
                    .is_some_and(|mut stdin| stdin.write_all(source.as_bytes()).is_ok());
                child.wait().is_ok_and(|status| status.success()) && written
            });
        if !assembled {
            eprintln!("skipped: `as` cannot assemble a test object");
            return None;
        }
        Some(ld)
    }

    /// Links the object with the script that is the first of `files`
    /// (paths relative to a new directory, and texts), written there; ld
    /// runs in that directory, so that `INCLUDE`s find the files. Returns
    /// what ld printed if the link fails.
    pub(crate) fn link(&self, files: &[(String, String)]) -> Result<Linked, String> {
        let n = self.links.get();
        self.links.set(n + 1);
        let dir = self.dir.join(n.to_string());
        for (path, text) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().expect("a file in the directory")).unwrap();
            fs::write(path, text).unwrap();
        }
        let out = Command::new("ld")
            .current_dir(&dir)
            .arg("-T")
            .arg(&files[0].0)
            .arg(self.dir.join("t.o"))
            .arg("-o")
            .arg(dir.join("a.out"))
            .output()
            .expect("ld runs");
        if out.status.success() {
            Ok(Linked {
                out: dir.join("a.out"),
            })
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }
}

/// The output file of a link that [`Ld::link`] made.
pub(crate) struct Linked {
    out: PathBuf,
}

impl Linked {
    /// The value of the symbol `name`, as `nm` lists it.
    pub(crate) fn symbol(&self, name: &str) -> Option<u64> {
        self.listed("nm", &[], |fields| {
            let [value, _, symbol] = fields else {
                return None;
            };
            (*symbol == name).then(|| u64::from_str_radix(value, 16).ok())?
        })
    }

    /// The size of the output section `name`, as `size -A` lists it.
    pub(crate) fn section_size(&self, name: &str) -> Option<u64> {
        self.listed("size", &["-A", "-d"], |fields| match fields {
            [section, size, _] if *section == name => size.parse().ok(),
            _ => None,
        })
    }

    /// The first value that `find` gives for the fields of a line that
    /// `program` with `args` prints for the output file.
    fn listed(
        &self,
        program: &str,
        args: &[&str],
        find: impl Fn(&[&str]) -> Option<u64>,
    ) -> Option<u64> {
        let out = Command::new(program)
            .args(args)
            .arg(&self.out)
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                find(&fields)
            })
    }
}

impl Drop for Ld {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
