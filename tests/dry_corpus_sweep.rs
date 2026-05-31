//! Threshold-sweep report defending the default threshold of 0.82.
//!
//! Loops over integer steps `i in 10..=19` mapped to `t = i as f64 * 0.05`
//! (avoiding float drift), computes precision/recall/F1/FP-rate/FN-rate over
//! the FLOOR rows of the corpus at each threshold, and prints a 10-row table
//! (visible under `cargo test -- --nocapture`).
//!
//! The single machine assertion defends the default threshold without pinning
//! an exact optimum: `f1(0.82) >= f1(0.50) && f1(0.82) >= f1(0.95)`.

#[path = "dry_corpus/mod.rs"]
mod dry_corpus;

use std::fs;
use std::path::PathBuf;

use dry_corpus::{CORPUS, Label};
use dry4ts::duplicate_finder::{self, FindResult};
use dry4ts::options::{Format, Options};

// ---------------------------------------------------------------------------
// TempDir — same pattern as dry_corpus.rs; duplicated here to keep the sweep
// self-contained without editing the harness file.
// ---------------------------------------------------------------------------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "dry4ts-sweep-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        path.push(unique);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, name: &str, text: &str) {
        let file = self.path.join(name);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(&file, text).expect("write source file");
    }

    fn raw_options(&self) -> Options {
        Options {
            paths: vec![self.path.to_string_lossy().to_string()],
            threshold: 0.0,
            min_lines: 1,
            min_nodes: 1,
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

// ---------------------------------------------------------------------------
// Pair scoring — same logic as dry_corpus.rs; duplicated to avoid depending
// on the harness's private `score_pair`.
// ---------------------------------------------------------------------------

fn score_pair(pair: &dry_corpus::Pair) -> f64 {
    let dir = TempDir::new(pair.name);
    dir.write(&format!("left.{}", pair.ext), pair.left);
    dir.write(&format!("right.{}", pair.ext), pair.right);

    let result = duplicate_finder::find_duplicates(&dir.raw_options());
    let candidates = match result {
        FindResult::Ok(candidates) => candidates,
        FindResult::ParseError { file, message } => {
            panic!(
                "corpus pair '{}': ParseError scanning {}: {}",
                pair.name, file, message
            );
        }
        FindResult::WalkError { message } => {
            panic!("corpus pair '{}': WalkError: {}", pair.name, message);
        }
    };

    let best = candidates
        .iter()
        .filter(|c| c.left.file != c.right.file)
        .map(|c| c.score)
        .fold(f64::NEG_INFINITY, f64::max);

    if best == f64::NEG_INFINITY { 0.0 } else { best }
}

// ---------------------------------------------------------------------------
// Metrics computation over the FLOOR rows only.
// ---------------------------------------------------------------------------

struct Metrics {
    precision: f64,
    recall: f64,
    f1: f64,
    fp_rate: f64,
    fn_rate: f64,
}

fn metrics(threshold: f64) -> Metrics {
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut tn = 0usize;
    let mut fn_ = 0usize;

    for pair in CORPUS.iter().filter(|p| p.in_floor) {
        let score = score_pair(pair);
        let predicted = score >= threshold;
        let actual = pair.label == Label::ExpectedDuplicate;

        match (predicted, actual) {
            (true, true) => tp += 1,
            (true, false) => fp += 1,
            (false, true) => fn_ += 1,
            (false, false) => tn += 1,
        }
    }

    let precision = if tp + fp == 0 {
        0.0
    } else {
        tp as f64 / (tp + fp) as f64
    };
    let recall = if tp + fn_ == 0 {
        0.0
    } else {
        tp as f64 / (tp + fn_) as f64
    };
    let f1 = if precision + recall == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    };
    let fp_rate = if fp + tn == 0 {
        0.0
    } else {
        fp as f64 / (fp + tn) as f64
    };
    let fn_rate = if fn_ + tp == 0 {
        0.0
    } else {
        fn_ as f64 / (fn_ + tp) as f64
    };

    Metrics {
        precision,
        recall,
        f1,
        fp_rate,
        fn_rate,
    }
}

// ---------------------------------------------------------------------------
// Sweep test
// ---------------------------------------------------------------------------

/// Prints a 10-row threshold sweep table and asserts the default 0.82 is not
/// dominated by either extreme (0.50 or 0.95) of the sweep range.
///
/// Run with `cargo test --test dry_corpus_sweep -- --nocapture` to see the
/// table.
#[test]
fn threshold_sweep_defends_default() {
    eprintln!(
        "{:<12} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "threshold", "precision", "recall", "f1", "fp_rate", "fn_rate"
    );
    eprintln!("{}", "-".repeat(64));

    let mut f1_at_050 = 0.0_f64;
    let mut f1_at_095 = 0.0_f64;

    for i in 10usize..=19 {
        let threshold = i as f64 * 0.05;
        let m = metrics(threshold);

        eprintln!(
            "{:<12.2} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>10.3}",
            threshold, m.precision, m.recall, m.f1, m.fp_rate, m.fn_rate
        );

        // Capture the endpoints using integer step indices to avoid any
        // floating-point representation ambiguity.
        if i == 10 {
            f1_at_050 = m.f1;
        }
        if i == 19 {
            f1_at_095 = m.f1;
        }
    }

    // The loop steps land at 0.50, 0.55, …, 0.90, 0.95.  The default 0.82
    // is not one of those grid points, so measure it directly.
    let default_m = metrics(0.82);
    let f1_at_default = default_m.f1;

    eprintln!("{}", "-".repeat(64));
    eprintln!(
        "default (0.82): precision={:.3} recall={:.3} f1={:.3}",
        default_m.precision, default_m.recall, default_m.f1
    );

    assert!(
        f1_at_default >= f1_at_050 && f1_at_default >= f1_at_095,
        "f1(0.82)={:.3} should be >= f1(0.50)={:.3} and >= f1(0.95)={:.3}",
        f1_at_default,
        f1_at_050,
        f1_at_095,
    );
}
