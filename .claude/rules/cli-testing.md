# Testing Strategy

Testing rules for dry4ts, the structural duplicate-code finder for TypeScript and TSX.

dry4ts has three test layers:

- Unit tests co-located in each `src` module as `#[cfg(test)] mod tests`.
- Property tests with `proptest` for the structural invariants that must hold for all inputs.
- Integration tests in `tests/cli_integration.rs` that drive the public library surface over temp-dir fixtures.

Fixtures are inline TypeScript/TSX source strings (or files written into a temp dir), never captured command output. dry4ts only reads files; it never spawns shells or wraps other commands, so there is no shell-escaping or command-output layer to test.

## Unit Tests (Co-located) [CRITICAL]

Triggers: any change to a `src` module's behavior.

Every module carries its own `#[cfg(test)] mod tests` block. Test the module's public surface directly with small, readable fixtures. Errors are values (enums), so assert on the variant, not on a panic.

Module -> what its unit tests pin:

- `candidate.rs` -> `Candidate::compare` ordering (score DESC, then file/line tie-breaks; non-finite scores via `total_cmp`).
- `config.rs` -> `.dry4tsrc.json` parsing (valid / malformed / unknown-key / fractional int), `deny_unknown_fields`, and `Config::load` discovery (walk-up, explicit, disabled).
- `duplicate_finder.rs` -> end-to-end `find_duplicates` over temp dirs, the `ignore`-crate walk (built-in dir prune, file-level exclude via `**/*.test.ts`, per-target rooting, explicit-file bypass, malformed-glob rejection), line mapping, and the `FindResult` / `ScanFileResult` variants.
- `format.rs` -> text and JSON rendering, two-decimal rounding, the empty-case forms.
- `normalizer.rs` -> AST normalization, candidate-root collection, fingerprint shape.
- `normalized_node.rs` -> `node_count`, `fingerprint` S-expressions, `fingerprints` dedup.
- `options.rs` -> argv parsing (`parse_cli` -> `CliResult`), the `resolve` precedence merge (CLI > config > defaults, per field; ignore layering), and `Options::parse` -> `ParseResult::{Ok, Help, Error}`.
- `location.rs` -> `line_range` rendering and `overlaps`.

Example: assert on the result variant, never on a panic.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rejects_unknown_format_value() {
        assert_eq!(
            Options::parse(&args(&["--format", "yaml"])),
            ParseResult::Error("unknown format: yaml".to_string())
        );
    }
}
```

For `duplicate_finder.rs`, fixtures are inline TS written into a self-cleaning temp dir (the `TempDir` helper in that module's tests), then scanned through `find_duplicates`. Prefer realistic declarations (a function or method with a loop and a branch) over one-liners, because the min-lines / min-nodes filters discard trivial snippets.

```rust
#[test]
fn reports_cross_file_matches_with_renamed_locals() {
    let dir = TempDir::new("renamed");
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
    assert_eq!(candidates[0].left.file, left);
    assert_eq!(candidates[0].right.file, right);
}
```

## Property Tests (proptest) [CRITICAL]

Triggers: any change to normalization, fingerprinting, similarity, sorting, or argv parsing.

`proptest` is a dev-dependency. Use it for invariants that must hold across all inputs, not just the hand-picked cases unit tests cover. Put property tests in a `mod properties` inside the module's test module so they share its helpers, and use `prop_assert!` / `prop_assert_eq!` (not `assert!`) so shrinking reports the minimal failing case.

A reusable `identifier()` strategy (a safe base name plus a numeric suffix) generates valid, non-reserved names for renaming properties.

```rust
fn identifier() -> impl Strategy<Value = String> {
    let bases = prop::sample::select(vec![
        "foo", "bar", "baz", "item", "value", "node", "acc", "tmp",
    ]);
    (bases, 0u32..9999).prop_map(|(base, n)| format!("{base}{n}"))
}
```

Invariants worth a property test:

- Normalizer determinism: the same source normalizes to the same tree and the same fingerprint set every time. Identifier and literal renaming must not change the fingerprints, since the normalizer erases names and literal values.

```rust
proptest! {
    #[test]
    fn fingerprints_invariant_under_renaming(
        fn1 in identifier(), p1 in identifier(),
        fn2 in identifier(), p2 in identifier(),
    ) {
        let body = |f: &str, p: &str| format!(
            "function {f}({p}: number[]): number[] {{\n  const result: number[] = [];\n  for (const value of {p}) {{\n    if (value > 0) {{\n      result.push(value + 1);\n    }}\n  }}\n  return result;\n}}"
        );
        prop_assert_eq!(fingerprints(&body(&fn1, &p1)), fingerprints(&body(&fn2, &p2)));
    }
}
```

- Jaccard bounds and symmetry: similarity always lands in `[0.0, 1.0]`, and `compare(a, b) == compare(b, a)`.

```rust
proptest! {
    #[test]
    fn jaccard_is_bounded_and_symmetric(a in identifier(), b in identifier(), c in identifier(), d in identifier()) {
        let left = fingerprints(&format!("function {a}({b}: number): number {{ return {b} + 1; }}"));
        let right = fingerprints(&format!("function {c}({d}: number): number {{ return {d} + 2; }}"));
        let ab = jaccard(&left, &right);
        let ba = jaccard(&right, &left);
        prop_assert!((0.0..=1.0).contains(&ab));
        prop_assert!((ab - ba).abs() < 1e-12);
    }
}
```

- Options round-trip: any `Options` produced by `Options::parse` re-parses to the same value when rendered back to argv; every `Format` variant survives a `--format <name>` round-trip.

- Location symmetry: `Location::overlaps(a, b) == Location::overlaps(b, a)` for any two locations.

```rust
proptest! {
    #[test]
    fn overlaps_is_symmetric(a1 in 1u32..1000, a2 in 1u32..1000, b1 in 1u32..1000, b2 in 1u32..1000) {
        let a = Location::new("x.ts".to_string(), a1.min(a2), a1.max(a2));
        let b = Location::new("x.ts".to_string(), b1.min(b2), b1.max(b2));
        prop_assert_eq!(Location::overlaps(&a, &b), Location::overlaps(&b, &a));
    }
}
```

## Integration Tests (`tests/cli_integration.rs`) [IMPORTANT]

Triggers: changes to CLI dispatch, exit codes, output format, or path resolution.

Integration tests exercise dry4ts through its public library surface: `cli::run` for exit codes, and `duplicate_finder::find_duplicates` + `format::{text, json}` for the scan-and-render path. They write inline TS into a self-cleaning temp dir and assert on the exit code and the output shape.

Exit-code contract (see `cli::run`): parse error -> 2, help -> 0, successful scan -> 0, find/parse/walk error -> 1.

```rust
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
    dir.write("only.ts", "export const x = 1;\n");
    assert_eq!(dry4ts::cli::run(vec![dir.path.to_string_lossy().to_string()]), 0);
}
```

Assert on output shape rather than an exact byte-for-byte dump: text starts with `DUPLICATE score=` and ends with a newline; JSON parses and carries the expected snake_case keys; the empty case renders `No duplicate candidates found.\n` (text) and `{\n  "candidates": null\n}\n` (JSON).

```rust
#[test]
fn empty_result_renders_text_and_json_empty_forms() {
    let dir = TempDir::new("empty-render");
    dir.write("only.ts", "export const x = 1;\n");
    let candidates = expect_ok(duplicate_finder::find_duplicates(&dir.options(0.82, 4, 20, Format::Text)));
    assert_eq!(format::text(&candidates), "No duplicate candidates found.\n");
    assert_eq!(format::json(&candidates), "{\n  \"candidates\": null\n}\n");
}
```

Cover at least: a matching pair rendered as both text and JSON, the empty-dir / no-match case, the parse-error exit code, TSX scanning, and the intra-file overlap guard (a class against its own nested method must not self-match).

## Edge Cases and Robustness [IMPORTANT]

Triggers: parser-handling changes, path-walk changes, large-input concerns.

dry4ts's real threat surface is reading untrusted TypeScript and walking directories, not shell input. Cover these explicitly:

- Malformed TS must not panic. A file the parser cannot build an AST from is mapped to `ScanFileResult::Unparseable`, which the finder skips with a stderr warning and continues. A true IO failure (unreadable file, unsupported extension) is `ScanFileResult::ReadError`, surfaced as `FindResult::ParseError { file, message }` and exit 1. Test both, and confirm a good pair still matches when an unparseable file sits alongside it.

```rust
#[test]
fn skips_unparseable_files_and_continues_the_scan() {
    let dir = TempDir::new("unparseable");
    dir.write("broken.ts", "export function broken( {\n  const x =\n");
    // ... plus two good files that match ...
    let candidates = expect_ok(find_duplicates(&dir.options(0.8, 4, 8)));
    assert_eq!(candidates.len(), 1, "candidates: {candidates:?}");
}
```

- Empty input: an empty file or a directory with no source files yields `FindResult::Ok(vec![])` and the empty-render forms above.

- Unicode identifiers: source with non-ASCII identifiers (e.g. `function 合計(...) { ... }`) parses and normalizes without panicking; because names are erased, the fingerprints match the ASCII-named structural twin.

- Large and deeply nested input: scanning is `O(n^2)` over candidate entries and recursion in the normalizer and walker tracks AST/directory depth. Add a test (or a `#[ignore]`-marked stress test run on demand) that scans a generated file with many declarations or deep nesting and asserts it completes and does not panic.

- Directory-walk path handling: paths that fail to stat are skipped silently; `.git`, `node_modules`, and `dist` are not descended; output paths are forward-slash-normalized regardless of OS. Test each with temp-dir layouts.

```rust
#[test]
fn skips_node_modules_dist_and_git_directories() {
    let dir = TempDir::new("walk");
    let a = dir.write("a.ts", "export const a = 1;\n");
    for skip in [".git", "node_modules", "dist"] {
        dir.write(&format!("{skip}/b.ts"), "export const b = 2;\n");
    }
    let FilesResult::Ok(files) = files_for_paths(&[dir.path.to_string_lossy().to_string()]) else {
        panic!("expected ok files");
    };
    assert_eq!(files, vec![a]);
}
```

## CI

CI runs three gates; run all three locally before pushing:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test` runs the co-located unit tests, the proptest properties, and `tests/cli_integration.rs` together.

## Fixture Principle

Use representative TS/TSX source over trivial synthetic snippets. The min-lines and min-nodes filters discard tiny declarations, so a fixture should look like real code worth deduplicating: a function or method with a loop and a branch, a small React component for TSX. Two structurally identical declarations with different identifiers are the canonical positive fixture; the same structure with a genuinely different body is the canonical negative.

NOTE: a fingerprint set is derived purely from structure (kind tags plus sorted operator/modifier markers), so renaming identifiers or changing literal values in a fixture must not change which pairs match. If it does, the normalizer changed -> add a determinism property before tightening the threshold.

## Benchmarks and Measurement

The benchmark suite lives in `benches/` (`pipeline`, `normalize`, `jaccard`),
all built on the shared `testgen` corpus generators. Reproduction commands are
below; criterion writes its baseline data under `target/criterion/`.

### Infrastructure facts

- The shared deterministic test generator lives in `pub mod testgen` (i.e.
  `src/testgen.rs`, declared `pub` in `src/lib.rs`), NOT behind `#[cfg(test)]`.
  This is intentional: criterion bench binaries are separate compilation units and
  cannot see `#[cfg(test)]` items; making the module fully public is the only way
  bench targets can call the corpus generators.
- Benches are compiled and linted by `cargo clippy --all-targets -- -D warnings`.
  Any clippy warning in a bench file fails the CI gate. Keep bench files
  warning-clean, including unused-import and dead-code lints.
- The peak-memory test is feature-gated behind the `count-alloc` feature and
  marked `#[ignore]`. Stress tests are also `#[ignore]`. Neither runs under the
  plain `cargo test` CI gate. They are on-demand only.

### Commands

Run the criterion benchmarks (reduced sampling, under two minutes):

```bash
cargo bench --bench pipeline  -- --warm-up-time 1 --measurement-time 2
cargo bench --bench normalize -- --warm-up-time 1 --measurement-time 2
cargo bench --bench jaccard   -- --warm-up-time 1 --measurement-time 2
```

Run the peak-RSS and stress tests on demand:

```bash
cargo test --features count-alloc -- --ignored peak_rss --nocapture
```

Plain `cargo test` (the CI gate) does NOT run harness=false bench targets. Never
add `--benches` to the CI test step.

## Anti-Patterns

[FAIL] Asserting a panic for malformed input.

```rust
// WRONG: dry4ts returns errors as values; malformed TS is skipped, not panicked.
let result = std::panic::catch_unwind(|| scan_file(&file, &options));
assert!(result.is_err());
```

[DONE] Assert on the result variant.

```rust
// RIGHT
assert!(matches!(scan_file(&file, &options), ScanFileResult::Unparseable { .. }));
```

[FAIL] One-liner fixtures that the filters discard.

```rust
// WRONG: a single short line is below min-lines/min-nodes, so it never becomes a candidate.
dir.write("a.ts", "export const a = 1;\n");
dir.write("b.ts", "export const b = 2;\n");
```

[DONE] Realistic declarations sized above the filters.

```rust
// RIGHT: a multi-line function with a loop and a branch clears min-lines/min-nodes.
dir.write("a.ts", "export function pick(xs: T[]): T[] {\n  const out: T[] = [];\n  for (const x of xs) {\n    if (x.ok) out.push(x);\n  }\n  return out;\n}\n");
```

[FAIL] Comparing exact whole-document output where shape is what matters.

```rust
// WRONG: brittle against incidental formatting; pins more than the contract.
assert_eq!(format::text(&candidates), "DUPLICATE score=0.88\n  a.ts:1-9\n  b.ts:1-9\n");
```

[DONE] Assert on the parts of the shape the contract guarantees.

```rust
// RIGHT
let text = format::text(&candidates);
assert!(text.starts_with("DUPLICATE score="));
assert!(text.ends_with('\n'));
```

[FAIL] A single hand-picked case where an invariant should hold for all inputs.

```rust
// WRONG: one example does not establish symmetry.
assert_eq!(Location::overlaps(&a, &b), Location::overlaps(&b, &a));
```

[DONE] A proptest property over generated inputs (see the Location symmetry property above).
