//! Labeled clone corpus for structural-detection regression testing.
//!
//! # Structural-scope facts (cross-reference: `.claude/rules/oxc-normalization.md`)
//!
//! **JSX element-name blindness.** JSX element names are `JSXIdentifier` nodes,
//! which `is_dropped` erases entirely. Two components that differ only in which
//! HTML tag they render (e.g. `<ul>…</ul>` vs `<div>…</div>`, or `<li>` vs
//! `<span>`) produce byte-identical fingerprint sets and score Jaccard 1.0. This
//! is intentional: element names are identifiers; swapping them is the same class
//! of rename that we treat as invariant everywhere else.
//!
//! **Operator and literal erasure.** All literal values (`StringLiteral`,
//! `NumericLiteral`, `BooleanLiteral`, `BigIntLiteral`, `RegExpLiteral`,
//! `NullLiteral`, `TemplateElement`) are erased by `is_dropped`. Operators
//! survive as `op:` markers (`op:Addition`, `op:StrictEquality`, etc.) so `+`
//! vs `===` produce distinct fingerprints, but two functions that differ only in
//! the literal values they use (e.g. `return 10` vs `return 99`) are treated as
//! identical. A consequence: two switch statements with the same number of
//! identically-shaped case arms but entirely different case-label literals and
//! return values collapse to the same fingerprint set and score 1.0
//! (`doc_switch_collapse`). This is a documented limitation, not a bug.
//!
//! **Type-4 out of scope.** Semantic equivalence across different syntax forms
//! (for-of vs while, if/else vs ternary, loop vs reduce) is NOT detected. The
//! normalizer uses the bare `AstType` debug name as its kind tag with no
//! control-flow canonicalization (`src/normalizer.rs`, `fn tag_for`), so a
//! `ForOfStatement` and a `WhileStatement` are structurally distinct even when
//! they compute the same result. Type-4 pairs in this corpus carry
//! `Label::ExpectedDistinct` and are documented as known limitations rather than
//! defects.
//!
//! # `in_floor` flag
//!
//! Each [`Pair`] has an `in_floor` field. When `true`, the pair is a STABLE
//! example used in the harness's precision/recall floor assertion
//! (`precision >= 0.90`, `recall >= 0.90`, `f1 >= 0.90` at threshold 0.82).
//! When `false`, the pair is informational — it documents a known boundary
//! behavior or a score that lands within ~0.05 of the 0.82 threshold — and is
//! excluded from the floor so that an oxc point-release that shifts scores by a
//! small amount cannot break CI.

#![allow(dead_code)]

pub mod pairs;
pub use pairs::CORPUS;

/// Clone taxonomy, following the standard Type-1..4 classification plus a
/// hard-negative category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneType {
    /// Exact copy (possibly with whitespace/comment differences).
    Type1,
    /// Renamed identifiers and/or changed literal values; identical structure.
    Type2,
    /// Near-miss: small structural differences (extra statement, reordered
    /// declarations, wrapped condition). May or may not cross the threshold.
    Type3,
    /// Semantic equivalents in different syntactic forms (for vs while, etc.).
    /// Out of scope; always `ExpectedDistinct` in this corpus.
    Type4,
    /// Clearly unrelated code with no structural similarity.
    HardNegative,
}

/// Expected detection outcome at the default threshold (0.82).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    /// The pair should be reported as a duplicate at threshold 0.82.
    ExpectedDuplicate,
    /// The pair should NOT be reported at threshold 0.82.
    ExpectedDistinct,
}

/// One labeled corpus entry: two TypeScript (or TSX) snippets with metadata
/// describing the expected detection outcome.
///
/// Every snippet must clear the default filters (min-lines >= 4, min-nodes >= 8)
/// so it actually becomes a candidate inside `find_duplicates`.
pub struct Pair {
    /// Short identifier used in assertions and error messages.
    pub name: &'static str,
    /// Clone taxonomy category.
    pub clone_type: CloneType,
    /// Expected detection outcome at the default threshold 0.82.
    pub label: Label,
    /// File extension to write the snippet with (`"ts"` or `"tsx"`).
    pub ext: &'static str,
    /// Left snippet (a complete, self-contained TypeScript declaration).
    pub left: &'static str,
    /// Right snippet (the compared declaration).
    pub right: &'static str,
    /// Whether this pair participates in the precision/recall floor.
    ///
    /// `true` means the pair's score is comfortably (> 0.05) away from the
    /// 0.82 threshold on the correct side, so small oxc-version fluctuations
    /// cannot flip the outcome and break CI.
    ///
    /// `false` means the pair is informational: it documents a known boundary
    /// or documented-surprise behavior and is excluded from the floor
    /// computation.
    pub in_floor: bool,
}
