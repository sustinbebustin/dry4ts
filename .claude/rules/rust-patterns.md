# Rust Patterns — dry4ts Development Rules

dry4ts-specific Rust idioms and constraints. Applied to all code in this repository.

dry4ts is a structural duplicate-code finder for TypeScript/TSX. It only reads
files: it parses TS with the oxc parser, normalizes the AST, fingerprints
subtrees, and reports similar declaration pairs. It never spawns shells, never
runs user commands, and never wraps an external tool.

## Non-Negotiable dry4ts Rules

These override general Rust conventions:

1. **No async** — Zero `tokio`, `async-std`, `futures`. dry4ts is single-threaded
   blocking I/O by design. The directory walk uses the `ignore` crate through its
   sequential `Walk` (`WalkBuilder::build`), never `WalkParallel`/`build_parallel`.
   Async buys nothing here and complicates the call graph.
2. **Errors as values** — Expected failures are returned, never thrown. Use the
   domain result enums (`options::ParseResult`/`CliResult`, `config::ConfigResult`,
   `options::resolve`'s `Result<Options, String>`, `duplicate_finder::FindResult`),
   not panics. No `anyhow`, no `.context()?`. `panic!`/`unwrap()`/`expect()` only
   for genuine programming errors that cannot occur on a valid input.
3. **Make illegal states unrepresentable** — Validate at the boundary, then carry
   a type that cannot hold a bad value. `parse_format` rejects an unknown
   `--format` (and the config `format` string) and only ever constructs the
   closed `Format` enum. Argv parses into a partial `CliInput` (`Option` per
   field) and `config::Config` holds pre-validation primitives; the pure
   `resolve` merge is the one place that produces a concrete, validated
   `Options`. Ignore patterns are **exclude-only**: `validate_ignore_pattern`
   rejects a leading `!`, so built-in ignores can never be un-ignored and the
   engine `!`-prefix stays internal to `build_overrides`.
4. **Never panic on untrusted TS** — A malformed or hostile source file must
   surface as `FindResult::ParseError { file, message }`, not a panic. Parsing
   untrusted TS without crashing is part of the threat surface, alongside
   directory-walk path handling and resource use on huge inputs.
5. **Exit codes come from `cli::run`** — `cli::run` returns the process exit code
   for dry4ts's own outcome: 0 success/help, 1 find/parse/walk error, 2 bad
   argument OR config error (malformed/missing config, unknown format, bad ignore
   glob), 3 ran fine but reported duplicates under `--fail-on-found` (opt-in,
   else 0). There is no wrapped command whose exit code is passed through.

## Error Handling — Errors as Values via Enums

Expected failures are data. Each module that can fail defines a result enum and
returns it; the caller matches exhaustively. `thiserror` is available for richer
error types, but the established pattern in these modules is a plain enum carrying
a user-facing `String` message or structured variant fields.

### Parse boundary: `ParseResult`

```rust
// options.rs — argv parsing returns a value, never throws.
pub enum ParseResult {
    Ok(Options),
    Help,
    Error(String),
}

// [DONE] Correct — reject bad input at the boundary, return a typed outcome.
pub fn parse(args: &[String]) -> ParseResult {
    // ...
    if let Some(error) = apply_value_option(&mut acc, arg, value) {
        return ParseResult::Error(error); // e.g. "unknown format: yaml"
    }
    // ...
    ParseResult::Ok(Options { /* validated fields only */ })
}
```

`Format` is a closed enum, so an unknown `--format` value is rejected during
`parse` and the constructed `Options` can never carry an illegal format.

### Scan boundary: `FindResult`

```rust
// duplicate_finder.rs — a scan failure is a value with enough context to act on.
pub enum FindResult {
    Ok(Vec<Candidate>),
    ParseError { file: String, message: String },
    WalkError { message: String },
}
```

```rust
// [FAIL] Wrong — anyhow/context is not dry4ts's style, and a panic on a bad
// file would crash the whole scan instead of reporting the offending file.
fn find_duplicates(options: &Options) -> anyhow::Result<Vec<Candidate>> {
    let src = std::fs::read_to_string(&path).unwrap();      // panics on I/O error
    let parsed = parse(&src).context("parse failed")?;       // wrong error model
    // ...
}
```

```rust
// [DONE] Correct — every failure path is a FindResult variant naming the file.
match parse_file(&file, &src) {
    Ok(roots) => collect(roots),
    Err(message) => return FindResult::ParseError { file, message },
}
```

### The caller matches exhaustively and maps to an exit code

```rust
// cli.rs — the single place that turns outcomes into a process exit code.
pub fn run(args: Vec<String>) -> i32 {
    match Options::parse(&args) {
        ParseResult::Error(message) => {
            eprintln!("{message}\n\n{}", Options::usage());
            2
        }
        ParseResult::Help => {
            println!("{}", Options::usage());
            0
        }
        ParseResult::Ok(options) => match duplicate_finder::find_duplicates(&options) {
            FindResult::ParseError { file, message } => {
                eprintln!("{file}: {message}");
                1
            }
            FindResult::WalkError { message } => {
                eprintln!("{message}");
                1
            }
            FindResult::Ok(candidates) => {
                let output = match options.format {
                    Format::Json => format::json(&candidates),
                    Format::Text => format::text(&candidates),
                };
                print!("{output}");
                0
            }
        },
    }
}
```

NOTE: `unwrap()`/`expect()` are fine inside `#[cfg(test)]` to assert a known-good
shape (e.g. `let ParseResult::Ok(opts) = result else { panic!() };`). They are not
fine on an input path that untrusted TS or argv can reach.

## Ownership — Borrow Over Clone

The normalizer and fingerprinter are the hot paths: they touch every AST node.
Borrow source slices; clone only when you must own the data.

```rust
// [DONE] Prefer borrows when reading source.
fn non_blank_lines<'a>(source: &'a str) -> Vec<&'a str> {
    source.lines().filter(|line| !line.trim().is_empty()).collect()
}

// [DONE] Clone only when the result must outlive the borrow.
fn owned_kinds(nodes: &[NormalizedNode]) -> Vec<String> {
    nodes.iter().map(|n| n.kind.clone()).collect()
}

// [FAIL] Unnecessary clone of the whole source in a hot path.
fn non_blank_lines(source: &str) -> Vec<String> {
    let owned = source.to_string();             // pointless allocation per file
    owned.lines().map(str::to_string).collect() // and again per line
}
```

## Iterators Over Loops

```rust
// [DONE] Iterator chain — idiomatic and allocation-light.
let kinds: Vec<&str> = nodes.iter().map(|n| n.kind.as_str()).collect();

// [FAIL] Manual loop — verbose, mutable accumulator.
let mut kinds = Vec::new();
for n in &nodes {
    kinds.push(n.kind.as_str());
}
```

## String Handling — `&str` In, `String` Out

```rust
// String: owned, heap-allocated
// &str: borrowed slice (prefer in function signatures)
// &String: almost never — use &str instead

fn tag_for(kind: &str) -> String {   // [DONE] &str in, String out
    format!("kind:{kind}")
}

fn tag_for(kind: &String) -> String { // [FAIL] unnecessary &String
    format!("kind:{kind}")
}
```

## Match — Exhaustive and Explicit

```rust
// [DONE] Exhaustive match, every variant handled explicitly.
match find_duplicates(&options) {
    FindResult::Ok(candidates) => emit(&candidates),
    FindResult::ParseError { file, message } => eprintln!("{file}: {message}"),
    FindResult::WalkError { message } => eprintln!("{message}"),
}

// [FAIL] Silent swallow — a real failure vanishes and the scan looks clean.
match find_duplicates(&options) {
    FindResult::Ok(candidates) => emit(&candidates),
    _ => {}
}
```

Prefer matching every variant by name over a catch-all `_`; when a new variant is
added, the compiler then forces you to handle it.

## Type Patterns

### Newtype for validation

Wrap a raw value so an invalid one cannot be constructed. Parse at the boundary,
then carry the newtype.

```rust
// A threshold is a similarity score in 0.0..=1.0. The newtype guarantees any
// Threshold value is in range, so comparison code never re-checks bounds.
pub struct Threshold(f64);

impl Threshold {
    pub fn parse(value: &str) -> Result<Threshold, String> {
        let n: f64 = value
            .parse()
            .map_err(|_| format!("invalid value for --threshold: {value}"))?;
        if (0.0..=1.0).contains(&n) {
            Ok(Threshold(n))
        } else {
            Err(format!("threshold out of range (0.0-1.0): {value}"))
        }
    }

    pub fn value(&self) -> f64 {
        self.0
    }
}
```

The `Format` enum is the same idea taken to its conclusion: an illegal format is
unrepresentable rather than range-checked.

### Builder for many optional fields

Reach for a builder only when a config grows several optional fields. dry4ts's
`Options` is small enough to construct directly via `Options::defaults()` plus the
argv parser; do not add a builder unless the field count genuinely warrants it.

```rust
// Use a builder when a struct accumulates several optional knobs.
pub struct ScanConfig {
    threshold: f64,
    min_lines: usize,
    min_nodes: usize,
}

impl ScanConfig {
    pub fn new() -> Self {
        Self { threshold: 0.82, min_lines: 4, min_nodes: 20 }
    }
    pub fn threshold(mut self, n: f64) -> Self { self.threshold = n; self }
    pub fn min_lines(mut self, n: usize) -> Self { self.min_lines = n; self }
}

// Usage: ScanConfig::new().threshold(0.9).min_lines(8)
```

## Module Structure — Flat, Centered on a Primary Type

The source tree is flat (`src/candidate.rs`, `src/normalized_node.rs`,
`src/location.rs`, `src/options.rs`, `src/config.rs`, `src/normalizer.rs`,
`src/duplicate_finder.rs`, `src/format.rs`, `src/cli.rs`, `src/lib.rs`,
`src/main.rs`). A module centered on a primary domain type exports that type and
attaches its constructors and operations via `impl`, with co-located tests.

```rust
// 1. Module doc — what the primary type is and any boundary invariants.
//! A normalized AST node: a kind tag plus normalized children.

// 2. Imports
use std::collections::HashSet;

// 3. The primary type
pub struct NormalizedNode {
    pub kind: String,
    pub children: Vec<NormalizedNode>,
}

// 4. Constructors and operations attached to the primary type
impl NormalizedNode {
    pub fn new(kind: String, children: Vec<NormalizedNode>) -> Self { /* ... */ }
    pub fn leaf(kind: String) -> Self { /* ... */ }
    pub fn node_count(&self) -> usize { /* ... */ }
    pub fn fingerprint(&self) -> String { /* ... */ }
    pub fn fingerprints(&self) -> HashSet<String> { /* ... */ }
}

// 5. Private helpers, if any

// 6. Tests — always present, co-located.
#[cfg(test)]
mod tests {
    use super::*;
    // unit tests; proptest where structural invariants are worth checking
}
```

`Candidate`, `Location`, and `Options` follow the same shape: `pub struct X` plus
an `impl X` of constructors and ops (e.g. `Candidate::compare`,
`Location::overlaps`, `Options::parse`). When a module accumulates substantial
logic for a different domain type, split it into a sibling module rather than
growing a catch-all.

## Testing

- Plain `#[cfg(test)] mod tests` unit tests co-located in each `src` module.
- Integration tests live in `tests/cli_integration.rs` and drive `cli::run`.
- `proptest` (dev-dependency) is the property-testing tool — use it for the
  normalizer, fingerprinting, similarity, and the argv parser, where structural
  invariants and round-trips are worth checking across many inputs.
- Fixtures are inline TS source strings or temp-dir files, not captured output.
- A failing test that exposes a real bug is acceptable; do not weaken or delete a
  correct test to make the suite pass.

CI runs, and you should run locally before finishing:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Anti-Patterns (dry4ts-Specific)

| Pattern | Problem | Fix |
|---------|---------|-----|
| `panic!`/`unwrap()` on untrusted TS | One bad file crashes the whole scan | Return `FindResult::ParseError { file, message }` |
| `anyhow` + `.context()?` everywhere | Wrong error model for this repo | Return a domain result enum (`ParseResult`/`FindResult`) |
| Bare `String` error where a variant fits | Loses structure the caller needs (which file?) | Add/extend a typed enum variant |
| `tokio::main` / `async fn` | Unneeded complexity, no benefit here | Plain blocking single-threaded code |
| Catch-all `_ => {}` on a result enum | A real failure is swallowed silently | Match every variant; map to output + exit code |
| `source.to_string()` / per-line clone in the normalizer | Extra allocation on the hottest path | Borrow with `&str` / `&[T]` |
| `&String` in a signature | Forces callers to own | Take `&str` |
| Validating a value at every use site | Illegal states stay representable | Validate once at the boundary; carry a newtype/enum |
