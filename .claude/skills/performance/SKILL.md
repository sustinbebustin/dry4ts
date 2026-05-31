---
name: performance
description: dry4ts performance optimization - scan throughput, peak memory, and graceful behavior on large or pathological TS/TSX trees
---

# dry4ts Performance

Systematic performance analysis and optimization for dry4ts, focusing on **end-to-end scan throughput**, **peak memory on a large repo**, and **graceful behavior on pathological inputs** (huge or deeply-nested files).

dry4ts is a batch tree-scanner: it walks a directory, parses each `.ts`/`.tsx`/`.mts`/`.cts` file once with oxc, normalizes each candidate declaration, fingerprints every subtree, and then compares every candidate against every other. Cost lives in four places, in roughly increasing risk: directory walk, oxc parsing, normalization plus fingerprinting, and the O(n^2) pairwise Jaccard pass. Optimize what the measurement actually points at; do not guess.

## When to Use

- **After scanning-path changes**: the directory walk, `scan_file`, the normalizer, or `find_duplicates`.
- **When a scan feels slow** on a real repository, or memory climbs on a large tree.
- **Before tightening or relaxing defaults** (`--min-lines`, `--min-nodes`, `--threshold`), since candidate count drives the quadratic pass.
- **Proactive**: after any change that touches `src/duplicate_finder.rs`, `src/normalizer.rs`, or `src/normalized_node.rs`.

## Performance Targets

These are working targets, not hard CI gates. Measure on a fixed large fixture tree so numbers are comparable across runs.

| Metric | Target | Verification Method |
|--------|--------|---------------------|
| **Scan throughput** | >= 5 MB/sec of source on a release build | `hyperfine 'dry4ts <dir>'` against a fixed fixture tree, divide by total source bytes |
| **Peak memory** | < 100 MB resident on a large repo (thousands of files) | `/usr/bin/time -v dry4ts <dir>` (Linux) |
| **Pathological input** | no panic, bounded memory on a huge or deeply-nested single file | run against a crafted fixture; confirm exit 0/1 and no abort |
| **Candidate growth** | sub-quadratic wall time as files are added | scan 1x, 2x, 4x copies of a fixture; wall time should not grow faster than ~n^2 in candidate count |

NOTE: dry4ts never spawns a shell and never runs user commands; it only reads files. The relevant threat surface for resource use is large inputs and the quadratic comparison, not command execution.

## Performance Analysis Workflow

The spine is always: establish a baseline -> make one change -> re-measure -> compare -> profile the hottest path. Never change two things at once.

### 1. Establish Baseline

Build release first; the dev profile is not representative.

```bash
cargo build --release

# Throughput baseline against a fixed fixture tree
hyperfine 'target/release/dry4ts ./fixtures/large-tree' \
  --warmup 1 --export-json /tmp/baseline_scan.json

# Peak memory baseline (Linux)
/usr/bin/time -v target/release/dry4ts ./fixtures/large-tree 2>&1 \
  | grep "Maximum resident set size" > /tmp/baseline_memory.txt

# Peak memory baseline (macOS)
/usr/bin/time -l target/release/dry4ts ./fixtures/large-tree 2>&1 \
  | grep "maximum resident set size" > /tmp/baseline_memory.txt
```

### 2. Make One Change

Implement a single optimization. Keep the diff small enough to attribute the result to it.

### 3. Rebuild and Measure

```bash
cargo build --release

hyperfine 'target/release/dry4ts ./fixtures/large-tree' \
  --warmup 1 --export-json /tmp/after_scan.json

/usr/bin/time -v target/release/dry4ts ./fixtures/large-tree 2>&1 \
  | grep "Maximum resident set size" > /tmp/after_memory.txt
```

### 4. Compare Results

```bash
# Wall-time comparison, baseline vs candidate binary
hyperfine \
  './baseline/dry4ts ./fixtures/large-tree' \
  'target/release/dry4ts ./fixtures/large-tree' \
  --warmup 1

# Example output:
#   Benchmark 1: ./baseline/dry4ts ./fixtures/large-tree
#     Time (mean +/- s):     820 ms +/-  12 ms
#   Benchmark 2: target/release/dry4ts ./fixtures/large-tree
#     Time (mean +/- s):     610 ms +/-   9 ms
#
#   Summary
#     'target/release/dry4ts ./fixtures/large-tree' ran 1.34 times faster

# Peak memory comparison
diff /tmp/baseline_memory.txt /tmp/after_memory.txt
```

### 5. Profile the Hot Path

If wall time regressed (or you want to know where the budget goes), profile rather than speculate.

```bash
cargo install flamegraph

# Profile a release scan of the fixture tree
cargo flamegraph -- ./fixtures/large-tree

# Open flamegraph.svg and look for:
# - oxc_parser::Parser::parse        (parse cost)
# - NormalizedNode::fingerprint /    (fingerprint string-building churn)
#   collect_fingerprints
# - duplicate_finder::similarity     (the O(n^2) Jaccard pass)
```

For heap allocation pressure, attribute allocations with DHAT.

```bash
# Add to a profiling build only (behind a feature/cfg, never in the shipped binary):
#   #[global_allocator]
#   static ALLOC: dhat::Alloc = dhat::Alloc;
# then run and inspect dhat-heap.json, or:
valgrind --tool=dhat target/release/dry4ts ./fixtures/large-tree
```

## Common Performance Issues

### Issue 1: [IMPORTANT] oxc parse cost / re-parsing files

**Symptom**: flamegraph dominated by `oxc_parser::Parser::parse`; throughput scales with total source bytes, not candidate count.

Parsing is unavoidable work, but it must happen exactly once per file. `scan_file` reads the file, builds a fresh `Allocator`, parses once, and visits the resulting program. The risk is accidentally parsing the same file twice (for example, a separate pre-pass that re-parses to count something already available from the visit), or holding many per-file arenas alive at once.

```rust
// [DONE] One allocator per file, parsed once, dropped before the next file.
//        Owned fingerprint Strings are copied into `entries`, so they outlive
//        the arena. This is the established scan_file shape.
let allocator = Allocator::default();
let parsed = Parser::new(&allocator, &text, source_type).parse();
// ... visit, collect entries, then `allocator` drops here.

// [FAIL] Re-parsing the same file a second time to recompute something the
//        first visit already produced doubles parse cost for zero gain.
```

NOTE: keep one allocator per file and let it drop before the next file so arenas do not accumulate. Do not introduce a whole-tree allocator that lives for the entire scan; that is what pushes peak memory up on large repos.

### Issue 2: [IMPORTANT] Normalizer allocation churn building fingerprints

**Symptom**: flamegraph shows heavy time in `NormalizedNode::fingerprint` / `collect_fingerprints`; DHAT shows many short-lived `String` allocations.

Fingerprinting serializes each subtree to an S-expression string. `collect_fingerprints` walks every node and calls `fingerprint()` on it, and `fingerprint()` re-serializes that node's entire subtree. A node near the root therefore re-serializes work its children also serialize. The generic principle stays: **borrow over clone, and do not recompute what you can build once.**

```rust
// [FAIL] Cloning the input before working on it, for no reason.
fn fingerprint_all(node: &NormalizedNode) -> Vec<String> {
    let owned = node.clone();          // whole subtree cloned, then discarded
    owned.children.iter().map(|c| c.fingerprint()).collect()
}

// [DONE] Borrow the node; only the returned fingerprint Strings are owned.
fn fingerprint_all(node: &NormalizedNode) -> Vec<String> {
    node.children.iter().map(|c| c.fingerprint()).collect()
}
```

If fingerprinting shows up hot, the structural fix is to build each subtree's fingerprint once (bottom-up: a parent's fingerprint is `(kind <child fingerprints>)`, so a child's already-computed string can be reused) instead of re-serializing the subtree at every ancestor. Measure first; only restructure if the flamegraph says this path is worth it.

### Issue 3: [CRITICAL] O(n^2) pairwise Jaccard blow-up

**Symptom**: wall time grows far faster than file count; flamegraph dominated by `duplicate_finder::similarity` and the nested loop in `find_duplicates`; small repos are instant but a large monorepo stalls.

This is the real scaling risk. `find_duplicates` compares every candidate entry against every other one: for `n` candidates that is `n * (n - 1) / 2` Jaccard computations. Candidate count, not file count, is what blows up, and it grows as you lower `--min-lines` or `--min-nodes` (more, smaller declarations qualify).

```rust
// The cost center: every entry against every other entry.
for i in 0..entries.len() {
    for j in (i + 1)..entries.len() {
        // Location::overlaps guard, then similarity(left, right) -> Jaccard.
    }
}
```

**Primary lever: pre-filter candidates before the quadratic pass.** `scan_file` already drops candidates below `options.min_lines` and `options.min_nodes`:

```rust
if line_span as usize >= options.min_lines && nodes >= options.min_nodes {
    entries.push(/* ... */);
}
```

Raising these thresholds is the cheapest way to cut `n`: tiny declarations are both unlikely to be meaningful duplicates and the largest contributor to candidate count. When investigating a slow scan, **measure candidate-count growth first**, then decide whether the fix is better defaults, a documented recommendation to the user, or a structural change.

**Measure candidate growth before optimizing the comparison:**

```bash
# How many candidates survive filtering at various thresholds? Wall time
# tracks roughly the square of this number.
hyperfine \
  'target/release/dry4ts ./fixtures/large-tree --min-nodes 20' \
  'target/release/dry4ts ./fixtures/large-tree --min-nodes 40' \
  'target/release/dry4ts ./fixtures/large-tree --min-nodes 80' \
  --warmup 1
```

If pre-filtering is not enough, the structural options (in rough order of effort) are: cheap rejects before the full Jaccard (size-ratio bound on fingerprint-set sizes, since very differently-sized sets cannot exceed the threshold), or bucketing candidates so only plausibly-similar ones are compared. Treat these as deliberate, measured changes, not speculative additions.

## Optimization Techniques

### Technique 1: Borrow over clone in the scan path

Filter and fingerprint by borrowing the normalized tree; allocate only the owned `String` fingerprints that must outlive the per-file arena. A `clone()` of a `NormalizedNode` copies its entire subtree, which is pure waste in a read-only walk.

### Technique 2: Cheap rejects before expensive work

Order checks cheapest-first. In `find_duplicates`, the `Location::overlaps` guard already short-circuits same-file overlapping pairs before `similarity` runs. Any added pre-filter (a fingerprint-set size bound, for instance) belongs before the full Jaccard intersection, not after.

### Technique 3: Filter early to shrink the quadratic

The cheapest comparison is the one never made. Drop unqualified candidates in `scan_file` (via `min_lines` / `min_nodes`) so they never enter the `entries` vector and never participate in the O(n^2) pass.

## Performance Checklist

Before committing changes to the scan path:

### Throughput
- [ ] Build release (`cargo build --release`) before any timing.
- [ ] Benchmark with `hyperfine 'dry4ts <fixture-tree>' --warmup 1`.
- [ ] Compare against a saved baseline binary; investigate a regression beyond run-to-run variance.

### Memory
- [ ] Profile with `/usr/bin/time -v dry4ts <fixture-tree>` (Linux) or `-l` (macOS).
- [ ] Confirm peak resident set stays bounded on a large tree.
- [ ] Confirm per-file arenas drop between files (no whole-tree allocator).

### Pathological Inputs
- [ ] Run against a huge single file and a deeply-nested file.
- [ ] Confirm no panic and bounded memory (graceful handling, not a crash).

### Candidate Growth
- [ ] Measure candidate-count sensitivity to `--min-lines` / `--min-nodes`.
- [ ] Confirm wall time on a large tree is dominated by the expected path (parse vs Jaccard) via flamegraph.

## CI

dry4ts CI runs exactly three gates:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

There is no performance gate in CI today, and none is required to merge. If you want one, do not bolt timing onto an unrelated step. Add a dedicated job that builds release and benchmarks `dry4ts` against a **fixed, committed large fixture tree** so results are comparable run to run:

```yaml
# Optional, separate job. Not a merge blocker unless deliberately made one.
- name: scan-throughput
  run: |
    cargo build --release
    cargo install hyperfine
    hyperfine 'target/release/dry4ts ./fixtures/large-tree' \
      --warmup 1 --runs 10
```

A fixed fixture tree is the only meaningful baseline; benchmarking against an arbitrary or moving directory produces noise, not a gate.

## Optimization Priorities

Highest to lowest expected impact on a large scan:

1. **[CRITICAL] Shrink the quadratic** -> pre-filter candidates (`--min-lines` / `--min-nodes`) before the O(n^2) Jaccard pass. This is the dominant cost as repos grow.
2. **[IMPORTANT] Parse once** -> never re-parse a file; keep one per-file arena that drops before the next file.
3. **[IMPORTANT] Cut fingerprint churn** -> borrow over clone, and build each subtree's fingerprint once instead of re-serializing it at every ancestor.
4. **[MINOR] Micro-allocations elsewhere** -> only after the above; measure before touching.

When in doubt: profile with `flamegraph`, confirm whether parse or the Jaccard pass owns the budget, then fix the hottest path.

## Tools Reference

| Tool | Purpose | Command |
|------|---------|---------|
| **hyperfine** | Benchmark scan wall time | `hyperfine 'dry4ts <dir>' --warmup 1` |
| **time** | Peak memory (Linux) | `/usr/bin/time -v dry4ts <dir>` |
| **time** | Peak memory (macOS) | `/usr/bin/time -l dry4ts <dir>` |
| **flamegraph** | CPU profiling, find the hot path | `cargo flamegraph -- <dir>` |
| **DHAT** | Heap allocation attribution | `valgrind --tool=dhat target/release/dry4ts <dir>` |
| **cargo bloat** | Where binary size goes | `cargo bloat --release --crates` |
| **cargo tree** | Dependency tree | `cargo tree` |
| **strace** | Syscall counts, file I/O on the walk (Linux) | `strace -c target/release/dry4ts <dir>` |

**Install tools**:
```bash
# macOS
brew install hyperfine

# Linux / cross-platform via cargo
cargo install hyperfine
cargo install flamegraph
cargo install cargo-bloat
```
