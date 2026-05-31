# dry4ts

orientation for agents working in this repo. it is intentionally short: it
anchors what dry4ts is, where things live, how to build and check it, and the
conventions that are non-negotiable here. read it before touching code.

## what dry4ts is

dry4ts is a structural duplicate-code finder for TypeScript and TSX. it is a
single Rust crate (edition 2024, rust-version 1.95.0 per `Cargo.toml`, ~2400
LOC) producing a binary named `dry4ts`. the pipeline (see the module doc in
`src/lib.rs`) is: scan the requested paths -> parse each source file via oxc ->
select candidate declarations -> normalize the AST (drop identifiers and literal
values, keep `AstType` kind tags plus sorted operator/modifier markers) ->
collect a per-subtree S-expression fingerprint set for each candidate -> filter
by min-lines and min-nodes -> compute pairwise Jaccard similarity -> report
declaration pairs scoring at or above the threshold. it is distributed as a
prebuilt Rust binary shipped through npm; `npx dry4ts .` runs it. an optional
committed `.dry4tsrc.json` supplies defaults and gitignore-style
`ignorePatterns`; CLI flags override the config, which overrides built-in
defaults.

## module map

the source tree is flat. there is no nested command tree.

- `src/main.rs` -> thin binary entry. takes argv minus the program name, calls
  `cli::run`, and `process::exit`s with the returned code.
- `src/cli.rs` -> dispatch. parses argv (`options::parse_cli`), loads the config
  (`config::Config::load`), merges them (`options::resolve`), validates ignore
  globs, runs `duplicate_finder::find_duplicates`, picks `format::text` or
  `format::json`, and returns an `i32` exit code. exit codes: 0 = help and
  success, 1 = find/parse/walk error, 2 = bad argument OR config error
  (malformed/missing config, unknown format, bad glob), 3 = ran fine but
  reported duplicates under `--fail-on-found` (opt-in; 0 otherwise).
- `src/options.rs` -> `Options` (resolved, always concrete: adds
  `ignore_patterns` and `fail_on_found`), `Format`/`ConfigChoice` enums,
  `CliInput` (partial argv, `Option` per overridable field), `CliResult`,
  `ParseResult`. `parse_cli` does the hand-rolled argv scan (value options set
  `Some`, `--ignore` appends, `--config`/`--no-config` set the `ConfigChoice`);
  `resolve(&Config, &CliInput)` is the pure precedence merge
  (`defaults <- config <- cli`, ignore patterns layered built-ins-first via
  `builtin_ignores`). `parse_go_int`/`parse_go_float` mirror Go `strconv`.
  contract-pinned defaults: `paths` `["."]`, threshold 0.82, min-lines 4,
  min-nodes 20, format `Text`, `ignore_patterns` = `builtin_ignores()`,
  `fail_on_found` false.
- `src/config.rs` -> the `.dry4tsrc.json` boundary. `Config` (partial,
  `Deserialize`, camelCase, `deny_unknown_fields`), `ConfigSource`
  `{ Discover, Explicit, Disabled }`, `ConfigResult` `{ Found, Error(String) }`.
  `Config::load` is the only fs seam (walk-up discovery, explicit path, or
  disabled); scalars stay pre-validation primitives and are validated by
  `options::resolve` so config and CLI share one error vocabulary.
- `src/duplicate_finder.rs` -> path walk (via the `ignore` crate), per-file
  scan, and pairwise Jaccard. `FindResult` enum
  `{ Ok, ParseError { file, message }, WalkError { message } }` plus internal
  `FilesResult` and `ScanFileResult` enums. walks `.ts`, `.tsx`, `.mts`, `.cts`
  with `WalkBuilder` + an exclude-only `Override` (`build_overrides` prefixes
  every pattern with `!` to dodge the whitelist trap; `validate_ignore_patterns`
  pre-checks globs at the boundary). all automatic ignore sources (incl
  `.gitignore`) are disabled; only `options.ignore_patterns` apply -- a matched
  dir is pruned, a matched file is dropped on its own. an explicitly named file
  bypasses the ignore patterns. un-stat-able paths are skipped silently; an
  unparseable file is skipped with a stderr warning and the scan still exits 0;
  a true read error becomes `ParseError` and exits 1.
- `src/normalizer.rs` -> oxc `Visit`-based walk turning an AST into a
  `NormalizedNode` tree. defines `is_dropped`, `is_candidate_root`, the marker
  logic, and `source_type_for`.
- `src/normalized_node.rs` -> `NormalizedNode { kind, children }` with
  `node_count()`, `fingerprint()` (the S-expression rendering), and
  `fingerprints()` (the deduped `HashSet`).
- `src/candidate.rs` -> `Candidate` (a reported pair) and `Candidate::compare`, a
  stable comparator: score descending via `f64::total_cmp`, then file and line
  tiebreaks.
- `src/location.rs` -> `Location { file, start_line, end_line }` with
  `line_range()` formatting as `file:start-end`.
- `src/format.rs` -> `text()` and `json()` renderers. scores are 2dp,
  round-half-away-from-zero. JSON is snake_case, 2-space indent, trailing
  newline, and the empty case renders as `"candidates": null`.
- `tests/cli_integration.rs` -> integration tests over the public surface
  (`cli::run` exit codes and `find_duplicates` over a self-cleaning `TempDir` of
  inline TS fixtures).

## build / test / lint

the CI gate (`.github/workflows/ci.yml`) runs exactly these, in order:

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`

[IMPORTANT] clippy runs with `-D warnings`, so any warning fails the build.
keep the tree warning-clean.

for manual checks: `cargo run -- --help` and, for example,
`cargo run -- --threshold 0.75 .`.

## conventions

these are dry4ts ground truth and override any general guidance.

- errors as values. expected failure paths are modeled with enums, never with
  `anyhow`/`.context()?` and never with a panic. the real types are
  `options::ParseResult::{ Ok, Help, Error(String) }`,
  `options::CliResult::{ Ok, Help, Error(String) }`,
  `config::ConfigResult::{ Found, Error(String) }`, `options::resolve`'s
  `Result<Options, String>`, and `duplicate_finder::FindResult::{ Ok,
  ParseError { file, message }, WalkError { message } }`, plus the internal
  `FilesResult`, `ScanFileResult`, and `CandidateRoot`. `thiserror` is a
  dependency; `anyhow` is not used anywhere. `expect()` and `panic!` appear only
  inside `#[cfg(test)]` blocks and `tests/` setup, never on a library path.
- make illegal states unrepresentable. the `Format` enum rejects unknown
  `--format` values at the parse boundary (`parse_format` returns an `Error` for
  anything it does not recognize), and `config::Config` carries pre-validation
  primitives that `options::resolve` runs through that same boundary, so the
  config can never inject an unknown format or an unvalidated value. ignore
  patterns are exclude-only: `validate_ignore_pattern` rejects a leading `!` so
  the built-in ignores can never be un-ignored.
- no regex IN dry4ts source. detection is AST-based via oxc; do not add
  `lazy_static!` / `Regex` / hand-rolled regex for detection. argv integer and
  float validation is hand-rolled byte scanning in `options.rs`. path globbing
  uses the `ignore` crate (which compiles globs via `globset`/`regex-automata`
  internally) -- that transitive engine is an accepted dependency for the walk,
  not regex in our own code.
- explicit excludes only. the `ignore` crate's automatic sources (`.gitignore`,
  global gitignore, `.ignore`, parent walk-up, hidden-file skipping) are
  disabled via `standard_filters(false)`; dry4ts excludes only its built-ins
  plus config/CLI patterns, and never follows symlinks. config discovery walks
  up from the working directory to the first `.dry4tsrc.json` unless `--config`
  or `--no-config` is given.
- no async. single-threaded blocking I/O only; zero `tokio`, `async-std`, or
  `futures`. the `ignore` crate is used through its sequential `Walk`
  (`WalkBuilder::build`), never `WalkParallel`/`build_parallel`.
- oxc parsing. `source_type_for` derives the `SourceType` via
  `SourceType::from_path`; `.tsx` enables JSX. a file that fails to build an AST
  is skipped (warned on stderr), it does not abort the scan.

## testing

unit tests live in `#[cfg(test)] mod tests` blocks inside each `src` module;
integration tests live in `tests/cli_integration.rs`. `proptest` is the
property-testing dev-dependency and is a good fit for normalizer invariants and
the options parser. there is no insta or snapshot testing, no token-savings
assertions, and no captured-command-output fixtures. fixtures are inline TS
source strings or temp-dir files (see the `TempDir` usage in
`tests/cli_integration.rs`). tests assert exact strings and exit codes against
the pinned output contract.

## npm distribution

standalone-binary model, not napi. `npm/dry4ts` is the launcher: its
`bin/dry4ts.js` resolves the platform-specific `@dry4ts/<platform>` optional
dependency and `spawnSync`s it with `shell: false`, forwarding argv and stdio
and propagating the exit code; the `DRY4TS_BINARY` env var overrides the
resolved path. there is one binary package per platform under
`npm/@dry4ts/<platform>`. `npm/scripts/generate-packages.mjs` builds the
platform packages from the release artifacts. release CI
(`.github/workflows/release.yml`) builds a binary per target, smoke-tests via
`node npm/dry4ts/bin/dry4ts.js --help`, then OIDC trusted-publishes the platform
packages followed by the launcher.

## threat surface

dry4ts never spawns shells and never runs user commands; it only reads files.
the real surfaces are:

- directory-walk path handling via the `ignore` crate: symlinks are not followed
  (`follow_links(false)`, so symlink loops cannot be traversed), un-stat-able
  paths are skipped silently, and output paths are separator-normalized
  (`to_slash` in `duplicate_finder.rs`). ignore globs from config/CLI are
  untrusted-ish text but only narrow the file set; a malformed glob is rejected
  at the boundary (exit 2), never panics.
- parsing untrusted or malformed TypeScript without panicking: a file that does
  not parse must be skipped and the scan must continue.
- resource use on very large inputs.

the launcher spawns the binary with `shell: false`, so there is no shell
interpolation of arguments.

## git / commit policy

never commit, push, or open a PR unless explicitly asked. never add AI or agent
attribution to commits, PRs, or any file. no emojis anywhere in the repo.
