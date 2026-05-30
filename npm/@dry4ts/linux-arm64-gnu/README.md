# @dry4ts/linux-arm64-gnu

Platform binary package for [dry4ts](https://github.com/sustinbebustin/dry4ts),
a structural duplicate-code finder for TypeScript and TSX.

This package ships the prebuilt `dry4ts` binary for `linux-arm64-gnu`. npm installs it
automatically as an optional dependency of `dry4ts` only when the host
`os`/`cpu`/`libc` match; the `dry4ts` launcher then resolves and runs it.

NOTE: The binary in this package is produced by the release CI cross-build
matrix (`.github/workflows/release.yml`) and is not committed to the repository.
This directory holds only the package metadata until CI populates it at release
time.
