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
    let code = dry4ts::cli::run(vec![dir.path.to_string_lossy().to_string()]);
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
