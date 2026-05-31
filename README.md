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
files; `.git`, `node_modules`, and `dist` are always skipped, plus anything your
[config](#configuration) or `--ignore` excludes. dry4ts does **not** read your
`.gitignore` -- excludes are explicit, so committed noise (tests, generated
files) is filtered only when you say so.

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
| `--ignore GLOB` | | Exclude paths matching GLOB (repeatable; gitignore-style). |
| `--config PATH` | | Use PATH as the config file, skipping discovery. |
| `--no-config` | | Ignore any `.dry4tsrc.json` discovery. |
| `--fail-on-found` | | Exit `3` if any duplicate pairs are reported. |
| `--help`, `-h` | | Print help and exit. |

With no path given, dry4ts scans the current directory. CLI flags override the
config file, which overrides the built-in defaults.

## Configuration

Commit a `.dry4tsrc.json` so your `package.json` script and CI stop being flag
soup. Every key is optional and mirrors a CLI flag:

```json
{
  "threshold": 0.85,
  "minLines": 6,
  "minNodes": 24,
  "format": "text",
  "ignorePatterns": ["**/*.test.{ts,tsx}", "**/types/database.ts"],
  "failOnFound": true
}
```

| Key | Type | Same as |
|---|---|---|
| `threshold` | number | `--threshold` |
| `minLines` | integer | `--min-lines` |
| `minNodes` | integer | `--min-nodes` |
| `format` | `"text"` \| `"json"` | `--format` |
| `ignorePatterns` | string[] | repeated `--ignore` |
| `failOnFound` | boolean | `--fail-on-found` |

An unknown key (a typo like `minLine`) is an error, not a silent no-op.

**Discovery.** dry4ts walks up from the current directory to the first
`.dry4tsrc.json`, so a scan launched from a package subdir still picks up the
workspace-root config. `--config PATH` loads an exact file and skips discovery;
`--no-config` disables discovery entirely.

**Precedence.** A CLI flag overrides the config file, which overrides the
built-in defaults -- per field, so setting `threshold` in the config does not
disturb the default `minLines`.

**Ignore patterns** use gitignore-style globs and are *exclude-only* (a leading
`!` is rejected -- there is no re-include). They apply at the **file** level, so
`**/*.test.ts` drops just the test files while their siblings are still scanned,
and a matched **directory** (`build`, `src/generated`) prunes its whole subtree.
The built-in `.git`, `node_modules`, and `dist` skips are always in effect and
cannot be turned off. The layers stack: built-ins, then config `ignorePatterns`,
then `--ignore`. dry4ts does not consult `.gitignore`.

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
- `2` -- a bad argument or a configuration error: an unknown flag, a malformed
  or unreadable config file, an unknown `format`, or an invalid ignore glob
  (the message and usage go to stderr).
- `3` -- ran successfully **and** reported at least one duplicate, only when
  `--fail-on-found` (or `failOnFound` in the config) is set. Off by default, so
  a bare scan still exits `0` whether or not it finds duplicates.

A file that cannot be parsed is not an error: dry4ts notes it on stderr, skips
it, and keeps scanning the rest, still exiting `0` (or `3` under
`--fail-on-found`). Exit `1` is reserved for genuine I/O failures -- an
unreadable file or a directory walk that fails.

## Scope and limitations

dry4ts is a structural clone detector. It operates on AST shape after erasing identifiers
and literal values, so it targets Type-1 (exact) and Type-2 (renamed identifiers,
changed literals) clones -- the core strength, verified by the labeled corpus at
precision/recall/F1 == 1.0 at the default threshold of 0.82. See
`.claude/rules/oxc-normalization.md` for the full normalization contract.

### What structural detection catches

- **Type-1 (exact clones)**: structurally identical declarations, including all literal
  values, report a Jaccard score of 1.0.
- **Type-2 (renamed/literal-changed clones)**: identifiers, member names, string and
  numeric literals, template elements, and JSX text are all erased before scoring. Two
  declarations that were copy-pasted and then had variables renamed or constants changed
  are indistinguishable from the originals and score 1.0.
- **Operator and modifier distinctions survive**: `op:Addition` vs `op:Multiplication`,
  `mod:public` vs `mod:private`, `mod:async`, `mod:static`, etc. are retained as
  sorted marker leaves and participate in scoring.

### What structural detection intentionally does not catch

- **Type-4 semantic clones**: declarations that compute the same result through
  different algorithms (e.g. a bubble sort and a merge sort) have different structures
  and score low. dry4ts does not attempt semantic equivalence.
- **Control-flow and syntax-form refactors (Type-3 near-misses below threshold)**:
  common refactors that preserve behavior but change the AST shape score below the
  default threshold and are not reported:
  - `for`-of vs `while` vs C-style `for` (each is a distinct `AstType` tag; no
    canonicalization is applied)
  - `if`/`else` vs ternary (`ConditionalExpression` vs `IfStatement`)
  - if-guard vs `&&`-guard
  - statement body vs `try`/`catch`-wrapped body
  Function declaration vs `const` arrow function scores just above 0.82 and is reported;
  the threshold boundary is sensitive near this class of refactors.
- **JSX element-name blindness**: JSX opening/closing element names are `JSXIdentifier`
  nodes, which are in the dropped-identifier set. Two components that render the same
  structural shape but different element types (e.g. `<div>` vs `<section>`) score 1.0.
- **Set-not-multiset Jaccard and repeated identical statements**: `fingerprints()` builds
  a `HashSet`, so repeated identical subtrees collapse to one entry. A function body that
  repeats the same statement shape N times produces the same fingerprint set as one with
  that statement once. This means statement-count differences within a body of repeated
  identical shapes are not reflected in the Jaccard score. This is a deliberate design
  choice (documented in `.claude/rules/oxc-normalization.md`: "identical repeated subtrees
  count once") that makes the score robust to statement duplication within a declaration,
  at the cost of count-sensitivity.
- **Literal-value erasure collapsing switch dispatch tables**: two `switch` statements
  with the same number of cases but entirely different case-label values and bodies
  that share the same statement shape (e.g. all arms return a literal) produce identical
  fingerprint sets and score 1.0. Only the case count and the per-arm statement shapes
  distinguish switches; literal values and identifier names in case labels are dropped.

These are the honest boundaries that make the tool's reports trustworthy: within its
stated scope (Type-1 and Type-2 clones), precision and recall are both 1.0 at the
default threshold.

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
