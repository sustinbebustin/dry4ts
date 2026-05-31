---
name: security-guardian
description: Security review for dry4ts - parsing untrusted TS without panicking, directory-walk path handling, and resource bounds on pathological inputs.
allowed-tools: Read Grep Glob Bash
---

# Security Guardian

Security analysis for dry4ts. dry4ts reads third-party TypeScript/TSX files off disk and
fingerprints their structure. It never spawns a shell and never executes the code it reads,
so the classic CLI threat (command injection) does not apply. The real surface is narrow and
concrete: ingesting hostile source without crashing, walking directory trees safely, and
staying within sane resource bounds on adversarial repositories.

## When to Use

- After changes to `duplicate_finder.rs` (the walk + parse path), `normalizer.rs`, or
  `normalized_node.rs`.
- Before a release.
- Whenever code starts slicing strings/bytes by index, unwrapping a fallible result, or
  introducing an unbounded loop or allocation over input-derived data.

## Threat Model

dry4ts has three real surfaces. Everything is read-only and single-threaded.

| Surface | Severity | Impact | Mitigation |
|---------|----------|--------|------------|
| Parsing hostile TS/TSX | [HIGH] | panic -> process abort, no output | honor `parsed.panicked`, no unwrap on parser output, bounds-check before slicing |
| Directory-walk path handling | [MEDIUM] | symlink loop hang, escape outside roots, non-UTF8 path mishandling | bounded/iterative walk, skip non-files, lossy path handling already in place |
| Resource bounds | [MEDIUM] | DoS via huge file or O(n^2) candidate blowup | min-lines / min-nodes guards, cap pathological input |

NOTE: There is no untrusted command, no shell, no hook, and no network. If a review finds
itself reasoning about argument escaping or process spawning, it has wandered off dry4ts's
actual surface.

## Surface 1: Parsing Hostile TS/TSX

dry4ts feeds arbitrary file contents to the oxc parser. The parser must never take the
process down, and downstream normalization must never panic on whatever AST shape comes back.

### Honor the parser's failure signal

`scan_file` in `src/duplicate_finder.rs` already models this correctly: a parser that cannot
build an AST sets `parsed.panicked`, and that is mapped to a tolerated `Unparseable` value
(skipped with a stderr warning), distinct from a true IO failure (`ReadError`, which aborts
with exit 1). Preserve that split. Do not treat unparseable content as fatal, and do not let
a parser result flow downstream when `panicked` is set.

```rust
// [DONE] Correct: inspect panicked, return a value, never unwrap the AST blindly.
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
```

```rust
// [FAIL] Wrong: walking a possibly-incomplete AST as if it always built.
let parsed = Parser::new(&allocator, &text, source_type).parse();
let mut visitor = NormalizerVisitor::new();
visitor.visit_program(&parsed.program); // may visit a partial tree from broken input
```

### No unchecked slicing on input-derived offsets

Byte offsets come from the parser/span machinery, not from a trusted constant. Index a `&str`
or `&[u8]` only after a bounds check, or use a checked accessor. An out-of-range slice panics,
which on hostile input is a denial of service.

```rust
// [FAIL] Wrong: a crafted span makes start..end land outside the source.
let snippet = &source[start..end];

// [DONE] Correct: bounds-checked accessor returns None instead of panicking.
let Some(snippet) = source.get(start..end) else {
    return ScanFileResult::Unparseable {
        file: file.to_string(),
        message: "span out of range".to_string(),
    };
};
```

NOTE: `line_for_offset` uses `partition_point`, which is total and cannot panic on any offset.
Prefer that shape - operations that are total over their input domain - over manual indexing.

### Errors as values, not panics or anyhow

Expected failures are enum variants. dry4ts uses `thiserror` and plain enums
(`FindResult`, `ScanFileResult`, `FilesResult`, `ParseResult`) - not `anyhow`, not
`.context()?`, not `bail!`. Add a new variant rather than reaching for a panic or a thrown
error on any path that hostile input can reach.

```rust
// [DONE] Correct: a new expected-failure variant, surfaced by the caller.
enum ScanFileResult {
    Ok(Vec<Entry>),
    ReadError { file: String, message: String },
    Unparseable { file: String, message: String },
}

// [FAIL] Wrong: panicking on a value-bearing failure path.
let entries = scan(file).expect("scan must succeed"); // aborts on crafted input
```

## Surface 2: Directory-Walk Path Handling

`files_for_paths` and `walk_directory` in `src/duplicate_finder.rs` resolve user-supplied
paths into a sorted, deduped file list. The walk reads directory entries; it never opens
anything outside what the entries point to.

- **Symlink loops / very deep trees.** `walk_directory` recurses on `file_type.is_dir()`.
  A symlinked directory cycle or a pathologically deep tree can recurse without bound.
  When touching the walk, prefer following only real directories (a symlink reports as a
  symlink, not a dir, via `fs::symlink_metadata` / `DirEntry::file_type`, which does not
  follow links) and/or cap recursion depth. Today the walk relies on `file_type.is_dir()`
  from `DirEntry::file_type()`, which does not traverse a symlink target - keep it that way.
- **Non-UTF8 paths.** Paths are converted with `to_string_lossy()` before being slashed and
  stored. That is deliberate: a non-UTF8 filename degrades to replacement characters rather
  than panicking. Do not switch to a panicking conversion (`to_str().unwrap()`).
- **Non-files.** The walk explicitly continues past anything that is not a regular file
  (`if !file_type.is_file() { continue; }`). Preserve that guard so a FIFO, device node, or
  socket is never read as source.
- **Un-stat-able / out-of-root paths.** A path that fails `fs::metadata` is skipped silently;
  only directories passed as roots are walked. dry4ts does not chase `..` or absolute paths
  out of a requested root on its own - it only descends into what a root contains.

```rust
// [DONE] Correct: a non-regular-file entry is skipped, not read.
if !file_type.is_file() {
    continue;
}

// [DONE] Correct: lossy conversion keeps a non-UTF8 name from panicking.
let slashed = to_slash(&path.to_string_lossy());
```

## Surface 3: Resource Bounds

The comparison is O(n^2) over candidate entries (`find_duplicates`), and each candidate
carries a `HashSet<String>` of fingerprints. A pathological repository - thousands of tiny
near-duplicate declarations, or one enormous generated file - can drive CPU and memory hard.

- **min-lines / min-nodes are the throttle.** The `min_lines` and `min_nodes` filters in
  `scan_file` discard trivial candidates before they ever reach the O(n^2) loop. They default
  to 4 lines / 20 nodes (`Options::defaults`). Lowering them on a large tree is the realistic
  way to blow up candidate count - recommend keeping them at or above defaults for untrusted
  input, and treat any change that weakens the guard as a resource-safety regression.
- **Single huge file.** `scan_file` reads the whole file into memory with
  `fs::read_to_string`. For untrusted input, consider a size cap before parsing and treat an
  oversized file as `Unparseable` (skip + warn) rather than letting one file dominate memory.

```rust
// [DONE] Pattern: cap oversized input as a value, before parsing.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

if fs::metadata(file).map(|m| m.len()).unwrap_or(0) > MAX_FILE_BYTES {
    return ScanFileResult::Unparseable {
        file: file.to_string(),
        message: "file exceeds size cap; skipped".to_string(),
    };
}
```

## Testing: Malicious Input Must Not Panic

The core regression test is a panic-resistance sweep: feed degenerate inputs through the parse
path and assert the run produces a value (no panic, no abort). Use inline TS strings or temp
files - dry4ts has no captured-output fixtures and no snapshots.

```rust
#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn hostile_inputs_never_panic() {
        let dir = TempDir::new("hostile");
        let inputs: &[&str] = &[
            "",                                    // empty
            "\n\n\n\n",                            // only newlines
            "\u{FFFD}".repeat(1000).as_str(),      // unicode replacement chars
            "export function broken( {\n const x =", // truncated, unparseable
        ];
        for (i, src) in inputs.iter().enumerate() {
            dir.write(&format!("h{i}.ts"), src);
        }
        // A 1MB blob in its own file.
        dir.write("blob.ts", &"a".repeat(1_000_000));

        // Must return a FindResult value, not panic.
        let result = find_duplicates(&dir.options(0.8, 4, 8));
        assert!(matches!(
            result,
            FindResult::Ok(_) | FindResult::ParseError { .. } | FindResult::WalkError { .. }
        ));
    }

    #[test]
    fn binary_bytes_are_tolerated_or_skipped() {
        // Non-UTF8 / binary content read as a source file must not panic;
        // it is either skipped (Unparseable) or produces no candidates.
        let dir = TempDir::new("binary");
        let path = dir.path.join("bin.ts");
        std::fs::write(&path, [0x00u8, 0x01, 0x02, 0xff, 0xfe]).expect("write bytes");
        let result = find_duplicates(&dir.options(0.8, 4, 8));
        assert!(matches!(
            result,
            FindResult::Ok(_) | FindResult::ParseError { .. }
        ));
    }
}
```

Property testing with `proptest` (the project's dev-dependency) is the right tool to broaden
this: generate arbitrary byte strings, write them as `.ts`, and assert `find_duplicates`
returns a `FindResult` variant for every input. The invariant is total: no input panics.

```rust
proptest! {
    #[test]
    fn arbitrary_source_never_panics(src in ".{0,4096}") {
        let dir = TempDir::new("prop");
        dir.write("p.ts", &src);
        let result = find_duplicates(&dir.options(0.82, 4, 20));
        prop_assert!(matches!(
            result,
            FindResult::Ok(_) | FindResult::ParseError { .. } | FindResult::WalkError { .. }
        ));
    }
}
```

## Audit: Find the Panic Vectors

The audit is grep for panic-on-input patterns outside tests, then read each hit and confirm
it cannot be reached by hostile input. dry4ts is AST-based and uses no regex, so there is no
ReDoS surface and nothing to escape.

```bash
# .unwrap() / .expect() outside #[cfg(test)] - candidate panic sites.
grep -rn --include='*.rs' -E '\.unwrap\(\)|\.expect\(' src/

# panic!/unreachable!/todo! in production code.
grep -rn --include='*.rs' -E 'panic!|unreachable!|todo!|unimplemented!' src/

# Index/slice expressions that can panic out of bounds (review each by hand).
grep -rn --include='*.rs' -E '\[[a-z_]+\.\.|\[[0-9]+\]' src/

# Unbounded recursion / collection growth driven by input.
grep -rn --include='*.rs' 'walk_directory' src/
```

For each hit, confirm it is either inside a `#[cfg(test)]` block (acceptable - test setup may
`expect`) or provably unreachable on input-derived values. A surviving `.unwrap()` on a
parser result, a span offset, or a directory entry is a finding.

## Dependency CVE Scanning

dry4ts ships as a Rust binary distributed through npm (the `dry4ts` launcher plus the
`@dry4ts/<platform>` binary packages). Its dependency tree - oxc parser crates, `serde`,
`thiserror` - is the one place a known CVE can land without any code change here.

```bash
# Known-vulnerability scan against the lockfile.
cargo install cargo-audit
cargo audit

# Policy enforcement (advisories, license, duplicate/yanked crates).
cargo install cargo-deny
cargo deny check advisories
```

Run these before a release and whenever bumping `oxc_*` or `serde`. A new advisory against a
parser crate is the most likely route to a real vulnerability in this codebase.

## Incident Response

If a panic or resource issue is found:

1. **Reproduce.** Capture the exact input file or generated bytes as a failing test
   (inline string or temp file) that panics or blows up today.
2. **Classify.** [HIGH] = panic / process abort on input; [MEDIUM] = unbounded resource use;
   note which surface (parse / walk / bounds).
3. **Fix as a value.** Convert the panic into an enum variant (`Unparseable`, `ReadError`,
   `WalkError`) or add a bounds/size guard. Never silence with `unwrap`.
4. **Regression-test.** The captured input must now return a `FindResult` variant, not panic.
   Add a `proptest` case if the class of input is broad.
5. **Verify.** `cargo fmt --check` ; `cargo clippy --all-targets -- -D warnings` ;
   `cargo test`.
6. **Release.** Patch version bump; if a dependency advisory drove it, note the bumped crate.

### Example advisory

```markdown
## Security Advisory: panic on crafted TS input in dry4ts 0.1.0

Severity: [HIGH]
Affected: 0.1.0
Fixed in: 0.1.1

Description:
dry4ts 0.1.0 panics (aborting the scan with no output) when normalizing a
declaration whose parser-reported span lands outside the source bytes. A
hostile .ts file in a scanned tree can therefore deny service to the run.

Impact:
Denial of service. No code execution: dry4ts only reads files, never runs them.

Fix:
Span access is now bounds-checked; an out-of-range span is reported as an
Unparseable file (skipped with a stderr warning) instead of panicking.
Upgrade to 0.1.1. Workaround: exclude the offending file from the scan roots.
```

```markdown
## Security Advisory: unbounded memory on a pathological tree in dry4ts 0.1.0

Severity: [MEDIUM]
Affected: 0.1.0
Fixed in: 0.1.1

Description:
A tree containing many thousands of tiny near-duplicate declarations drives the
O(n^2) comparison and per-candidate fingerprint sets into excessive memory and
CPU when min-lines / min-nodes are set below the defaults.

Impact:
Denial of service on a crafted repository.

Fix:
Document and recommend keeping --min-lines / --min-nodes at or above defaults
(4 / 20) for untrusted input; add a per-file size cap that skips oversized files.
```

## Tooling Reference

- `cargo audit` - dependency CVE scanning.
- `cargo deny check advisories` - dependency advisory / policy enforcement.
- `cargo clippy --all-targets -- -D warnings` - catches many unchecked-index and
  unwrap-on-fallible patterns at lint time.
- `proptest` - property tests for the "no input panics" invariant.
