---
name: tdd-rust
description: TDD workflow for dry4ts. Red-Green-Refactor with Rust idioms over the parse -> normalize -> fingerprint -> Jaccard pipeline. Errors-as-values enums, inline TS/TSX fixtures, proptest invariants. Auto-triggers on new module or function work.
triggers:
  - "add function"
  - "implement"
  - "write tests for"
  - "test coverage"
  - "fix failing test"
  - "refactor"
allowed-tools:
  - Read
  - Write
  - Edit
  - Bash
effort: medium
tags: [tdd, testing, rust, oxc, proptest, dry4ts]
---

# dry4ts TDD Workflow

Enforce Red-Green-Refactor for all dry4ts work: the structural duplicate
finder for TypeScript and TSX. The pipeline is pure and deterministic
(parse via oxc -> normalize the AST -> fingerprint subtrees -> pairwise
Jaccard -> report pairs), which makes it a good fit for test-first
development and property tests.

## The Loop

```
1. RED      -- write a failing test (inline TS/TSX source or a temp-dir fixture)
2. GREEN    -- implement the minimum to pass; return an errors-as-value type
3. REFACTOR -- clean up, keep tests green
4. INVARIANT-- add proptest properties for normalization / similarity
5. GATE     -- cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test
```

NOTE: errors are values here, never thrown on expected paths. Functions
return enums such as `options::ParseResult`, `duplicate_finder::FindResult`,
or `normalizer::ScanFileResult` -- there is no `anyhow`, no `.context()?`,
and no panic on a fallible path. `thiserror` is available for error enums.

## Step 1: Choose a Fixture, Write the Test (Red)

dry4ts only ever reads source text. Two fixture styles, both already used in
the codebase:

- Inline TS/TSX strings for pure functions (normalizer, fingerprints,
  Jaccard, formatters). See the literals in `src/duplicate_finder.rs` tests.
- A self-cleaning temp directory for anything that walks paths or reads
  files. Mirror the `TempDir` helper that already exists in
  `src/duplicate_finder.rs` and `tests/cli_integration.rs`.

### Inline source (pure function under test)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_of_parent_is_s_expression() {
        // Arrange
        let parent = NormalizedNode::new(
            "Block".to_string(),
            vec![NormalizedNode::leaf("ReturnStatement".to_string())],
        );

        // Act
        let fingerprint = parent.fingerprint();

        // Assert -- plain assert_eq! on the normalized output, no snapshots.
        assert_eq!(fingerprint, "(Block ReturnStatement)");
    }
}
```

### Temp-dir fixture (walk / read / end-to-end scan)

Copy the established `TempDir` helper rather than inventing a new one. It
writes TS/TSX files into a unique temp directory and removes the tree on
drop:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Format;
    use std::fs;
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

        fn write(&self, name: &str, text: &str) {
            let file = self.path.join(name);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(&file, text).expect("write source file");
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
        // Arrange -- two structurally identical functions with renamed locals.
        let dir = TempDir::new("renamed");
        dir.write(
            "left.ts",
            "export function selectEnabled(tasks: Task[]): Task[] {\n  const chosen: Task[] = [];\n  for (const task of tasks) {\n    if (task.enabled) {\n      chosen.push(task);\n    }\n  }\n  return chosen;\n}\n",
        );
        dir.write(
            "right.ts",
            "export function pickVisible(widgets: Widget[]): Widget[] {\n  const found: Widget[] = [];\n  for (const widget of widgets) {\n    if (widget.visible) {\n      found.push(widget);\n    }\n  }\n  return found;\n}\n",
        );

        // Act
        let candidates = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));

        // Assert
        assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
    }
}
```

Run: `cargo test` -> the new test fails (function not implemented yet).

## Step 2: Minimum Implementation (Green)

Implement the smallest thing that passes, and return an errors-as-value type
-- never `Result<String>` with `.context`. The two shapes you will reach for:

### A pure function returning a domain value

```rust
// src/normalized_node.rs

/// Jaccard similarity over two fingerprint sets; 0.0 when the union is empty.
/// Pure and total: returns a value in [0.0, 1.0], no panic.
pub fn jaccard(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
    let intersection = left.iter().filter(|fp| right.contains(*fp)).count();
    let union = left.len() + right.iter().filter(|fp| !left.contains(*fp)).count();
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}
```

### A fallible operation returning an enum (errors as values)

Model expected failures as enum variants, the way the codebase already does.
The caller pattern-matches and maps each variant to an exit code -- it never
catches a panic:

```rust
// src/duplicate_finder.rs

/// Result of a full scan. Expected failures are returned as values.
#[derive(Debug, PartialEq)]
pub enum FindResult {
    Ok(Vec<Candidate>),
    ParseError { file: String, message: String },
    WalkError { message: String },
}

pub fn find_duplicates(options: &Options) -> FindResult {
    let files = match files_for_paths(&options.paths) {
        FilesResult::Ok(files) => files,
        FilesResult::WalkError(message) => return FindResult::WalkError { message },
    };
    // ... scan, normalize, fingerprint, compare ...
    FindResult::Ok(candidates)
}
```

Argv parsing follows the same rule -- `Options::parse` returns
`ParseResult::{Ok, Help, Error(String)}` so an illegal flag is a value, not a
thrown error. `Format` is an enum, so an unknown `--format` value is rejected
at the parse boundary and internal state can never hold an unknown format.

Run: `cargo test` -> green.

## Step 3: Refactor

Tighten naming, drop dead branches, prefer borrows over clones, keep illegal
states unrepresentable. Re-run `cargo test` after each change; the tests are
the safety net.

## Step 4: Property Tests with proptest

`proptest` is the dev-dependency for property testing -- use it for the
normalizer and similarity math, where a single example rarely pins the real
invariant. There is no snapshot tooling; assert structural properties
directly.

Useful invariants:

- Jaccard is symmetric: `jaccard(a, b) == jaccard(b, a)`.
- A non-empty set against itself scores exactly 1.0.
- A set against the empty set scores 0.0.
- An identical subtree pair scores 1.0 (same fingerprint set).
- Every score lies in `[0.0, 1.0]`.
- `node_count` equals 1 + the sum of children's counts.

```rust
#[cfg(test)]
mod prop_tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashSet;

    fn fingerprint_set() -> impl Strategy<Value = HashSet<String>> {
        proptest::collection::hash_set("[a-z]{1,6}", 0..16)
    }

    proptest! {
        #[test]
        fn jaccard_is_symmetric(a in fingerprint_set(), b in fingerprint_set()) {
            prop_assert_eq!(jaccard(&a, &b), jaccard(&b, &a));
        }

        #[test]
        fn jaccard_of_nonempty_set_with_itself_is_one(a in fingerprint_set()) {
            prop_assume!(!a.is_empty());
            prop_assert_eq!(jaccard(&a, &a), 1.0);
        }

        #[test]
        fn jaccard_stays_in_unit_interval(a in fingerprint_set(), b in fingerprint_set()) {
            let score = jaccard(&a, &b);
            prop_assert!((0.0..=1.0).contains(&score));
        }
    }
}
```

For the normalizer, build a small `NormalizedNode` arbitrary and assert
fingerprint determinism (same input -> same fingerprint) and that
`fingerprints()` dedupes repeated subtrees.

## Step 5: Edge Cases -- no panic on hostile input

dry4ts parses untrusted TypeScript and walks user-supplied directories. The
real threat surface is malformed source, empty input, and large inputs --
not shell injection (it never spawns a shell or runs user commands). Every
fallible path must return a value, never panic.

```rust
#[test]
fn empty_directory_yields_no_candidates() {
    // Arrange
    let dir = TempDir::new("empty");
    dir.write("only.ts", "export const x = 1;\n");

    // Act
    let candidates = expect_ok(find_duplicates(&dir.options(0.82, 4, 20)));

    // Assert -- nothing matches a single trivial declaration.
    assert_eq!(candidates.len(), 0);
}

#[test]
fn unparseable_source_is_skipped_not_a_panic() {
    // Arrange -- syntactically broken TS the parser cannot build an AST from.
    let dir = TempDir::new("broken");
    dir.write("broken.ts", "export function broken( {\n  const x =\n");
    dir.write("ok.ts", "export const a = 1;\n");

    // Act -- the broken file is skipped with a stderr warning; the scan
    // continues and still succeeds (mirrors createSourceFile tolerance).
    let candidates = expect_ok(find_duplicates(&dir.options(0.82, 4, 20)));

    // Assert
    assert_eq!(candidates.len(), 0);
}

#[test]
fn unstatable_path_is_skipped_silently() {
    let dir = TempDir::new("unstat");
    dir.write("a.ts", "export const a = 1;\n");
    let mut options = dir.options(0.82, 4, 20);
    options.paths.push("/nonexistent/path/zzz".to_string());
    // The missing path is skipped; the scan still succeeds (no panic).
    let candidates = expect_ok(find_duplicates(&options));
    assert_eq!(candidates.len(), 0);
}
```

For pure functions, exercise the empty boundary directly:

```rust
#[test]
fn jaccard_of_two_empty_sets_is_zero() {
    use std::collections::HashSet;
    let empty: HashSet<String> = HashSet::new();
    assert_eq!(jaccard(&empty, &empty), 0.0);
}
```

## Step 6: Wiring and Integration Coverage

There is no command-routing table to register against. The wiring is a thin
pipeline in `src/cli.rs`:

```
Options::parse(args)  -- ParseResult::{Ok, Help, Error}
   -> find_duplicates(&options)  -- FindResult::{Ok, ParseError, WalkError}
   -> format::text / format::json
   -> exit code (2 parse error, 0 help/success, 1 find error)
```

A new pure function is exercised through its module's `#[cfg(test)]` tests.
End-to-end behavior -- exit codes, text/json rendering over real temp-dir
sources -- lives in `tests/cli_integration.rs`, which drives the library
through its public surface (`dry4ts::cli::run`, `duplicate_finder::find_duplicates`,
`format::text` / `format::json`). Add or extend a case there when behavior is
observable end to end:

```rust
#[test]
fn parse_error_returns_exit_code_two() {
    assert_eq!(dry4ts::cli::run(vec!["--bogus".to_string()]), 2);
}
```

## Arrange-Act-Assert Pattern

Every test reads top to bottom as setup, the single action under test, then
assertions:

```rust
#[test]
fn fingerprints_collect_self_and_descendants_deduped() {
    // Arrange
    let node = NormalizedNode::new(
        "Block".to_string(),
        vec![
            NormalizedNode::leaf("Stmt".to_string()),
            NormalizedNode::leaf("Stmt".to_string()),
        ],
    );

    // Act
    let fps = node.fingerprints();

    // Assert -- the duplicate "Stmt" collapses to one entry.
    assert!(fps.contains("(Block Stmt Stmt)"));
    assert!(fps.contains("Stmt"));
    assert_eq!(fps.len(), 2);
}
```

## Naming Conventions

- Test names are full sentences describing the behavior:
  `reports_cross_file_matches_with_renamed_locals`,
  `rejects_unknown_format_value`, `negative_int_clamps_to_zero`.
- Unit tests live in `#[cfg(test)] mod tests` inside the module under test.
- Property tests can sit in a sibling `#[cfg(test)] mod prop_tests` block.
- Integration tests live in `tests/cli_integration.rs`.
- Temp-dir labels are short and describe the scenario: `TempDir::new("renamed")`.

## What "Done" Looks Like

- [ ] The behavior is covered by a test that failed before the change (Red).
- [ ] The implementation returns an errors-as-value type, not `Result<String>`
      with `.context`; no panic on any expected path.
- [ ] Output is asserted with plain `assert_eq!` / `assert!` on normalized
      values (no snapshots).
- [ ] Normalizer / Jaccard behavior has at least one proptest invariant.
- [ ] Empty-input and malformed-input cases assert no panic.
- [ ] End-to-end behavior, if observable, is covered in `tests/cli_integration.rs`.
- [ ] `cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test`
      all pass (this is the CI gate).

## Never Do This

```rust
// [FAIL] anyhow / .context error style -- dry4ts uses errors-as-value enums.
fn scan(path: &str) -> anyhow::Result<String> {
    let text = std::fs::read_to_string(path).context("read failed")?; // wrong
    Ok(text)
}

// [FAIL] thrown / panicking failure on an expected path.
fn parse_threshold(s: &str) -> f64 {
    s.parse().unwrap() // a bad CLI value must be ParseResult::Error, not a panic
}

// [FAIL] snapshot assertions -- there is no insta / snapshot tooling here.
// assert_snapshot!(output);  // use assert_eq! on the normalized string instead

// [FAIL] a single hand-picked example where a property is the real contract.
#[test]
fn jaccard_works() {
    assert_eq!(jaccard(&a, &b), 0.5); // one case; add proptest for the invariant
}

// [FAIL] boolean flags for a closed set of states.
struct Out { is_json: bool, is_text: bool } // use the Format enum instead
```
