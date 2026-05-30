//! A reported duplicate pair: two locations whose normalized structures are
//! similar enough (Jaccard score >= threshold) to warrant review.

use std::cmp::Ordering;

use crate::location::Location;

/// A pair of locations reported as a structural duplicate.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub score: f64,
    pub left: Location,
    pub right: Location,
    pub left_nodes: usize,
    pub right_nodes: usize,
}

impl Candidate {
    pub fn new(
        score: f64,
        left: Location,
        right: Location,
        left_nodes: usize,
        right_nodes: usize,
    ) -> Self {
        Self {
            score,
            left,
            right,
            left_nodes,
            right_nodes,
        }
    }

    /// Comparator for a stable sort: score DESC, then left.file ASC,
    /// left.start_line ASC, right.file ASC, right.start_line ASC.
    ///
    /// Uses `f64::total_cmp` (reversed) for the score key so non-finite
    /// thresholds never panic; the caller pairs this with the stable
    /// `slice::sort_by` to match V8/Go's stable sort.
    pub fn compare(a: &Candidate, b: &Candidate) -> Ordering {
        // score DESC: reverse the total ordering so larger scores sort first.
        match b.score.total_cmp(&a.score) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match a.left.file.cmp(&b.left.file) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match a.left.start_line.cmp(&b.left.start_line) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match a.right.file.cmp(&b.right.file) {
            Ordering::Equal => {}
            ord => return ord,
        }
        a.right.start_line.cmp(&b.right.start_line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(score: f64, lf: &str, ls: u32, rf: &str, rs: u32) -> Candidate {
        Candidate::new(
            score,
            Location::new(lf.to_string(), ls, ls + 1),
            Location::new(rf.to_string(), rs, rs + 1),
            10,
            10,
        )
    }

    #[test]
    fn higher_score_sorts_first() {
        let a = candidate(0.9, "a.ts", 1, "b.ts", 1);
        let b = candidate(0.8, "a.ts", 1, "b.ts", 1);
        assert_eq!(Candidate::compare(&a, &b), Ordering::Less);
        assert_eq!(Candidate::compare(&b, &a), Ordering::Greater);
    }

    #[test]
    fn equal_score_breaks_ties_by_left_file_then_lines() {
        let a = candidate(0.8, "a.ts", 1, "z.ts", 1);
        let b = candidate(0.8, "b.ts", 1, "a.ts", 1);
        assert_eq!(Candidate::compare(&a, &b), Ordering::Less);
    }

    #[test]
    fn equal_score_and_file_breaks_by_left_start_line() {
        let a = candidate(0.8, "a.ts", 1, "z.ts", 5);
        let b = candidate(0.8, "a.ts", 2, "a.ts", 1);
        assert_eq!(Candidate::compare(&a, &b), Ordering::Less);
    }

    #[test]
    fn sort_orders_a_realistic_list() {
        let mut list = [
            candidate(0.80, "b.ts", 1, "c.ts", 1),
            candidate(0.90, "a.ts", 1, "b.ts", 1),
            candidate(0.80, "a.ts", 1, "c.ts", 1),
        ];
        list.sort_by(Candidate::compare);
        assert_eq!(list[0].score, 0.90);
        assert_eq!(list[1].left.file, "a.ts");
        assert_eq!(list[2].left.file, "b.ts");
    }
}
