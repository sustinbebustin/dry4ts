#!/usr/bin/env node
"use strict";

// Standalone-binary launcher. Resolves the platform-specific dry4ts binary from
// the matching @dry4ts/<platform> optional dependency and spawns it, forwarding
// argv, stdio, and the exit code. No build or download step: the platform
// package ships a prebuilt binary that npm/pnpm/yarn install only when the
// current os/cpu/libc matches.

const { spawnSync } = require("node:child_process");

// platform key -> { package: "@dry4ts/<code-target>", binary: "dry4ts(.exe)" }.
// Keys are `${platform}-${arch}` plus a `-musl`/`-gnu` libc suffix on Linux.
//
// This map is the full set of targets the launcher knows how to spawn. It is
// intentionally broader than PUBLISHED below: a key here with no published
// package (e.g. the musl and win32-arm64 targets) is a recognized host for
// which no prebuilt binary ships yet, so the not-installed error can say so
// instead of wrongly blaming a missing optional dependency.
const PLATFORMS = {
  "linux-x64-gnu": { package: "@dry4ts/linux-x64-gnu", binary: "dry4ts" },
  "linux-x64-musl": { package: "@dry4ts/linux-x64-musl", binary: "dry4ts" },
  "linux-arm64-gnu": { package: "@dry4ts/linux-arm64-gnu", binary: "dry4ts" },
  "linux-arm64-musl": { package: "@dry4ts/linux-arm64-musl", binary: "dry4ts" },
  "darwin-x64": { package: "@dry4ts/darwin-x64", binary: "dry4ts" },
  "darwin-arm64": { package: "@dry4ts/darwin-arm64", binary: "dry4ts" },
  "win32-x64-msvc": { package: "@dry4ts/win32-x64-msvc", binary: "dry4ts.exe" },
  "win32-arm64-msvc": { package: "@dry4ts/win32-arm64-msvc", binary: "dry4ts.exe" },
};

// The platform packages actually published to npm and listed as
// optionalDependencies of this launcher. Keep in sync with package.json. A
// target in PLATFORMS but not here has no prebuilt binary available.
const PUBLISHED = new Set([
  "linux-x64-gnu",
  "linux-arm64-gnu",
  "darwin-x64",
  "darwin-arm64",
  "win32-x64-msvc",
]);

// Detect musl vs glibc on Linux. Prefer the runtime glibc version reported by
// process.report; fall back to scanning shared objects, then `ldd --version`.
function isMusl() {
  try {
    const report = process.report.getReport();
    const header = report && report.header;
    if (header && header.glibcVersionRuntime) {
      return false;
    }
    const sharedObjects = (header && header.sharedObjects) || [];
    if (sharedObjects.some((so) => /libc\.musl-|ld-musl-/.test(so))) {
      return true;
    }
    if (header && Object.prototype.hasOwnProperty.call(header, "glibcVersionRuntime")) {
      return false;
    }
  } catch {
    // process.report unavailable; fall through to ldd.
  }
  try {
    const result = spawnSync("ldd", ["--version"], { encoding: "utf8" });
    const output = `${result.stdout || ""}${result.stderr || ""}`;
    return /musl/.test(output);
  } catch {
    return false;
  }
}

function platformKey() {
  const { platform, arch } = process;
  if (platform === "linux") {
    const libc = isMusl() ? "musl" : "gnu";
    return `${platform}-${arch}-${libc}`;
  }
  if (platform === "win32") {
    return `${platform}-${arch}-msvc`;
  }
  return `${platform}-${arch}`;
}

function fail(message) {
  process.stderr.write(`dry4ts: ${message}\n`);
  process.exit(1);
}

function resolveBinary() {
  // Escape hatch matching esbuild/biome: an explicit binary path override.
  if (process.env.DRY4TS_BINARY) {
    return process.env.DRY4TS_BINARY;
  }
  const key = platformKey();
  const entry = PLATFORMS[key];
  if (!entry) {
    fail(
      `unsupported platform ${key}. Supported platforms: ${Object.keys(PLATFORMS).join(", ")}. ` +
        "Set DRY4TS_BINARY to a local build to override.",
    );
  }
  const subpath = `${entry.package}/${entry.binary}`;
  try {
    return require.resolve(subpath);
  } catch {
    if (PUBLISHED.has(key)) {
      fail(
        `the ${entry.package} package is not installed. Reinstall dry4ts with optional ` +
          "dependencies enabled (npm install --include=optional), or set DRY4TS_BINARY to a local build.",
      );
    }
    fail(
      `no prebuilt dry4ts binary is published for ${key} yet (the ${entry.package} package ` +
        "does not exist on npm). Build dry4ts from source and set DRY4TS_BINARY to point at it.",
    );
  }
}

function main() {
  const binary = resolveBinary();
  const result = spawnSync(binary, process.argv.slice(2), {
    stdio: "inherit",
    shell: false,
  });
  if (result.error) {
    throw result.error;
  }
  process.exit(result.status === null ? 1 : result.status);
}

main();
