//! Fixtures for tests: script texts with an optional `$0` cursor marker.

use std::path::PathBuf;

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
