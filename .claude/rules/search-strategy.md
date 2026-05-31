# Search Strategy — dry4ts Codebase Navigation

Efficient search patterns for the dry4ts Rust crate (a structural duplicate-code
finder for TypeScript/TSX). The source tree is a flat ten-file `src/`, so most
questions resolve to a single module.

## Priority Order

1. **Grep** (exact pattern, fast) -> for known symbols/strings
2. **Glob** (file discovery) -> for finding modules by name
3. **Read** (full file) -> only after locating the right file
4. **Broad-research agent** -> last resort for >3 open-ended queries

Never use Bash for search (`find`, `grep`, `rg`) — use the dedicated tools.

## Module Map

```
src/
├── main.rs              -> binary entry; reads argv, calls cli::run, exits with its code
├── lib.rs              -> crate root; module wiring and re-exports
├── cli.rs              -> pub fn run(args: Vec<String>) -> i32; dispatch + exit codes
├── options.rs          -> Options, Format enum, ParseResult; Options::parse (CLI parse boundary)
├── duplicate_finder.rs -> find_duplicates(&Options) -> FindResult; walk + pairwise compare driver
├── normalizer.rs       -> oxc parse + NormalizerVisitor; source_type_for, CandidateRoot
├── normalized_node.rs  -> NormalizedNode; fingerprint() / fingerprints() S-expression hashing
├── candidate.rs        -> Candidate, Jaccard score field, Candidate::compare ordering
├── location.rs         -> Location; line_range(), overlaps()
└── format.rs           -> output rendering: text() and json()

tests/
└── cli_integration.rs  -> end-to-end CLI tests (temp dirs, real argv)
```

Unit tests are co-located in each module under `#[cfg(test)] mod tests`.

## Common Search Patterns

### "Where is CLI arg parsing?"

```
Read file_path="src/options.rs"
# Options::parse(&[String]) -> ParseResult; Format enum is the parse-boundary
# that rejects bad --format values. Start here for any flag/validation question.
```

### "Where is the entry point / exit-code dispatch?"

```
Grep pattern="pub fn run" path="src/cli.rs" output_mode="content"
# cli::run matches ParseResult then FindResult and returns an i32 exit code.
```

### "Where is similarity computed?"

```
Grep pattern="fn similarity\|score\|compare" type="rust" path="src"
# Pairwise Jaccard scoring lives in src/duplicate_finder.rs (fn similarity).
# Candidate ordering for output lives in src/candidate.rs (Candidate::compare).
```

### "How is the AST normalized?"

```
Read file_path="src/normalizer.rs"        # oxc parse + NormalizerVisitor, source_type_for, CandidateRoot
Read file_path="src/normalized_node.rs"    # NormalizedNode + fingerprint()/fingerprints()
# Normalization drops identifiers and literal values, keeping kind tags plus
# sorted operator/modifier markers, then hashes subtrees as S-expressions.
```

### "Where is the directory walk / parse-error handling?"

```
Read file_path="src/duplicate_finder.rs"
# find_duplicates drives the walk and comparison. The result enums encode every
# expected failure as a value: FindResult{Ok, ParseError{file,message}, WalkError{message}},
# with internal FilesResult and ScanFileResult feeding into it.
```

### "Where is output formatted?"

```
Read file_path="src/format.rs"
# text() renders the human report; json() renders the machine output. Which one
# runs is decided by the Format enum from src/options.rs.
```

### "Where is function X defined?"

```
Grep pattern="fn find_duplicates\|fn fingerprint\|fn run\b" type="rust"
```

### "Which modules have tests?"

```
Grep pattern="#\[cfg\(test\)\]" type="rust" output_mode="files_with_matches"
```

### "All source modules"

```
Glob pattern="src/*.rs"
```

## Navigation Rules

### Adding or changing a CLI flag

1. `src/options.rs` -> add the field to `Options`, handle it in `Options::parse`,
   and return a `ParseResult::Error(String)` for bad input (errors as values, no panic).
2. If it selects output shape, extend the `Format` enum so illegal values are
   rejected at the parse boundary.
3. `src/cli.rs` -> thread the option through to `duplicate_finder::find_duplicates`.
4. Add tests in `src/options.rs` `#[cfg(test)] mod tests` and, for behavior,
   `tests/cli_integration.rs`.

### Debugging duplicate output

1. `src/duplicate_finder.rs::find_duplicates` -> the walk + pairwise comparison driver.
2. Trace `fn similarity` for the Jaccard score, and `Candidate::compare` in
   `src/candidate.rs` for result ordering.
3. `src/normalizer.rs` (NormalizerVisitor) + `src/normalized_node.rs`
   (`fingerprint`/`fingerprints`) if the issue is which subtrees match.
4. `src/format.rs` if the values are right but the rendering is wrong.

### Parse / walk failure handling

1. `src/duplicate_finder.rs` -> `FindResult`, `FilesResult`, `ScanFileResult`
   enumerate every expected failure as a value.
2. `src/cli.rs` -> maps those variants to messages and exit codes.
   Expected failure paths return errors as values; they never panic.

## Anti-Patterns

[FAIL] Don't read every `src/*.rs` file to find one symbol — Grep first.
[FAIL] Don't use Bash `find src -name "*.rs"` — use Glob.
[FAIL] Don't read `cli.rs` end to end to learn dispatch — Grep for the variant name.
[FAIL] Don't search `Cargo.toml` for dependencies with Bash — use Grep with `glob="Cargo.toml"`.

## Dependency Check

```
# Confirm a crate is already a dependency before adding (these are the real ones):
Grep pattern="^oxc_parser\|^oxc_ast\|^thiserror\|^serde\|^proptest" glob="Cargo.toml" output_mode="content"

# Guard: no async (single-threaded blocking by design) — these must NOT appear:
Grep pattern="tokio\|async-std\|futures\|async fn" type="rust"

# Guard: error handling is thiserror enums, not anyhow; matching is AST-based, not regex.
# Neither crate belongs here — these must NOT appear:
Grep pattern="anyhow\|use regex\|Regex::new\|lazy_static" type="rust"
```
