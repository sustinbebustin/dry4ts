# dry4ts

## What is dry4ts?

A single Rust binary, delivered through npm, that finds **structural duplicate
code** in TypeScript and TSX. It looks past names and literals to the shape of
your code, so a declaration that was copied once and has since drifted apart
still turns up as a matching pair.

1. `npx dry4ts .` walks your sources and picks out the declarations worth
   comparing -- functions, methods, arrow functions, classes, interfaces, type
   aliases, enums, constructors, and accessors.
2. Each one is normalized: identifiers, member names, and literal values are
   thrown away, and only the structure is kept -- statements, control flow,
   operators, and modifiers.
3. The normalized shapes are fingerprinted and scored pairwise. Any pair scoring
   at or above the threshold is reported, by file and line range.

The result: copy-pasted code that has since been renamed, retyped, or lightly
edited still shows up as a duplicate -- the kind of pair that plain text search
and exact-clone detectors both miss.

## Why shape, not text

Copy-pasted code rarely stays identical. Variables get renamed, constants
change, a field is added on one side. Plain text search misses those pairs, and
exact-clone detectors do too. dry4ts throws away the parts that drift -- every
identifier, member name, and literal value -- and compares only what remains:
the arrangement of statements, control flow, operators, and modifiers. Two
declarations with nothing in common but their structure still score highly.

## Prerequisites

- [Node.js](https://nodejs.org/) -- any current version, for the `npx` / npm
  path below.

That is all. The prebuilt binary for your platform is fetched automatically as
an optional dependency; there is nothing to compile and no separate download.

## Install

### Run it once, with npx

```bash
npx dry4ts .
```

No install, no toolchain, no build step.

### As a dev dependency

Keep it in a project and wire it into a script:

```bash
npm install --save-dev dry4ts
```

```json
{
  "scripts": {
    "dupes": "dry4ts src"
  }
}
```

Then `npm run dupes` scans `src` on demand or in CI.

## Quick start

1. Scan the current directory.

```bash
dry4ts .
```

2. Scan specific files or directories. Every path feeds one shared comparison
   set, so candidates from different arguments are matched against each other.

```bash
dry4ts src/foo.ts src/bar.ts
```

3. Tighten or loosen what counts as a duplicate, and switch to machine output.

```bash
dry4ts --threshold 0.9 ./src
dry4ts --json --threshold 0.9 ./src
```

A directory argument is walked recursively for `.ts`, `.tsx`, `.mts`, and `.cts`
files; `.git`, `node_modules`, and `dist` are skipped.

## How it works

dry4ts rewrites each candidate declaration into a normalized form that keeps its
structural kinds and operator/modifier markers but drops names and values. It
then fingerprints that form at every level -- the whole declaration and each
node within it -- and gathers the results into a set.

Two declarations are scored by how much their fingerprint sets overlap, using
the Jaccard ratio:

```text
score = fingerprints present in both / fingerprints present in either
```

`1.0` means the two normalized shapes are indistinguishable. The score drops as
each side gains structure the other lacks. Any pair scoring at or above
`--threshold` (default `0.82`) is reported.

Structure that survives normalization includes:

- the shape of functions, methods, and arrow functions
- parameter lists and type annotations
- statement blocks and their order
- control flow: `if`, `for`, `for-of`, `while`, `switch`
- assignments, returns, calls, property access, and indexing
- array, object, and JSX literals
- operators (`+`, `===`, `&&`, `||`, and the rest)
- modifiers (`export`, `async`, `public`, `private`, `static`, `readonly`)

For instance, these two validators share no names, fields, messages, or bounds,
yet they normalize to the same shape -- so dry4ts scores them `1.0`:

```ts
function validateProfile(input: ProfileDraft): string[] {
  const problems: string[] = [];
  if (input.displayName.trim() === "") {
    problems.push("display name is required");
  }
  if (input.age < 13) {
    problems.push("age is below the minimum");
  }
  return problems;
}

function checkVenue(form: VenueForm): string[] {
  const issues: string[] = [];
  if (form.title.trim() === "") {
    issues.push("title is required");
  }
  if (form.capacity < 1) {
    issues.push("capacity is below the minimum");
  }
  return issues;
}
```

## Usage

```bash
dry4ts [options] [file-or-directory ...]
```

| Option | Default | What it does |
|---|---|---|
| `--threshold N` | `0.82` | Report pairs scoring at least N (`0.0`-`1.0`). |
| `--min-lines N` | `4` | Skip candidates shorter than N source lines. |
| `--min-nodes N` | `20` | Skip candidates with fewer than N normalized nodes. |
| `--format F` | `text` | Output format: `text` or `json`. |
| `--json` | | Shorthand for `--format json`. |
| `--text` | | Shorthand for `--format text`. |
| `--help`, `-h` | | Print help and exit. |

With no path given, dry4ts scans the current directory.

## Output

The default text format is meant to be skimmed:

```text
DUPLICATE score=0.91
  src/forms/profile.ts:8-19
  src/forms/venue.ts:24-35
```

The JSON format is meant for other tools. Each entry pairs two locations with
its score and the normalized node count on each side:

```json
{
  "candidates": [
    {
      "score": 0.91,
      "left": {"file": "src/forms/profile.ts", "start_line": 8, "end_line": 19},
      "right": {"file": "src/forms/venue.ts", "start_line": 24, "end_line": 35},
      "left_nodes": 54,
      "right_nodes": 54
    }
  ]
}
```

With no matches, text mode prints `No duplicate candidates found.` and JSON mode
prints `{ "candidates": null }`.

### Exit codes

- `0` -- ran successfully, with or without matches; also `--help`.
- `1` -- a file could not be read, or a directory walk failed.
- `2` -- a bad argument or parse error (the message and usage go to stderr).

A file that cannot be parsed is not an error: dry4ts notes it on stderr, skips
it, and keeps scanning the rest, still exiting `0`. Exit `1` is reserved for
genuine I/O failures -- an unreadable file or a directory walk that fails.

## Development

dry4ts is a single Rust crate. Build and test it with cargo:

```bash
cargo build --release
cargo test
cargo run -- --help
cargo run -- --threshold 0.75 .
```

The npm side lives under `npm/`: a launcher package (`npm/dry4ts`) plus one
binary package per platform (`npm/@dry4ts/<platform>`). See
[`npm/README.md`](./npm/README.md) for how those platform packages are built and
published.

Parsing is handled by [oxc](https://oxc.rs), a fast Rust TypeScript and JSX
parser.

## License

[MIT](./LICENSE)
