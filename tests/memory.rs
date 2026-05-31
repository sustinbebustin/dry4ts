// Peak-RSS measurement, gated behind the `count-alloc` feature so the default
// build and `cargo test` never compile or run this file.
//
// Run on demand:
//   cargo test --features count-alloc -- --ignored peak_rss
//
// The test prints the peak heap allocation observed while `find_duplicates`
// scans a NearMiss corpus. NearMiss is the expensive case: every even/odd pair
// has a fractional Jaccard score, so the O(n^2) comparison loop cannot prune
// early and does more work per pair than Identical or Renamed corpora.

#![cfg(feature = "count-alloc")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use dry4ts::duplicate_finder::{self, FindResult};
use dry4ts::options::{Format, Options};
use dry4ts::testgen::{self, Similarity};

// ---------------------------------------------------------------------------
// Counting allocator
// ---------------------------------------------------------------------------

/// A `GlobalAlloc` wrapper that tracks current and peak heap usage in bytes.
///
/// Two atomics are kept: `current` (live bytes) and `peak` (high-water mark).
/// Both use `Relaxed` ordering because the test is single-threaded and we only
/// need eventual consistency of the high-water mark — a missed in-flight bump
/// underestimates peak by at most one allocation, which is acceptable for an
/// informational RSS probe.
struct CountingAllocator {
    current: AtomicUsize,
    peak: AtomicUsize,
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let prev = self.current.fetch_add(layout.size(), Ordering::Relaxed);
            let new = prev + layout.size();
            // Update peak if this is a new high-water mark.
            let mut peak = self.peak.load(Ordering::Relaxed);
            while new > peak {
                match self.peak.compare_exchange_weak(
                    peak,
                    new,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(current_peak) => peak = current_peak,
                }
            }
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        self.current.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            // Realloc replaces old bytes with new_size bytes. Update current
            // and peak by the delta (which may be negative).
            if new_size > layout.size() {
                let delta = new_size - layout.size();
                let prev = self.current.fetch_add(delta, Ordering::Relaxed);
                let new = prev + delta;
                let mut peak = self.peak.load(Ordering::Relaxed);
                while new > peak {
                    match self.peak.compare_exchange_weak(
                        peak,
                        new,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(current_peak) => peak = current_peak,
                    }
                }
            } else {
                let delta = layout.size() - new_size;
                self.current.fetch_sub(delta, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

impl CountingAllocator {
    /// Return the peak heap allocation observed since program start, in bytes.
    fn peak_bytes(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator {
    current: AtomicUsize::new(0),
    peak: AtomicUsize::new(0),
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

struct TempDir {
    path: std::path::PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "dry4ts-mem-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        path.push(unique);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, name: &str, text: &str) {
        let file = self.path.join(name);
        std::fs::write(&file, text).expect("write source file");
    }

    fn options(&self, threshold: f64, min_lines: usize, min_nodes: usize) -> Options {
        Options {
            paths: vec![self.path.to_string_lossy().to_string()],
            threshold,
            min_lines,
            min_nodes,
            format: Format::Text,
            ignore_patterns: dry4ts::options::builtin_ignores(),
            fail_on_found: false,
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

/// Number of declarations in the NearMiss corpus used for the RSS probe.
///
/// NearMiss produces O(n^2/2) candidate pairs, each requiring a Jaccard
/// comparison. Keeping LARGE at 400 yields ~80 000 pairs — expensive enough
/// to observe real allocation pressure but bounded to a few seconds on any
/// modern machine. Do not raise this without also tightening MAX_ELAPSED_SECS.
const LARGE: usize = 400;

/// Wall-clock ceiling for the probe, in seconds. The scan must complete within
/// this limit so a O(n^2) regression cannot silently turn this into a
/// multi-minute test.
const MAX_ELAPSED_SECS: u64 = 30;

/// Peak-RSS probe for a NearMiss corpus.
///
/// This test is `#[ignore]`d so it never runs under plain `cargo test`. Run it
/// on demand with:
///
///   cargo test --features count-alloc -- --ignored peak_rss
///
/// The test prints the peak heap bytes and asserts a wall-clock ceiling so a
/// super-linear regression cannot go unnoticed.
#[test]
#[ignore]
fn peak_rss() {
    // Write LARGE declarations across individual files (one per declaration)
    // so the O(n^2) cross-file pairing loop gets the full n*(n-1)/2 pairs,
    // matching the expensive-case pipeline bench.
    let dir = TempDir::new("rss");
    let src = testgen::corpus(LARGE, Similarity::NearMiss);

    // Split into individual declarations on the double-newline boundary that
    // corpus() uses as the separator, then write each to its own file.
    let decls: Vec<&str> = src.split("\n\n").collect();
    for (i, decl) in decls.iter().enumerate() {
        dir.write(&format!("decl_{i:04}.ts"), decl);
    }

    let opts = dir.options(0.82, 4, 20);

    let start = Instant::now();
    let result = duplicate_finder::find_duplicates(&opts);
    let elapsed = start.elapsed();

    // The scan must complete — no walk or parse errors on generated input.
    match result {
        FindResult::Ok(_) => {}
        other => panic!("expected FindResult::Ok, got {other:?}"),
    }

    let peak = ALLOCATOR.peak_bytes();
    println!(
        "peak_rss: {peak} bytes ({:.1} MiB) for LARGE={LARGE} NearMiss declarations, elapsed={:.2}s",
        peak as f64 / (1024.0 * 1024.0),
        elapsed.as_secs_f64(),
    );

    assert!(
        elapsed.as_secs() < MAX_ELAPSED_SECS,
        "scan took {:.2}s, exceeded ceiling of {MAX_ELAPSED_SECS}s — possible O(n^2) regression",
        elapsed.as_secs_f64(),
    );
}
