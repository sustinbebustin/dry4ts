//! Integration tests exercising the library through its public surface:
//! `cli::run` exit codes for help and parse errors, plus the pure
//! `find_duplicates` + `format` path over temporary fixture directories.

use std::fs;
use std::path::PathBuf;

use dry4ts::duplicate_finder::{self, FindResult};
use dry4ts::format;
use dry4ts::options::{Format, Options};

/// A temp directory that cleans itself up on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "dry4ts-it-{label}-{}-{}",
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

    fn options(
        &self,
        threshold: f64,
        min_lines: usize,
        min_nodes: usize,
        format: Format,
    ) -> Options {
        Options {
            paths: vec![self.path.to_string_lossy().to_string()],
            threshold,
            min_lines,
            min_nodes,
            format,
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

fn expect_ok(result: FindResult) -> Vec<dry4ts::candidate::Candidate> {
    match result {
        FindResult::Ok(candidates) => candidates,
        other => panic!("expected ok, got {other:?}"),
    }
}

#[test]
fn help_returns_exit_code_zero() {
    assert_eq!(dry4ts::cli::run(vec!["--help".to_string()]), 0);
}

#[test]
fn parse_error_returns_exit_code_two() {
    assert_eq!(dry4ts::cli::run(vec!["--bogus".to_string()]), 2);
}

#[test]
fn successful_scan_returns_exit_code_zero() {
    let dir = TempDir::new("exit");
    dir.write("empty.ts", "export const x = 1;\n");
    // `--no-config` so the result does not depend on a `.dry4tsrc.json` that
    // might sit above the working directory during the test run.
    let code = dry4ts::cli::run(vec![
        dir.path.to_string_lossy().to_string(),
        "--no-config".to_string(),
    ]);
    assert_eq!(code, 0);
}

#[test]
fn renamed_locals_match_and_render_text_and_json() {
    let dir = TempDir::new("render");
    dir.write(
        "left.ts",
        "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled && task.weight > 0) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n",
    );
    dir.write(
        "right.ts",
        "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible && widget.score > 0) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n",
    );
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(
        0.8,
        4,
        8,
        Format::Text,
    )));
    assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");

    let text = format::text(&candidates);
    assert!(text.starts_with("DUPLICATE score="), "text: {text}");
    assert!(text.ends_with('\n'));

    let json = format::json(&candidates);
    assert!(json.contains("\"start_line\""));
    assert!(json.contains("\"end_line\""));
    assert!(json.contains("\"left_nodes\""));
    assert!(json.contains("\"right_nodes\""));
    assert!(json.ends_with("\n"));
}

#[test]
fn empty_result_renders_text_and_json_empty_forms() {
    let dir = TempDir::new("empty-render");
    dir.write("only.ts", "export const x = 1;\n");
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(
        0.82,
        4,
        20,
        Format::Text,
    )));
    assert_eq!(
        format::text(&candidates),
        "No duplicate candidates found.\n"
    );
    assert_eq!(format::json(&candidates), "{\n  \"candidates\": null\n}\n");
}

#[test]
fn tsx_scanning_finds_structural_match() {
    let dir = TempDir::new("tsx");
    dir.write(
        "left.tsx",
        "export function TagList(labels: Label[]) {\n  return (\n    <ul>\n      {labels.map((label) => (\n        <li>{label.text}</li>\n      ))}\n    </ul>\n  );\n}\n",
    );
    dir.write(
        "right.tsx",
        "export function MenuList(entries: Entry[]) {\n  return (\n    <ul>\n      {entries.map((entry) => (\n        <li>{entry.name}</li>\n      ))}\n    </ul>\n  );\n}\n",
    );
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(
        0.8,
        4,
        8,
        Format::Text,
    )));
    assert!(!candidates.is_empty());
}

#[test]
fn methods_inside_classes_match_across_files_with_overlap_guard() {
    let dir = TempDir::new("methods");
    dir.write(
        "registry.ts",
        "export class Registry {\n  collect(units: Unit[]): Map<string, number> {\n    const table = new Map<string, number>();\n    for (const unit of units) {\n      if (unit.active && unit.size > 0) {\n        table.set(unit.key, unit.size);\n      }\n    }\n    return table;\n  }\n}\n",
    );
    dir.write(
        "catalog.ts",
        "export class Catalog {\n  gather(parts: Part[]): Map<string, number> {\n    const index = new Map<string, number>();\n    for (const part of parts) {\n      if (part.listed && part.count > 0) {\n        index.set(part.code, part.count);\n      }\n    }\n    return index;\n  }\n}\n",
    );
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(
        0.75,
        4,
        8,
        Format::Text,
    )));
    assert!(!candidates.is_empty());
    for candidate in &candidates {
        assert_ne!(candidate.left.file, candidate.right.file);
    }
}

#[test]
fn unstatable_path_is_skipped_silently() {
    let dir = TempDir::new("unstat");
    dir.write("a.ts", "export const a = 1;\n");
    let mut options = dir.options(0.82, 4, 20, Format::Text);
    options.paths.push("/nonexistent/path/zzz".to_string());
    // The missing path is skipped; the scan still succeeds.
    let candidates = expect_ok(duplicate_finder::find_duplicates(&options));
    assert_eq!(candidates.len(), 0);
}

// --- Config + ignore + fail-on-found wiring through cli::run ---
//
// Two structural twins, so they match at any reasonable threshold. Every
// fail-on-found test below pins exit-code wiring, not output bytes.
const TWIN_LEFT: &str = "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled && task.weight > 0) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n";
const TWIN_RIGHT: &str = "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible && widget.score > 0) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n";

/// Runs `cli::run` over `dir` plus the given extra args.
fn run_in(dir: &TempDir, extra: &[&str]) -> i32 {
    let mut args = vec![dir.path.to_string_lossy().to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    dry4ts::cli::run(args)
}

/// Writes a config file under `dir` and returns its path (never the discovered
/// name, so it is only ever used via an explicit `--config`).
fn write_config(dir: &TempDir, body: &str) -> String {
    let path = dir.path.join("dry4ts.config.json");
    fs::write(&path, body).expect("write config");
    path.to_string_lossy().to_string()
}

#[test]
fn malformed_config_via_explicit_path_exits_two() {
    let dir = TempDir::new("cfg-malformed");
    let config = write_config(&dir, "{ not json");
    assert_eq!(run_in(&dir, &["--config", &config]), 2);
}

#[test]
fn unknown_config_key_exits_two() {
    let dir = TempDir::new("cfg-unknown-key");
    let config = write_config(&dir, r#"{ "minLine": 5 }"#);
    assert_eq!(run_in(&dir, &["--config", &config]), 2);
}

#[test]
fn missing_explicit_config_exits_two() {
    let dir = TempDir::new("cfg-missing");
    assert_eq!(
        run_in(&dir, &["--config", "/nonexistent/dry4ts.config.json"]),
        2
    );
}

#[test]
fn config_and_no_config_conflict_exits_two() {
    assert_eq!(
        dry4ts::cli::run(vec![
            "--config".to_string(),
            "x.json".to_string(),
            "--no-config".to_string(),
        ]),
        2
    );
}

#[test]
fn unknown_format_in_config_exits_two() {
    let dir = TempDir::new("cfg-format");
    let config = write_config(&dir, r#"{ "format": "yaml" }"#);
    assert_eq!(run_in(&dir, &["--config", &config]), 2);
}

#[test]
fn bad_ignore_glob_in_config_exits_two() {
    let dir = TempDir::new("cfg-glob");
    let config = write_config(&dir, r#"{ "ignorePatterns": ["src/["] }"#);
    assert_eq!(run_in(&dir, &["--config", &config]), 2);
}

#[test]
fn bad_ignore_glob_via_cli_flag_exits_two() {
    // The same malformed glob from `--ignore` (not config) is also a config
    // error (exit 2), validated at the boundary before the walk.
    let dir = TempDir::new("cli-bad-glob");
    dir.write("a.ts", "export const a = 1;\n");
    assert_eq!(run_in(&dir, &["--no-config", "--ignore", "src/["]), 2);
}

#[test]
fn fail_on_found_exits_three_when_duplicates_are_reported() {
    let dir = TempDir::new("fail-yes");
    dir.write("left.ts", TWIN_LEFT);
    dir.write("right.ts", TWIN_RIGHT);
    let code = run_in(
        &dir,
        &[
            "--no-config",
            "--fail-on-found",
            "--threshold",
            "0.8",
            "--min-lines",
            "4",
            "--min-nodes",
            "8",
        ],
    );
    assert_eq!(code, 3);
}

#[test]
fn fail_on_found_exits_zero_when_no_duplicates() {
    let dir = TempDir::new("fail-none");
    dir.write("only.ts", TWIN_LEFT);
    let code = run_in(&dir, &["--no-config", "--fail-on-found"]);
    assert_eq!(code, 0);
}

#[test]
fn duplicates_without_fail_flag_still_exit_zero() {
    let dir = TempDir::new("fail-off");
    dir.write("left.ts", TWIN_LEFT);
    dir.write("right.ts", TWIN_RIGHT);
    let code = run_in(
        &dir,
        &[
            "--no-config",
            "--threshold",
            "0.8",
            "--min-lines",
            "4",
            "--min-nodes",
            "8",
        ],
    );
    assert_eq!(code, 0);
}

#[test]
fn config_fail_on_found_drives_exit_three() {
    // The config alone (no CLI flag) turns on fail-on-found, proving config is
    // wired through resolve into the exit-code decision.
    let dir = TempDir::new("cfg-fail");
    let config = write_config(&dir, r#"{ "failOnFound": true }"#);
    dir.write("left.ts", TWIN_LEFT);
    dir.write("right.ts", TWIN_RIGHT);
    let code = run_in(
        &dir,
        &[
            "--config",
            &config,
            "--threshold",
            "0.8",
            "--min-lines",
            "4",
            "--min-nodes",
            "8",
        ],
    );
    assert_eq!(code, 3);
}

// --- New integration tests: exit-code-1, symlink loop, deep-alongside-good, stress ---

/// Writes `src` to a file, makes it unreadable, and runs cli::run with its
/// path. The walker adds an explicitly-named existing file to the scan list,
/// so scan_file is invoked and returns ReadError when read_to_string fails,
/// which surfaces as FindResult::ParseError -> exit 1.
#[cfg(unix)]
#[test]
fn read_error_returns_exit_code_one() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("read-err");
    // Write a minimal TS file so it exists and is stat-able.
    let file_path = dir.path.join("unreadable.ts");
    fs::write(&file_path, "export const x = 1;\n").expect("write file");
    // Remove all permissions so fs::read_to_string fails.
    fs::set_permissions(&file_path, fs::Permissions::from_mode(0o000)).expect("set permissions");
    let code = dry4ts::cli::run(vec![
        file_path.to_string_lossy().to_string(),
        "--no-config".to_string(),
    ]);
    // Restore permissions so TempDir::drop can remove the file.
    fs::set_permissions(&file_path, fs::Permissions::from_mode(0o644))
        .expect("restore permissions");
    assert_eq!(code, 1, "a read error must exit 1");
}

/// A directory symlink pointing back to its parent creates a loop. The walker
/// must not follow it (follow_links=false) and must return FindResult::Ok
/// rather than hanging or panicking.
#[cfg(unix)]
#[test]
fn symlink_loop_is_not_followed() {
    use std::os::unix::fs;

    let dir = TempDir::new("symloop");
    dir.write("good.ts", "export const x = 1;\n");
    // Create a directory symlink pointing back to the temp dir itself.
    let link = dir.path.join("loop_link");
    fs::symlink(&dir.path, &link).expect("create symlink");

    let opts = dir.options(0.82, 4, 20, Format::Text);
    // Must complete in finite time and not produce a walk error.
    let result = duplicate_finder::find_duplicates(&opts);
    assert!(
        matches!(result, FindResult::Ok(_)),
        "symlink loop must not cause a walk error: {result:?}"
    );
}

/// A directory containing a deeply nested file (which the robustness guard
/// skips) plus a genuine duplicate pair. cli::run must exit 0, and
/// find_duplicates must still report the good pair despite the deep file.
#[test]
fn deep_file_alongside_good_pair_via_cli() {
    let dir = TempDir::new("deep-alongside");

    // The paren depth exceeds MAX_SOURCE_NESTING (1000) so the pre-parse guard
    // skips it via ScanFileResult::Unparseable.
    let deep_src = dry4ts::testgen::deep_nesting(1200, dry4ts::testgen::NestKind::Paren);
    dir.write("deep.ts", &deep_src);

    dir.write("left.ts", TWIN_LEFT);
    dir.write("right.ts", TWIN_RIGHT);

    // cli::run must exit 0: skipping an unparseable file is not a hard error.
    let code = run_in(
        &dir,
        &[
            "--no-config",
            "--threshold",
            "0.8",
            "--min-lines",
            "4",
            "--min-nodes",
            "8",
        ],
    );
    assert_eq!(code, 0, "a skipped deep file must not abort the run");

    // find_duplicates must also report the good pair.
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(
        0.8,
        4,
        8,
        Format::Text,
    )));
    assert_eq!(
        candidates.len(),
        1,
        "the good pair must still be reported: {candidates:?}"
    );
}

/// O(n^2) stress test: ~2000 near-miss declarations must complete without
/// panic. Ignored by default to keep `cargo test` fast.
#[ignore]
#[test]
fn stress_near_miss_corpus_does_not_panic() {
    const N: usize = 2000;
    let dir = TempDir::new("stress-nm");
    // Split the corpus across individual files so every declaration is a
    // separate candidate root and the O(n^2) pairing loop is fully exercised.
    let src = dry4ts::testgen::corpus(N, dry4ts::testgen::Similarity::NearMiss);
    let decls: Vec<&str> = src.split("\n\n").collect();
    for (i, decl) in decls.iter().enumerate() {
        dir.write(&format!("decl_{i:04}.ts"), decl);
    }
    let result = duplicate_finder::find_duplicates(&dir.options(0.82, 4, 8, Format::Text));
    assert!(
        matches!(result, FindResult::Ok(_)),
        "O(n^2) stress scan must not panic or error: {result:?}"
    );
}

/// High-depth deep-nesting stress: all NestKind variants at depth 6000 must
/// be skipped without SIGABRT. Ignored by default.
#[ignore]
#[test]
fn stress_high_depth_deep_nesting_is_skipped_not_aborted() {
    use dry4ts::testgen::{NestKind, deep_nesting};

    let dir = TempDir::new("stress-deep");
    let kinds = [
        NestKind::Paren,
        NestKind::Array,
        NestKind::Object,
        NestKind::Ternary,
        NestKind::MemberChain,
        NestKind::BinaryChain,
    ];
    for kind in kinds {
        dir.write(&format!("deep_{kind:?}.ts"), &deep_nesting(6000, kind));
    }
    // A good pair alongside ensures the scan returns Ok and still reports matches.
    dir.write("left.ts", TWIN_LEFT);
    dir.write("right.ts", TWIN_RIGHT);

    let result = duplicate_finder::find_duplicates(&dir.options(0.8, 4, 8, Format::Text));
    assert!(
        matches!(result, FindResult::Ok(_)),
        "high-depth scan must return Ok, not abort: {result:?}"
    );
}

#[test]
fn cli_ignore_flag_excludes_test_file_end_to_end() {
    // widget.ts and widget.test.ts are twins. With both scanned, fail-on-found
    // trips (exit 3); excluding the test file leaves no pair (exit 0). This
    // pins the full --ignore -> walk -> scan path through cli::run.
    let dir = TempDir::new("cli-ignore");
    dir.write("widget.ts", TWIN_LEFT);
    dir.write("widget.test.ts", TWIN_RIGHT);
    let base = [
        "--no-config",
        "--fail-on-found",
        "--threshold",
        "0.8",
        "--min-lines",
        "4",
        "--min-nodes",
        "8",
    ];

    let without = run_in(&dir, &base);
    assert_eq!(without, 3, "expected a reported pair without the ignore");

    let mut with_ignore = base.to_vec();
    with_ignore.extend(["--ignore", "**/*.test.ts"]);
    let with = run_in(&dir, &with_ignore);
    assert_eq!(with, 0, "expected the test-file twin to be excluded");
}
