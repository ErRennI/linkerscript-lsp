//! Benchmarks of lexing and parsing a large script, a typical one, and
//! expressions that nest deep or chain long.
//!
//! Run with `cargo bench -p syntax --bench parse`.

use std::hint::black_box;
use std::time::Duration;

use criterion::{criterion_group, Criterion};

// The generators are shared with the benchmarks and tests of `analysis`.
#[path = "../../analysis/tests/perf_inputs/mod.rs"]
#[allow(dead_code)]
mod perf_inputs;

/// The stack of the thread that runs the benchmarks, as large as the one
/// `analysis` asks for: the parser recurses as deep as the expressions
/// nest.
const STACK_SIZE: usize = 256 * 1024 * 1024;

/// (a) Lexing, and lexing and parsing, a 50 000-line script.
fn parse_large(c: &mut Criterion) {
    let text = perf_inputs::generate_large_script(50_000);
    assert!(syntax::parse(&text).errors().is_empty());
    let mut group = c.benchmark_group("50k_lines");
    group.bench_function("lex", |b| b.iter(|| syntax::lex(black_box(&text))));
    group.bench_function("parse", |b| b.iter(|| syntax::parse(black_box(&text))));
    group.finish();
}

/// Parsing a typical vendor script, as after each keystroke in it.
fn parse_typical(c: &mut Criterion) {
    let text = perf_inputs::STM32F4;
    assert!(syntax::parse(text).errors().is_empty());
    c.bench_function("stm32f4/parse", |b| {
        b.iter(|| syntax::parse(black_box(text)))
    });
}

/// Parsing expressions that nest as deep as the parser takes or chain
/// long.
fn parse_pathological(c: &mut Criterion) {
    let inputs = [
        ("deep_parens_4900", perf_inputs::deep_parens(4_900)),
        ("ternary_chain_2000", perf_inputs::ternary_chain(2_000)),
        ("plus_chain_5000", perf_inputs::plus_chain(5_000)),
    ];
    let mut group = c.benchmark_group("syntax/pathological");
    for (name, text) in &inputs {
        assert!(syntax::parse(text).errors().is_empty(), "{name}");
        group.bench_function(*name, |b| b.iter(|| syntax::parse(black_box(text))));
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = parse_large, parse_typical, parse_pathological
}

/// The benchmarks, on a thread with a stack large enough for the deepest
/// inputs.
fn main() {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(|| {
            benches();
            Criterion::default().configure_from_args().final_summary();
        })
        .expect("spawn the benchmark thread")
        .join()
        .expect("the benchmarks ran");
}
