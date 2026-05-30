//! A normalized syntax-tree node: a structural kind tag plus its (already
//! normalized) children.
//!
//! Identifiers and literal values are erased before this stage. Marker leaves
//! (operator/modifier markers) appear as children whose `kind` is the marker
//! string, so they contribute to node counts and fingerprints just like
//! structural kinds.

use std::collections::HashSet;

/// A normalized node: a stable kind tag plus its normalized children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedNode {
    pub kind: String,
    pub children: Vec<NormalizedNode>,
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
    pub fn node_count(&self) -> usize {
        let mut total = 1;
        for child in &self.children {
            total += child.node_count();
        }
        total
    }

    /// S-expression serialization: a leaf with no children serializes to the
    /// bare kind; a parent serializes to `(kind child1 ...)`.
    pub fn fingerprint(&self) -> String {
        if self.children.is_empty() {
            return self.kind.clone();
        }
        let mut out = String::from("(");
        out.push_str(&self.kind);
        for child in &self.children {
            out.push(' ');
            out.push_str(&child.fingerprint());
        }
        out.push(')');
        out
    }

    /// The set of fingerprints for this node and every descendant (pre-order).
    /// Duplicates collapse, so repeated subtrees count once.
    pub fn fingerprints(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        self.collect_fingerprints(&mut out);
        out
    }

    fn collect_fingerprints(&self, out: &mut HashSet<String>) {
        out.insert(self.fingerprint());
        for child in &self.children {
            child.collect_fingerprints(out);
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
}
