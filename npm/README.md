# npm distribution

dry4ts ships as a self-contained Rust binary via npm, following the
standalone-binary model (like oxlint and biome): a small launcher package picks
the matching prebuilt binary at runtime.

## Layout

- `dry4ts/` -- the main published package. Contains the launcher
  (`bin/dry4ts.js`) and exact-pinned `optionalDependencies` on every platform
  package, so npm/pnpm/yarn install only the one matching the host
  os/cpu/libc.
- `@dry4ts/<code-target>/` -- platform packages. Each carries `os`/`cpu`/(`libc`)
  fields and a single prebuilt binary. Only the binary's metadata is committed;
  the binary itself is produced and copied in by CI (`scripts/generate-packages.mjs`).
- `scripts/generate-packages.mjs` -- run in the CI publish job. Refreshes each
  platform `package.json`, copies the downloaded build artifact in, chmods it
  executable, and syncs the main package version + `optionalDependencies`.

## Scaffolded platform packages

Committed: `linux-x64-gnu`, `linux-arm64-gnu`, `darwin-x64`, `darwin-arm64`,
`win32-x64-msvc`. The host platform package built and verified locally is
`linux-x64-gnu`; the rest are populated by the CI cross-build matrix at release
time (no binary is committed to the repository).

## Optional platform packages (not scaffolded by default)

The launcher's `PLATFORMS` map already includes keys for additional targets, so
adding support is just creating the package plus a CI matrix entry:

- `@dry4ts/linux-x64-musl` (`libc: ["musl"]`)
- `@dry4ts/linux-arm64-musl` (`libc: ["musl"]`)
- `@dry4ts/win32-arm64-msvc`

## Local override

Set `DRY4TS_BINARY` to an absolute path to bypass platform resolution and run a
local build (useful for development and CI smoke tests).
