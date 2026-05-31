---
name: ship
description: Build, version bump, tag & push workflow - automates the dry4ts release cycle
allowed-tools: Read Write Edit Bash Grep Glob
---

# Ship Release

Systematic release workflow for dry4ts: pre-release checks, lockstep version bump
across the crate and the npm packages, an annotated tag, and the push that triggers
the npm publish workflow.

dry4ts ships as a Rust binary distributed through npm: a launcher package
(`npm/dry4ts`) plus one platform package per target (`npm/@dry4ts/<platform>`).
`npx dry4ts .` resolves the matching prebuilt binary at runtime. There is no
crates.io publish and no CHANGELOG automation.

## When to Use

- **Manual invocation**: when ready to cut a new version.
- **After feature completion**: before tagging and publishing.

## Pre-Release Checklist

Run the same gate CI runs (`.github/workflows/ci.yml`). All three must pass.

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Then confirm a clean tree:

```bash
git status   # expect: "nothing to commit, working tree clean"
```

NOTE: there are no `#[ignore]` tests and no benchmark gate. Unit tests live in
`#[cfg(test)] mod tests` blocks inside each `src` module, with integration tests
in `tests/cli_integration.rs` and property tests via `proptest`. `cargo test`
covers all of them.

## Release Workflow

### Step 1: Determine Version Bump

Semantic versioning (MAJOR.MINOR.PATCH):

- **MAJOR** (v1.0.0): breaking CLI or output-format changes.
- **MINOR** (v0.X.0): new features (new flags, new output formats, new heuristics).
- **PATCH** (v0.0.X): bug fixes, parsing or normalization corrections.

Examples:

- New `--format` value or detection heuristic -> MINOR bump.
- Fix a normalizer edge case or a CLI parse error -> PATCH bump.
- Removing or renaming a CLI flag -> MAJOR bump.

### Step 2: Update Version In Lockstep

[CRITICAL] Six files carry the version and must stay equal. They currently all
read `0.1.0`.

1. `Cargo.toml` -> `version` (line 3).
2. `npm/dry4ts/package.json` -> `version`.
3. `npm/dry4ts/package.json` -> all five `optionalDependencies` pins
   (`@dry4ts/linux-x64-gnu`, `@dry4ts/linux-arm64-gnu`, `@dry4ts/darwin-x64`,
   `@dry4ts/darwin-arm64`, `@dry4ts/win32-x64-msvc`).
4-8. Each platform package `version`:
   `npm/@dry4ts/linux-x64-gnu/package.json`,
   `npm/@dry4ts/linux-arm64-gnu/package.json`,
   `npm/@dry4ts/darwin-x64/package.json`,
   `npm/@dry4ts/darwin-arm64/package.json`,
   `npm/@dry4ts/win32-x64-msvc/package.json`.

The launcher's `version` is the source of truth: at release time
`npm/scripts/generate-packages.mjs` reads it and re-syncs the platform package
versions and the `optionalDependencies` pins from it. Even so, keep all six in
sync in the commit so local checkouts and `npm install` from source resolve
correctly.

Update by hand (or with your editor's find-and-replace) to keep this portable
across macOS and Linux -- avoid `sed -i` since its in-place flag differs between
GNU and BSD sed. After editing, confirm every file agrees:

```bash
grep -R '"version"' npm/dry4ts/package.json npm/@dry4ts/*/package.json
grep '^version' Cargo.toml
# every line should show the same X.Y.Z
```

Example `Cargo.toml`:

```toml
[package]
name = "dry4ts"
version = "0.2.0"   # was 0.1.0
edition = "2024"
```

If you keep a hand-maintained `CHANGELOG.md`, add the entry now. There is no
release-please or any other changelog automation in this repo, so nothing is
generated for you.

### Step 3: Build and Verify Locally

```bash
cargo build --release

target/release/dry4ts --version
# should print the new X.Y.Z

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

### Step 4: Commit the Version Bump

```bash
git add Cargo.toml Cargo.lock \
        npm/dry4ts/package.json \
        npm/@dry4ts/*/package.json

git commit -m "chore(release): v0.2.0

Bump crate, launcher, platform packages, and optionalDependency pins to 0.2.0."
```

### Step 5: Create the Annotated Tag

The push of a `vX.Y.Z` tag is the release trigger. The tag must be annotated.

```bash
git tag -a v0.2.0 -m "Release v0.2.0"
```

### Step 6: Push

```bash
git push origin main
git push origin v0.2.0
```

Pushing the tag starts `.github/workflows/release.yml`, which:

1. Builds the `dry4ts` binary for all five targets (aarch64 Linux via `cross`,
   the rest natively).
2. Smoke-tests each artifact through the launcher (`node npm/dry4ts/bin/dry4ts.js --help`).
3. Runs `npm/scripts/generate-packages.mjs` to stamp each platform package with
   its binary, os/cpu/libc fields, and the launcher's version.
4. Publishes the five `@dry4ts/<platform>` packages, then the `dry4ts` launcher,
   to npm.

Publishing uses npm OIDC trusted publishing (the workflow's `id-token: write`
permission). There is no `NPM_TOKEN` secret and no crates.io step. Each package
-- `dry4ts` and every `@dry4ts/*` -- must list this repo and workflow as its
trusted publisher in its npm settings. The publish step skips any package whose
exact version is already on the registry, so a re-run is safe.

## Post-Release Verification

```bash
gh run watch                       # watch the release workflow
gh run list --limit 1              # confirm it succeeded
```

Once the workflow is green, verify the published launcher end to end:

```bash
npx dry4ts@0.2.0 --help            # resolves the platform binary from npm
npx dry4ts@0.2.0 --version         # should print 0.2.0
```

## Rollback Plan

dry4ts is on npm only, so rollback is an npm operation -- there is no crates.io
yank.

### Option 1: Patch release (preferred)

Fix forward. Land the fix, bump to the next PATCH, and run this workflow again.

```bash
# fix the bug, then:
cargo test
# bump all six version slots to the next patch (e.g. 0.2.1), commit, tag, push
```

### Option 2: Deprecate the bad version

Leave it installable but warn anyone who pulls it.

```bash
npm deprecate dry4ts@0.2.0 "Broken release; use 0.2.1 or later."
# optionally deprecate the matching platform packages too:
npm deprecate "@dry4ts/linux-x64-gnu@0.2.0" "Broken release; use 0.2.1 or later."
```

NOTE: `npm unpublish` is only possible within npm's narrow unpublish window and
breaks anyone already depending on the version. Prefer a patch release or a
deprecation over unpublishing.

### Option 3: Revert the tag (before publish completes)

If the tag was pushed but you caught a problem before relying on the published
output, delete the tag and the GitHub run, then re-cut once fixed.

```bash
git tag -d v0.2.0
git push origin :refs/tags/v0.2.0
```

This does not retract anything already published to npm -- use Option 1 or 2 for
that.

## Release Script (Optional)

Save as `scripts/ship.sh`. It runs the gate, builds, and verifies; it leaves the
six version edits, commit, and tag to you so the lockstep bump stays deliberate.

```bash
#!/bin/bash
set -euo pipefail

if [ $# -ne 1 ]; then
    echo "Usage: $0 <version>"
    echo "Example: $0 0.2.0"
    exit 1
fi

NEW_VERSION=$1

echo "[ship] release checks for v$NEW_VERSION"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

echo "[ship] update the version in all six files by hand, then re-run this script:"
echo "  - Cargo.toml (version)"
echo "  - npm/dry4ts/package.json (version + 5 optionalDependencies pins)"
echo "  - npm/@dry4ts/<platform>/package.json (version, x5)"

echo "[ship] building release binary"
cargo build --release

echo "[ship] verifying binary reports v$NEW_VERSION"
target/release/dry4ts --version | grep -q "$NEW_VERSION" \
    || { echo "[FAIL] binary version does not match $NEW_VERSION"; exit 1; }

echo "[ship] confirming all six version slots agree"
grep -Rh '"version"' npm/dry4ts/package.json npm/@dry4ts/*/package.json \
    | grep -q "\"$NEW_VERSION\"" \
    || { echo "[FAIL] npm package versions out of sync"; exit 1; }

echo "[ship] checks pass. Commit, then:"
echo "  git tag -a v$NEW_VERSION -m \"Release v$NEW_VERSION\""
echo "  git push origin main && git push origin v$NEW_VERSION"
```

Usage:

```bash
chmod +x scripts/ship.sh
./scripts/ship.sh 0.2.0
```

## Version History Reference

```bash
git tag -l "v*"             # list all version tags
git log --oneline --tags    # commits with tags
```

## Common Issues

### Issue: workflow fails after the tag push

Fix on `main`, delete the tag, and re-create it.

```bash
git checkout main
# apply fix
cargo test
git commit -am "fix: release build issue"
git push origin main

git tag -d v0.2.0
git push origin :refs/tags/v0.2.0
git tag -a v0.2.0 -m "Release v0.2.0 (rebuild)"
git push origin v0.2.0
```

The publish step skips any platform package already on the registry, so a partial
publish followed by a re-run completes only the missing packages.

### Issue: version mismatch after bump

`target/release/dry4ts --version` shows the old version.

```bash
cargo update -p dry4ts   # resync Cargo.lock
cargo build --release
target/release/dry4ts --version
```

### Issue: npm version slots out of sync

The launcher version, its five `optionalDependencies` pins, and the five platform
package versions must all be equal. Re-check:

```bash
grep -R '"version"' npm/dry4ts/package.json npm/@dry4ts/*/package.json
grep -n 'optionalDependencies' -A6 npm/dry4ts/package.json
```

Fix any stragglers by hand so all six read the same X.Y.Z.

## Security Considerations

dry4ts only reads files -- it never spawns a shell or runs user commands -- so the
release surface is small. Before tagging:

- [ ] No secrets committed (no API keys, tokens, or `.env` files).
- [ ] npm publish stays on OIDC trusted publishing; do not add an `NPM_TOKEN`
      secret to the workflow.
- [ ] Dependency changes (oxc, serde, thiserror, proptest) are intentional and
      `Cargo.lock` is committed.
