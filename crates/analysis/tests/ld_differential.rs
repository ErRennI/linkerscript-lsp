//! GNU ld as the oracle, in both directions. The prefix of a probe in
//! `tests/ld_probes` says what ld 2.42 does with it:
//!
//! - `accept_*.ld`: ld links it, and we report no Error.
//! - `reject_*.ld`: ld rejects it, and we report at least one Error.
//! - `linkfail_*.ld`: ld parses it but the link fails for a reason we may
//!   only warn about (an undefined symbol, say), not a syntax error; it
//!   needs an `expect:` header, and we report that code at any severity.
//!
//! Each kind has probes: a test of a kind with none fails, so that it
//! cannot pass for want of probes.
//!
//! An optional first line `/* expect: <code> */` means we report at least
//! one diagnostic with that code, of any severity. Each probe is linked
//! with `ld -T probe.ld t.o`, where `t.o` is a small object assembled with
//! `as`. ld runs in the directory of the probes, so that a probe can name
//! files next to it, such as those in `tests/ld_probes/inputs`, in
//! `INPUT` and `GROUP` lists. The comparison with ld is skipped when GNU
//! ld or `as` is not on the `PATH`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use analysis::{diagnostics, Analysis, Diagnostic, Severity};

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

/// The probes of `kind`, at least one.
fn probes_of(kind: Kind) -> Vec<PathBuf> {
    let found: Vec<PathBuf> = probes()
        .into_iter()
        .filter(|p| Kind::of(p) == kind)
        .collect();
    assert!(!found.is_empty(), "no {kind:?} probes");
    found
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

/// What ld 2.42 does with a probe, from the prefix of its file name.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Accept,
    Reject,
    LinkFail,
}

impl Kind {
    fn of(probe: &Path) -> Kind {
        let name = probe.file_name().unwrap().to_string_lossy();
        if name.starts_with("accept_") {
            Kind::Accept
        } else if name.starts_with("reject_") {
            Kind::Reject
        } else if name.starts_with("linkfail_") {
            Kind::LinkFail
        } else {
            panic!("{name}: probe names start with accept_, reject_ or linkfail_")
        }
    }

    /// Whether ld links a probe of this kind.
    fn ld_links(self) -> bool {
        self == Kind::Accept
    }
}

fn name(probe: &Path) -> String {
    probe.file_name().unwrap().to_string_lossy().into_owned()
}

/// The code in a first line `/* expect: <code> */`, if there is one.
fn expected_code(text: &str) -> Option<&str> {
    let line = text.lines().next()?;
    line.trim()
        .strip_prefix("/* expect:")?
        .strip_suffix("*/")
        .map(str::trim)
}

/// The code in a first line `/* expect-warning: <code> */`, if there is one.
fn expected_warning_code(text: &str) -> Option<&str> {
    let line = text.lines().next()?;
    line.trim()
        .strip_prefix("/* expect-warning:")?
        .strip_suffix("*/")
        .map(str::trim)
}

fn analyze(probe: &Path) -> (String, Vec<Diagnostic>) {
    let text = fs::read_to_string(probe).unwrap();
    let mut an = Analysis::default();
    let file = an.set_file(probe.to_path_buf(), text.clone());
    let found = diagnostics(&an, file);
    (text, found)
}

fn errors_of(probe: &Path) -> Vec<String> {
    let (text, found) = analyze(probe);
    found
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| format!("{:?} {}: {:?}", d.range, d.message, &text[d.range]))
        .collect()
}

#[test]
fn ld_agrees_with_recorded_outcomes() {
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
    let mut mismatches = Vec::new();
    for kind in [Kind::Accept, Kind::Reject, Kind::LinkFail] {
        probes_of(kind);
    }
    for probe in probes() {
        let kind = Kind::of(&probe);
        let run = Command::new("ld")
            .current_dir(probe.parent().unwrap())
            .arg("-T")
            .arg(&probe)
            .arg(&object)
            .arg("-o")
            .arg(&output)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .expect("ld runs");
        let linked = run.status.success();
        if linked != kind.ld_links() {
            mismatches.push(format!(
                "{}: {kind:?} probe, but ld {}",
                name(&probe),
                if linked { "links it" } else { "fails" }
            ));
        } else if kind == Kind::LinkFail
            && String::from_utf8_lossy(&run.stderr).contains("syntax error")
        {
            mismatches.push(format!(
                "{}: LinkFail probe, but ld stops with a syntax error",
                name(&probe)
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "ld disagrees with the probe names:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn accepted_probes_have_no_errors() {
    let failures: Vec<String> = probes_of(Kind::Accept)
        .into_iter()
        .filter_map(|p| {
            let errors = errors_of(&p);
            (!errors.is_empty()).then(|| format!("{}:\n  {}", name(&p), errors.join("\n  ")))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "errors on scripts that ld links:\n{}",
        failures.join("\n")
    );
}

#[test]
fn rejected_probes_have_errors() {
    let missing: Vec<String> = probes_of(Kind::Reject)
        .into_iter()
        .filter(|p| errors_of(p).is_empty())
        .map(|p| name(&p))
        .collect();
    assert!(
        missing.is_empty(),
        "no error on scripts that ld rejects: {missing:?}"
    );
}

#[test]
fn probes_report_their_expected_code() {
    let mut failures = Vec::new();
    probes_of(Kind::LinkFail);
    for probe in probes() {
        let (text, found) = analyze(&probe);
        if let Some(code) = expected_warning_code(&text) {
            if !found
                .iter()
                .any(|d| d.severity == Severity::Warning && d.code == code)
            {
                let got: Vec<(&str, Severity)> =
                    found.iter().map(|d| (d.code, d.severity)).collect();
                failures.push(format!(
                    "{}: expected warning {code}, got {got:?}",
                    name(&probe)
                ));
            }
            continue;
        }
        match (expected_code(&text), Kind::of(&probe)) {
            (None, Kind::LinkFail) => failures.push(format!(
                "{}: a linkfail_ probe needs an expect: header",
                name(&probe)
            )),
            (None, _) => {}
            (Some(code), Kind::Reject) => {
                if !found
                    .iter()
                    .any(|d| d.severity == Severity::Error && d.code == code)
                {
                    let got: Vec<(&str, Severity)> =
                        found.iter().map(|d| (d.code, d.severity)).collect();
                    failures.push(format!(
                        "{}: expected error {code}, got {got:?}",
                        name(&probe)
                    ));
                }
            }
            (Some(code), _) => {
                if !found.iter().any(|d| d.code == code) {
                    let got: Vec<&str> = found.iter().map(|d| d.code).collect();
                    failures.push(format!("{}: expected {code}, got {got:?}", name(&probe)));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A script that nests `n` levels of a construct, each on a line of its
/// own, so that ld's message names the level it stops at.
type Nesting = fn(usize) -> String;

const SECTIONS: &str = "SECTIONS { .text : { *(.text) } }\n";

/// Constructs that nest, and the most levels of each that GNU ld 2.42
/// reads: one more makes its parser run out of stack ("memory
/// exhausted"). These are the probes of both sides of each boundary,
/// generated, as they are large.
const NESTINGS: &[(&str, Nesting, usize)] = &[
    (
        "?: chain",
        |n| format!("{SECTIONS}c = 1;\na = {}0;\n", "c ? 1 :\n".repeat(n)),
        2_497,
    ),
    (
        "? branches",
        |n| {
            format!(
                "{SECTIONS}c = 1;\na = {}c{};\n",
                "c ?\n".repeat(n),
                " : c".repeat(n)
            )
        },
        4_994,
    ),
    (
        "calls",
        |n| {
            format!(
                "{SECTIONS}a = {}1{};\n",
                "ABSOLUTE(\n".repeat(n),
                ")".repeat(n)
            )
        },
        4_995,
    ),
    (
        "second arguments",
        |n| {
            format!(
                "{SECTIONS}a = {}1{};\n",
                "MAX(1,\n".repeat(n),
                ")".repeat(n)
            )
        },
        2_497,
    ),
    (
        "segment starts",
        |n| {
            format!(
                "{SECTIONS}a = {}1{};\n",
                "SEGMENT_START(text ,\n".repeat(n),
                ")".repeat(n)
            )
        },
        1_665,
    ),
    (
        "in a body",
        |n| {
            format!(
                "c = 1;\nSECTIONS {{ .text : {{ *(.text) a = {}0; }} }}\n",
                "c ? 1 :\n".repeat(n)
            )
        },
        2_494,
    ),
    (
        "in a fill",
        |n| {
            format!(
                "c = 1;\nSECTIONS {{ .text : {{ *(.text) }} = {}0 }}\n",
                "c ? 1 :\n".repeat(n)
            )
        },
        2_493,
    ),
    (
        "in a memory region",
        |n| {
            format!("MEMORY {{ Q : ORIGIN = 0, LENGTH = 1M\nR : ORIGIN = {}1{}, LENGTH = 1M }}\n{SECTIONS}", "ABSOLUTE(\n".repeat(n), ")".repeat(n))
        },
        4_991,
    ),
    (
        "in a segment",
        |n| {
            format!("PHDRS {{ t PT_LOAD FILEHDR AT(0) FLAGS({}1{}); }}\nSECTIONS {{ .text : {{ *(.text) }} :t }}\n", "ABSOLUTE(\n".repeat(n), ")".repeat(n))
        },
        4_989,
    ),
    (
        "extern blocks",
        |n| {
            format!(
                "{SECTIONS}VERSION {{ v {{ global: {}x;{} }}; }}\n",
                "extern \"C++\" {\n".repeat(n),
                " };".repeat(n)
            )
        },
        2_496,
    ),
    (
        "extern blocks of an anonymous node",
        |n| {
            format!(
                "{SECTIONS}VERSION {{ {{ {}x;{} }}; }}\n",
                "extern \"C++\" {\n".repeat(n),
                " };".repeat(n)
            )
        },
        2_497,
    ),
    (
        "extern blocks after patterns",
        |n| {
            format!(
                "{SECTIONS}VERSION {{ v {{ {}x;{} }}; }}\n",
                "a; extern \"C++\" {\n".repeat(n),
                " };".repeat(n)
            )
        },
        1_664,
    ),
    (
        "AS_NEEDED in INPUT",
        |n| {
            format!(
                "{SECTIONS}INPUT({}t.o{})\n",
                "AS_NEEDED(\n".repeat(n),
                ")".repeat(n)
            )
        },
        3_330,
    ),
    (
        "AS_NEEDED in GROUP",
        |n| {
            format!(
                "{SECTIONS}GROUP({}t.o{})\n",
                "AS_NEEDED(\n".repeat(n),
                ")".repeat(n)
            )
        },
        3_329,
    ),
    (
        "AS_NEEDED after files",
        |n| {
            format!(
                "{SECTIONS}GROUP({}t.o{})\n",
                "t.o AS_NEEDED(\n".repeat(n),
                ")".repeat(n)
            )
        },
        2_497,
    ),
    (
        "NOCROSSREFS",
        |n| {
            format!(
                "SECTIONS {{ .text : {{ *(.text) }} .a : {{ *(.a) }} }}\nNOCROSSREFS({})\n",
                ".a\n".repeat(n)
            )
        },
        9_992,
    ),
    (
        "segment qualifiers",
        |n| {
            format!(
                "PHDRS {{ t PT_LOAD {}; }}\nSECTIONS {{ .text : {{ *(.text) }} :t }}\n",
                "FILEHDR\n".repeat(n)
            )
        },
        4_994,
    ),
];

/// The line of the first Error "parser-stack" of `text`, if any.
fn parser_stack_line(text: &str) -> Option<usize> {
    let text = text.to_string();
    std::thread::Builder::new()
        .stack_size(analysis::ANALYSIS_STACK_SIZE)
        .spawn(move || {
            let mut an = Analysis::default();
            let file = an.set_file("/probe/deep.ld".into(), text.clone());
            let found = diagnostics(&an, file);
            found
                .iter()
                .find(|d| d.code == "parser-stack" && d.severity == Severity::Error)
                .map(|d| text[..usize::from(d.range.start())].matches('\n').count() + 1)
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn parser_stack_runs_out_where_lds_does() {
    let ld = gnu_ld_available();
    let work = WorkDir(std::env::temp_dir().join(format!("ld-stack-{}", std::process::id())));
    fs::create_dir_all(&work.0).unwrap();
    let object = work.0.join("t.o");
    let ld = ld && assemble(&object);
    if !ld {
        eprintln!("GNU ld or `as` is missing: only the server's side is checked");
    }
    let mut failures = Vec::new();
    for &(what, nesting, most) in NESTINGS {
        for n in [most, most + 1] {
            let text = nesting(n);
            let ours = parser_stack_line(&text);
            let theirs = ld.then(|| {
                let script = work.0.join("deep.ld");
                fs::write(&script, &text).unwrap();
                let run = Command::new("ld")
                    .current_dir(&work.0)
                    .arg("-T")
                    .arg(&script)
                    .arg(&object)
                    .arg("-o")
                    .arg(work.0.join("a.out"))
                    .output()
                    .expect("ld runs");
                let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
                stderr.lines().find_map(|l| {
                    let (_, rest) = l.split_once("deep.ld:")?;
                    let (line, message) = rest.split_once(':')?;
                    (message.trim() == "memory exhausted").then(|| line.parse::<usize>().ok())?
                })
            });
            let expected = (n > most).then_some(());
            if ours.map(|_| ()) != expected {
                failures.push(format!(
                    "{what}, {n} levels: the server's error at {ours:?}"
                ));
            }
            if let Some(theirs) = theirs {
                if theirs != ours {
                    failures.push(format!(
                        "{what}, {n} levels: ld stops at line {theirs:?}, the server at {ours:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
