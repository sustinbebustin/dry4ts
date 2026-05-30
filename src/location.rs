//! A source location: a file path and an inclusive line range.
//!
//! Paths are stored forward-slash-normalized by the finder regardless of OS so
//! output is identical across platforms. Line numbers are 1-based.

/// A file path with an inclusive 1-based line range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    pub start_line: u32,
    pub end_line: u32,
}

impl Location {
    pub fn new(file: String, start_line: u32, end_line: u32) -> Self {
        Self {
            file,
            start_line,
            end_line,
        }
    }

    /// Renders `file:start-end`, e.g. `src/widgets/grid.ts:8-19`.
    pub fn line_range(&self) -> String {
        format!("{}:{}-{}", self.file, self.start_line, self.end_line)
    }

    /// True when two locations are in the same file and their line ranges
    /// intersect. Used to suppress same-file self-matches (a nested candidate
    /// against its enclosing candidate).
    pub fn overlaps(a: &Location, b: &Location) -> bool {
        a.file == b.file && a.start_line <= b.end_line && b.start_line <= a.end_line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_range_renders_file_and_range() {
        let loc = Location::new("src/widgets/grid.ts".to_string(), 8, 19);
        assert_eq!(loc.line_range(), "src/widgets/grid.ts:8-19");
    }

    #[test]
    fn overlaps_is_true_for_intersecting_same_file_ranges() {
        let a = Location::new("a.ts".to_string(), 1, 10);
        let b = Location::new("a.ts".to_string(), 5, 15);
        assert!(Location::overlaps(&a, &b));
        assert!(Location::overlaps(&b, &a));
    }

    #[test]
    fn overlaps_is_false_for_disjoint_same_file_ranges() {
        let a = Location::new("a.ts".to_string(), 1, 4);
        let b = Location::new("a.ts".to_string(), 5, 9);
        assert!(!Location::overlaps(&a, &b));
    }

    #[test]
    fn overlaps_is_false_across_different_files() {
        let a = Location::new("a.ts".to_string(), 1, 10);
        let b = Location::new("b.ts".to_string(), 1, 10);
        assert!(!Location::overlaps(&a, &b));
    }

    #[test]
    fn overlaps_is_true_for_touching_endpoints() {
        let a = Location::new("a.ts".to_string(), 1, 5);
        let b = Location::new("a.ts".to_string(), 5, 9);
        assert!(Location::overlaps(&a, &b));
    }
}
