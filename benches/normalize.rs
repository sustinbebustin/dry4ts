//! Parse + normalize benchmark, isolating the per-file normalization cost
//! from the O(n^2) Jaccard pairing loop.
//!
//! Two axes are measured:
//! - `normalize/single`: parse + visit_program + into_candidates for one
//!   realistic function declaration. Tracks the baseline per-file cost and
//!   makes `node.clone()` and marker-string allocation visible.
//! - `normalize/large`: parse + visit_program + into_candidates for a source
//!   file containing many declarations. Exercises the within-file candidate
//!   collection loop and shows how cost scales with declaration count.
//!
//! No file I/O: source strings are constructed once outside the timed closure
//! so only parsing and normalization are measured.

use std::hint::black_box;

use criterion::{
    BenchmarkGroup, BenchmarkId, Criterion, criterion_group, criterion_main, measurement::WallTime,
};

use dry4ts::normalizer::{NormalizerVisitor, source_type_for};
use dry4ts::testgen::{self, Similarity};

use oxc_allocator::Allocator;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;

/// Declaration counts for the "large" axis.
const LARGE_SIZES: &[usize] = &[10, 50, 200];

/// Parse and normalize `source` as a `.ts` file, returning the number of
/// candidate roots collected. Black-boxes the allocator, source, and result
/// so the compiler cannot elide the work.
fn parse_and_normalize(source: &str) -> usize {
    let allocator = black_box(Allocator::default());
    let source_type = source_type_for("bench.ts").expect("ts source type");
    let parsed = Parser::new(&allocator, black_box(source), source_type).parse();
    let mut visitor = NormalizerVisitor::new();
    visitor.visit_program(&parsed.program);
    let candidates = visitor.into_candidates();
    black_box(candidates.len())
}

fn bench_normalize(c: &mut Criterion) {
    // --- Single-declaration axis ---
    // One realistic function declaration, the smallest meaningful input.
    // Measures the fixed per-file overhead (allocator setup, parse, visit).
    let single_src = testgen::function_decl(0);

    let mut single_group: BenchmarkGroup<WallTime> = c.benchmark_group("normalize/single");
    single_group.bench_function("function_decl", |b| {
        b.iter(|| parse_and_normalize(black_box(&single_src)));
    });
    single_group.finish();

    // --- Large-file axis ---
    // N declarations in one source string, one allocator+parse+visit per
    // iteration. Shows how per-file normalization cost grows with candidate
    // count and makes the node.clone() cost per candidate visible.
    let mut large_group: BenchmarkGroup<WallTime> = c.benchmark_group("normalize/large");
    for &n in LARGE_SIZES {
        let src = testgen::corpus(n, Similarity::Renamed);
        large_group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| parse_and_normalize(black_box(&src)));
        });
    }
    large_group.finish();
}

criterion_group!(benches, bench_normalize);
criterion_main!(benches);
