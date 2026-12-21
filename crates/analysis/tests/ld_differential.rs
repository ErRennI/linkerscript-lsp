//! GNU ld as the oracle: no script in `tests/ld_probes` that `ld` links
//! may get an error diagnostic, since an error means that ld rejects the
//! script. Each probe is linked with `ld -T probe.ld t.o`, where `t.o` is
//! a small object assembled with `as`. Skipped when GNU ld or `as` is not
//! on the `PATH`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use analysis::{diagnostics, Analysis, Severity};

/// The object linked with each probe: code, data and an entry point.
const OBJECT_SOURCE: &str = ".text\n.globl _start\n_start: nop\n.data\n.long 1\n";

/// A directory of its own, removed when dropped.
struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether `ld` is GNU ld.
fn gnu_ld_available() -> bool {
    Command::new("ld")
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("GNU ld")
        })
}

/// Assembles [`OBJECT_SOURCE`] into `object`.
fn assemble(object: &Path) -> bool {
    let Ok(mut child) = Command::new("as")
        .arg("-o")
        .arg(object)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(OBJECT_SOURCE.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

fn probes() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ld_probes");
    let mut probes: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "ld"))
        .collect();
    probes.sort();
    probes
}

#[test]
fn scripts_that_ld_links_have_no_errors() {
    if !gnu_ld_available() {
        eprintln!("skipped: GNU ld is not on the PATH");
        return;
    }
    let work =
        WorkDir(std::env::temp_dir().join(format!("ld-differential-{}", std::process::id())));
    fs::create_dir_all(&work.0).unwrap();
    let object = work.0.join("t.o");
    if !assemble(&object) {
        eprintln!("skipped: `as` cannot assemble a test object");
        return;
    }
    let output = work.0.join("a.out");
    let mut linked = 0;
    let mut rejected = Vec::new();
    let mut failures = Vec::new();
    for probe in probes() {
        let name = probe.file_name().unwrap().to_string_lossy().into_owned();
        let status = Command::new("ld")
            .arg("-T")
            .arg(&probe)
            .arg(&object)
            .arg("-o")
            .arg(&output)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("ld runs");
        if !status.success() {
            rejected.push(name);
            continue;
        }
        linked += 1;
        let text = fs::read_to_string(&probe).unwrap();
        let mut an = Analysis::default();
        let file = an.set_file(probe.clone(), text.clone());
        let errors: Vec<String> = diagnostics(&an, file)
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| format!("{:?} {}: {:?}", d.range, d.message, &text[d.range]))
            .collect();
        if !errors.is_empty() {
            failures.push(format!("{name}:\n  {}", errors.join("\n  ")));
        }
    }
    eprintln!("{linked} probes linked by ld; not linked here: {rejected:?}");
    assert!(
        failures.is_empty(),
        "errors on scripts that ld links:\n{}",
        failures.join("\n")
    );
}
