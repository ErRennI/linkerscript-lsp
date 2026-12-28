//! The inputs of the benchmarks, and the latency budgets of an edit and of
//! what grows with the size of a script.

mod perf_inputs;

use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use analysis::{
    code_actions_for, completions, diagnostics, format, Analysis, FileId, Severity, TextSize,
    ANALYSIS_STACK_SIZE,
};
use perf_inputs::{
    cortex_m_rt_edit, crossed_defined_chain, deep_parens, defined_chain, generate_include_chain,
    generate_large_script, invalid_char_chain, plus_chain, stm32f4_edit, ternary_chain, TypingEdit,
    CORTEX_M_MEMORY,
};

/// An analysis of `generate_large_script(lines)` as `/bench/main.ld` and an
/// include chain of `chain` files next to it. Returns the files, `main.ld`
/// first.
fn load(lines: usize, chain: usize) -> (Analysis, Vec<FileId>) {
    let mut an = Analysis::default();
    let mut files = vec![an.set_file("/bench/main.ld".into(), generate_large_script(lines))];
    for (name, text) in generate_include_chain(chain) {
        files.push(an.set_file(PathBuf::from("/bench").join(name), text));
    }
    (an, files)
}

#[test]
fn large_script_has_about_the_lines_asked_for() {
    for lines in [40, 1_000, 50_000] {
        let count = generate_large_script(lines).lines().count();
        assert!(
            count <= lines && lines < count + 12,
            "{count} lines for {lines}"
        );
    }
}

#[test]
fn large_script_and_its_chain_have_no_diagnostics() {
    // The longest chain GNU ld reads: 10 files, the script included.
    let (an, files) = load(2_000, 9);
    for file in files {
        let path = an.file_path(file).display().to_string();
        assert_eq!(diagnostics(&an, file), vec![], "{path}");
        assert_eq!(an.include_closure(file).len(), 10, "{path}");
    }
    // One more is too many for ld.
    let (an, files) = load(2_000, 10);
    let codes: Vec<_> = diagnostics(&an, files[0]).iter().map(|d| d.code).collect();
    assert_eq!(codes, ["include-depth"]);
    assert_eq!(diagnostics(&an, files[1]), vec![]);
}

#[test]
fn large_script_alone_has_no_errors() {
    let mut an = Analysis::default();
    let main = an.set_file("/bench/main.ld".into(), generate_large_script(5_000));
    let diags = diagnostics(&an, main);
    let errors: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errors, Vec::<&analysis::Diagnostic>::new());
    // Only the `INCLUDE` of the chain, which is not loaded.
    let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["include-not-found"]);
}

/// The long expressions of the benchmarks have no errors, and only those
/// of the `?:` chain warn: its conditions are symbols no script defines,
/// where those of the `DEFINED` chain are guarded.
#[test]
fn pathological_inputs_have_no_errors() {
    let inputs = [
        (deep_parens(100), 0),
        (ternary_chain(100), 100),
        (defined_chain(100), 0),
        (plus_chain(100), 0),
    ];
    for (text, warnings) in inputs {
        let mut an = Analysis::default();
        let file = an.set_file("/bench/long.ld".into(), text);
        let diags = diagnostics(&an, file);
        assert!(
            diags.iter().all(|d| d.severity == Severity::Warning),
            "{diags:?}"
        );
        assert_eq!(diags.len(), warnings, "{diags:?}");
    }
}

/// A character typed in a typical script, then the diagnostics and the
/// completions at the cursor, as an editor asks for them after a
/// keystroke, takes less than 10 ms (the median of many runs, so that a
/// busy machine does not fail it).
///
/// Timing means something in an optimized build only, so the test checks
/// nothing in a debug build; run it with `cargo test --release`.
#[test]
fn edit_latency_budget() {
    if cfg!(debug_assertions) {
        eprintln!("edit_latency_budget: skipped in a debug build; run `cargo test --release`");
        return;
    }
    const RUNS: usize = 51;
    let budget = Duration::from_millis(10);
    let scenarios: [(TypingEdit, &[(&str, &str)]); 2] = [
        (stm32f4_edit(), &[]),
        (cortex_m_rt_edit(), &[("/bench/memory.x", CORTEX_M_MEMORY)]),
    ];
    for (edit, others) in scenarios {
        let mut an = Analysis::default();
        for &(path, text) in others {
            an.set_file(path.into(), text.to_string());
        }
        let mut times: Vec<Duration> = (0..=RUNS)
            .map(|i| {
                let (text, cursor) = &edit.texts[i % 2];
                let cursor = TextSize::try_from(*cursor).expect("offset fits");
                let start = Instant::now();
                let file = an.set_file(edit.path.into(), text.clone());
                black_box(diagnostics(&an, file));
                let completions = completions(&an, file, cursor);
                let time = start.elapsed();
                assert!(!completions.is_empty(), "{}: no completions", edit.path);
                time
            })
            // The first run loads the file.
            .skip(1)
            .collect();
        times.sort();
        let median = times[RUNS / 2];
        assert!(
            median < budget,
            "{}: median {median:?} over {RUNS} runs",
            edit.path
        );
    }
}

/// The median of `runs` timings of `f`, after `setup` for each; nothing is
/// timed in a debug build, where this returns `None`.
fn median_time<T>(
    runs: usize,
    mut setup: impl FnMut() -> T,
    mut f: impl FnMut(T),
) -> Option<Duration> {
    if cfg!(debug_assertions) {
        return None;
    }
    let mut times: Vec<Duration> = (0..runs)
        .map(|_| {
            let input = setup();
            let start = Instant::now();
            f(input);
            start.elapsed()
        })
        .collect();
    times.sort();
    Some(times[runs / 2])
}

/// The medians of `runs` timings of `f` on an input of size `n / 2` and on
/// one of size `n`, after `setup` of the size for each; the two are timed
/// in turn, so that a load on the machine slows both alike, and what `f`
/// returns is dropped after each timing, so that each run starts with the
/// same memory free. Nothing is timed in a debug build, where this returns
/// `None`.
fn median_times_half_and_full<T, U>(
    runs: usize,
    n: usize,
    mut setup: impl FnMut(usize) -> T,
    mut f: impl FnMut(T) -> U,
) -> Option<(Duration, Duration)> {
    if cfg!(debug_assertions) {
        return None;
    }
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..runs {
        for (size, times) in [n / 2, n].into_iter().zip(&mut times) {
            let input = setup(size);
            let start = Instant::now();
            let output = black_box(f(input));
            times.push(start.elapsed());
            drop(output);
        }
    }
    let [half, full] = times.map(|mut times| {
        times.sort();
        times[runs / 2]
    });
    Some((half, full))
}

/// Fails unless `full`, the time of an input of size `n`, is less than 3
/// times `half`, that of size `n / 2`: work that grows with the size of
/// the input takes about twice as long, and work that grows faster, which
/// a fast machine may still do within a budget, takes 4 times as long or
/// more.
fn assert_grows_linearly(what: &str, half: Duration, full: Duration) {
    let ratio = full.as_secs_f64() / half.as_secs_f64();
    assert!(
        ratio < 3.0,
        "{what}: {full:?} for an input twice as large as one of {half:?} (ratio {ratio:.2})"
    );
}

/// The diagnostics of the 50 000-line script and its include chain, with no
/// model cached (as after an edit of it), take less than 400 ms, and less
/// than 3 times those of a 25 000-line script: they look up the tokens of
/// thousands of definitions, and each lookup costs as much as the depth of
/// the tree, not as the number of items in the script. Like
/// [`edit_latency_budget`], it checks nothing in a debug build.
#[test]
fn large_script_diagnostics_budget() {
    let times = median_times_half_and_full(
        11,
        50_000,
        |lines| load(lines, 4),
        |(an, files)| {
            let found = diagnostics(&an, files[0]);
            (an, found)
        },
    );
    let Some((half, median)) = times else {
        eprintln!("large_script_diagnostics_budget: skipped in a debug build");
        return;
    };
    assert!(median < Duration::from_millis(400), "median {median:?}");
    assert_grows_linearly("large script diagnostics", half, median);
}

/// A script of `n` output sections, each loaded after the one before
/// (`AT(ADDR(...))`) and followed by an assignment to `.` that takes its
/// address: uses of sections that GNU ld must have placed.
fn section_uses(n: usize) -> String {
    let mut text = String::from("SECTIONS {\n  .s0 : { *(.s0) }\n");
    for k in 1..n {
        text.push_str(&format!(
            "  .s{k} : AT(ADDR(.s{})) {{ *(.s{k}) }}\n  . = ADDR(.s{k}) + 1;\n",
            k - 1
        ));
    }
    text.push_str("}\n");
    text
}

/// The diagnostics of a script with 20 000 sections, each used where ld
/// must have placed it, take less than 3 times those of one with 10 000:
/// the sections are looked up by name once for all uses.
#[test]
fn section_uses_diagnostics_grow_linearly() {
    let times = median_times_half_and_full(
        5,
        20_000,
        |n| {
            let mut an = Analysis::default();
            let file = an.set_file("/bench/uses.ld".into(), section_uses(n));
            (an, file)
        },
        |(an, file)| {
            let found = diagnostics(&an, file);
            assert!(found.is_empty(), "{:?}", &found[..found.len().min(3)]);
            (an, found)
        },
    );
    let Some((half, full)) = times else {
        eprintln!("section_uses_diagnostics_grow_linearly: skipped in a debug build");
        return;
    };
    assert_grows_linearly("section uses diagnostics", half, full);
}

/// Completions in the 50 000-line script, whose model is cached (as after
/// an edit of another file), take less than 100 µs: finding the
/// token at the cursor costs as much as the depth of the tree, not as the
/// number of items in the script. Checks nothing in a debug build.
#[test]
fn large_script_completion_budget() {
    let (an, files) = load(50_000, 4);
    let main = files[0];
    let cursor = an.file_text(main).find(">FLASH").expect("a region use") + 1;
    let cursor = TextSize::try_from(cursor).expect("offset fits");
    assert!(!completions(&an, main, cursor).is_empty());
    let median = median_time(
        51,
        || (),
        |()| {
            black_box(completions(&an, main, cursor));
        },
    );
    let Some(median) = median else {
        eprintln!("large_script_completion_budget: skipped in a debug build");
        return;
    };
    assert!(median < Duration::from_micros(100), "median {median:?}");
}

/// Expression completions (`Context::Expr`, which scans all symbols in the
/// model) in the 50 000-line script take less than 50 ms once the model is
/// cached. Checks nothing but results in a debug build.
#[test]
fn large_script_expr_completion_budget() {
    let (an, files) = load(50_000, 4);
    let main = files[0];
    let needle = "_estack = ";
    let cursor = an.file_text(main).find(needle).expect("an expr") + needle.len();
    let cursor = TextSize::try_from(cursor).expect("offset fits");
    let items = completions(&an, main, cursor);
    assert!(
        items.iter().any(|i| i.label == "ALIGN")
            && items.iter().any(|i| i.label == "_min_heap_size"),
        "expected expr completions"
    );
    let median = median_time(
        11,
        || (),
        |()| {
            black_box(completions(&an, main, cursor));
        },
    );
    let Some(median) = median else {
        eprintln!("large_script_expr_completion_budget: skipped in a debug build");
        return;
    };
    assert!(median < Duration::from_millis(50), "median {median:?}");
}

/// Quick fixes (`code_actions_for`) on the 50 000-line script stay fast:
/// `Change to` suggestions avoid reparsing the whole file, and fixes that
/// check the tree cache `before` errors and avoid redundant fragment parses.
/// Checks nothing but results in a debug build.
#[test]
fn large_script_code_actions_budget() {
    let (mut an, files) = load(50_000, 4);
    let main = files[0];
    let text = an.file_text(main).replacen(">FLASH", ">FLAS", 1).replacen(
        "_min_heap_size = 0x200;",
        "_min_heap_size = _min_stack_siz;",
        1,
    );
    an.set_file("/bench/main.ld".into(), text);
    let diags = diagnostics(&an, main);
    let region_diag = diags
        .iter()
        .find(|d| d.code == "undefined-region")
        .expect("undefined-region diagnostic");
    let symbol_diag = diags
        .iter()
        .find(|d| d.code == "undefined-symbol")
        .expect("undefined-symbol diagnostic");

    let region_actions = code_actions_for(&an, main, region_diag.range, &diags);
    assert!(
        region_actions
            .iter()
            .any(|a| a.title == "Change to `FLASH`")
            && region_actions
                .iter()
                .any(|a| a.title == "Add `FLAS` to MEMORY"),
        "{region_actions:?}"
    );
    let symbol_actions = code_actions_for(&an, main, symbol_diag.range, &diags);
    assert!(
        symbol_actions
            .iter()
            .any(|a| a.title == "Change to `_min_stack_size`"),
        "{symbol_actions:?}"
    );

    let symbol_median = median_time(
        11,
        || (),
        |()| {
            black_box(code_actions_for(&an, main, symbol_diag.range, &diags));
        },
    );
    let region_median = median_time(
        5,
        || (),
        |()| {
            black_box(code_actions_for(&an, main, region_diag.range, &diags));
        },
    );
    let (Some(symbol_median), Some(region_median)) = (symbol_median, region_median) else {
        eprintln!("large_script_code_actions_budget: skipped in a debug build");
        return;
    };
    assert!(
        symbol_median < Duration::from_millis(50),
        "symbol code_actions median {symbol_median:?}"
    );
    assert!(
        region_median < Duration::from_millis(150),
        "region code_actions median {region_median:?}"
    );
}

/// Formatting a `?:` chain of 5 000 links, which nests 5 000 levels deep
/// (as deep as the parser takes), takes less than 100 ms: whether a piece
/// is in an expression or starts the address of a section is known from
/// the walk down the tree, not looked up the tree from each piece. Runs on
/// a thread with the stack the server gives the analysis; checks nothing
/// but the output in a debug build.
#[test]
fn deep_expression_format_budget() {
    let median = std::thread::Builder::new()
        .stack_size(ANALYSIS_STACK_SIZE)
        .spawn(|| {
            let mut an = Analysis::default();
            let text = ternary_chain(5_000);
            let file = an.set_file("/bench/long.ld".into(), text.clone());
            assert_eq!(format(&an, file), Some(text));
            let median = median_time(
                3,
                || (),
                |()| {
                    black_box(format(&an, file));
                },
            );
            // Dropped here, on the large stack: dropping a tree recurses
            // as deep as it nests.
            drop(an);
            median
        })
        .expect("spawn")
        .join()
        .expect("the thread ran");
    let Some(median) = median else {
        eprintln!("deep_expression_format_budget: skipped in a debug build");
        return;
    };
    assert!(median < Duration::from_millis(100), "median {median:?}");
}

/// The diagnostics of `DEFINED(c) ? c : ...` chains of 5 000 links, which
/// nest 5 000 levels deep (as deep as the parser takes), take less than
/// 100 ms: the node of each use is found from that of the use before, not
/// from the root, and what exempts it from a definition is kept along the
/// nodes around it, not looked up in them, so that the uses walk the tree
/// about once in all. So do those of a `?:` chain with an invalid
/// character in each link, whose nodes are found and told in or out of a
/// file list the same way. Runs on a thread with the stack the server
/// gives the analysis; checks nothing but the diagnostics in a debug build.
#[test]
fn deep_expression_diagnostics_budget() {
    let links = 5_000;
    // The input, and how many warnings it has: one for each use in the
    // crossed chain, none in the other, and one for each use and each
    // invalid character in the chain of those.
    for (text, warnings) in [
        (defined_chain(links), 0),
        (crossed_defined_chain(links), links),
        (invalid_char_chain(links), 2 * links),
    ] {
        let median = std::thread::Builder::new()
            .stack_size(ANALYSIS_STACK_SIZE)
            .spawn(move || {
                let load = || {
                    let mut an = Analysis::default();
                    let file = an.set_file("/bench/long.ld".into(), text.clone());
                    (an, file)
                };
                let (an, file) = load();
                let found = diagnostics(&an, file);
                // And one Error: GNU ld's parser runs out of stack in a
                // chain of more than 2 497 links.
                let (errors, found): (Vec<_>, Vec<_>) = found
                    .into_iter()
                    .partition(|d| d.severity == Severity::Error);
                assert_eq!(errors.len(), 1, "{errors:?}");
                assert_eq!(errors[0].code, "parser-stack");
                assert_eq!(found.len(), warnings);
                // Dropped after the timing, on the large stack: dropping a
                // tree recurses as deep as it nests.
                let mut done = vec![an];
                let median = median_time(3, load, |(an, file)| {
                    black_box(diagnostics(&an, file));
                    done.push(an);
                });
                drop(done);
                median
            })
            .expect("spawn")
            .join()
            .expect("the thread ran");
        let Some(median) = median else {
            eprintln!("deep_expression_diagnostics_budget: not timed in a debug build");
            continue;
        };
        assert!(median < Duration::from_millis(100), "median {median:?}");
    }
}

/// Parsing parentheses nested 4 900 deep, about as deep as the parser
/// takes them, takes less than 20 ms, and less than 3 times parsing them
/// nested 2 450 deep: the green tree's cache of nodes keeps the hash of
/// each, so that it hashes no node again as it grows. Runs on a thread
/// with the stack the server gives the analysis; checks nothing but the
/// parse in a debug build.
#[test]
fn deep_parens_parse_budget() {
    let times = std::thread::Builder::new()
        .stack_size(ANALYSIS_STACK_SIZE)
        .spawn(move || {
            assert!(syntax::parse(&deep_parens(4_900)).errors().is_empty());
            // Each tree is dropped after its timing, on the large stack:
            // dropping a tree recurses as deep as it nests.
            median_times_half_and_full(11, 4_900, deep_parens, |text| syntax::parse(&text))
        })
        .expect("spawn")
        .join()
        .expect("the thread ran");
    let Some((half, median)) = times else {
        eprintln!("deep_parens_parse_budget: skipped in a debug build");
        return;
    };
    assert!(median < Duration::from_millis(20), "median {median:?}");
    assert_grows_linearly("deep parentheses parse", half, median);
}
