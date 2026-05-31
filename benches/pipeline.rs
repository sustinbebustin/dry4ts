//! End-to-end throughput benchmark for the O(n^2) pairwise Jaccard hot path.
//!
//! Parameterized over corpus sizes 50/200/800 so the super-linear pairing curve
//! is visible across sizes. The temp corpus is written once per size outside the
//! timed closure; only `find_duplicates` is measured.

use std::fs;
use std::hint::black_box;
use std::path::PathBuf;

use criterion::{
    BenchmarkGroup, BenchmarkId, Criterion, criterion_group, criterion_main, measurement::WallTime,
};

use dry4ts::duplicate_finder::{self, FindResult};
use dry4ts::options::{Format, Options};
use dry4ts::testgen::{self, Similarity};

/// Sizes to sweep. Each produces n/2 NearMiss pairs at default threshold 0.82,
/// exercising the full O(n^2) comparison loop without filtering everything out.
const SIZES: &[usize] = &[50, 200, 800];

/// A self-cleaning temporary directory. Cleaned on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "dry4ts-bench-pipeline-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        path.push(unique);
        fs::create_dir_all(&path).expect("create bench temp dir");
        Self { path }
    }

    fn write_file(&self, name: &str, content: &str) {
        let dest = self.path.join(name);
        fs::write(&dest, content).expect("write bench source file");
    }

    fn options(&self) -> Options {
        Options {
            paths: vec![self.path.to_string_lossy().to_string()],
            threshold: 0.82,
            min_lines: 4,
            min_nodes: 20,
            format: Format::Text,
            ignore_patterns: dry4ts::options::builtin_ignores(),
            fail_on_found: false,
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Write `n` NearMiss declarations, one per file, into `dir`.
///
/// One declaration per file maximises the number of candidate pairs the
/// O(n^2) loop must evaluate and makes the pairing curve clearly visible.
fn populate(dir: &TempDir, n: usize) {
    for i in 0..n {
        let src = if i % 2 == 0 {
            testgen::corpus(1, Similarity::Renamed)
        } else {
            // Use NearMiss by taking the near-miss variant directly through
            // corpus with n=2 (even=base, odd=near-miss) and picking the second.
            testgen::corpus(2, Similarity::NearMiss)
                .split("\n\n")
                .nth(1)
                .unwrap_or("")
                .to_string()
        };
        // Use seed-derived file names so each file is distinct.
        dir.write_file(&format!("decl_{i:04}.ts"), &src);
    }
}

fn bench_pipeline(c: &mut Criterion) {
    let mut group: BenchmarkGroup<WallTime> = c.benchmark_group("pipeline/find_duplicates");

    for &n in SIZES {
        // Build the corpus ONCE per size, outside the timed closure.
        let dir = TempDir::new(&format!("n{n}"));
        populate(&dir, n);
        let opts = dir.options();

        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| {
                let result = duplicate_finder::find_duplicates(black_box(&opts));
                // Consume the result so the compiler cannot elide the call.
                match result {
                    FindResult::Ok(candidates) => black_box(candidates.len()),
                    FindResult::ParseError { .. } | FindResult::WalkError { .. } => 0,
                }
            });
        });

        // `dir` drops here, cleaning up the corpus for this size before the
        // next iteration allocates its own directory.
    }

    group.finish();
}

criterion_group!(benches, bench_pipeline);
criterion_main!(benches);
