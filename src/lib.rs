//! dry4ts: a structural duplicate-code finder for TypeScript and TSX.
//!
//! The pipeline mirrors the reference implementation: scan paths, parse each
//! source file, select candidate declarations, normalize the AST (dropping
//! identifiers and literal values while keeping stable kind tags and sorted
//! operator/modifier markers), collect per-subtree S-expression fingerprint
//! sets, filter by min-lines/min-nodes, compute pairwise Jaccard similarity,
//! and report pairs at or above the threshold.

pub mod candidate;
pub mod cli;
pub mod config;
pub mod duplicate_finder;
pub mod format;
pub mod location;
pub mod normalized_node;
pub mod normalizer;
pub mod options;
pub mod testgen;
