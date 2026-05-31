//! A normalized syntax-tree node: a structural kind tag plus its (already
//! normalized) children.
//!
//! Identifiers and literal values are erased before this stage. Marker leaves
//! (operator/modifier markers) appear as children whose `kind` is the marker
//! string, so they contribute to node counts and fingerprints just like
//! structural kinds.

use std::collections::HashSet;

// --- FNV-1a 64-bit tree hashing (deterministic, platform-independent) --------
//
// FNV-1a is chosen over the default HashMap hasher (which is randomly seeded
// per-process and not deterministic across platforms) for two reasons:
//
//  1. Determinism: the same node tree must hash to the same u64 regardless of
//     OS, architecture, or run. FNV uses fixed-point arithmetic with no seeding.
//  2. Speed: one multiply + one XOR per byte is cheaper than SipHash-1-3 (the
//     Rust default), which matters on the fingerprint hot path.
//
// 64-bit collision probability for independently-distributed inputs is ~2^-64
// per pair, so on a corpus with <<2^32 distinct subtrees no collision is
// expected. The proptest guard below checks this empirically on real inputs.
//
// IMPORTANT: child hashes are fed as raw little-endian bytes into the FNV-1a
// state, NOT combined with `h = h * PRIME ^ child_hash`. The multiplicative
// combination `h = h * P ^ f(h)` forms short cycles when `f` is the same
// combination with the same multiplier (empirically cycles of period 2 appear
// for right-linear chains of identical-kind nodes), making many distinct subtrees
// hash to the same value. Serializing everything to bytes avoids this by breaking
// the algebraic symmetry: the node kind, arity, and each child hash are written
// as a flat byte stream and FNV-1a is run over the whole thing.

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Compute the Merkle hash of a normalized node from its kind string and the
/// already-computed hashes of its children.
///
/// The byte layout fed to FNV-1a is:
///   kind bytes | 0xFF (separator) | u64le(child_count) | u64le(child[0]) | ...
///
/// The `0xFF` separator prevents kind `"AB"` with 0 children from colliding
/// with kind `"A"` with one child whose hash starts with the byte `0x42` (='B').
/// The `u64le(child_count)` is mixed before the child hashes so an empty-child
/// internal node and a leaf with the same kind hash to different values.
/// Order is preserved because child hashes are fed left-to-right.
#[inline]
fn hash_node(kind: &str, child_hashes: &[u64]) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    for &b in kind.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    // Separator byte so a kind whose last byte happens to equal the first byte
    // of the arity encoding cannot alias a different kind.
    h ^= 0xff;
    h = h.wrapping_mul(FNV_PRIME);
    // Child count (arity) as 8 little-endian bytes.
    for &b in &(child_hashes.len() as u64).to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    // Each child hash as 8 little-endian bytes, left-to-right (order-sensitive).
    for &ch in child_hashes {
        for &b in &ch.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

/// A normalized node: a stable kind tag plus its normalized children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedNode {
    pub kind: String,
    pub children: Vec<NormalizedNode>,
}

impl Drop for NormalizedNode {
    /// Iterative drop to prevent stack overflow when releasing a deeply nested
    /// tree. The default derived drop would recurse into `children` and their
    /// children, which overflows for trees deeper than a few thousand levels.
    fn drop(&mut self) {
        // Drain children into a flat worklist; each iteration drains one
        // level's children into the worklist, which are then processed in the
        // next iterations. The original `self.children` is cleared in place.
        let mut worklist: Vec<NormalizedNode> = std::mem::take(&mut self.children);
        while let Some(mut node) = worklist.pop() {
            // Move node's children into the worklist before `node` drops.
            worklist.extend(std::mem::take(&mut node.children));
            // `node` drops here with an empty `children` vec -- no recursion.
        }
    }
}

impl NormalizedNode {
    pub fn new(kind: String, children: Vec<NormalizedNode>) -> Self {
        Self { kind, children }
    }

    /// A leaf marker node (no children).
    pub fn leaf(kind: String) -> Self {
        Self {
            kind,
            children: Vec::new(),
        }
    }

    /// 1 + the node count of every child (marker leaves included).
    ///
    /// Iterative to prevent stack overflow on deeply nested trees.
    pub fn node_count(&self) -> usize {
        let mut total = 0usize;
        let mut stack: Vec<&NormalizedNode> = vec![self];
        while let Some(node) = stack.pop() {
            total += 1;
            for child in &node.children {
                stack.push(child);
            }
        }
        total
    }

    /// The maximum depth of the tree rooted at `self`. A lone leaf has depth 1.
    ///
    /// Iterative to prevent stack overflow on deeply nested trees.
    pub fn depth(&self) -> usize {
        // Stack entries carry the node and the depth at which it sits.
        let mut max_depth = 0usize;
        let mut stack: Vec<(&NormalizedNode, usize)> = vec![(self, 1)];
        while let Some((node, d)) = stack.pop() {
            if d > max_depth {
                max_depth = d;
            }
            for child in &node.children {
                stack.push((child, d + 1));
            }
        }
        max_depth
    }

    /// S-expression serialization: a leaf with no children serializes to the
    /// bare kind; a parent serializes to `(kind child1 ...)`.
    ///
    /// Iterative post-order to prevent stack overflow on deeply nested trees.
    /// Output is byte-identical to the recursive formulation.
    pub fn fingerprint(&self) -> String {
        // Post-order using two stacks: one for DFS traversal, one to build the
        // result bottom-up.  Each stack entry is either a reference into the
        // tree (to be processed) or a sentinel marker recording that we are
        // about to close a parent's S-expression.
        //
        // We use an index-pair (depth in the work stack) trick instead:
        // push nodes onto `work` in reverse-child order; when popped, push
        // their fingerprint String onto `result`. Parents wait until all their
        // children have been pushed to `result`, then combine them.
        //
        // Implementation: two parallel stacks.
        //   work: Vec<WorkItem> -- references to nodes to fingerprint
        //   result: Vec<String> -- completed fingerprints, children before parents
        //
        // Each WorkItem carries the node and the number of children it has so
        // we can know when to gather them from `result`.

        enum WorkItem<'a> {
            /// Push this node's children (if any) then a Combine for this node.
            Expand(&'a NormalizedNode),
            /// Gather `child_count` strings from the result stack and form the
            /// S-expression `(kind c1 c2 ...)`, or just `kind` when count == 0.
            Combine { kind: &'a str, child_count: usize },
        }

        let mut work: Vec<WorkItem<'_>> = vec![WorkItem::Expand(self)];
        let mut result: Vec<String> = Vec::new();

        while let Some(item) = work.pop() {
            match item {
                WorkItem::Expand(node) => {
                    // Schedule the combine step first (it must run after children).
                    work.push(WorkItem::Combine {
                        kind: &node.kind,
                        child_count: node.children.len(),
                    });
                    // Push children in reverse order so they are processed
                    // left-to-right (the last pushed is popped first).
                    for child in node.children.iter().rev() {
                        work.push(WorkItem::Expand(child));
                    }
                }
                WorkItem::Combine { kind, child_count } => {
                    if child_count == 0 {
                        result.push(kind.to_string());
                    } else {
                        // Children are the top `child_count` entries on `result`,
                        // in left-to-right order (they were pushed right-to-left
                        // during Expand, then popped/combined left-to-right).
                        let base = result.len() - child_count;
                        let children = result.drain(base..).collect::<Vec<_>>();
                        let mut out = String::from("(");
                        out.push_str(kind);
                        for child_fp in &children {
                            out.push(' ');
                            out.push_str(child_fp);
                        }
                        out.push(')');
                        result.push(out);
                    }
                }
            }
        }

        // Exactly one fingerprint remains: the root's.
        debug_assert_eq!(result.len(), 1);
        result.pop().unwrap_or_default()
    }

    /// The set of fingerprints for this node and every descendant (pre-order).
    /// Duplicates collapse, so repeated subtrees count once.
    pub fn fingerprints(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        collect_fingerprints(self, &mut out);
        out
    }

    /// The set of per-node Merkle hashes for this node and every descendant.
    ///
    /// Each node's hash is computed bottom-up (post-order) as:
    ///   `h(node) = combine(fnv1a(kind), arity, [h(child_0), h(child_1), ...])`
    ///
    /// This is O(total nodes) rather than O(sum-of-subtree-sizes) because each
    /// child hash is a single u64 -- the child's subtree is not re-serialized.
    /// The hash uniquely identifies the subtree structure (kind tags plus child
    /// order) with 2^-64 collision probability per pair of distinct subtrees.
    ///
    /// Two nodes get the same hash iff their S-expression strings are equal
    /// (modulo astronomically-rare 64-bit collision), so Jaccard computed over
    /// these hashes is numerically identical to Jaccard over the String set.
    ///
    /// DETERMINISM: uses FNV-1a with fixed constants -- no process-level seed,
    /// no platform-specific state. Identical inputs always produce identical sets.
    pub fn fingerprint_hashes(&self) -> HashSet<u64> {
        let mut out = HashSet::new();
        collect_fingerprint_hashes(self, &mut out);
        out
    }
}

/// Iterative post-order fingerprint collection.
///
/// Each node's fingerprint is computed once from its children's fingerprints
/// and inserted into `out`. Children are guaranteed to be processed before
/// their parent by the two-phase Expand/Combine scheduling, so every child's
/// fingerprint string is already on the `fps` accumulator stack when the
/// parent's Combine step runs.
fn collect_fingerprints(root: &NormalizedNode, out: &mut HashSet<String>) {
    enum Step<'a> {
        Expand(&'a NormalizedNode),
        Combine { kind: &'a str, child_count: usize },
    }

    let mut work: Vec<Step<'_>> = vec![Step::Expand(root)];
    // Fingerprint strings produced per node, in post-order; parents consume
    // the top `child_count` entries to build their own string.
    let mut fps: Vec<String> = Vec::new();

    while let Some(step) = work.pop() {
        match step {
            Step::Expand(node) => {
                // Schedule the combine step BEFORE children so it runs AFTER
                // all children have been pushed to `fps`.
                work.push(Step::Combine {
                    kind: &node.kind,
                    child_count: node.children.len(),
                });
                // Push children in reverse so left-to-right comes off the stack.
                for child in node.children.iter().rev() {
                    work.push(Step::Expand(child));
                }
            }
            Step::Combine { kind, child_count } => {
                let fp = if child_count == 0 {
                    kind.to_string()
                } else {
                    // The top `child_count` entries on `fps` are this node's
                    // children's fingerprints (left-to-right).
                    let base = fps.len() - child_count;
                    let mut s = String::from("(");
                    s.push_str(kind);
                    for child_fp in &fps[base..] {
                        s.push(' ');
                        s.push_str(child_fp);
                    }
                    s.push(')');
                    // Discard the children's fps from the accumulator; they
                    // are already in `out` from their own Combine steps.
                    fps.truncate(base);
                    s
                };
                out.insert(fp.clone());
                fps.push(fp);
            }
        }
    }
}

/// Iterative post-order hash collection, O(total nodes).
///
/// Each node's hash is computed once from its children's hashes (already on
/// the `hashes` accumulator stack when the parent's Combine step runs). The
/// two-phase Expand/Combine scheduling guarantees children are processed first.
fn collect_fingerprint_hashes(root: &NormalizedNode, out: &mut HashSet<u64>) {
    enum Step<'a> {
        Expand(&'a NormalizedNode),
        Combine { kind: &'a str, child_count: usize },
    }

    let mut work: Vec<Step<'_>> = vec![Step::Expand(root)];
    // Per-node hashes produced in post-order; parents consume the top
    // `child_count` entries to build their own hash.
    let mut hashes: Vec<u64> = Vec::new();

    while let Some(step) = work.pop() {
        match step {
            Step::Expand(node) => {
                // Schedule the combine step BEFORE children so it runs AFTER
                // all children have been pushed to `hashes`.
                work.push(Step::Combine {
                    kind: &node.kind,
                    child_count: node.children.len(),
                });
                // Push children in reverse so left-to-right order is preserved.
                for child in node.children.iter().rev() {
                    work.push(Step::Expand(child));
                }
            }
            Step::Combine { kind, child_count } => {
                let base = hashes.len() - child_count;
                let h = hash_node(kind, &hashes[base..]);
                // Discard the children's hashes; they are already in `out`.
                hashes.truncate(base);
                out.insert(h);
                hashes.push(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_of_leaf_is_bare_kind() {
        let leaf = NormalizedNode::leaf("Identifier".to_string());
        assert_eq!(leaf.fingerprint(), "Identifier");
    }

    #[test]
    fn fingerprint_of_parent_is_s_expression() {
        let parent = NormalizedNode::new(
            "Block".to_string(),
            vec![NormalizedNode::leaf("ReturnStatement".to_string())],
        );
        assert_eq!(parent.fingerprint(), "(Block ReturnStatement)");
    }

    #[test]
    fn node_count_includes_self_and_all_descendants() {
        let node = NormalizedNode::new(
            "Block".to_string(),
            vec![
                NormalizedNode::leaf("a".to_string()),
                NormalizedNode::new(
                    "Inner".to_string(),
                    vec![NormalizedNode::leaf("b".to_string())],
                ),
            ],
        );
        // Block + a + Inner + b = 4
        assert_eq!(node.node_count(), 4);
    }

    #[test]
    fn fingerprints_collect_self_and_descendants_deduped() {
        let node = NormalizedNode::new(
            "Block".to_string(),
            vec![
                NormalizedNode::leaf("Stmt".to_string()),
                NormalizedNode::leaf("Stmt".to_string()),
            ],
        );
        let fps = node.fingerprints();
        // "(Block Stmt Stmt)" and "Stmt" -- the duplicate "Stmt" collapses.
        assert!(fps.contains("(Block Stmt Stmt)"));
        assert!(fps.contains("Stmt"));
        assert_eq!(fps.len(), 2);
    }

    /// Build a right-linear chain of depth `n` iteratively (no recursion), so
    /// this test helper itself cannot overflow regardless of `n`.
    fn make_chain(depth: usize) -> NormalizedNode {
        // Build from the innermost leaf outward.
        let mut node = NormalizedNode::leaf("Leaf".to_string());
        for _ in 1..depth {
            node = NormalizedNode::new("Node".to_string(), vec![node]);
        }
        node
    }

    #[test]
    fn node_count_does_not_overflow_on_deep_chain() {
        // A 1_000_000-deep right-linear chain must not stack-overflow.
        let chain = make_chain(1_000_000);
        let count = chain.node_count();
        assert_eq!(count, 1_000_000);
    }

    #[test]
    fn depth_does_not_overflow_on_deep_chain() {
        // A 1_000_000-deep right-linear chain must not stack-overflow.
        let chain = make_chain(1_000_000);
        let d = chain.depth();
        assert_eq!(d, 1_000_000);
    }

    #[test]
    fn depth_of_leaf_is_one() {
        let leaf = NormalizedNode::leaf("X".to_string());
        assert_eq!(leaf.depth(), 1);
    }

    #[test]
    fn depth_of_two_level_tree_is_two() {
        let node = NormalizedNode::new(
            "Parent".to_string(),
            vec![NormalizedNode::leaf("Child".to_string())],
        );
        assert_eq!(node.depth(), 2);
    }

    #[test]
    fn fingerprint_does_not_overflow_on_deep_chain() {
        // 20_000-deep chain: fingerprint is O(depth^2) bytes, so keep depth
        // well below 1M to avoid OOM while still proving no stack overflow.
        let chain = make_chain(20_000);
        let fp = chain.fingerprint();
        // The root wraps 19,999 Node layers around the central Leaf:
        //   "(Node (Node ... (Node Leaf) ...))"
        // Starts with "(Node" and ends with ")" (the outermost closing paren).
        assert!(fp.starts_with("(Node"));
        // The innermost node is "(Node Leaf)" -- "Leaf" appears surrounded by
        // spaces/parens and the whole string ends with many closing parens.
        assert!(fp.contains("Leaf"));
        assert!(fp.ends_with(')'));
    }

    /// Pins the set-semantics contract: N identical-shaped children yield
    /// exactly the expected small number of distinct fingerprints.
    /// This guards the [CRITICAL] invariant that repeated subtrees count once.
    #[test]
    fn fingerprints_dedup_identical_child_subtrees() {
        // 50 identical leaf children -- the set must collapse them to 1 entry
        // for "Leaf", plus 1 entry for the parent S-expression.
        let children: Vec<NormalizedNode> = (0..50)
            .map(|_| NormalizedNode::leaf("Leaf".to_string()))
            .collect();
        let parent = NormalizedNode::new("Block".to_string(), children);
        let fps = parent.fingerprints();
        // "Leaf" (once, collapsed from 50) + the parent S-expr "(Block Leaf Leaf ...)" = 2
        assert_eq!(fps.len(), 2, "fps = {fps:?}");
        assert!(fps.contains("Leaf"));
        // The parent S-expr must contain all 50 child references in the string.
        let parent_fp: Vec<&String> = fps.iter().filter(|s| s.starts_with('(')).collect();
        assert_eq!(parent_fp.len(), 1);
        let s = parent_fp[0];
        // 50 space-separated "Leaf" tokens inside the parent S-expr.
        assert_eq!(s.matches("Leaf").count(), 50);
    }

    // -- fingerprint_hashes cross-check tests ---------------------------------
    //
    // These tests assert that `fingerprint_hashes` produces the same SET
    // CARDINALITY as `fingerprints` on a handful of fixtures. Equal cardinality
    // means no collision was observed and the dedup logic is equivalent.

    /// Helper: compute Jaccard over u64 hash sets using the same formula as
    /// `duplicate_finder::similarity` uses over String sets.
    fn jaccard_u64(left: &HashSet<u64>, right: &HashSet<u64>) -> f64 {
        let intersection = left.iter().filter(|h| right.contains(*h)).count();
        let union = left.len() + right.len() - intersection;
        if union == 0 {
            0.0
        } else {
            intersection as f64 / union as f64
        }
    }

    /// Helper: compute Jaccard over String sets (the original formula).
    fn jaccard_str(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
        let intersection = left.iter().filter(|h| right.contains(*h)).count();
        let union = left.len() + right.len() - intersection;
        if union == 0 {
            0.0
        } else {
            intersection as f64 / union as f64
        }
    }

    #[test]
    fn fingerprint_hashes_cardinality_matches_strings_for_leaf() {
        let leaf = NormalizedNode::leaf("Leaf".to_string());
        assert_eq!(leaf.fingerprint_hashes().len(), leaf.fingerprints().len());
    }

    #[test]
    fn fingerprint_hashes_cardinality_matches_strings_for_small_tree() {
        let node = NormalizedNode::new(
            "Block".to_string(),
            vec![
                NormalizedNode::leaf("Stmt".to_string()),
                NormalizedNode::leaf("Stmt".to_string()),
            ],
        );
        // String set has 2 entries (deduped); hash set must also have 2.
        assert_eq!(node.fingerprint_hashes().len(), node.fingerprints().len());
    }

    #[test]
    fn fingerprint_hashes_cardinality_matches_strings_for_deep_chain() {
        // A depth-500 chain has 500 distinct S-expression strings; hash set
        // must match cardinality (no collision observed).
        let chain = make_chain(500);
        assert_eq!(
            chain.fingerprint_hashes().len(),
            chain.fingerprints().len(),
            "hash set cardinality must equal string set cardinality"
        );
    }

    #[test]
    fn fingerprint_hashes_dedup_identical_subtrees() {
        // 50 identical leaf children: string set = 2 (one leaf + one parent).
        // Hash set must also deduplicate to 2.
        let children: Vec<NormalizedNode> = (0..50)
            .map(|_| NormalizedNode::leaf("Leaf".to_string()))
            .collect();
        let parent = NormalizedNode::new("Block".to_string(), children);
        assert_eq!(
            parent.fingerprint_hashes().len(),
            parent.fingerprints().len()
        );
    }

    #[test]
    fn jaccard_over_hashes_equals_jaccard_over_strings_for_structural_twins() {
        // Two structural twins (same shape, different kinds) must give the same
        // Jaccard score via both the String and u64 paths.
        let make = |kind_a: &str, kind_b: &str| {
            NormalizedNode::new(
                "Root".to_string(),
                vec![
                    NormalizedNode::new(
                        kind_a.to_string(),
                        vec![NormalizedNode::leaf("Leaf".to_string())],
                    ),
                    NormalizedNode::new(
                        kind_b.to_string(),
                        vec![NormalizedNode::leaf("Leaf".to_string())],
                    ),
                ],
            )
        };
        let a = make("Alpha", "Beta");
        let b = make("Alpha", "Gamma");

        let score_str = jaccard_str(&a.fingerprints(), &b.fingerprints());
        let score_u64 = jaccard_u64(&a.fingerprint_hashes(), &b.fingerprint_hashes());
        assert!(
            (score_str - score_u64).abs() < 1e-12,
            "Jaccard score mismatch: str={score_str} u64={score_u64}"
        );
    }

    mod properties {
        use super::*;
        use proptest::prelude::*;

        /// Strategy for a simple kind tag string (no special characters).
        fn kind_tag() -> impl Strategy<Value = String> {
            prop::sample::select(vec![
                "Function",
                "Block",
                "IfStatement",
                "ReturnStatement",
                "BinaryExpression",
                "CallExpression",
                "MemberExpression",
                "VariableDeclaration",
                "ForOfStatement",
                "ArrowFunction",
            ])
            .prop_map(|s| s.to_string())
        }

        /// Strategy for a small NormalizedNode tree (leaf or 1-2 children).
        fn small_node() -> impl Strategy<Value = NormalizedNode> {
            let leaf = kind_tag().prop_map(NormalizedNode::leaf);
            leaf.prop_recursive(4, 32, 4, |inner| {
                (kind_tag(), prop::collection::vec(inner, 0..=4))
                    .prop_map(|(kind, children)| NormalizedNode::new(kind, children))
            })
        }

        proptest! {
            /// The u64 hash set and the String fingerprint set must have equal
            /// cardinality on real (structurally valid) inputs. Equal cardinality
            /// means: (a) the dedup logic is equivalent, and (b) no hash collision
            /// was observed in this run. This is a probabilistic guard -- it rules
            /// out implementation bugs and catches collisions if they occur on the
            /// test corpus, but does not prove collision-freedom in the mathematical
            /// sense.
            #[test]
            fn hash_set_cardinality_equals_string_set_cardinality(node in small_node()) {
                let str_len = node.fingerprints().len();
                let u64_len = node.fingerprint_hashes().len();
                prop_assert_eq!(str_len, u64_len, "cardinality mismatch: strings != hashes");
            }

            /// Jaccard similarity computed over u64 hash sets must equal Jaccard
            /// over String sets within floating-point rounding (1e-12 tolerance).
            /// Equal cardinality + equal intersection count => identical Jaccard.
            #[test]
            fn jaccard_over_hashes_matches_jaccard_over_strings(
                left in small_node(),
                right in small_node(),
            ) {
                let score_str = jaccard_str(&left.fingerprints(), &right.fingerprints());
                let score_u64 = jaccard_u64(&left.fingerprint_hashes(), &right.fingerprint_hashes());
                prop_assert!(
                    (score_str - score_u64).abs() < 1e-12,
                    "Jaccard mismatch: str={score_str} u64={score_u64}"
                );
            }
        }
    }
}
