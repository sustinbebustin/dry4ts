---
name: design-patterns
description: Rust design patterns for dry4ts. Newtype, Builder, State Machine, RAII, Strategy/enum-dispatch, Extension Trait. Applied to the parser/normalizer/finder modules. Use when designing new modules or refactoring existing ones.
triggers:
  - "design pattern"
  - "how to structure"
  - "best pattern for"
  - "refactor to pattern"
allowed-tools:
  - Read
  - Grep
  - Glob
effort: medium
tags: [rust, design-patterns, architecture, newtype, builder, dry4ts]
---

# dry4ts Rust Design Patterns

Patterns that apply to dry4ts's pipeline modules: argv parsing (`options.rs`), AST
normalization (`normalizer.rs`, `normalized_node.rs`), the scan/compare finder
(`duplicate_finder.rs`), and output rendering (`format.rs`). The source tree is
flat -- one module per domain type, no nested command tree. Several of these
patterns are already in the codebase; the examples below point at the real ones.

dry4ts conventions these examples follow:

- Errors as values via enums (`ParseResult`, `FindResult`, `ScanFileResult`),
  never `anyhow`/`.context()?`, never a panic on an expected failure path.
- Make illegal states unrepresentable -- `Format` is an enum so an unknown format
  cannot exist past the parse boundary.
- No regex (it is AST-based via `oxc`), no async (single-threaded blocking).

## Pattern 1: Newtype (Type Safety)

Use when: a primitive carries an invariant you want enforced at the boundary -- a
threshold in `[0.0, 1.0]`, a non-empty fingerprint, a 1-based line number. Wrap
it, validate at construction, and return the failure as a value.

```rust
// Without Newtype -- any f64 flows in, invalid scores surface late.
fn report(threshold: f64) { ... }
report(1.7);  // accepted, then quietly skews every comparison

// With Newtype -- the invariant is checked once, at the edge.
/// A Jaccard threshold constrained to [0.0, 1.0].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Threshold(f64);

impl Threshold {
    /// Errors are returned as values (a user-facing message), not thrown.
    pub fn new(value: f64) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("threshold must be in 0.0..=1.0, got {value}"));
        }
        Ok(Self(value))
    }

    pub fn get(self) -> f64 {
        self.0
    }
}
```

For a structured error type, define a `thiserror` enum instead of a `String`:

```rust
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum ThresholdError {
    #[error("threshold must be in 0.0..=1.0, got {0}")]
    OutOfRange(f64),
}

impl Threshold {
    pub fn new(value: f64) -> Result<Self, ThresholdError> {
        if (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(ThresholdError::OutOfRange(value))
        }
    }
}
```

NOTE: dry4ts never spawns shells or runs user commands -- it only reads files. So a
Newtype here is about domain invariants (range, non-empty), not shell-metacharacter
sanitization. Do not add that kind of validation.

## Pattern 2: Builder / Accumulator (Assembling Options)

Use when: a struct has several fields with defaults that get filled in
incrementally. `options.rs` already does this with an internal `Accumulator`: it
seeds the contract-pinned defaults (threshold 0.82, min-lines 4, min-nodes 20,
format text), mutates fields as argv is walked, then produces a validated
`Options` at the end.

```rust
// options.rs -- the accumulator threads defaults while parsing argv.
struct Accumulator {
    paths: Vec<String>,
    threshold: f64,
    min_lines: usize,
    min_nodes: usize,
    format: Format,
}

// Each value option mutates the accumulator and returns an error as a value
// (Some(message)) on bad input rather than throwing.
fn apply_value_option(acc: &mut Accumulator, arg: &str, value: &str) -> Option<String> {
    match arg {
        "--threshold" => match parse_go_float(value) {
            Some(n) => { acc.threshold = n; None }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        // ...
        _ => Some(format!("unknown option: {arg}")),
    }
}
```

A fluent builder is the same idea for a struct you construct in test or library
code. Reach for it when there are 4+ optional fields; for `Location`'s three
obvious fields a plain `Location::new(file, start, end)` is clearer.

```rust
// Useful for assembling Options in a test without positional-arg confusion.
impl Options {
    pub fn threshold(mut self, n: f64) -> Self { self.threshold = n; self }
    pub fn min_nodes(mut self, n: usize) -> Self { self.min_nodes = n; self }
    pub fn format(mut self, f: Format) -> Self { self.format = f; self }
}

let options = Options::defaults().threshold(0.9).min_nodes(30).format(Format::Json);
```

When NOT to use a builder: a 1-3 field struct with obvious meaning. Over-engineering
for the simple case.

## Pattern 3: State Machine (Phased Walks)

Use when: a left-to-right pass has distinct phases where context changes behavior.
`Options::parse` is a small one -- it walks argv with an index, and an arg means
different things depending on whether the previous arg was a value option. AST
normalization is the larger one: enter a node, recurse into children, erase
identifiers/literals, emit a kind tag, exit.

```rust
// options.rs -- index-driven walk. Value options consume the *next* arg, so the
// loop advances by two; everything else advances by one. State is the cursor `i`
// plus the accumulator built so far.
let mut i = 0;
while i < args.len() {
    let arg = &args[i];
    if is_value_option(arg) {
        let Some(value) = args.get(i + 1) else {
            return ParseResult::Error(format!("missing value for {arg}"));
        };
        i += 2;
        if let Some(error) = apply_value_option(&mut acc, arg, value) {
            return ParseResult::Error(error);
        }
        continue;
    }
    if arg.starts_with("--") {
        return ParseResult::Error(format!("unknown option: {arg}"));
    }
    acc.paths.push(arg.clone());
    i += 1;
}
```

For the normalization walk, the phases live in the `Visit` impl in
`normalizer.rs`: enter (push a kind tag), descend (recurse over children, dropping
names and literal values), exit (pop). Keep the per-node decision explicit rather
than smearing it across nested `if/else`.

## Pattern 4: RAII (Scoped Cleanup)

Use when: a resource must be released when it goes out of scope. dry4ts is a
read-only scanner, so production code holds no long-lived resources worth wrapping.
Where RAII earns its keep is the test fixtures: both `duplicate_finder.rs` tests
and `tests/cli_integration.rs` define a `TempDir` whose `Drop` removes the scratch
directory, so a failing assertion never leaves files behind.

```rust
// tests/cli_integration.rs -- temp-dir fixture with Drop-based cleanup.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!("dry4ts-it-{label}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path.join(name), text).expect("write source file");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best-effort: a cleanup failure must not mask the test's own outcome.
        let _ = fs::remove_dir_all(&self.path);
    }
}
```

NOTE: cleanup in `Drop` is best-effort (`let _ = ...`) on purpose -- the test's
real assertion, not the teardown, decides pass/fail.

## Pattern 5: Strategy via enum dispatch (Output Format)

Use when: one operation has a fixed, known set of variants chosen at runtime.
dry4ts's real example is the `Format` enum and the `match` in `cli.rs` that picks
the renderer. The variants are closed and small, so an enum (not a trait object)
is the right tool: illegal formats are rejected at the parse boundary, and the
`match` is exhaustive.

```rust
// options.rs -- the closed set of formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

// cli.rs -- dispatch to the matching renderer. Exhaustive: adding a variant is a
// compile error until every match arm handles it.
let output = match options.format {
    Format::Json => format::json(&candidates),
    Format::Text => format::text(&candidates),
};
```

Adding a third format (say `Format::Sarif`) means: add the variant, accept it in
`apply_value_option`, and add one arm here. The compiler enforces that you do not
forget the arm. That is the payoff of a closed enum over open trait-object
dispatch.

## Pattern 6: Extension Trait (Methods on Borrowed Types)

Use when: you want ergonomic helpers on a type. dry4ts attaches its node helpers
directly to the owned `NormalizedNode` (its primary type), which is the simplest
form -- inherent methods, not a trait.

```rust
// normalized_node.rs -- domain logic lives on the primary type.
impl NormalizedNode {
    /// 1 + the node count of every child (marker leaves included).
    pub fn node_count(&self) -> usize {
        1 + self.children.iter().map(NormalizedNode::node_count).sum::<usize>()
    }

    /// S-expression: a leaf serializes to the bare kind; a parent to
    /// `(kind child1 ...)`.
    pub fn fingerprint(&self) -> String {
        if self.children.is_empty() {
            return self.kind.clone();
        }
        let mut out = format!("({}", self.kind);
        for child in &self.children {
            out.push(' ');
            out.push_str(&child.fingerprint());
        }
        out.push(')');
        out
    }
}
```

A standalone extension trait is only warranted when you need methods on a type you
do not own (e.g. `&[NormalizedNode]`). Even then, prefer a free function in the
relevant module unless the method-call syntax genuinely reads better.

```rust
// Only if call-site ergonomics justify it -- e.g. fingerprints over a slice.
pub trait NodeSliceExt {
    fn total_nodes(&self) -> usize;
}

impl NodeSliceExt for [NormalizedNode] {
    fn total_nodes(&self) -> usize {
        self.iter().map(NormalizedNode::node_count).sum()
    }
}
```

## Pattern Selection Guide

| Situation | Pattern | Avoid |
|-----------|---------|-------|
| Primitive with an invariant (threshold range, non-empty fingerprint) | Newtype + validating constructor | Raw `f64` / `String` everywhere |
| 4+ optional fields with defaults | Builder / Accumulator (`options.rs`) | Long positional constructor |
| Phased left-to-right walk (argv, AST traversal) | State machine (explicit cursor/visitor) | Nested `if/else` soup |
| Resource (temp dir) needing cleanup | RAII via `Drop` | Manual teardown at every return |
| Closed set of runtime variants (output format) | Enum + exhaustive `match` | Open trait-object dispatch |
| Helpers on the primary type | Inherent methods (`impl NormalizedNode`) | A trait you do not need |

## Anti-Patterns in dry4ts Context

```rust
// [FAIL] Trait-object dispatch layer over the flat modules. The pipeline is a
// straight-line function call chain (parse -> walk -> normalize -> compare ->
// render); a registry of Box<dyn Stage> buys nothing but indirection.
trait PipelineStage { fn run(&self, input: &str) -> Box<dyn Stage>; }

// [DONE] Plain functions and an exhaustive match in cli.rs -- easy to trace.
let result = duplicate_finder::find_duplicates(&options);
```

```rust
// [FAIL] Throwing / anyhow on an expected failure path.
let source = fs::read_to_string(path).context("read failed")?;  // not our style

// [DONE] Errors as values -- the finder already returns ScanFileResult/FindResult.
match fs::read_to_string(path) {
    Ok(source) => ScanFileResult::Ok(scan(&source)),
    Err(e) => ScanFileResult::ReadError { file: path.to_string(), message: e.to_string() },
}
```

```rust
// [FAIL] async "future-proofing". dry4ts is single-threaded blocking by design;
// async adds startup cost and a runtime for no benefit on a read-only scan.
async fn find_duplicates(options: &Options) -> FindResult { ... }

// [DONE] Synchronous.
pub fn find_duplicates(options: &Options) -> FindResult { ... }
```

```rust
// [FAIL] A boolean flag where the state is really a closed enum.
struct Config { is_json: bool, is_text: bool }  // both true? neither?

// [DONE] One enum; illegal combinations cannot be represented.
struct Config { format: Format }
```

Verification after any change: `cargo fmt --check`, `cargo clippy --all-targets --
-D warnings`, `cargo test`. Property tests use `proptest` (a dev-dependency); unit
tests are `#[cfg(test)] mod tests` in each module, integration tests live in
`tests/cli_integration.rs`. There is no snapshot framework and no captured-output
fixtures -- fixtures are inline TS source strings or temp-dir files.
