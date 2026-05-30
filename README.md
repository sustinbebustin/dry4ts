# dry4ts

dry4ts is a structural duplicate-code finder for TypeScript and TSX. It looks
past names and literals to the shape of your code, so declarations that were
copied once and have since drifted apart still turn up as a matching pair,
reported by file and line range.

It is a single Rust binary delivered through npm. `npx dry4ts .` runs it with no
toolchain, build step, or download to manage.

## Why shape, not text

Copy-pasted code rarely stays identical. Variables get renamed, constants
change, a field is added on one side. Plain text search misses those pairs, and
exact-clone detectors do too. dry4ts throws away the parts that drift -- every
identifier, member name, and literal value -- and compares only what remains:
the arrangement of statements, control flow, operators, and modifiers. Two
declarations with nothing in common but their structure still score highly.

## How it works

dry4ts walks each source file and picks out the declarations worth comparing:
functions, methods, arrow functions, classes, interfaces, type aliases, enums,
constructors, and accessors. Each one is rewritten into a normalized form that
keeps its structural kinds and operator/modifier markers but drops names and
values. dry4ts then fingerprints that form at every level -- the whole
declaration and each node within it -- and gathers the results into a set.

Two declarations are then scored by how much their fingerprint sets overlap,
using the Jaccard ratio:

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

## Install

Run it once, without installing anything:

```bash
npx dry4ts .
```

Or keep it as a dev dependency and wire it into a script:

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

The prebuilt binary for your platform comes down automatically as an optional
dependency -- there is nothing to compile and no separate download.

## Usage

```bash
dry4ts [options] [file-or-directory ...]
```

Options:

```text
--threshold N   report pairs scoring at least N (0.0-1.0); default 0.82
--min-lines N   skip candidates shorter than N source lines; default 4
--min-nodes N   skip candidates with fewer than N normalized nodes; default 20
--format F      "text" or "json"; default text
--json          shorthand for --format json
--text          shorthand for --format text
--help, -h      print this help
```

Examples:

```bash
dry4ts .
dry4ts src/foo.ts src/bar.ts
dry4ts --json --threshold 0.9 ./src
```

Every path on the command line feeds into one shared comparison set, so
candidates from different arguments are matched against each other. A directory
argument is walked recursively for `.ts`, `.tsx`, `.mts`, and `.cts` files;
`.git`, `node_modules`, and `dist` are skipped.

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

## Exit codes

- `0` -- ran successfully (with or without matches); also `--help`.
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
binary package per platform (`npm/@dry4ts/<platform>`). See `npm/README.md` for
how those platform packages are built and published.

Parsing is handled by [oxc](https://oxc.rs), a fast Rust TypeScript and JSX
parser.

## License

MIT. Copyright (c) 2026 sustinbebustin.
