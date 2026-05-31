//! Precision/recall/F1 harness over the labeled dry4ts clone corpus.
//!
//! For each [`Pair`] in [`CORPUS`] the harness writes the two snippets into a
//! self-cleaning temp directory, calls `find_duplicates` at threshold 0.0
//! (min-lines 1, min-nodes 1) to read the raw best cross-file Jaccard score,
//! and then classifies the pair at a given threshold:
//!
//! ```
//! predicted_duplicate(threshold) = best_score >= threshold
//! actual_duplicate               = label == ExpectedDuplicate
//! ```
//!
//! The `metrics(threshold)` function aggregates TP/FP/TN/FN over the FLOOR
//! rows only (`in_floor == true`), computing precision, recall, F1, FP rate,
//! and FN rate. The guardrail tests assert floors and set-membership, never
//! exact float values.

#[path = "dry_corpus/mod.rs"]
mod dry_corpus;

use std::fs;
use std::path::PathBuf;

use dry_corpus::{CORPUS, Label};
use dry4ts::duplicate_finder::{self, FindResult};
use dry4ts::options::{Format, Options};

// ---------------------------------------------------------------------------
// TempDir — copied from the established pattern in cli_integration.rs and
// duplicate_finder.rs unit tests.
// ---------------------------------------------------------------------------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "dry4ts-corpus-{label}-{}-{}",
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

    fn write(&self, name: &str, text: &str) -> String {
        let file = self.path.join(name);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(&file, text).expect("write source file");
        file.to_string_lossy().to_string()
    }

    /// Options for a raw-score scan: threshold 0.0, min-lines 1, min-nodes 1,
    /// so every candidate survives filtering and the best score is readable.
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
// Pair scoring — writes left + right into a fresh temp dir and returns the
// best cross-file Jaccard score plus the candidate count.
// ---------------------------------------------------------------------------

/// Runs one corpus pair through `find_duplicates` at threshold 0.0 / min-lines
/// 1 / min-nodes 1 and returns `(best_score, candidate_count)`.
///
/// Panics on `FindResult::ParseError` or `FindResult::WalkError` so that a
/// snippet typo surfaces immediately rather than silently producing 0 candidates.
fn score_pair(pair: &dry_corpus::Pair) -> (f64, usize) {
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

    // Keep only cross-file candidates (same-file pairs are intra-file; the
    // overlap guard already removes them, but be explicit here for clarity).
    let cross: Vec<_> = candidates
        .iter()
        .filter(|c| c.left.file != c.right.file)
        .collect();

    let best = cross
        .iter()
        .map(|c| c.score)
        .fold(f64::NEG_INFINITY, f64::max);

    let best_score = if best == f64::NEG_INFINITY { 0.0 } else { best };
    (best_score, cross.len())
}

// ---------------------------------------------------------------------------
// Metrics
// ---------------------------------------------------------------------------

/// Aggregated precision/recall/F1 metrics over a threshold.
#[derive(Debug)]
pub struct Metrics {
    pub threshold: f64,
    pub tp: usize,
    pub fp: usize,
    pub tn: usize,
    pub fn_: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
    pub fp_rate: f64,
    pub fn_rate: f64,
}

/// Computes precision/recall/F1 over the FLOOR rows (`in_floor == true`) at
/// the given threshold. A pair is predicted duplicate when its best cross-file
/// score is >= `threshold`.
pub fn metrics(threshold: f64) -> Metrics {
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut tn = 0usize;
    let mut fn_ = 0usize;

    for pair in CORPUS.iter().filter(|p| p.in_floor) {
        let (score, _) = score_pair(pair);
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
        threshold,
        tp,
        fp,
        tn,
        fn_,
        precision,
        recall,
        f1,
        fp_rate,
        fn_rate,
    }
}

// ---------------------------------------------------------------------------
// Guardrail tests
// ---------------------------------------------------------------------------

/// Floor assertion: precision >= 0.90, recall >= 0.90, f1 >= 0.90 at 0.82.
///
/// Checks that the floor rows (in_floor=true) collectively meet the quality bar
/// at the default threshold. This test fails when the corpus balance shifts,
/// the normalizer regresses, or a floor pair's label is wrong.
#[test]
fn floor_precision_recall_f1_at_default_threshold() {
    let m = metrics(0.82);
    eprintln!(
        "threshold=0.82 tp={} fp={} tn={} fn={} precision={:.3} recall={:.3} f1={:.3}",
        m.tp, m.fp, m.tn, m.fn_, m.precision, m.recall, m.f1
    );
    assert!(
        m.precision >= 0.90,
        "precision {:.3} < 0.90 at threshold 0.82 (tp={} fp={} tn={} fn={})",
        m.precision,
        m.tp,
        m.fp,
        m.tn,
        m.fn_
    );
    assert!(
        m.recall >= 0.90,
        "recall {:.3} < 0.90 at threshold 0.82 (tp={} fp={} tn={} fn={})",
        m.recall,
        m.tp,
        m.fp,
        m.tn,
        m.fn_
    );
    assert!(
        m.f1 >= 0.90,
        "f1 {:.3} < 0.90 at threshold 0.82 (tp={} fp={} tn={} fn={})",
        m.f1,
        m.tp,
        m.fp,
        m.tn,
        m.fn_
    );
}

/// Membership allowlist: specific Type-1 and Type-2 pairs MUST be predicted
/// duplicate at threshold 0.82.
///
/// These are the strongest positive cases. If any of them stop matching, the
/// normalizer has regressed on its core invariant (rename/literal erasure).
#[test]
fn specific_pairs_always_match() {
    let always_match = [
        "t1_exact_copy",
        "t1_exact_method",
        "t2_renamed_fn",
        "t2_renamed_class",
        "t2_jsx_component",
        "t2_enum",
        "t2_interface",
        "t2_recursive",
        "t2_union_alias",
    ];

    for name in always_match {
        let pair = CORPUS
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("corpus pair '{}' not found", name));
        let (score, _) = score_pair(pair);
        assert!(
            score >= 0.82,
            "pair '{}' expected duplicate at 0.82 but best score was {:.4}",
            name,
            score
        );
    }
}

/// Membership deny-list: Type-4 and hard-negative pairs must NOT be predicted
/// duplicate at threshold 0.82.
///
/// If any of these start matching, either the threshold is too low or the
/// normalizer is collapsing structurally distinct code into the same fingerprints.
#[test]
fn specific_pairs_never_match() {
    let never_match = [
        "t4_loop_vs_reduce",
        "t4_switch_vs_ifelse",
        "hn_same_shape_diff_domain",
        "hn_distinct_max_vs_join",
        "hn_unrelated_getters",
        "hn_operator_only_additive",
    ];

    for name in never_match {
        let pair = CORPUS
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("corpus pair '{}' not found", name));
        let (score, _) = score_pair(pair);
        assert!(
            score < 0.82,
            "pair '{}' expected distinct at 0.82 but best score was {:.4}",
            name,
            score
        );
    }
}

/// Self-consistency: every corpus pair (floor AND informational) must parse
/// successfully and yield at least one cross-file candidate at threshold 0.0
/// (min-lines 1, min-nodes 1).
///
/// `score_pair` panics on `FindResult::ParseError` or `FindResult::WalkError`,
/// so those failures surface immediately without a separate assertion.
///
/// The `count >= 1` assertion is applied to ALL pairs because at threshold 0.0
/// with min-lines 1 and min-nodes 1 every snippet must be parseable AND contain
/// at least one recognized candidate root; a count of 0 indicates that a file
/// was silently skipped as `Unparseable` (i.e., the snippet contains invalid
/// TypeScript) or that the snippet is too trivial to clear the candidate-root
/// detection. Both indicate a corpus data error that must be fixed.
#[test]
fn corpus_self_consistency() {
    for pair in CORPUS.iter() {
        let (score, count) = score_pair(pair);
        assert!(
            count >= 1,
            "corpus pair '{}': expected >= 1 cross-file candidate at threshold 0.0, \
             got 0 (score={:.4}); the snippet may be invalid TypeScript (silently \
             skipped as Unparseable) or too trivial to produce a candidate root — \
             verify the snippet parses and contains a recognized declaration",
            pair.name,
            score
        );
        // Scores must be in [0.0, 1.0] regardless of label.
        assert!(
            (0.0..=1.0).contains(&score),
            "corpus pair '{}': score {:.4} is outside [0.0, 1.0]",
            pair.name,
            score
        );
    }
}
