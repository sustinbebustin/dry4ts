---
name: code-simplifier
description: Review dry4ts Rust code for idiomatic simplification. Detects over-engineering, unnecessary allocations, verbose patterns. Applies Rust idioms without changing behavior.
triggers:
  - "simplify"
  - "too verbose"
  - "over-engineered"
  - "refactor this"
  - "make this idiomatic"
allowed-tools:
  - Read
  - Grep
  - Glob
  - Edit
effort: low
tags: [rust, simplify, refactor, idioms, dry4ts]
---

# dry4ts Code Simplifier

Review and simplify Rust code in dry4ts while respecting the project's invariants.

dry4ts is a structural duplicate-code finder for TypeScript/TSX. It reads files,
parses them with the oxc parser, normalizes the AST, fingerprints subtrees, and
reports declaration pairs by Jaccard similarity. The modules are flat:
`src/options.rs`, `src/duplicate_finder.rs`, `src/normalizer.rs`,
`src/normalized_node.rs`, `src/candidate.rs`, `src/location.rs`, `src/format.rs`,
`src/cli.rs`, `src/lib.rs`, `src/main.rs`.

## Invariants (never simplify away)

dry4ts handles expected failures as values, not exceptions. Collapsing these
into `bool`/`Option` or a thrown `?` loses information the caller needs to map to
the right exit code and message.

- [CRITICAL] Errors-as-values enums stay enums. `options::ParseResult::{Ok, Help, Error}`,
  `duplicate_finder::FindResult::{Ok, ParseError, WalkError}`, and
  `duplicate_finder::ScanFileResult::{Ok, ReadError, Unparseable}` carry distinct
  outcomes. Do not flatten them into `Option<T>` or `Result<T, String>` that erases a variant.
- [CRITICAL] The `parsed.panicked` guard in `scan_file` stays. After
  `Parser::new(...).parse()`, the `if parsed.panicked { ... }` branch maps
  unparseable content to `ScanFileResult::Unparseable`. Removing it walks a partial AST.
- [CRITICAL] Exit-code mapping derived from result variants stays. The caller turns
  `FindResult::ParseError`/`WalkError` (and `ScanFileResult::ReadError`) into a nonzero
  exit; `Unparseable` is tolerated and the scan continues. Do not collapse to `Ok(())`.
- [IMPORTANT] `#[cfg(test)] mod tests` stays. Never delete a test module to make a
  diff smaller.

## Simplification Patterns

These are genuine idioms and apply directly to dry4ts.

### 1. Iterator chains over manual loops

```rust
// - bad: manual accumulation
let mut sources = Vec::new();
for entry in entries {
    let name = entry.file_name();
    if is_source_file(&name) {
        sources.push(name.to_string());
    }
}

// - good: iterator chain
let sources: Vec<String> = entries
    .filter(|e| is_source_file(&e.file_name()))
    .map(|e| e.file_name().to_string())
    .collect();
```

### 2. String building

```rust
// - bad: verbose push loop
let mut out = String::new();
for (i, line) in lines.iter().enumerate() {
    out.push_str(line);
    if i < lines.len() - 1 {
        out.push('\n');
    }
}

// - good: join
let out = lines.join("\n");
```

### 3. Option/Result chaining

```rust
// - bad: nested match
let ext = match Path::new(path).extension() {
    Some(os) => match os.to_str() {
        Some(s) => Some(s.to_string()),
        None => None,
    },
    None => None,
};

// - good: chained
let ext = Path::new(path)
    .extension()
    .and_then(|os| os.to_str())
    .map(str::to_string);
```

### 4. Struct destructuring

Bind the `Options` fields you use instead of repeating `options.` everywhere.

```rust
// - bad: repeated field access
fn summary(options: &Options) -> String {
    format!(
        "threshold {} min-lines {} min-nodes {}",
        options.threshold, options.min_lines, options.min_nodes
    )
}

// - good: destructure
fn summary(options: &Options) -> String {
    let Options { threshold, min_lines, min_nodes, .. } = options;
    format!("threshold {threshold} min-lines {min_lines} min-nodes {min_nodes}")
}
```

### 5. Early returns over nesting

```rust
// - bad: deeply nested
fn first_source(paths: &[String]) -> Option<&String> {
    if !paths.is_empty() {
        if let Some(first) = paths.first() {
            if is_source_file(first) {
                return Some(first);
            }
        }
    }
    None
}

// - good: early return
fn first_source(paths: &[String]) -> Option<&String> {
    let first = paths.first()?;
    if !is_source_file(first) {
        return None;
    }
    Some(first)
}
```

### 6. Avoid redundant clones

```rust
// - bad: pointless owned copy
fn slash_count(path: &str) -> usize {
    let owned = path.to_string();
    owned.chars().filter(|c| *c == '/').count()
}

// - good: work with &str
fn slash_count(path: &str) -> usize {
    path.chars().filter(|c| *c == '/').count()
}
```

Borrow over clone in hot paths. The pairwise scan touches every entry's
fingerprint set, so a stray `.clone()` of a `HashSet<String>` there is real cost.

### 7. Use `if let` for a single variant

```rust
// - bad: full match for one arm
match find_duplicates(&options) {
    FindResult::Ok(candidates) => render(&candidates),
    _ => {}
}

// - good: if let
if let FindResult::Ok(candidates) = find_duplicates(&options) {
    render(&candidates);
}
```

NOTE: `if let` is for cases where ignoring the other variants is genuinely correct.
At the top level, every `FindResult` variant must still be handled and mapped to an
exit code -- see the invariants above.

## Verification

Run the same gate CI runs after any simplification.

```bash
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test
```

dry4ts uses errors-as-values, not unwrap-in-prod. Outside `#[cfg(test)]`,
`.unwrap()` and `.expect()` should be rare and deliberate (test helpers and
init-time invariants only). Check that a simplification did not introduce one:

```bash
# Flag .unwrap()/.expect() so each can be confirmed test-only or justified.
grep -rn --include='*.rs' -E '\.unwrap\(\)|\.expect\(' src/
# Read around each hit: anything outside a #[cfg(test)] mod tests block is suspect.
```

## What NOT to Simplify

- [FAIL] Do not turn `FindResult` or `ScanFileResult` match arms into `?` on a thrown
  error. The variants (`ParseError`/`WalkError`/`ReadError`/`Unparseable`) carry the
  file and message and decide the exit code; `?` would erase that distinction.
- [FAIL] Do not drop the `parsed.panicked` branch in `scan_file`. It is the only thing
  separating tolerated unparseable content from a usable AST.
- [DONE] Keep the `Options` destructuring example (pattern 4) only as written against the
  real fields -- `paths`, `threshold`, `min_lines`, `min_nodes`, `format`. Do not
  invent argument structs that do not exist in this crate.
- Leave error-message construction intact. `format!("...{file}...")` strings in the
  `ParseError`/`ReadError` paths are user-facing; shortening them loses recovery context.
