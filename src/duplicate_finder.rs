//! Resolves paths to source files, normalizes each candidate declaration, and
//! reports pairwise structural duplicates.
//!
//! Expected failures (an unreadable file, a path walk that fails) are returned
//! as values rather than thrown; there are no panics on fallible paths.

use std::collections::HashSet;
use std::fs;
use std::path::{MAIN_SEPARATOR, Path};

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};
use oxc_allocator::Allocator;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;

use crate::candidate::Candidate;
use crate::location::Location;
use crate::normalizer::{self, NormalizerVisitor};
use crate::options::Options;

const SOURCE_EXTENSIONS: [&str; 4] = ["ts", "tsx", "mts", "cts"];

/// Maximum bracket/paren/brace nesting depth before the pre-parse guard
/// skips a file. The oxc parser is recursive-descent with no stack guard; past
/// this depth it overflows the native stack before `parsed.panicked` can be
/// checked. 1000 is conservative: real code rarely exceeds ~100 levels.
const MAX_SOURCE_NESTING: usize = 1000;

/// Maximum node depth of a normalized tree before the declaration is dropped
/// from the candidate set. This bounds the O(depth^2) string work done by
/// `fingerprint()` and guards member/binary/ternary chains that pass the
/// pre-parse bracket check because they contain no brackets.
const MAX_NODE_DEPTH: usize = 2000;

/// A single comparison unit: one normalized candidate declaration with its
/// source location, normalized node count, and fingerprint set.
///
/// Fingerprints are stored as u64 Merkle hashes (via
/// `NormalizedNode::fingerprint_hashes`) rather than full S-expression strings.
/// The hash set is order-isomorphic to the String set: same cardinality, same
/// intersection counts, and therefore identical Jaccard scores. Using u64 makes
/// the pairwise comparison scan significantly cheaper: hash lookup and equality
/// are ~8 bytes instead of variable-length String operations.
struct Entry {
    location: Location,
    nodes: usize,
    fingerprints: HashSet<u64>,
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

/// Returns the maximum `()[]{}<>` nesting depth found in `source`, scanning
/// the raw bytes in a single linear pass and ignoring brackets that appear
/// inside comments and string/template literals.
///
/// Undercounting is safe: it causes us to not skip a file rather than to
/// over-skip real code. The function never overcounts because it only opens a
/// bracket depth in unambiguous token positions.
///
/// Ignored spans:
///   - `//` line comments (to end of line)
///   - `/* */` block comments
///   - `'...'` and `"..."` string literals (backslash escapes handled)
///   - `` `...` `` template literals (treated as opaque; no nesting tracked)
///
/// Template expression nesting (`${...}`) is NOT tracked: bracketed content
/// inside `${}` would be counted, but that is safe (undercounting, not
/// overcounting) because the template span guard stops as soon as it sees the
/// backtick open.
///
/// NOTE: JSX angle brackets (`<Tag>`) are NOT counted. `<` and `>` are
/// ambiguous (comparison operators), so counting them would over-count and
/// cause false skips on valid JSX. The parser's primary overflow risk is
/// deeply nested `()[]{}`, not JSX depth.
pub fn max_bracket_nesting(source: &str) -> usize {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut depth: usize = 0;
    let mut max_depth: usize = 0;

    while i < len {
        let b = bytes[i];

        // Line comment: skip to end of line.
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment: skip to closing `*/`.
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            // skip past `*/`
            if i + 1 < len {
                i += 2;
            } else {
                i = len; // unterminated block comment; stop
            }
            continue;
        }

        // Single-quoted string literal.
        if b == b'\'' {
            i += 1;
            while i < len && bytes[i] != b'\'' {
                if bytes[i] == b'\\' {
                    i += 1; // skip escaped character
                }
                i += 1;
            }
            if i < len {
                i += 1; // closing quote
            }
            continue;
        }

        // Double-quoted string literal.
        if b == b'"' {
            i += 1;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            if i < len {
                i += 1;
            }
            continue;
        }

        // Template literal (backtick): treat as opaque span.
        if b == b'`' {
            i += 1;
            while i < len && bytes[i] != b'`' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            if i < len {
                i += 1;
            }
            continue;
        }

        // Bracket open: (, [, {
        if b == b'(' || b == b'[' || b == b'{' {
            depth += 1;
            if depth > max_depth {
                max_depth = depth;
            }
            i += 1;
            continue;
        }

        // Bracket close: ), ], }
        if b == b')' || b == b']' || b == b'}' {
            depth = depth.saturating_sub(1);
            i += 1;
            continue;
        }

        i += 1;
    }

    max_depth
}

/// Builds an exclude-only override matcher rooted at `root` from gitignore-
/// style patterns.
///
/// Each pattern is emitted with a leading `!`, which is load-bearing:
/// `OverrideBuilder` treats a bare glob as a WHITELIST, and once any whitelist
/// is present every path that matches no glob is *ignored*. Prefixing `!`
/// makes each pattern an ignore (exclude) rule, leaving zero whitelists, so a
/// non-matching path is kept and a matching one is dropped -- the exclude-only
/// semantics dry4ts wants. Callers pass pre-validated patterns (non-empty, no
/// leading `!`), so this `!` is the sole, internal source of the prefix.
///
/// Globs are matched relative to `root`, so the matcher is rebuilt per scan
/// target rather than shared across targets that have different roots.
fn build_overrides(root: &str, patterns: &[String]) -> Result<Override, String> {
    let mut builder = OverrideBuilder::new(root);
    for pattern in patterns {
        builder
            .add(&format!("!{pattern}"))
            .map_err(|error| format!("invalid ignore pattern {pattern}: {error}"))?;
    }
    builder
        .build()
        .map_err(|error| format!("invalid ignore patterns: {error}"))
}

/// Checks that every ignore pattern compiles into a glob, independent of any
/// scan root. Called at the config/CLI boundary so a malformed glob surfaces
/// as a configuration error (exit 2) rather than a runtime walk error.
pub fn validate_ignore_patterns(patterns: &[String]) -> Result<(), String> {
    build_overrides(".", patterns).map(|_| ())
}

/// Resolves the given paths to a sorted, deduped list of source files.
///
/// A path that fails to stat is silently skipped. An explicitly named file is
/// added directly -- it is the user's stated intent, so it is NOT subjected to
/// the ignore patterns (naming `dist/foo.ts` means to scan it). A directory is
/// walked with the `ignore` crate, applying `ignore_patterns` with gitignore
/// semantics: a matched directory is pruned (its whole subtree skipped) while
/// a matched file is dropped on its own, leaving siblings scannable. Walk/IO
/// errors are returned as a walk-error value.
fn files_for_paths(paths: &[String], ignore_patterns: &[String]) -> FilesResult {
    let mut seen: HashSet<String> = HashSet::new();
    let mut files: Vec<String> = Vec::new();
    for target in paths {
        let Ok(metadata) = fs::metadata(target) else {
            // Un-stat-able path: skip silently.
            continue;
        };
        if metadata.is_dir() {
            if let Some(message) = walk_directory(target, ignore_patterns, &mut seen, &mut files) {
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

/// Walks `dir` with the `ignore` crate, collecting source files into `files`
/// and mutating `seen` for dedup. All automatic ignore sources (`.gitignore`,
/// global gitignore, `.ignore`, parent walk-up, hidden-file skipping) are
/// disabled via `standard_filters(false)`: dry4ts excludes ONLY its own
/// built-ins plus config/CLI patterns. Symlinks are never followed, so
/// symlink loops cannot be traversed. Returns an error message on a walk/IO
/// failure, otherwise `None`.
fn walk_directory(
    dir: &str,
    ignore_patterns: &[String],
    seen: &mut HashSet<String>,
    files: &mut Vec<String>,
) -> Option<String> {
    let overrides = match build_overrides(dir, ignore_patterns) {
        Ok(overrides) => overrides,
        Err(message) => return Some(message),
    };
    let mut builder = WalkBuilder::new(dir);
    builder
        .standard_filters(false)
        .follow_links(false)
        .overrides(overrides);
    for result in builder.build() {
        let entry = match result {
            Ok(entry) => entry,
            Err(error) => return Some(error.to_string()),
        };
        // A directory matching an ignore pattern is pruned by the walker; here
        // we only collect the files it yields.
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
        {
            continue;
        }
        let slashed = to_slash(&entry.path().to_string_lossy());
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

    // Pre-parse bracket depth guard. The oxc parser is unguarded recursive
    // descent; past MAX_SOURCE_NESTING bracket levels it overflows the native
    // stack before `parsed.panicked` can be checked, defeating errors-as-values.
    // This linear byte scan is cheaper than a parse and catches paren/array/
    // object bombs. Bracket contents inside comments and string literals are
    // not counted, so false positives (skipping valid real code) are very rare.
    // Undercounting is safe: it only causes us to not skip, never to over-skip.
    let nesting = max_bracket_nesting(&text);
    if nesting > MAX_SOURCE_NESTING {
        return ScanFileResult::Unparseable {
            file: file.to_string(),
            message: format!(
                "source nesting depth ~{nesting} exceeds limit {MAX_SOURCE_NESTING}; \
                 skipping to avoid a parser stack overflow"
            ),
        };
    }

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

        // Post-normalize node depth cap. Member chains, binary chains, and
        // right-associative ternaries parse without bracketing, so they pass
        // the pre-parse guard above but can produce extremely deep normalized
        // trees. Cap per-declaration before the O(depth^2) fingerprint work.
        // `candidate.depth` is pre-computed in the visitor at leave_node; no
        // additional tree walk is needed here.
        let node_depth = candidate.depth;
        if node_depth > MAX_NODE_DEPTH {
            eprintln!(
                "dry4ts: skipping over-deep declaration in {file} \
                 (node depth {node_depth} exceeds limit {MAX_NODE_DEPTH})"
            );
            continue;
        }

        // All three values (node_count, depth, fingerprint_hashes) were
        // pre-computed at candidate-root finalization, so no tree walk happens
        // here -- the normalizer's single pass over the subtree is the only one.
        let nodes = candidate.node_count;
        if line_span as usize >= options.min_lines && nodes >= options.min_nodes {
            entries.push(Entry {
                location: Location::new(file.to_string(), start_line, end_line),
                nodes,
                fingerprints: candidate.fingerprint_hashes,
            });
        }
    }
    ScanFileResult::Ok(entries)
}

/// Jaccard similarity over two u64 fingerprint hash sets; 0 when the union is
/// empty.
///
/// The union is computed via the inclusion-exclusion identity:
///   |A ∪ B| = |A| + |B| - |A ∩ B|
/// This avoids a second full pass over `right` to count elements absent from
/// `left`, replacing it with a single subtraction. The identity is exact over
/// true sets (no duplicate elements within a HashSet), so the result is
/// algebraically identical to the two-pass form.
///
/// Each fingerprint is a u64 Merkle hash that is order-isomorphic to the
/// corresponding S-expression String: same cardinality, same intersection, so
/// the Jaccard score is numerically identical to the String-based formula.
fn similarity(left: &Entry, right: &Entry) -> f64 {
    let intersection = left
        .fingerprints
        .iter()
        .filter(|fp| right.fingerprints.contains(*fp))
        .count();
    // |A ∪ B| = |A| + |B| - |A ∩ B|  (exact for sets, avoids a second scan)
    let union = left.fingerprints.len() + right.fingerprints.len() - intersection;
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
    let files = match files_for_paths(&options.paths, &options.ignore_patterns) {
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

    // Pre-compute the size-ratio bound once: if the threshold is a finite
    // value in (0, 1], a pair whose fingerprint sets differ enough in size
    // can never reach the threshold. Specifically, Jaccard(A,B) <=
    // min(|A|,|B|) / max(|A|,|B|) because |A∩B| <= min and |A∪B| >= max.
    // So we skip the pair when min/max < threshold, i.e. when
    // min < threshold * max.
    //
    // The bound only applies when threshold is finite and > 0: a threshold
    // of 0.0 matches everything (skip is never safe); Infinity/NaN must fall
    // through to `similarity` so `total_cmp` ordering is preserved exactly.
    let use_size_ratio_prune = options.threshold.is_finite() && options.threshold > 0.0;

    let mut candidates: Vec<Candidate> = Vec::new();
    for i in 0..entries.len() {
        for j in (i + 1)..entries.len() {
            let left = &entries[i];
            let right = &entries[j];
            if Location::overlaps(&left.location, &right.location) {
                continue;
            }
            // Size-ratio early exit: if the smaller set is too much smaller
            // than the larger one, the Jaccard score is provably below the
            // threshold regardless of the actual overlap. This avoids the
            // O(|left|) hash-lookup scan entirely for the pruned pairs.
            if use_size_ratio_prune {
                let l = left.fingerprints.len();
                let r = right.fingerprints.len();
                let (min_size, max_size) = if l <= r { (l, r) } else { (r, l) };
                // Guard: max_size == 0 means both sets are empty, which the
                // similarity function handles as 0.0. With threshold > 0 that
                // pair would never be reported anyway, so pruning it is safe.
                if max_size == 0 || (min_size as f64) < options.threshold * (max_size as f64) {
                    continue;
                }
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
                ignore_patterns: crate::options::builtin_ignores(),
                fail_on_found: false,
            }
        }

        /// Like [`Self::options`] but appends extra ignore patterns on top of
        /// the built-ins, matching how `resolve` layers config/CLI patterns.
        fn options_ignoring(
            &self,
            threshold: f64,
            min_lines: usize,
            min_nodes: usize,
            extra_ignores: &[&str],
        ) -> Options {
            let mut options = self.options(threshold, min_lines, min_nodes);
            options
                .ignore_patterns
                .extend(extra_ignores.iter().map(|s| s.to_string()));
            options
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
        let FilesResult::Ok(files) = files_for_paths(
            &[dir.path.to_string_lossy().to_string()],
            &crate::options::builtin_ignores(),
        ) else {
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
        let FilesResult::Ok(files) = files_for_paths(&["/nonexistent/path/xyz".to_string()], &[])
        else {
            panic!("expected ok files");
        };
        assert!(files.is_empty());
    }

    // Three structural twins (same shape, different names/literals), so every
    // cross-file pair scores ~1.0. Used to prove which files reach the scan.
    const TWIN_A: &str = "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled && task.weight > 0) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n";
    const TWIN_B: &str = "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible && widget.score > 0) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n";
    const TWIN_C: &str = "export function filterReady(items: Item[]): Item[] {\n  const ready: Item[] = [];\n  for (const item of items) {\n    if (item.active && item.level > 0) {\n      ready.push(item);\n    }\n  }\n  return ready;\n}\n";

    #[test]
    fn file_level_exclude_drops_test_file_but_keeps_its_siblings() {
        // widget.ts, helper.ts, widget.test.ts are all twins in one directory.
        // `**/*.test.ts` must drop ONLY widget.test.ts (file-level exclude),
        // leaving its directory siblings to still match each other.
        let dir = TempDir::new("file-level");
        dir.write("widget.ts", TWIN_A);
        dir.write("helper.ts", TWIN_B);
        dir.write("widget.test.ts", TWIN_C);

        // Without the ignore, all three pair up: 3 candidates.
        let all = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));
        assert_eq!(all.len(), 3, "candidates: {all:?}");

        // With it, the .test.ts file is gone but widget.ts ~ helper.ts remains.
        let filtered = expect_ok(find_duplicates(&dir.options_ignoring(
            0.8,
            4,
            8,
            &["**/*.test.ts"],
        )));
        assert_eq!(filtered.len(), 1, "candidates: {filtered:?}");
        for candidate in &filtered {
            assert!(!candidate.left.file.ends_with(".test.ts"));
            assert!(!candidate.right.file.ends_with(".test.ts"));
        }
    }

    #[test]
    fn builtin_dir_prune_survives_an_unrelated_config_ignore() {
        // A config ignore of `build` must not displace the built-in node_modules
        // prune: the planted twin under node_modules stays unscanned.
        let dir = TempDir::new("builtin-survives");
        let a = dir.write("a.ts", TWIN_A);
        dir.write("node_modules/evil.ts", TWIN_B);
        let mut ignores = crate::options::builtin_ignores();
        ignores.push("build".to_string());
        let FilesResult::Ok(files) =
            files_for_paths(&[dir.path.to_string_lossy().to_string()], &ignores)
        else {
            panic!("expected ok files");
        };
        assert_eq!(files, vec![a]);
    }

    #[test]
    fn builtin_prune_applies_to_every_path_not_just_the_first() {
        // Regression: override globs match relative to each walk root, so the
        // matcher must be rebuilt per target. Two sibling dirs each hide a twin
        // in node_modules; both must be pruned, not just the first path's.
        let dir = TempDir::new("multi-path");
        let ax = dir.write("a/x.ts", TWIN_A);
        dir.write("a/node_modules/skip.ts", TWIN_B);
        let by = dir.write("b/y.ts", TWIN_C);
        dir.write("b/node_modules/skip.ts", TWIN_B);
        let a_dir = dir.path.join("a").to_string_lossy().to_string();
        let b_dir = dir.path.join("b").to_string_lossy().to_string();
        let FilesResult::Ok(mut files) =
            files_for_paths(&[a_dir, b_dir], &crate::options::builtin_ignores())
        else {
            panic!("expected ok files");
        };
        files.sort();
        let mut expected = vec![ax, by];
        expected.sort();
        assert_eq!(files, expected);
    }

    #[test]
    fn explicitly_named_file_under_an_ignored_dir_is_still_scanned() {
        // Naming a file directly is an explicit request; it bypasses the ignore
        // patterns even though it lives under a built-in-pruned `dist` dir.
        let dir = TempDir::new("explicit-file");
        let file = dir.write("dist/foo.ts", TWIN_A);
        let FilesResult::Ok(files) = files_for_paths(
            std::slice::from_ref(&file),
            &crate::options::builtin_ignores(),
        ) else {
            panic!("expected ok files");
        };
        assert_eq!(files, vec![file]);
    }

    #[test]
    fn validate_ignore_patterns_accepts_globs_and_rejects_malformed() {
        assert!(
            validate_ignore_patterns(&["**/*.test.ts".to_string(), "build".to_string()]).is_ok()
        );
        // An unclosed character class is not a valid glob.
        assert!(validate_ignore_patterns(&["src/[".to_string()]).is_err());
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

    // -- max_bracket_nesting tests -----------------------------------------

    #[test]
    fn max_bracket_nesting_deep_parens_exceed_limit() {
        // Build a string of 2000 open parens followed by 2000 close parens.
        // The nesting depth is 2000, which exceeds MAX_SOURCE_NESTING (1000).
        let source = "(".repeat(2000) + &")".repeat(2000);
        assert!(
            max_bracket_nesting(&source) > MAX_SOURCE_NESTING,
            "expected depth > {MAX_SOURCE_NESTING}"
        );
    }

    #[test]
    fn max_bracket_nesting_deep_array_exceeds_limit() {
        let source = "[".repeat(1500) + &"]".repeat(1500);
        assert!(max_bracket_nesting(&source) > MAX_SOURCE_NESTING);
    }

    #[test]
    fn max_bracket_nesting_normal_code_is_well_under_limit() {
        let source = r#"
            export function processItems(items: Item[]): Result[] {
                const out: Result[] = [];
                for (const item of items) {
                    if (item.active && item.score > 0) {
                        out.push({ id: item.id, value: item.score });
                    }
                }
                return out;
            }
        "#;
        assert!(max_bracket_nesting(source) < MAX_SOURCE_NESTING);
    }

    #[test]
    fn max_bracket_nesting_ignores_brackets_in_string_literals() {
        // Brackets inside strings must not affect the count.
        let source = r#"const s = "(((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((";"#;
        // The nesting from the string's brackets must not count; only the outer
        // declaration structure has actual code brackets (none in this snippet).
        assert!(
            max_bracket_nesting(source) < 10,
            "brackets inside string literals must not be counted"
        );
    }

    #[test]
    fn max_bracket_nesting_ignores_brackets_in_block_comments() {
        // Brackets inside /* */ comments must not affect the count.
        let source = "/* (((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((( */ const x = 1;";
        assert!(
            max_bracket_nesting(source) < 10,
            "brackets inside block comments must not be counted"
        );
    }

    // -- scan_file robustness tests -----------------------------------------

    #[test]
    fn deep_paren_file_is_skipped_and_good_pair_still_matches() {
        // A 5000-deep paren bomb sits alongside a normal matching pair. The bomb
        // must be skipped (bracket guard) and the good pair still reported.
        let dir = TempDir::new("paren-bomb");
        // Depth 5000 exceeds MAX_SOURCE_NESTING (1000).
        let bomb_src = "(".repeat(5000) + &")".repeat(5000);
        dir.write("bomb.ts", &bomb_src);
        dir.write("left.ts", TWIN_A);
        dir.write("right.ts", TWIN_B);
        let result = find_duplicates(&dir.options(0.8, 4, 8));
        let candidates = match result {
            FindResult::Ok(c) => c,
            other => panic!("expected FindResult::Ok, got {other:?}"),
        };
        assert_eq!(candidates.len(), 1, "the good pair must still match");
    }

    // Builds a deep TypeScript member chain: `a.b.b.b....b` with `depth` dots.
    fn deep_member_chain(depth: usize) -> String {
        let mut s = String::from("function f() { return a");
        for _ in 0..depth {
            s.push_str(".b");
        }
        s.push_str("; }");
        s
    }

    // Builds a deep right-associative ternary: `a ? 1 : a ? 1 : ... 0`.
    fn deep_ternary(depth: usize) -> String {
        let mut s = String::new();
        s.push_str("function f() { return ");
        for _ in 0..depth {
            s.push_str("a ? 1 : ");
        }
        s.push_str("0; }");
        s
    }

    #[test]
    fn over_deep_member_and_ternary_chains_are_dropped_not_crashed() {
        // These chains parse without brackets, so the pre-parse guard does not
        // fire. The post-normalize node-depth cap must drop them without
        // panicking. Run on a thread with a small stack to confirm the cap
        // fires before any overflow.
        //
        // Stack size: 64 MiB -- large enough for the normalizer Visit walk
        // (which is recursive) on depth~8000, but small enough to overflow
        // without the cap at depth~15000.
        let result = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let dir = TempDir::new("chain-depth");
                // Depth 8000: well above MAX_NODE_DEPTH (2000).
                dir.write("member.ts", &deep_member_chain(8000));
                dir.write("ternary.ts", &deep_ternary(8000));
                // Two good files that should still match.
                dir.write("left.ts", TWIN_A);
                dir.write("right.ts", TWIN_B);
                find_duplicates(&dir.options(0.8, 4, 8))
            })
            .expect("spawn worker thread")
            .join()
            .expect("worker thread did not panic");

        let candidates = match result {
            FindResult::Ok(c) => c,
            other => panic!("expected FindResult::Ok, got {other:?}"),
        };
        // The deep declarations are skipped; the good pair still matches.
        assert_eq!(
            candidates.len(),
            1,
            "good pair must match despite over-deep declarations"
        );
    }

    // -- false-positive / boundary coverage tests ----------------------------

    // Fixtures used by the false-positive / boundary tests below. All are sized
    // above the default min-lines=4 and min-nodes=8 filters so any zero-result
    // is due to dissimilarity or a higher filter setting, not to being below the
    // admission threshold.

    /// A function with a loop and a branch: many structural nodes.
    const FN_WITH_LOOP: &str = "export function collectActive(records: Record[]): Record[] {\n  const result: Record[] = [];\n  for (const record of records) {\n    if (record.active && record.priority > 0) {\n      result.push(record);\n    }\n  }\n  return result;\n}\n";

    /// An interface with four property signatures: structurally unrelated to a
    /// function with a loop.
    const INTERFACE_SHAPE: &str = "export interface RecordShape {\n  id: string;\n  active: boolean;\n  priority: number;\n  label: string;\n}\n";

    /// Base form used by the near-miss pair (no early-return guard).
    const NEAR_MISS_BASE: &str = "export function collectValid(records: Record[]): Record[] {\n  const output: Record[] = [];\n  for (const record of records) {\n    if (record.valid && record.priority > 0) {\n      output.push(record);\n    }\n  }\n  return output;\n}\n";

    /// Near-miss: same core loop but adds an early-return guard before it.
    /// The guard introduces nodes (IfStatement with StrictEquality and
    /// MemberExpression) absent from the base, dropping Jaccard below 0.82.
    /// Measured score against NEAR_MISS_BASE: approximately 0.72.
    const NEAR_MISS_GUARDED: &str = "export function collectValid(records: Record[]): Record[] {\n  const output: Record[] = [];\n  if (records.length === 0) {\n    return output;\n  }\n  for (const record of records) {\n    if (record.valid && record.priority > 0) {\n      output.push(record);\n    }\n  }\n  return output;\n}\n";

    /// A function declaration and a TSInterfaceDeclaration are structurally
    /// unrelated: one has a loop, branches, and push/return; the other has only
    /// property signatures. At the default threshold their Jaccard score is well
    /// below 0.82, so no pair should be reported. This is the first test to
    /// assert a zero-result caused by *dissimilarity* rather than filtering or
    /// an empty input.
    #[test]
    fn different_structures_do_not_match() {
        let dir = TempDir::new("dissimilar");
        dir.write("fn.ts", FN_WITH_LOOP);
        dir.write("iface.ts", INTERFACE_SHAPE);
        // min-lines=4, min-nodes=8 so both pass the filters; any match would be
        // due to structural similarity, not filtering.
        let candidates = expect_ok(find_duplicates(&dir.options(0.82, 4, 8)));
        assert_eq!(
            candidates.len(),
            0,
            "a function and an interface are structurally dissimilar; \
             expected no candidate, got: {candidates:?}"
        );
    }

    /// A pair of functions that are structurally similar but not identical
    /// (NEAR_MISS_GUARDED has an extra early-return guard) scores a fractional
    /// Jaccard value (~0.72). The pair must be reported when the threshold is
    /// set below that score and absent when set above it. This pins the
    /// `>= threshold` boundary at a non-1.0 score.
    #[test]
    fn near_miss_respects_threshold_boundary() {
        let dir = TempDir::new("near-miss");
        dir.write("base.ts", NEAR_MISS_BASE);
        dir.write("guarded.ts", NEAR_MISS_GUARDED);
        // Below the measured score (~0.72): the pair is reported.
        let low = expect_ok(find_duplicates(&dir.options(0.60, 4, 8)));
        assert_eq!(
            low.len(),
            1,
            "expected pair at threshold 0.60, got: {low:?}"
        );
        // Above the measured score: the pair is absent.
        let high = expect_ok(find_duplicates(&dir.options(0.82, 4, 8)));
        assert_eq!(
            high.len(),
            0,
            "expected no pair at threshold 0.82, got: {high:?}"
        );
    }

    /// A declaration with enough lines to pass `--min-lines` but very few
    /// normalized nodes must be dropped by `--min-nodes` alone. This isolates
    /// the min-nodes filter from the min-lines filter.
    ///
    /// Each function below spans 5 lines (passes min-lines=4) but contains only
    /// a single ReturnStatement expression in the body (passes min-nodes=1 but
    /// fails min-nodes=30).
    #[test]
    fn filters_out_candidates_below_min_nodes() {
        let dir = TempDir::new("min-nodes");
        // 5 lines each, normalized to a tiny node tree.
        dir.write(
            "thin-a.ts",
            "export function thinA(\n  x: number,\n): number {\n  return x;\n}\n",
        );
        dir.write(
            "thin-b.ts",
            "export function thinB(\n  y: number,\n): number {\n  return y;\n}\n",
        );
        // min-lines=4 is satisfied (5 lines); min-nodes=30 is not.
        let candidates = expect_ok(find_duplicates(&dir.options(0.82, 4, 30)));
        assert_eq!(
            candidates.len(),
            0,
            "expected min-nodes to drop thin declarations, got: {candidates:?}"
        );
        // Sanity: with min-nodes=1 the same pair is reported (both thin
        // functions are structurally identical after normalization).
        let candidates_low = expect_ok(find_duplicates(&dir.options(0.82, 1, 1)));
        assert_eq!(
            candidates_low.len(),
            1,
            "expected pair when min-nodes=1, got: {candidates_low:?}"
        );
    }

    /// A `MethodDefinition` wraps an anonymous `Function` as its `value`
    /// property. That anonymous function must not yield a separate candidate
    /// root; the method itself is the single root. This pins the guard:
    /// `is_candidate_root && !(AstKind::Function(_) && parent_is_method)`.
    ///
    /// With two structurally identical classes across two files, the candidate
    /// roots per file are: Class + MethodDefinition (two, not three). At a
    /// threshold of 0.99 the cross-role pairs (Class[L]~Method[R] score ~0.90)
    /// are suppressed, leaving exactly two pairs: Class[L]~Class[R] and
    /// Method[L]~Method[R]. A third pair at 0.99 would mean the anonymous
    /// function body is incorrectly collected as a standalone root.
    #[test]
    fn method_inner_function_is_not_a_separate_candidate() {
        let dir = TempDir::new("inner-fn");
        // Build a class whose method body has enough nodes to pass the filters.
        // Different names between files exercise identifier erasure.
        let make_src = |class: &str, method: &str| {
            format!(
                "export class {class} {{\n  {method}(items: Item[]): Item[] {{\n    const result: Item[] = [];\n    for (const item of items) {{\n      if (item.active && item.score > 0) {{\n        result.push(item);\n      }}\n    }}\n    return result;\n  }}\n}}\n"
            )
        };
        dir.write("left.ts", &make_src("LeftService", "run"));
        dir.write("right.ts", &make_src("RightService", "execute"));
        // At threshold=0.99 the cross-role Class~Method pairs (~0.90) are
        // suppressed; only near-identical shape pairs survive.
        let candidates = expect_ok(find_duplicates(&dir.options(0.99, 4, 8)));
        // Class[L]~Class[R] and Method[L]~Method[R]: two pairs.
        // A third pair would mean the method's anonymous Function value is
        // incorrectly collected as a standalone candidate root.
        assert_eq!(
            candidates.len(),
            2,
            "expected exactly 2 candidates (class + method pairs); \
             a third would mean the method's function value is incorrectly a \
             standalone root; got: {candidates:?}"
        );
    }

    /// Unicode identifiers are erased during normalization, so a function with
    /// Unicode parameter/variable names must be structurally indistinguishable
    /// from its ASCII-named twin. The scanner must not panic on Unicode source.
    #[test]
    fn unicode_identifiers_match_ascii_twin() {
        let dir = TempDir::new("unicode");
        // ASCII-named structural form.
        dir.write("ascii.ts", FN_WITH_LOOP);
        // Same structure, Unicode identifiers. Names are BindingIdentifier /
        // IdentifierReference nodes, which are dropped, so the fingerprint sets
        // must match the ASCII twin exactly.
        // Unicode identifiers used: function-name=合計, param=アイテム,
        // result=結果, elem=要素.
        let unicode_src = concat!(
            "export function \u{5408}\u{8A08}(\u{30A2}\u{30A4}\u{30C6}\u{30E0}: Item[]): Item[] {\n",
            "  const \u{7D50}\u{679C}: Item[] = [];\n",
            "  for (const \u{8981}\u{7D20} of \u{30A2}\u{30A4}\u{30C6}\u{30E0}) {\n",
            "    if (\u{8981}\u{7D20}.active && \u{8981}\u{7D20}.score > 0) {\n",
            "      \u{7D50}\u{679C}.push(\u{8981}\u{7D20});\n",
            "    }\n",
            "  }\n",
            "  return \u{7D50}\u{679C};\n",
            "}\n",
        );
        dir.write("unicode.ts", unicode_src);
        let candidates = expect_ok(find_duplicates(&dir.options(0.82, 4, 8)));
        assert_eq!(
            candidates.len(),
            1,
            "unicode identifiers must not change the fingerprint set; \
             expected 1 match, got: {candidates:?}"
        );
    }

    /// An empty TypeScript file contains no declarations. The scanner must not
    /// panic and must produce no candidate roots; `find_duplicates` must return
    /// `FindResult::Ok` with an empty candidate list.
    #[test]
    fn truly_empty_file_yields_no_candidates_and_no_panic() {
        let dir = TempDir::new("empty-file");
        dir.write("empty.ts", "");
        let candidates = expect_ok(find_duplicates(&dir.options(0.0, 1, 1)));
        assert_eq!(
            candidates.len(),
            0,
            "an empty file must produce no candidates, got: {candidates:?}"
        );
    }

    mod properties {
        use super::*;
        use proptest::prelude::*;

        /// Runs `find_duplicates` with the size-ratio prune active and verifies
        /// the returned candidate set is identical to what the unmodified
        /// similarity path would produce. We do this by scanning the same pair
        /// at a given threshold and at threshold=0.0 (which disables the prune
        /// and returns all pairs), then confirming the scored pairs agree.
        ///
        /// Covers: finite thresholds in (0,1], threshold=0.0, threshold=1.0,
        /// and the prune-bypass for Infinity/NaN (exercised via the code path
        /// guard `use_size_ratio_prune = threshold.is_finite() && threshold > 0`).
        #[test]
        fn size_ratio_prune_matches_unpruned_candidates() {
            // Build two structurally different functions so some thresholds
            // prune them and others do not.
            let dir = TempDir::new("prune-guard");
            dir.write("base.ts", NEAR_MISS_BASE);
            dir.write("guarded.ts", NEAR_MISS_GUARDED);

            // At threshold=0.0 size-ratio prune is bypassed; all pairs emitted.
            let all = expect_ok(find_duplicates(&dir.options(0.0, 1, 1)));

            // At a threshold above the pair's score the prune fires and the
            // result must still be empty.
            let high = expect_ok(find_duplicates(&dir.options(0.99, 4, 8)));
            assert_eq!(high.len(), 0, "prune must not incorrectly emit a pair");

            // At a threshold below the pair's score (~0.72) the prune must NOT
            // fire (min/max >= threshold) and the pair must be emitted.
            let low = expect_ok(find_duplicates(&dir.options(0.50, 4, 8)));
            assert_eq!(
                low.len(),
                1,
                "prune must not incorrectly suppress a pair; got: {low:?}"
            );
            // The score at threshold=0.50 must equal the score at threshold=0.0
            // for the same pair (scores are immutable; only the filter differs).
            let score_all = all
                .iter()
                .find(|c| {
                    c.left.file.ends_with("base.ts") && c.right.file.ends_with("guarded.ts")
                        || c.left.file.ends_with("guarded.ts") && c.right.file.ends_with("base.ts")
                })
                .map(|c| c.score.to_bits());
            let score_low = low.first().map(|c| c.score.to_bits());
            assert_eq!(
                score_all, score_low,
                "size-ratio prune must not alter the computed score"
            );

            // threshold=1.0: only identical fingerprint sets pass; the near-miss
            // pair does not, so result is empty (and the prune is active).
            let exact = expect_ok(find_duplicates(&dir.options(1.0, 4, 8)));
            assert_eq!(
                exact.len(),
                0,
                "at threshold=1.0 near-miss must be pruned or scored out"
            );

            // Infinity/NaN: `use_size_ratio_prune` is false; must not panic and
            // must produce the same result as `f64::INFINITY` threshold
            // (nothing passes >= INFINITY).
            let inf_result = {
                let mut opts = dir.options(0.82, 4, 8);
                opts.threshold = f64::INFINITY;
                expect_ok(find_duplicates(&opts))
            };
            assert_eq!(inf_result.len(), 0, "INFINITY threshold: no pairs");

            let nan_result = {
                let mut opts = dir.options(0.82, 4, 8);
                opts.threshold = f64::NAN;
                expect_ok(find_duplicates(&opts))
            };
            assert_eq!(nan_result.len(), 0, "NaN threshold: no pairs");
        }

        proptest! {
            /// Scanning arbitrary byte sequences as TS source must never panic;
            /// the result is always Ok, Unparseable, or ReadError -- never a
            /// process abort.
            #[test]
            fn scan_file_never_panics_on_arbitrary_source(
                source in proptest::string::string_regex("[a-zA-Z0-9 \t\n{}\\[\\]()=+\\-*/;:.,<>!?'\"`_$#@%^&|~\\\\]{0,512}").unwrap()
            ) {
                let dir = TempDir::new("prop-scan");
                let file = dir.write("probe.ts", &source);
                let options = dir.options(0.0, 1, 1);
                // The result can be Ok, Unparseable, or ReadError, but must
                // not abort the process.
                let _result = scan_file(&file, &options);
            }

            /// The algebraic union identity |A ∪ B| = |A| + |B| - |A ∩ B| is
            /// exact over true sets: the one-pass formula used in `similarity`
            /// must produce the same union count as the two-pass form it
            /// replaced (counting elements of right absent from left).
            ///
            /// Generates two arbitrary sets of strings drawn from a small
            /// alphabet so overlap is common and edge cases (empty, identical,
            /// disjoint) are covered by shrinking.
            #[test]
            fn union_identity_matches_two_pass_form(
                left_elems in proptest::collection::hash_set("[a-z]{1,4}", 0..=20usize),
                right_elems in proptest::collection::hash_set("[a-z]{1,4}", 0..=20usize),
            ) {
                let intersection = left_elems
                    .iter()
                    .filter(|e| right_elems.contains(*e))
                    .count();

                // Two-pass form (the original implementation).
                let union_two_pass = left_elems.len()
                    + right_elems
                        .iter()
                        .filter(|e| !left_elems.contains(*e))
                        .count();

                // One-pass identity (the new implementation).
                let union_identity = left_elems.len() + right_elems.len() - intersection;

                prop_assert_eq!(union_two_pass, union_identity);

                // Jaccard scores computed both ways must be bitwise identical.
                let score_two_pass = if union_two_pass == 0 {
                    0.0f64
                } else {
                    intersection as f64 / union_two_pass as f64
                };
                let score_identity = if union_identity == 0 {
                    0.0f64
                } else {
                    intersection as f64 / union_identity as f64
                };
                prop_assert_eq!(score_two_pass.to_bits(), score_identity.to_bits());
            }
        }
    }
}
