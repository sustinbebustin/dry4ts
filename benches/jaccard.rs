//! Isolates distinct costs in the Jaccard hot path:
//!
//! - `jaccard` group: computes Jaccard similarity between two `HashSet<String>`
//!   fingerprint sets at sizes {100, 500, 2000} with a controllable overlap
//!   ratio. The sets are constructed deterministically from index-derived strings
//!   (no RNG, no clock) outside the timed closure so only the set-math is
//!   measured.
//!
//! - `jaccard_u64` group: same shape as `jaccard` but over `HashSet<u64>`
//!   (as used by `duplicate_finder::similarity` after OPT-B). Comparing the
//!   two groups shows the per-pair speedup from u64 vs String hashing.
//!
//! - `fingerprint_deep` group: builds a right-linear `NormalizedNode` chain at
//!   depths {100, 500, 2000} using public fields and measures `.fingerprints()`
//!   (the String S-expression path). O(depth^2) string-building cost.
//!
//! - `fingerprint_deep_u64` group: same chain depths but measures
//!   `.fingerprint_hashes()` (the u64 Merkle-hash path). O(depth) in contrast
//!   to the O(depth^2) String path, so the depth=2000 case shows the largest
//!   speedup.

use std::collections::HashSet;
use std::hint::black_box;

use criterion::{
    BenchmarkGroup, BenchmarkId, Criterion, criterion_group, criterion_main, measurement::WallTime,
};

use dry4ts::normalized_node::NormalizedNode;

/// Set sizes for the Jaccard group.
const JACCARD_SIZES: &[usize] = &[100, 500, 2000];

/// Depths for the fingerprint_deep group.
const DEEP_DEPTHS: &[usize] = &[100, 500, 2000];

/// Build two fingerprint sets of `size` elements with the given overlap ratio.
///
/// Elements are strings of the form `"fp{i}"` (shared) or `"l{i}"` / `"r{i}"`
/// (exclusive to left or right). The exact element strings are fully determined
/// by `size` and `overlap_ratio`; no RNG or system clock is involved.
///
/// Returns `(left, right)` where `|left| == |right| == size`.
fn build_sets(size: usize, overlap_ratio: f64) -> (HashSet<String>, HashSet<String>) {
    let shared = (size as f64 * overlap_ratio).round() as usize;
    let exclusive = size - shared;

    let mut left = HashSet::with_capacity(size);
    let mut right = HashSet::with_capacity(size);

    for i in 0..shared {
        let key = format!("fp{i}");
        left.insert(key.clone());
        right.insert(key);
    }
    for i in 0..exclusive {
        left.insert(format!("l{i}"));
        right.insert(format!("r{i}"));
    }

    (left, right)
}

/// Compute Jaccard similarity over String sets: `|intersection| / |union|`,
/// returning `0.0` when both sets are empty. Mirrors the original String-based
/// `similarity` computation in `duplicate_finder.rs`.
#[inline]
fn jaccard(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
    let intersection = left.iter().filter(|fp| right.contains(*fp)).count();
    let union = left.len() + right.iter().filter(|fp| !left.contains(*fp)).count();
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

/// Build two u64 fingerprint hash sets of `size` elements with the given
/// overlap ratio. Elements are derived from the same index-based scheme as
/// `build_sets` so the two functions are directly comparable.
fn build_sets_u64(size: usize, overlap_ratio: f64) -> (HashSet<u64>, HashSet<u64>) {
    let shared = (size as f64 * overlap_ratio).round() as usize;
    let exclusive = size - shared;

    let mut left: HashSet<u64> = HashSet::with_capacity(size);
    let mut right: HashSet<u64> = HashSet::with_capacity(size);

    // Use simple deterministic u64 values -- no hash computation needed here
    // because we are benchmarking the SET MATH, not the hash construction.
    // Shared elements get even indices; exclusive get odd offsets beyond that.
    for i in 0..shared {
        let key = (i as u64).wrapping_mul(2654435761); // Knuth multiplicative
        left.insert(key);
        right.insert(key);
    }
    for i in 0..exclusive {
        left.insert((i as u64).wrapping_mul(6364136223846793005).wrapping_add(1));
        right.insert((i as u64).wrapping_mul(1442695040888963407).wrapping_add(2));
    }

    (left, right)
}

/// Compute Jaccard similarity over u64 sets. Mirrors `duplicate_finder::similarity`
/// after OPT-B.
#[inline]
fn jaccard_u64(left: &HashSet<u64>, right: &HashSet<u64>) -> f64 {
    let intersection = left.iter().filter(|fp| right.contains(*fp)).count();
    let union = left.len() + right.len() - intersection;
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

/// Build a right-linear `NormalizedNode` chain of the given depth iteratively.
///
/// A chain of depth `d` is: `Node(Node(... Node(Leaf) ...))` with `d-1` `Node`
/// wrappers around a single `Leaf`. This is the worst case for
/// `fingerprints()` because every ancestor's S-expression includes the full
/// serialization of its subtree, making the total string work O(depth^2).
fn make_chain(depth: usize) -> NormalizedNode {
    let mut node = NormalizedNode::leaf("Leaf".to_string());
    for _ in 1..depth {
        node = NormalizedNode::new("Node".to_string(), vec![node]);
    }
    node
}

fn bench_jaccard(c: &mut Criterion) {
    // Use a 50 % overlap so both intersection and exclusive-right paths are
    // exercised and neither side degenerates to an empty set.
    const OVERLAP: f64 = 0.5;

    let mut group: BenchmarkGroup<WallTime> = c.benchmark_group("jaccard");

    for &size in JACCARD_SIZES {
        // Build the sets once per size outside the timed closure.
        let (left, right) = build_sets(size, OVERLAP);

        group.bench_with_input(BenchmarkId::from_parameter(size), &size, |b, _| {
            b.iter(|| black_box(jaccard(black_box(&left), black_box(&right))));
        });
    }

    group.finish();
}

fn bench_jaccard_u64(c: &mut Criterion) {
    // Same overlap as bench_jaccard so results are directly comparable.
    const OVERLAP: f64 = 0.5;

    let mut group: BenchmarkGroup<WallTime> = c.benchmark_group("jaccard_u64");

    for &size in JACCARD_SIZES {
        let (left, right) = build_sets_u64(size, OVERLAP);

        group.bench_with_input(BenchmarkId::from_parameter(size), &size, |b, _| {
            b.iter(|| black_box(jaccard_u64(black_box(&left), black_box(&right))));
        });
    }

    group.finish();
}

fn bench_fingerprint_deep(c: &mut Criterion) {
    let mut group: BenchmarkGroup<WallTime> = c.benchmark_group("fingerprint_deep");

    for &depth in DEEP_DEPTHS {
        // Build the chain once per depth outside the timed closure so only
        // the fingerprinting cost is measured.
        let chain = make_chain(depth);

        group.bench_with_input(BenchmarkId::from_parameter(depth), &depth, |b, _| {
            b.iter(|| black_box(black_box(&chain).fingerprints()));
        });
    }

    group.finish();
}

fn bench_fingerprint_deep_u64(c: &mut Criterion) {
    // Same chain shapes as bench_fingerprint_deep so the two groups are
    // directly comparable. The u64 path is O(depth) vs O(depth^2) for strings,
    // so depth=2000 shows the largest absolute speedup.
    let mut group: BenchmarkGroup<WallTime> = c.benchmark_group("fingerprint_deep_u64");

    for &depth in DEEP_DEPTHS {
        let chain = make_chain(depth);

        group.bench_with_input(BenchmarkId::from_parameter(depth), &depth, |b, _| {
            b.iter(|| black_box(black_box(&chain).fingerprint_hashes()));
        });
    }

    group.finish();
}

criterion_group!(
    benches,
    bench_jaccard,
    bench_jaccard_u64,
    bench_fingerprint_deep,
    bench_fingerprint_deep_u64
);
criterion_main!(benches);
