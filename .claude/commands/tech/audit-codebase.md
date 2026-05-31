---
model: sonnet
description: dry4ts codebase health audit -- categories scored 0-10
argument-hint: "[--category <cat>] [--fix] [--json]"
allowed-tools: [Read, Grep, Glob, Bash, Write]
---

# Audit Codebase -- dry4ts Project Health

Global and per-category score (0-10) with a prioritized action plan.

dry4ts is a single Rust crate (edition 2024) that reads TypeScript/TSX files,
parses them with the oxc parser, normalizes the AST, fingerprints subtrees, and
reports structurally duplicate declarations. It never spawns shells, never runs
user commands, and only READS files. The audit reflects that: the real threat
surface is directory-walk path handling, parsing untrusted TS without panicking,
and resource use on huge or pathologically nested inputs.

## Arguments

- `--category <cat>` -- Audit a single category: `secrets`, `correctness`, `deps`, `structure`, `tests`, `perf`
- `--fix` -- After the audit, propose the priority fixes
- `--json` -- JSON output for CI/CD

## Usage

```bash
/tech:audit-codebase
/tech:audit-codebase --category correctness
/tech:audit-codebase --fix
/tech:audit-codebase --json
```

Arguments: $ARGUMENTS

## Scoring Thresholds

| Score | Tier          | Status               |
| ----- | ------------- | -------------------- |
| 0-4   | [CRITICAL] T1 | Critical             |
| 5-7   | [IMPROVE] T2  | Improvement required |
| 8-10  | [OK] T3       | Production ready     |

## Phase 1: Secrets Audit (Weight: 2x)

dry4ts ships as a Rust binary distributed through npm. It holds no API keys and
talks to no service, so any credential-shaped string in the source is drift.

```bash
# Hardcoded API keys
Grep "sk-[a-zA-Z0-9]{20}" src/
Grep "Bearer [a-zA-Z0-9]" src/

# Credentials in code
Grep "password\s*=\s*\"" src/
Grep "token\s*=\s*\"[^$]" src/

# .env accidentally committed
git ls-files | grep "\.env" | grep -v "\.env\.example"

# Hardcoded absolute paths (home dir, machine-specific)
Grep "/home/[a-z]" src/ tests/
Grep "/Users/[A-Z]" src/ tests/
```

| Condition               | Score        |
| ----------------------- | ------------ |
| 0 secrets found         | 10/10        |
| Hardcoded absolute path | -1 per occ.  |
| Real credential exposed | 0/10 instant |

NOTE: Tests build paths from temp dirs (e.g. `std::env::temp_dir()` or
`tempfile`), never machine-specific absolute paths. A literal `/home/...` or
`/Users/...` in `tests/` is a portability bug, not just a style issue.

## Phase 2: Correctness and Safety Audit (Weight: 2x)

**Goal**: dry4ts parses untrusted TypeScript and walks untrusted directory
trees. It must not panic on bad input, and every expected failure must travel
back as a value through the `ParseResult` / `FindResult` enums -- never get
swallowed.

```bash
# Panic paths outside tests: dry4ts must degrade, not crash.
Grep "\.unwrap\(\)" src/ --glob "*.rs"
Grep "\.expect\(" src/ --glob "*.rs"
Grep "panic!" src/ --glob "*.rs"
Grep "unreachable!" src/ --glob "*.rs"
# For each hit, check whether it sits inside a #[cfg(test)] module.
# Inside tests: fine. Outside tests: a finding.

# Swallowed errors: results dropped on the floor instead of returned.
Grep "let _ =" src/ --glob "*.rs"
Grep "Err(_) =>" src/ --glob "*.rs"
Grep "\.ok\(\);" src/ --glob "*.rs"

# Drift toward an error style this crate does not use. dry4ts models
# expected failures as enums (ParseResult, FindResult) via thiserror; it
# does NOT use anyhow or .context(). Any hit here is a sign of drift.
Grep "\.context\(" src/ --glob "*.rs"
Grep "anyhow" src/ Cargo.toml
```

| Condition                                         | Score             |
| ------------------------------------------------- | ----------------- |
| 0 panic paths outside tests                       | 10/10             |
| `.unwrap()` / `.expect()` outside tests           | -1.5 per file     |
| `panic!` / `unreachable!` outside tests           | -2 per occurrence |
| Error swallowed instead of returned as a variant  | -1.5 per site     |
| `.context(` / `anyhow` present (error-style drift)| -2 per occurrence |

NOTE: A panic in test code is acceptable -- `expect("reason")` and `unwrap()`
inside `#[cfg(test)] mod tests` document an assumption the test relies on.
Production parsing and directory-walk code must instead return a
`FindResult::ParseError { file, message }` or `FindResult::WalkError { message }`.

## Phase 3: Dependencies Audit (Weight: 1x)

```bash
# Known vulnerabilities
cargo audit 2>&1 | tail -30

# Outdated dependencies
cargo outdated 2>&1 | head -30

# Async dependencies (dry4ts is single-threaded blocking by design)
Grep "tokio|async-std|futures|async fn" src/ Cargo.toml

# Release binary exists (sanity, not a size target)
ls -lh target/release/dry4ts 2>/dev/null || echo "Build needed: cargo build --release"
```

| Condition                        | Score        |
| -------------------------------- | ------------ |
| 0 high/critical CVE              | 10/10        |
| 1 moderate CVE                   | -1 per CVE   |
| 1+ high CVE                      | -2 per CVE   |
| 1+ critical CVE                  | 0/10 instant |
| Async dependency present         | -3           |

NOTE: dry4ts is deliberately synchronous. The dependency set is small and
intentional (oxc_allocator, oxc_ast, oxc_ast_visit, oxc_parser, oxc_span,
oxc_syntax, serde, serde_json, thiserror; dev: proptest). Treat any new async
runtime as drift to be removed, not merely flagged.

## Phase 4: Structure Audit (Weight: 1.5x)

**Goal**: dry4ts module conventions respected. The crate has a flat `src/`
layout (no nested command tree). Each module is centered on a primary type and
follows the namespaced pattern: `pub type X` / `pub struct X` paired with a
`impl X` (or a `const X = { ... }`-style grouping) carrying the constructors,
parsers, and operations for that type. Expected failures are modeled as enums
(`ParseResult`, `FindResult`, `Format`), and every module is registered with
`pub mod` in `lib.rs`.

```bash
# Library modules registered in lib.rs
Grep "pub mod " src/lib.rs

# Each src/*.rs module carries an embedded test module
Grep "#\[cfg\(test\)\]" src/ --glob "*.rs" --output_mode files_with_matches

# Flat layout sanity: there is no nested command tree, no *_cmd.rs files
Glob src/**/*_cmd.rs
Glob src/cmds/**/*.rs

# Errors modeled as enums, not stringly-typed escapes
Grep "enum ParseResult|enum FindResult|enum Format" src/ --glob "*.rs"
```

| Condition                                         | Score           |
| ------------------------------------------------- | --------------- |
| Every type-centric module has `#[cfg(test)]`      | 10/10           |
| Type-centric module without `#[cfg(test)]`        | -1 per module   |
| Module not registered with `pub mod` in lib.rs    | -1 per module   |
| Nested `src/cmds/` or `*_cmd.rs` file present     | -2 (layout drift)|
| Expected failure not modeled as an enum variant   | -1.5 per site   |

NOTE: `lib.rs`, `main.rs`, and `cli.rs` are thin wiring (module registration,
the binary entry point, and argv dispatch). They are not expected to carry their
own `#[cfg(test)]` block; their behavior is exercised through
`tests/cli_integration.rs`. Count the type-centric modules
(`candidate`, `duplicate_finder`, `format`, `location`, `normalized_node`,
`normalizer`, `options`) when scoring test-module presence.

## Phase 5: Tests Audit (Weight: 2x)

**Goal**: Rising coverage across the type-centric `src/*.rs` modules plus the
end-to-end `tests/cli_integration.rs`, with property tests where the logic is
combinator-heavy (normalization, fingerprinting, parsing).

```bash
# Type-centric modules and how many carry an embedded test module.
# Exclude the thin wiring files (lib.rs, main.rs, cli.rs).
Grep "#\[cfg\(test\)\]" src/ --glob "*.rs" --output_mode files_with_matches

# End-to-end CLI coverage
Glob tests/cli_integration.rs

# Property tests (proptest) -- rewarded for parsers / normalizers / transforms
Grep "proptest!|proptest::" src/ tests/ --glob "*.rs" --output_mode count

# Run the suite
cargo test 2>&1 | tail -20
```

| Coverage of type-centric modules | Score | Tier          |
| -------------------------------- | ----- | ------------- |
| <30% modules                     | 3/10  | [CRITICAL] T1 |
| 30-49%                           | 5/10  | [IMPROVE] T2  |
| 50-69%                           | 7/10  | [IMPROVE] T2  |
| 70-89%                           | 8/10  | [OK] T3       |
| 90%+ modules                     | 10/10 | [OK] T3       |

**Bonus**: `tests/cli_integration.rs` present and passing = +0.5. At least one
`proptest!` property test over normalization or fingerprinting = +0.5.

NOTE: Fixtures are inline TypeScript source strings or files written into a temp
dir during the test, not captured command output. There is no `tests/fixtures/`
directory of `.txt` snapshots, no snapshot framework, and no token-savings
assertions -- do not penalize their absence and do not reward adding them.

## Phase 6: Performance and Resource Audit (Weight: 2x)

**Goal**: dry4ts processes whole directory trees of TypeScript and recurses the
AST of every parsed file. Its real performance surface is resource use on huge
or deeply nested inputs, not process startup. Flag unbounded recursion and
quadratic blowups, not millisecond startup.

```bash
# AST traversal: confirm the subtree walk is bounded / not naively recursive
# on hostile input. Inspect the normalizer and fingerprint collection.
Grep "fn visit|recurse|walk|fingerprint" src/normalizer.rs src/duplicate_finder.rs

# Pairwise similarity is O(n^2) in candidate count by nature -- check for
# min-lines / min-nodes gating that prunes candidates before the n^2 step.
Grep "min_lines|min_nodes|jaccard|similarity" src/duplicate_finder.rs

# Directory traversal: confirm symlink / depth handling so a crafted tree
# cannot loop or explode the walk.
Grep "read_dir|symlink|follow|WalkDir|recurse" src/duplicate_finder.rs

# Avoidable allocation in the hot path (parse + normalize + fingerprint)
Grep "\.clone\(\)|\.to_string\(\)|\.to_vec\(\)" src/normalizer.rs src/duplicate_finder.rs --output_mode count
```

| Condition                                              | Score         |
| ------------------------------------------------------ | ------------- |
| Bounded AST walk + candidate gating before O(n^2) step | 10/10         |
| Unbounded recursion on AST depth (stack risk)          | -3            |
| No min-lines / min-nodes pruning before similarity     | -2            |
| Directory walk follows symlinks without cycle guard    | -2            |
| Heavy avoidable cloning in parse/normalize hot path    | -1 per site   |

NOTE: There are no `<10ms` startup, `<5MB` memory, or binary-size targets here.
Those were never dry4ts goals. The release profile strips symbols; correctness
on adversarial input and predictable scaling on large repos are what matter.

## Phase 7: Repository Hygiene (neutral note)

Not scored. Inspect `.claude/` contents for accuracy rather than rewarding
volume. The directory should describe dry4ts as it actually is -- a synchronous,
oxc-based, errors-as-values Rust crate distributed through npm -- and should not
carry leftover guidance about shell filters, command proxies, or async runtimes.

```bash
ls .claude/rules/ .claude/commands/tech/ 2>/dev/null
```

If any rule or command still references concepts that do not exist in dry4ts
(regex/lazy_static filters, anyhow/.context(), snapshot tests, token savings,
shell execution, a nested command tree), flag it for correction. Accuracy of the
guidance is the only thing that matters here.

## Phase 8: Global Score

```
Global score = (
  (secrets      x 2) +
  (correctness  x 2) +
  (structure    x 1.5) +
  (tests        x 2) +
  (perf         x 2) +
  (deps         x 1)
) / 10.5
```

## Output Format

```
[AUDIT] dry4ts -- {date}

+--------------+-------+----------+-------------------------------+
| Category     | Score | Tier     | Top issue                     |
+--------------+-------+----------+-------------------------------+
| Secrets      |  10.0 | [OK] T3  | 0 issues                      |
| Correctness  |   7.0 | [IMPROVE]| .unwrap() x3 outside tests    |
| Structure    |   9.0 | [OK] T3  | cli.rs has no test (wiring)   |
| Tests        |   8.0 | [OK] T3  | 6/7 type modules covered      |
| Performance  |   9.0 | [OK] T3  | symlink walk cycle guard ok   |
| Dependencies |   8.0 | [OK] T3  | 2 packages outdated           |
+--------------+-------+----------+-------------------------------+

Global score: 8.2 / 10  [OK] Tier 3
```

## Action Plan (--fix)

```
[PLAN] Steps toward Tier 3

Priority 1 -- Correctness (7.0 -> 8+):
  1. Replace .unwrap() on parse/walk paths with FindResult variants -- ~2h
  2. Audit `let _ =` / `Err(_) =>` sites; return the error as a value -- ~1h

Priority 2 -- Tests (8.0 -> 9+):
  1. Add #[cfg(test)] mod tests to the one uncovered type module -- ~2h
  2. Add a proptest over normalization invariants -- ~2h

Estimate: ~7h of work
```
