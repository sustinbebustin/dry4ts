// Generates the @dry4ts/<code-target> platform packages for a release.
//
// For each platform: refresh @dry4ts/<code-target>/package.json with the
// correct os/cpu/(libc) fields, copy the downloaded build artifact into the
// package directory as dry4ts(.exe), and chmod it executable. Also sync the
// main dry4ts package.json version and its exact-pinned optionalDependencies.
// Pure file I/O, no network.
//
// Layout assumptions (matching the release workflow):
//   npm/                          -- this directory's parent
//   npm/dry4ts/package.json       -- main launcher package
//   npm/@dry4ts/<target>/         -- platform packages
//   <artifactsDir>/dry4ts-<target>(.exe) -- downloaded build artifacts
//
// Usage: node generate-packages.mjs [artifactsDir]
//   artifactsDir defaults to ./artifacts relative to the repo root.

import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const scriptDir = dirname(fileURLToPath(import.meta.url));
const npmDir = resolve(scriptDir, "..");
const repoRoot = resolve(npmDir, "..");

// code-target -> npm platform fields. `binary` is the file name inside the
// package; the launcher resolves "@dry4ts/<codeTarget>/<binary>".
const PLATFORMS = [
  { codeTarget: "linux-x64-gnu", os: ["linux"], cpu: ["x64"], libc: ["glibc"], binary: "dry4ts" },
  { codeTarget: "linux-arm64-gnu", os: ["linux"], cpu: ["arm64"], libc: ["glibc"], binary: "dry4ts" },
  { codeTarget: "darwin-x64", os: ["darwin"], cpu: ["x64"], binary: "dry4ts" },
  { codeTarget: "darwin-arm64", os: ["darwin"], cpu: ["arm64"], binary: "dry4ts" },
  { codeTarget: "win32-x64-msvc", os: ["win32"], cpu: ["x64"], binary: "dry4ts.exe" },
];

function readJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function writeJson(path, value) {
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`);
}

function main() {
  const artifactsDir = resolve(process.argv[2] ?? join(repoRoot, "artifacts"));

  const mainPackagePath = join(npmDir, "dry4ts", "package.json");
  const mainPackage = readJson(mainPackagePath);
  const version = mainPackage.version;
  const license = mainPackage.license;
  const repository = mainPackage.repository;
  const homepage = mainPackage.homepage;
  const author = mainPackage.author;

  const optionalDependencies = {};

  for (const platform of PLATFORMS) {
    const packageName = `@dry4ts/${platform.codeTarget}`;
    const packageDir = join(npmDir, "@dry4ts", platform.codeTarget);
    mkdirSync(packageDir, { recursive: true });

    const packageJson = {
      name: packageName,
      version,
      description: `${platform.codeTarget} binary for dry4ts.`,
      license,
      author,
      repository,
      homepage,
      os: platform.os,
      cpu: platform.cpu,
      ...(platform.libc ? { libc: platform.libc } : {}),
      files: [platform.binary],
      publishConfig: { executableFiles: [platform.binary] },
    };
    writeJson(join(packageDir, "package.json"), packageJson);

    const artifactName = platform.binary === "dry4ts.exe"
      ? `dry4ts-${platform.codeTarget}.exe`
      : `dry4ts-${platform.codeTarget}`;
    const artifactPath = join(artifactsDir, artifactName);
    if (existsSync(artifactPath)) {
      const target = join(packageDir, platform.binary);
      copyFileSync(artifactPath, target);
      chmodSync(target, 0o755);
      console.log(`packed ${packageName}: ${artifactName} -> ${platform.binary}`);
    } else {
      console.warn(`warning: artifact ${artifactName} not found; ${packageName} package.json refreshed without a binary`);
    }

    // Exact pin (not ^) so the matching platform package is auto-selected.
    optionalDependencies[packageName] = version;
  }

  mainPackage.optionalDependencies = optionalDependencies;
  writeJson(mainPackagePath, mainPackage);
  console.log(`synced ${mainPackagePath} to version ${version}`);
}

main();
