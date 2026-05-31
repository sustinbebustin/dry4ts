---
model: haiku
description: dry4ts environment + repo health checks (toolchain, fmt/clippy/test, build, npx launcher)
---

# /diagnose

Check that the dry4ts toolchain and repo are in a buildable, testable state, then suggest fixes for anything broken.

dry4ts is a single Rust crate (edition 2024, rust 1.95.0) that ships as a binary via npm.
This command verifies the local build environment, runs the CI gate read-only, confirms the
binary builds and prints usage, and optionally checks the npm launcher layout.

## When to use

- After cloning the repo, switching toolchains, or pulling a large change.
- Before opening a PR, to confirm the CI gate will pass locally.
- When a build, `cargo test`, or `cargo run` is behaving unexpectedly.

## Execution

### 1. Parallel checks

Run these checks in parallel. They are read-only except where building is unavoidable.

```bash
# Toolchain: confirm cargo is present and meets rust-version (1.95.0, edition 2024)
if command -v cargo >/dev/null 2>&1; then
    cargo --version
    rustc --version
    echo "[DONE] cargo present (need rust 1.95.0+ for edition 2024)"
else
    echo "[FAIL] cargo not found -> install Rust via https://rustup.rs"
fi
```

```bash
# Repo identity + git status (confirm we are in the dry4ts crate)
if grep -q 'name = "dry4ts"' Cargo.toml 2>/dev/null; then
    echo "[DONE] in dry4ts crate"
    git status --short && git branch --show-current
else
    echo "[WARN] Cargo.toml does not name the dry4ts crate (wrong directory?)"
fi
```

```bash
# CI gate, check 1 of 3: formatting
if cargo fmt --check >/dev/null 2>&1; then
    echo "[DONE] cargo fmt --check (formatting clean)"
else
    echo "[FAIL] cargo fmt --check -> run 'cargo fmt' to fix"
fi
```

```bash
# CI gate, check 2 of 3: clippy with warnings denied
if cargo clippy --all-targets -- -D warnings >/dev/null 2>&1; then
    echo "[DONE] cargo clippy --all-targets -- -D warnings (no warnings)"
else
    echo "[FAIL] cargo clippy --all-targets -- -D warnings -> see output for lints"
fi
```

```bash
# CI gate, check 3 of 3: tests (unit tests in each module + tests/cli_integration.rs)
if cargo test >/dev/null 2>&1; then
    echo "[DONE] cargo test (all tests pass)"
else
    echo "[FAIL] cargo test -> re-run without redirect to see failures"
fi
```

### 2. Build + binary smoke check

```bash
# Confirm the binary builds and runs, and that --help prints usage.
if cargo build >/dev/null 2>&1; then
    echo "[DONE] cargo build"
    # cargo run --help prints Options::usage(); pick the built binary if present.
    if cargo run --quiet -- --help 2>&1 | grep -q "Usage: dry4ts"; then
        echo "[DONE] dry4ts --help prints usage"
    else
        echo "[FAIL] dry4ts --help did not print usage -> check src/options.rs USAGE"
    fi
else
    echo "[FAIL] cargo build -> re-run without redirect to see compile errors"
fi
```

NOTE: dry4ts is distributed via npm, not `cargo install`. The local check uses the
`target/` build (`cargo run` or `target/<profile>/dry4ts`); there is no global install step.

### 3. npm launcher layout (optional)

Only run if the npm packaging dirs exist. Skip silently otherwise.

```bash
# Launcher package + at least one platform binary package
if [ -d "npm/dry4ts" ]; then
    [ -f "npm/dry4ts/package.json" ] \
        && echo "[DONE] npm/dry4ts launcher package present" \
        || echo "[WARN] npm/dry4ts missing package.json"
    if ls npm/@dry4ts/*/ >/dev/null 2>&1; then
        echo "[DONE] platform package(s): $(ls npm/@dry4ts)"
    else
        echo "[WARN] no npm/@dry4ts/<platform> package found"
    fi
else
    echo "NOTE: npm launcher dirs not present (skipping launcher check)"
fi
```

## Output format

Summarize the results as a table:

```
===================================================
dry4ts Environment Diagnostic
===================================================

Toolchain:    [DONE] cargo present, rust 1.95.0+ | [FAIL] cargo not found
Repo:         [DONE] in dry4ts crate            | [WARN] wrong directory
fmt:          [DONE] cargo fmt --check          | [FAIL] needs 'cargo fmt'
clippy:       [DONE] clippy -D warnings         | [FAIL] lints present
test:         [DONE] cargo test                 | [FAIL] failing tests
build:        [DONE] cargo build + --help       | [FAIL] compile error / no usage
npm launcher: [DONE] launcher + platform pkgs   | [WARN] missing | NOTE: skipped

===================================================
```

## Suggested actions

Use `AskUserQuestion` only if issues are detected. Offer fixes that match the failures found:

```
question: "Issues detected. Which fixes should be applied?"
header: "Fixes"
multiSelect: true
options:
  - label: "cargo fmt"
    description: "Reformat the tree so 'cargo fmt --check' passes"
  - label: "Show clippy output"
    description: "Re-run 'cargo clippy --all-targets -- -D warnings' to see lints"
  - label: "Show test failures"
    description: "Re-run 'cargo test' without redirect to see which tests fail"
  - label: "Show build errors"
    description: "Re-run 'cargo build' to see compile errors"
```

Context-specific adaptations:

- If the toolchain check failed, do not offer fmt/clippy/test fixes; the only useful
  next step is installing or updating Rust (rust 1.95.0+ for edition 2024).
- Offer a fix only for a check that actually failed. Do not propose changes for passing checks.

## Running the fixes

### Fix: formatting

```bash
cargo fmt
cargo fmt --check
```

### Fix: clippy lints

```bash
# Surface the lints, fix them in source, then confirm.
cargo clippy --all-targets -- -D warnings
```

### Fix: test failures

```bash
# Run without redirect to see failing unit/integration tests.
cargo test
# Narrow to one module or test if needed, e.g.:
# cargo test normalizer
# cargo test --test cli_integration
```

### Fix: build errors

```bash
cargo build
cargo run -- --help
```

## Troubleshooting

### Toolchain too old (edition 2024 / rust 1.95.0)

Symptom: `cargo build` fails with an edition or rust-version error.

```bash
cargo --version
rustc --version
# If below 1.95.0, update the toolchain:
rustup update stable
```

### Tests pass but `--help` prints nothing

Symptom: the build smoke check reports `[FAIL]` on usage output.

The usage string lives in `src/options.rs` (the `USAGE` constant, surfaced by
`Options::usage()` and printed from `src/cli.rs` on `ParseResult::Help`). Confirm
`--help` is parsed to `ParseResult::Help` and that `cli` prints `Options::usage()`.

```bash
cargo run -- --help
```

### npm launcher mismatch

Symptom: the launcher check reports `[WARN]`.

The npm distribution is a launcher package (`npm/dry4ts`) plus one platform binary
package per target (`npm/@dry4ts/<platform>`, e.g. `linux-x64-gnu`, `darwin-arm64`,
`win32-x64-msvc`). If a platform package is missing, the packaging scripts under
`npm/scripts` need to regenerate it. This affects `npx dry4ts`, not the local
`cargo run` workflow, so it is a `[WARN]`, not a blocker for local development.
