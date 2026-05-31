# Search Strategy — dry4ts Codebase Navigation

Efficient search patterns for the dry4ts Rust crate (a structural duplicate-code
finder for TypeScript/TSX). The source tree is a flat `src/`, so most questions
resolve to a single module.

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
├── cli.rs              -> pub fn run(args: Vec<String>) -> i32; parse argv, load+merge config, dispatch + exit codes
├── options.rs          -> Options (resolved), Format/ConfigChoice, CliInput, CliResult, ParseResult; parse_cli + resolve (CLI > config > defaults)
├── config.rs           -> Config (.dry4tsrc.json: partial, camelCase, deny_unknown_fields), ConfigSource, ConfigResult, Config::load (discovery)
├── duplicate_finder.rs -> find_duplicates(&Options) -> FindResult; ignore-crate walk (build_overrides/validate_ignore_patterns) + pairwise compare driver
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
# parse_cli(&[String]) -> CliResult builds a partial CliInput; resolve(&Config,
# &CliInput) merges CLI > config > defaults. Options::parse is the config-free
# wrapper. parse_format is the shared boundary that rejects bad --format/config
# format values. Start here for any flag/precedence/validation question;
# src/config.rs for the .dry4tsrc.json schema and discovery.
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

1. `src/options.rs` -> add an `Option<T>` field to `CliInput`, set it in
   `parse_cli` (value options set `Some`; return `CliResult::Error(String)` for
   bad input -- errors as values, no panic), add the field to `Options`, and
   layer it in `resolve` (CLI > config > default).
2. If it should also be settable from the config file, add the matching field to
   `config::Config` (camelCase) and read it in `resolve`. If it selects output
   shape, extend the `Format` enum so illegal values are rejected at the
   `parse_format` boundary (shared by CLI and config).
3. `src/cli.rs` -> the option flows through `resolve` into `Options`; thread it
   to `duplicate_finder::find_duplicates` (or the exit-code decision).
4. Update the `USAGE` string, and add tests in `src/options.rs`
   `#[cfg(test)] mod tests` (precedence) and `tests/cli_integration.rs` (behavior).

### Config loading and precedence

1. `src/config.rs` -> `Config::load(ConfigSource)` is the only fs seam:
   walk-up discovery, explicit `--config`, or `--no-config`. Parse/IO failures
   return `ConfigResult::Error`.
2. `src/options.rs::resolve(&Config, &CliInput)` -> the pure merge. Ignore
   patterns layer built-ins-first via `builtin_ignores`.
3. `src/cli.rs` -> builds the `ConfigSource` from the working directory and maps
   any config/resolve error to exit 2.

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
Grep pattern="^oxc_parser\|^oxc_ast\|^thiserror\|^serde\|^ignore\|^proptest" glob="Cargo.toml" output_mode="content"

# Guard: no async (single-threaded blocking by design) — these must NOT appear.
# The `ignore` crate is used via its sequential Walk only, never build_parallel:
Grep pattern="tokio\|async-std\|futures\|async fn\|WalkParallel\|build_parallel" type="rust"

# Guard: error handling is thiserror enums, not anyhow; detection is AST-based,
# not regex (path globbing via the `ignore` crate is the one allowed exception,
# and lives behind that crate, not our source). These must NOT appear:
Grep pattern="anyhow\|use regex\|Regex::new\|lazy_static" type="rust"
```
