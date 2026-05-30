//! Resolves paths to source files, normalizes each candidate declaration, and
//! reports pairwise structural duplicates.
//!
//! Expected failures (an unreadable file, a path walk that fails) are returned
//! as values rather than thrown; there are no panics on fallible paths.

use std::collections::HashSet;
use std::fs;
use std::path::{MAIN_SEPARATOR, Path};

use oxc_allocator::Allocator;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;

use crate::candidate::Candidate;
use crate::location::Location;
use crate::normalizer::{self, NormalizerVisitor};
use crate::options::Options;

const SOURCE_EXTENSIONS: [&str; 4] = ["ts", "tsx", "mts", "cts"];
const SKIP_DIRECTORIES: [&str; 3] = [".git", "node_modules", "dist"];

/// A single comparison unit: one normalized candidate declaration with its
/// source location, normalized node count, and fingerprint set.
struct Entry {
    location: Location,
    nodes: usize,
    fingerprints: HashSet<String>,
}

/// Result of a full scan. Expected failures are returned as values.
#[derive(Debug, PartialEq)]
pub enum FindResult {
    Ok(Vec<Candidate>),
    ParseError { file: String, message: String },
    WalkError { message: String },
}

enum FilesResult {
    Ok(Vec<String>),
    WalkError(String),
}

/// Outcome of scanning one file. A `ReadError` is a true IO failure (the file
/// could not be read or has an unsupported extension) and aborts the run with
/// exit 1, matching the reference's `parse-error` path. `Unparseable` is content
/// the parser could not build an AST from; the reference's `ts.createSourceFile`
/// tolerates syntactically invalid source (it builds a partial AST and never
/// reports a parse error for bad syntax), so for drop-in compatibility the
/// finder skips such files with a stderr warning and continues rather than
/// aborting the whole scan.
enum ScanFileResult {
    Ok(Vec<Entry>),
    ReadError { file: String, message: String },
    Unparseable { file: String, message: String },
}

/// Replaces the platform path separator with `/`, matching the reference's
/// forward-slash normalization so output is identical across platforms.
fn to_slash(path: &str) -> String {
    if MAIN_SEPARATOR == '/' {
        path.to_string()
    } else {
        path.replace(MAIN_SEPARATOR, "/")
    }
}

fn is_source_file(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| SOURCE_EXTENSIONS.contains(&ext))
}

/// Resolves the given paths to a sorted, deduped list of source files. A path
/// that fails to stat is silently skipped. Directories are walked recursively,
/// skipping `.git`, `node_modules`, and `dist`. Walk/IO errors are returned as
/// a walk-error value.
fn files_for_paths(paths: &[String]) -> FilesResult {
    let mut seen: HashSet<String> = HashSet::new();
    let mut files: Vec<String> = Vec::new();
    for target in paths {
        let Ok(metadata) = fs::metadata(target) else {
            // Un-stat-able path: skip silently.
            continue;
        };
        if metadata.is_dir() {
            if let Some(message) = walk_directory(Path::new(target), &mut seen, &mut files) {
                return FilesResult::WalkError(message);
            }
        } else {
            let slashed = to_slash(target);
            if is_source_file(&slashed) && seen.insert(slashed.clone()) {
                files.push(slashed);
            }
        }
    }
    files.sort();
    FilesResult::Ok(files)
}

/// Recursively collects source files under `dir` into `files`, mutating `seen`
/// for dedup. Returns an error message on IO failure, otherwise `None`. Skips
/// directories named `.git`, `node_modules`, and `dist`.
fn walk_directory(
    dir: &Path,
    seen: &mut HashSet<String>,
    files: &mut Vec<String>,
) -> Option<String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return Some(error.to_string()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Some(error.to_string()),
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => return Some(error.to_string()),
        };
        let path = entry.path();
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if SKIP_DIRECTORIES.contains(&name.as_ref()) {
                continue;
            }
            if let Some(message) = walk_directory(&path, seen, files) {
                return Some(message);
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let slashed = to_slash(&path.to_string_lossy());
        if is_source_file(&slashed) && seen.insert(slashed.clone()) {
            files.push(slashed);
        }
    }
    None
}

/// Byte offsets of the start of every line in `source`. `line_table[0]` is 0
/// (the first line starts at offset 0). The 1-based line for a byte offset is
/// `table.partition_point(|&start| start <= offset)`.
fn line_starts(source: &str) -> Vec<u32> {
    let mut starts = vec![0u32];
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            // The next line starts after this newline.
            starts.push((index + 1) as u32);
        }
    }
    starts
}

/// The 1-based line number containing byte `offset`, via the precomputed table.
fn line_for_offset(line_starts: &[u32], offset: u32) -> u32 {
    line_starts.partition_point(|&start| start <= offset) as u32
}

/// Parses one file and collects every candidate-root declaration that passes
/// the min-lines and min-nodes filters. Nested candidates are independent
/// entries (a method inside a class becomes its own entry).
fn scan_file(file: &str, options: &Options) -> ScanFileResult {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => {
            return ScanFileResult::ReadError {
                file: file.to_string(),
                message: error.to_string(),
            };
        }
    };
    let Some(source_type) = normalizer::source_type_for(file) else {
        return ScanFileResult::ReadError {
            file: file.to_string(),
            message: format!("unsupported source extension for {file}"),
        };
    };

    // One allocator per file; dropped before the next file so the owned
    // fingerprint Strings (already copied into `entries`) outlive the arena.
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &text, source_type).parse();
    if parsed.panicked {
        let message = parsed
            .errors
            .first()
            .map(|error| error.to_string())
            .unwrap_or_else(|| "parser panicked".to_string());
        return ScanFileResult::Unparseable {
            file: file.to_string(),
            message,
        };
    }

    let mut visitor = NormalizerVisitor::new();
    visitor.visit_program(&parsed.program);
    let table = line_starts(&text);

    let mut entries: Vec<Entry> = Vec::new();
    for candidate in visitor.into_candidates() {
        let start_line = line_for_offset(&table, candidate.start);
        // `end` is exclusive (points one past the last byte). The reference maps
        // the end line via TS `getLineAndCharacterOfPosition(node.getEnd())` on
        // that exclusive position with no adjustment, so feed `end` directly to
        // match byte-for-byte: an exclusive end that lands on a line start (the
        // span's last byte being a newline) belongs to the line it begins,
        // exactly as TS reports it.
        let end_line = line_for_offset(&table, candidate.end);
        let line_span = end_line.saturating_sub(start_line) + 1;
        let nodes = candidate.node.node_count();
        if line_span as usize >= options.min_lines && nodes >= options.min_nodes {
            entries.push(Entry {
                location: Location::new(file.to_string(), start_line, end_line),
                nodes,
                fingerprints: candidate.node.fingerprints(),
            });
        }
    }
    ScanFileResult::Ok(entries)
}

/// Jaccard similarity over two fingerprint sets; 0 when the union is empty.
fn similarity(left: &Entry, right: &Entry) -> f64 {
    let intersection = left
        .fingerprints
        .iter()
        .filter(|fp| right.fingerprints.contains(*fp))
        .count();
    let union = left.fingerprints.len()
        + right
            .fingerprints
            .iter()
            .filter(|fp| !left.fingerprints.contains(*fp))
            .count();
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

/// Full O(n^2) scan across every candidate entry from every file (cross-file
/// and intra-file). Reports pairs whose Jaccard score >= threshold, skipping
/// overlapping same-file pairs, sorted by [`Candidate::compare`].
pub fn find_duplicates(options: &Options) -> FindResult {
    let files = match files_for_paths(&options.paths) {
        FilesResult::Ok(files) => files,
        FilesResult::WalkError(message) => return FindResult::WalkError { message },
    };

    let mut entries: Vec<Entry> = Vec::new();
    for file in &files {
        match scan_file(file, options) {
            ScanFileResult::Ok(file_entries) => entries.extend(file_entries),
            ScanFileResult::ReadError { file, message } => {
                return FindResult::ParseError { file, message };
            }
            ScanFileResult::Unparseable { file, message } => {
                // Mirror the reference's `ts.createSourceFile` tolerance: an
                // unparseable file is skipped (its candidates are simply absent)
                // and the scan continues, rather than failing the whole run.
                eprintln!("dry4ts: skipping {file}: {message}");
            }
        }
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    for i in 0..entries.len() {
        for j in (i + 1)..entries.len() {
            let left = &entries[i];
            let right = &entries[j];
            if Location::overlaps(&left.location, &right.location) {
                continue;
            }
            let score = similarity(left, right);
            if score >= options.threshold {
                candidates.push(Candidate::new(
                    score,
                    left.location.clone(),
                    right.location.clone(),
                    left.nodes,
                    right.nodes,
                ));
            }
        }
    }
    candidates.sort_by(Candidate::compare);
    FindResult::Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Format;
    use std::path::PathBuf;

    /// A temp directory that cleans itself up on drop.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let mut path = std::env::temp_dir();
            let unique = format!(
                "dry4ts-{label}-{}-{:?}",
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
            to_slash(&file.to_string_lossy())
        }

        fn options(&self, threshold: f64, min_lines: usize, min_nodes: usize) -> Options {
            Options {
                paths: vec![self.path.to_string_lossy().to_string()],
                threshold,
                min_lines,
                min_nodes,
                format: Format::Text,
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn expect_ok(result: FindResult) -> Vec<Candidate> {
        match result {
            FindResult::Ok(candidates) => candidates,
            other => panic!("expected ok, got {other:?}"),
        }
    }

    #[test]
    fn reports_cross_file_matches_with_renamed_locals() {
        let dir = TempDir::new("renamed");
        // `find_duplicates` sorts files, so the candidate's `left` is the
        // alphabetically-first file. Write that one first to bind it to `left`.
        let left = dir.write(
            "pick-visible.ts",
            "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible && widget.score > 0) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n",
        );
        let right = dir.write(
            "select-enabled.ts",
            "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled && task.weight > 0) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n",
        );
        let candidates = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));
        assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
        let candidate = &candidates[0];
        assert_eq!(candidate.left.file, left);
        assert_eq!(candidate.right.file, right);
        assert_eq!(candidate.left.start_line, 1);
        assert_eq!(candidate.left.end_line, 9);
    }

    #[test]
    fn matches_methods_inside_classes_as_independent_candidates() {
        let dir = TempDir::new("methods");
        dir.write(
            "registry.ts",
            "export class Registry {\n  collect(units: Unit[]): Map<string, number> {\n    const table = new Map<string, number>();\n    for (const unit of units) {\n      if (unit.active && unit.size > 0) {\n        table.set(unit.key, unit.size);\n      }\n    }\n    return table;\n  }\n}\n",
        );
        dir.write(
            "catalog.ts",
            "export class Catalog {\n  gather(parts: Part[]): Map<string, number> {\n    const index = new Map<string, number>();\n    for (const part of parts) {\n      if (part.listed && part.count > 0) {\n        index.set(part.code, part.count);\n      }\n    }\n    return index;\n  }\n}\n",
        );
        let candidates = expect_ok(find_duplicates(&dir.options(0.75, 4, 8)));
        assert!(!candidates.is_empty());
        // No candidate pairs a node with another in the same file (the overlap
        // guard suppresses a class against its own nested method).
        for candidate in &candidates {
            assert_ne!(candidate.left.file, candidate.right.file);
        }
    }

    #[test]
    fn filters_out_candidates_below_min_lines() {
        let dir = TempDir::new("filter");
        dir.write(
            "one.ts",
            "export function a(x: number): number { return x + 1; }\n",
        );
        dir.write(
            "two.ts",
            "export function b(y: number): number { return y + 2; }\n",
        );
        // Both functions are a single line, so min-lines (3) filters them out.
        let candidates = expect_ok(find_duplicates(&dir.options(0.8, 3, 1)));
        assert_eq!(candidates.len(), 0);
    }

    #[test]
    fn supports_tsx_sources() {
        let dir = TempDir::new("tsx");
        dir.write(
            "left.tsx",
            "export function TagList(labels: Label[]) {\n  return (\n    <ul>\n      {labels.map((label) => (\n        <li>{label.text}</li>\n      ))}\n    </ul>\n  );\n}\n",
        );
        dir.write(
            "right.tsx",
            "export function MenuList(entries: Entry[]) {\n  return (\n    <ul>\n      {entries.map((entry) => (\n        <li>{entry.name}</li>\n      ))}\n    </ul>\n  );\n}\n",
        );
        let candidates = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));
        assert!(!candidates.is_empty());
    }

    #[test]
    fn skips_node_modules_dist_and_git_directories() {
        let dir = TempDir::new("walk");
        let a = dir.write("a.ts", "export const a = 1;\n");
        for skip in [".git", "node_modules", "dist"] {
            dir.write(&format!("{skip}/b.ts"), "export const b = 2;\n");
        }
        let FilesResult::Ok(files) = files_for_paths(&[dir.path.to_string_lossy().to_string()])
        else {
            panic!("expected ok files");
        };
        assert_eq!(files, vec![a]);
    }

    #[test]
    fn skips_unparseable_files_and_continues_the_scan() {
        let dir = TempDir::new("unparseable");
        // A syntactically broken file the parser cannot build an AST from.
        dir.write("broken.ts", "export function broken( {\n  const x =\n");
        // Two good files that match, so the scan still reports their duplicate.
        dir.write(
            "left.ts",
            "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled && task.weight > 0) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n",
        );
        dir.write(
            "right.ts",
            "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible && widget.score > 0) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n",
        );
        // The unparseable file is skipped (not a parse-error abort); the good
        // pair still matches, mirroring the reference's createSourceFile
        // tolerance.
        let candidates = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));
        assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
    }

    #[test]
    fn unparseable_content_is_reported_distinctly_from_read_failure() {
        // `scan_file` maps content the parser cannot build an AST from to
        // `Unparseable` (tolerated, skipped) rather than `ReadError` (a true IO
        // failure that aborts the run).
        let dir = TempDir::new("scan-unparseable");
        let file = dir.write("broken.ts", "export function broken( {\n  const x =\n");
        let result = scan_file(&file, &dir.options(0.8, 4, 8));
        assert!(matches!(result, ScanFileResult::Unparseable { .. }));
    }

    #[test]
    fn read_failure_on_missing_file_is_a_read_error() {
        // A file that cannot be read is a `ReadError`, surfaced to the caller as
        // a parse-error (exit 1), unlike unparseable content.
        let dir = TempDir::new("scan-readfail");
        let result = scan_file(
            &format!("{}/missing.ts", dir.path.to_string_lossy()),
            &dir.options(0.8, 4, 8),
        );
        assert!(matches!(result, ScanFileResult::ReadError { .. }));
    }

    #[test]
    fn silently_skips_paths_that_cannot_be_statd() {
        let FilesResult::Ok(files) = files_for_paths(&["/nonexistent/path/xyz".to_string()]) else {
            panic!("expected ok files");
        };
        assert!(files.is_empty());
    }

    #[test]
    fn line_for_offset_maps_offsets_to_one_based_lines() {
        let source = "a\nbb\nccc\n";
        let table = line_starts(source);
        // offsets: 'a'@0 -> line 1; 'b'@2 -> line 2; 'c'@5 -> line 3.
        assert_eq!(line_for_offset(&table, 0), 1);
        assert_eq!(line_for_offset(&table, 2), 2);
        assert_eq!(line_for_offset(&table, 5), 3);
    }

    /// Resolves the start/end lines a real scan would report for the first
    /// candidate root in `source`, using the same offset handling as
    /// `scan_file`. Pins parity with the reference's
    /// `getLineAndCharacterOfPosition(node.getStart/getEnd())` semantics.
    fn candidate_lines(source: &str) -> (u32, u32) {
        let allocator = Allocator::default();
        let source_type = normalizer::source_type_for("probe.ts").expect("known extension");
        let parsed = Parser::new(&allocator, source, source_type).parse();
        assert!(!parsed.panicked, "parser panicked on probe source");
        let mut visitor = NormalizerVisitor::new();
        visitor.visit_program(&parsed.program);
        let table = line_starts(source);
        let candidate = visitor
            .into_candidates()
            .into_iter()
            .next()
            .expect("no candidate-root declaration in probe source");
        (
            line_for_offset(&table, candidate.start),
            line_for_offset(&table, candidate.end),
        )
    }

    #[test]
    fn end_line_matches_reference_for_single_line_declaration() {
        // Whole declaration on one line, no trailing newline.
        assert_eq!(
            candidate_lines("function f(): number { return 1; }"),
            (1, 1)
        );
    }

    #[test]
    fn end_line_matches_reference_for_multi_line_function() {
        // Closing `}` on line 4, no trailing newline after it.
        let source = "function f(x: number): number {\n  const y = x + 1;\n  return y;\n}";
        assert_eq!(candidate_lines(source), (1, 4));
    }

    #[test]
    fn end_line_matches_reference_for_trailing_declaration_without_final_newline() {
        // A declaration whose final token is the last byte of the file.
        let source = "const a = 1;\nfunction f(): number {\n  return 2;\n}";
        // `f` opens on line 2 and closes on line 4 with no final newline.
        assert_eq!(candidate_lines(source), (2, 4));
    }

    #[test]
    fn end_line_matches_reference_when_final_token_is_followed_by_newline() {
        // The exclusive end lands on the `\n` right after `}`. TS reports the
        // line of the `}` (the exclusive end is not yet on the next line start),
        // and feeding `end` to `line_for_offset` must agree.
        let source = "function f(): number {\n  return 3;\n}\n";
        assert_eq!(candidate_lines(source), (1, 3));
    }
}
