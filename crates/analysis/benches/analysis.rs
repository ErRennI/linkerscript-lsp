//! Benchmarks of the analysis of a large script and of edits in typical
//! ones.
//!
//! Run with `cargo bench -p analysis`; pass a name to run one, as in
//! `cargo bench -p analysis -- edit/stm32f4`.

use std::hint::black_box;
use std::path::PathBuf;
use std::time::Duration;

use analysis::{completions, diagnostics, Analysis, FileId, TextSize};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};

#[path = "../tests/perf_inputs/mod.rs"]
#[allow(dead_code)]
mod perf_inputs;

use perf_inputs::{
    chain_file_name, cortex_m_rt_edit, generate_include_chain, generate_large_script, stm32f4_edit,
    TypingEdit, CORTEX_M_MEMORY,
};

/// Sets `generate_large_script(lines)` as `/bench/main.ld` and an include
/// chain of `chain` files next to it. Returns the files, `main.ld` first.
fn load_generated(an: &mut Analysis, lines: usize, chain: usize) -> Vec<FileId> {
    let mut files = vec![an.set_file("/bench/main.ld".into(), generate_large_script(lines))];
    for (name, text) in generate_include_chain(chain) {
        files.push(an.set_file(PathBuf::from("/bench").join(name), text));
    }
    files
}

/// Sets version `i % 2` of the text of `edit` and asks for what an editor
/// asks for after a keystroke: the diagnostics, and the completions at the
/// cursor.
fn apply(an: &mut Analysis, edit: &TypingEdit, i: usize) -> usize {
    let (text, cursor) = &edit.texts[i % 2];
    let file = an.set_file(edit.path.into(), text.clone());
    let cursor = TextSize::try_from(*cursor).expect("offset fits");
    diagnostics(an, file).len() + completions(an, file, cursor).len()
}

/// (b) The diagnostics of a 50 000-line script with its include chain, as
/// after an edit: no model is cached.
fn diagnostics_large(c: &mut Criterion) {
    c.bench_function("diagnostics/50k_lines", |b| {
        b.iter_batched(
            || {
                let mut an = Analysis::default();
                let files = load_generated(&mut an, 50_000, 4);
                (an, files[0])
            },
            |(an, main)| {
                let count = diagnostics(&an, main).len();
                // Dropped after the measurement.
                (an, count)
            },
            BatchSize::PerIteration,
        )
    });
}

/// (c) A character typed in a typical script: `set_file`, diagnostics and
/// completions.
fn edit_typical(c: &mut Criterion) {
    let mut group = c.benchmark_group("edit");
    let stm32f4 = stm32f4_edit();
    let mut an = Analysis::default();
    apply(&mut an, &stm32f4, 0);
    let mut i = 0;
    group.bench_function("stm32f4", |b| {
        b.iter(|| {
            i += 1;
            black_box(apply(&mut an, &stm32f4, i))
        })
    });

    let link = cortex_m_rt_edit();
    let mut an = Analysis::default();
    an.set_file("/bench/memory.x".into(), CORTEX_M_MEMORY.to_string());
    apply(&mut an, &link, 0);
    let mut i = 0;
    group.bench_function("cortex_m_rt_link", |b| {
        b.iter(|| {
            i += 1;
            black_box(apply(&mut an, &link, i))
        })
    });
    group.finish();
}

/// (d) A character typed in the middle of a 20-file include chain
/// (`main.ld` of 1000 lines and 19 included files): `set_file`, then the
/// diagnostics of every file, as a server publishes them for open files.
fn chain_edit(c: &mut Criterion) {
    let mut an = Analysis::default();
    let files = load_generated(&mut an, 1_000, 19);
    let path = PathBuf::from("/bench").join(chain_file_name(10));
    let text = an
        .file_text(an.file_for_path(&path).expect("chain file"))
        .to_string();
    let texts = [text.clone(), text.replace("__s0_size", "__s1_size")];
    assert_ne!(texts[0], texts[1]);
    let mut i = 0;
    c.bench_function("chain_edit/20_files", |b| {
        b.iter(|| {
            i += 1;
            an.set_file(path.clone(), texts[i % 2].clone());
            let count: usize = files.iter().map(|&f| diagnostics(&an, f).len()).sum();
            black_box(count)
        })
    });
}

/// A character typed in `stm32f4.ld` while an unrelated 50 000-line script
/// is loaded too, then completions in that script, which need its model.
fn unrelated_edit(c: &mut Criterion) {
    let stm32f4 = stm32f4_edit();
    let mut an = Analysis::default();
    let main = load_generated(&mut an, 50_000, 4)[0];
    let text = an.file_text(main);
    let cursor = text.find(">FLASH").expect("a region use") + 1;
    let cursor = TextSize::try_from(cursor).expect("offset fits");
    apply(&mut an, &stm32f4, 0);
    let mut i = 0;
    c.bench_function("unrelated_edit/stm32f4_and_50k_lines", |b| {
        b.iter(|| {
            i += 1;
            let count = apply(&mut an, &stm32f4, i) + completions(&an, main, cursor).len();
            black_box(count)
        })
    });
}

criterion_group! {
    name = large;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = diagnostics_large, unrelated_edit
}
criterion_group! {
    name = edits;
    config = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = edit_typical, chain_edit
}
criterion_main!(large, edits);
