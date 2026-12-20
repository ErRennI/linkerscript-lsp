//! Benchmarks of lexing and parsing a large script.
//!
//! Run with `cargo bench -p syntax`.

use std::hint::black_box;
use std::time::Duration;

use criterion::{criterion_group, criterion_main, Criterion};

// The generator is shared with the benchmarks and tests of `analysis`.
#[path = "../../analysis/tests/perf_inputs/mod.rs"]
#[allow(dead_code)]
mod perf_inputs;

/// (a) Lexing, and lexing and parsing, a 50 000-line script.
fn parse_large(c: &mut Criterion) {
    let text = perf_inputs::generate_large_script(50_000);
    assert!(syntax::parse(&text).errors().is_empty());
    let mut group = c.benchmark_group("50k_lines");
    group.bench_function("lex", |b| b.iter(|| syntax::lex(black_box(&text))));
    group.bench_function("parse", |b| b.iter(|| syntax::parse(black_box(&text))));
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = parse_large
}
criterion_main!(benches);
