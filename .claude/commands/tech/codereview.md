---
model: sonnet
description: dry4ts Code Review — Local pre-PR review with auto-fix
argument-hint: "[--fix] [file-pattern]"
---

# dry4ts Code Review

Local review of the current branch before opening a PR. Applies the dry4ts quality criteria.

Principle: local preview -> fix -> then create a clean PR.

## Usage

```bash
/tech:codereview              # [CRITICAL] + [IMPORTANT] only (compact)
/tech:codereview --verbose    # + positive points + detailed [MINOR]
/tech:codereview main         # Review vs main (default: main)
/tech:codereview --staged     # Staged files only
/tech:codereview --auto       # Review + fix loop
/tech:codereview --auto --max 5
```

Arguments: $ARGUMENTS

## Step 1: Gather context

```bash
# Parse arguments
VERBOSE=false
AUTO_MODE=false
MAX_ITERATIONS=3
STAGED=false
BASE_BRANCH="main"

set -- "$ARGUMENTS"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --verbose) VERBOSE=true; shift ;;
    --auto) AUTO_MODE=true; shift ;;
    --max) MAX_ITERATIONS="$2"; shift 2 ;;
    --staged) STAGED=true; shift ;;
    *) BASE_BRANCH="$1"; shift ;;
  esac
done

# Modified files
git diff "$BASE_BRANCH"...HEAD --name-only

# Full diff
git diff "$BASE_BRANCH"...HEAD

# Stats
git diff "$BASE_BRANCH"...HEAD --stat
```

## Step 2: Load relevant guides (CONDITIONAL)

| If the diff touches...                          | Check                                                  |
| ----------------------------------------------- | ------------------------------------------------------ |
| `src/normalizer.rs` / `src/normalized_node.rs`  | AST normalization (drop identifiers/literals, kind tags)|
| `src/duplicate_finder.rs`                       | Directory walk + Jaccard similarity + `FindResult`     |
| `src/options.rs` / `src/cli.rs`                 | Arg parsing + `ParseResult` boundary validation        |
| `src/format.rs`                                 | `Format` enum + output rendering                       |
| `src/candidate.rs` / `src/location.rs`          | Candidate fingerprints + source spans                  |
| `src/main.rs` / `src/lib.rs`                    | Entry point + crate wiring                             |
| `tests/cli_integration.rs`                      | End-to-end CLI behavior                                 |
| `Cargo.toml`                                    | Dependencies (oxc, serde, thiserror; dev: proptest)    |

### dry4ts key rules

These are the conventions this review enforces. They are ground truth for this repo and
override any habits carried over from other Rust projects.

Error handling:
- Errors as values via enums, not panics on expected paths. The established types are
  `options::ParseResult::{Ok, Help, Error(String)}` and
  `duplicate_finder::FindResult::{Ok, ParseError { file, message }, WalkError { message }}`.
- `thiserror` is the dependency for error types. dry4ts does NOT use `anyhow` and does NOT
  use `.context()?`. If a change introduces `anyhow` or `.context()?`, flag it as drift from
  the codebase convention -- do not require it.
- Parse/validate at boundaries; return the appropriate enum variant instead of swallowing or
  unwrapping. A failed parse on a TS file should surface as `FindResult::ParseError`, not a panic.

Illegal states unrepresentable:
- Prefer enums (e.g. `Format`) over boolean flags + loose optionals. The `Format` enum rejects
  bad output-format values at the parse boundary; keep new options in that spirit.

Concurrency:
- No async. Single-threaded blocking by design. Flag any `tokio`, `async-std`, `futures`, or
  `async fn` introduced anywhere.

Tests:
- Plain `#[cfg(test)] mod tests` embedded in each `src` module, plus integration tests in
  `tests/cli_integration.rs`.
- `proptest` (dev-dependency) for parsers, normalizers, and transformations -- anything with
  invariants worth checking across many inputs (e.g. normalization is stable under identifier
  renaming, Jaccard is symmetric).
- Fixtures are inline TS source strings or temp-dir files, not captured command output.

Type safety:
- No `unsafe`. No `as` casts that can truncate or wrap silently -- use `try_into()` / checked
  conversions and handle the error path.

## Step 3: Analyze against criteria

### [CRITICAL] MUST FIX (blocking)

- `unwrap()` / `expect()` / `panic!()` outside `#[cfg(test)]` (a parse path that should return
  `FindResult::ParseError` instead of unwrapping the parser result)
- Swallowed errors instead of a returned enum variant (e.g. ignoring a parse/walk failure rather
  than returning `FindResult::ParseError` / `FindResult::WalkError`)
- Type-safety violations: `unsafe`, or an `as` cast that can truncate or wrap a value
- An async dependency or signature added (`tokio`, `async-std`, `futures`, `async fn`)
- A new `src/*.rs` module without a `#[cfg(test)] mod tests` block
- Hardcoded secret or credential

### [IMPORTANT] SHOULD FIX (important)

- `anyhow` / `.context()?` introduced where the codebase uses `ParseResult` / `FindResult` enums
- A boolean flag + loose optionals where an enum would make illegal states unrepresentable
- Function >50 lines (split recommended)
- Nesting >3 levels (prefer early returns)
- Useless `clone()` where a borrow (`&str`) is enough
- A normalizer/parser/transformation change without a `proptest` covering the relevant invariant
- An existing function modified without test coverage for the new code path
- `println!` in a non-output path (debug artifact) -- output belongs in `format.rs`

### [MINOR] CAN SKIP (suggestions)

- Non-critical optimizations
- Style refactoring
- Naming that could be improved but works
- Minor documentation improvements

## Step 4: Generate the report

### Compact format (default)

```markdown
## dry4ts Review

| [CRITICAL] | [IMPORTANT] |
| :--------: | :---------: |
|     2      |      3      |

[REQUEST CHANGES] - unwrap() on a parse path + swallowed walk error

---

### [CRITICAL] Blocking

- `duplicate_finder.rs:88` - `.unwrap()` on the parser result -> return `FindResult::ParseError`

\```rust
// [FAIL] Before (panics on malformed TS)
let program = parser.parse().unwrap();
// [DONE] After (errors as values)
let ret = parser.parse();
if !ret.errors.is_empty() {
    return FindResult::ParseError {
        file: path.to_owned(),
        message: ret.errors.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("; "),
    };
}
\```

- `duplicate_finder.rs:120` - directory walk error discarded -> return `FindResult::WalkError`

\```rust
// [FAIL] Before (entry error silently skipped)
let entry = match entry { Ok(e) => e, Err(_) => continue };
// [DONE] After
let entry = match entry {
    Ok(e) => e,
    Err(e) => return FindResult::WalkError { message: e.to_string() },
};
\```

### [IMPORTANT] Important

- `normalizer.rs:64` - 67-line function -> split in 2
- `format.rs:41` - useless clone(), borrow (&str) is enough
- `normalizer.rs` - no proptest for normalization stability under identifier renaming

| Prio        | File                | L   | Action                          |
| ----------- | ------------------- | --- | ------------------------------- |
| [CRITICAL]  | duplicate_finder.rs | 88  | return FindResult::ParseError   |
| [CRITICAL]  | duplicate_finder.rs | 120 | return FindResult::WalkError    |
| [IMPORTANT] | normalizer.rs       | 64  | split function                  |
```

Verbose mode (--verbose) — adds positive points + detailed [MINOR].

## Anti-hallucination rules (CRITICAL)

MANDATORY before flagging an issue:

1. Verify existence — Never recommend a pattern without verifying its presence in the codebase
2. Read the FULL file — Not just the diff, read the entire context
3. Count occurrences — An established pattern (>10 occurrences) is a "Suggestion", NOT "Blocking"

```bash
# Check how errors are returned in the module
Grep "FindResult::|ParseResult::" src/<module>.rs

# Count unwrap()/expect() outside tests (inside #[cfg(test)] = ok)
Grep "unwrap()|expect(" src/ --output_mode count

# Check that the module has a test block before flagging it as missing
Grep "#\[cfg\(test\)\]" src/<module>.rs
```

DO NOT flag:
- `unwrap()` / `expect()` inside `#[cfg(test)] mod tests` -> allowed (tests may panic on failure)
- A returned `ParseResult::Error(String)` or `FindResult::ParseError { .. }` -> this IS the
  established errors-as-values pattern, not a problem to "fix" with `anyhow`
- `_unused` variables -> may be intentional (warning suppression)

## Auto mode (--auto)

```
/tech:codereview --auto
    |
    v
+-----------------+
|  1. Review      |  report [CRITICAL] [IMPORTANT] [MINOR]
+--------+--------+
         |
   [CRITICAL] or [IMPORTANT] ?
    +----+----+
    | NO      | YES
    v         v
 [DONE]   +-----------------+
          |  2. Fix         |
          +--------+--------+
                   |
                   v
          +--------------------------------------------+
          |  3. Quality gate (real CI)                 |
          |  cargo fmt --check                         |
          |  cargo clippy --all-targets -- -D warnings |
          |  cargo test                                |
          +--------+-----------------------------------+
                   |
             Loop <-+ (max N iterations)
```

Auto-mode safeguards:
- Do not modify: `Cargo.lock`, `.env*`, `*secret*`
- If >5 files modified -> ask for confirmation
- Quality gate (matches CI exactly): `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
  (CI uses `fmt --check`, not `fmt --all`)
- If the quality gate fails -> `git reset --hard HEAD` + report errors
- One atomic commit per pass: `autofix(codereview): return FindResult on parse/walk failure`

## Recommended workflow

```
1. Develop on a feature branch
2. /tech:codereview -> preview issues (compact)
3a. Fix the [CRITICAL] and [IMPORTANT] manually
   OR
3b. /tech:codereview --auto -> automatic fix
4. /tech:codereview -> verify READY
5. gh pr create --base main
```
