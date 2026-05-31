# oxc normalization contract

the normalizer is the load-bearing core of dry4ts. its contract is subtle:
what gets dropped, what becomes a comparison unit, how markers are sorted, and
what the fingerprint/Jaccard math actually guarantees. this file states the
invariants any edit to the normalizer or its proptests must preserve. for the
project-wide rules (errors as values, no regex, no async) see CLAUDE.md.

## pipeline recap

parse -> normalize -> fingerprint -> Jaccard -> report. `src/lib.rs` and the
README "How it works" section describe the whole run: walk each `.ts`/`.tsx`/
`.mts`/`.cts` file, parse it with oxc, select candidate declarations, normalize
each one (drop identifiers and literal values, keep stable kind tags and sorted
operator/modifier markers), collect a per-subtree S-expression fingerprint set,
filter by `--min-lines`/`--min-nodes`, then score every pair by Jaccard overlap
and report pairs at or above `--threshold` (default 0.82).

## normalization invariants (src/normalizer.rs)

- kind tag = the bare oxc `AstType` debug name, `format!("{:?}", kind.ty())`
  (`tag_for`). NOTE: oxc `AstType` names differ from the reference TypeScript
  `SyntaxKind` names. the tool is internally consistent, but absolute node
  counts and scores are NOT expected to match the TS reference numerically. do
  not "fix" counts or tags to make them line up with TS numbers.

- dropped kinds (`is_dropped`): all identifier kinds (`IdentifierName`,
  `IdentifierReference`, `BindingIdentifier`, `LabelIdentifier`,
  `PrivateIdentifier`, `JSXIdentifier`) and all literal values (`String`,
  `Numeric`, `BigInt`, `RegExp`, `Boolean`, `Null` literals, `TemplateElement`,
  `JSXText`). dropped means the subtree is NOT descended and contributes
  nothing -- this is what makes renames and literal changes invariant. each
  dropped kind also has its `visit_*` overridden to a no-op, paired with the
  `is_dropped` guards in `enter_node`/`leave_node` so the stack stays balanced.
  [CRITICAL] INVARIANT: renaming a variable or changing a literal value must
  not change the fingerprint set.

- candidate roots (`is_candidate_root`): `Function`,
  `ArrowFunctionExpression`, `Class`, `MethodDefinition`,
  `TSInterfaceDeclaration`, `TSTypeAliasDeclaration`, `TSEnumDeclaration`. each
  is an independent comparison unit. the visitor collects them in source order
  -- the order their declarations close (`leave_node`) -- via
  `into_candidates`. NOTE: a `Function` directly inside a `MethodDefinition` is
  not a separate root; the method is the single root, the inner function is
  normalized as structure.

- markers: operator/modifier distinctions are appended as leaf children so
  distinctions like `+` vs `===` or `public` vs `private` survive into
  fingerprints. operators carry an `op:` prefix (`op:Addition`,
  `op:Multiplication`, etc. from `BinaryOperator`/`LogicalOperator`/
  `UnaryOperator`/`UpdateOperator`/`AssignmentOperator` debug names); modifiers
  carry a `mod:` prefix (`mod:public`/`mod:private`/`mod:protected`,
  `mod:static`, `mod:readonly`, `mod:async`, `mod:abstract`, `mod:override`,
  `mod:declare`, `mod:const`, and the `mod:export`/`mod:default` synthesized
  from the enclosing `Export*` frame). [CRITICAL] INVARIANT: markers are
  SORTED (`frame.markers.sort()` in `leave_node`) before they are emitted as
  leaves, so marker order is canonical. preserve the sort when adding markers.

## fingerprint and scoring invariants (src/normalized_node.rs)

- `fingerprint()`: a leaf (no children) serializes to the bare kind; a parent
  serializes to the S-expression `(kind child1 child2 ...)`. marker leaves are
  ordinary children -- they participate in counts and fingerprints exactly like
  structural kinds.

- `node_count()`: `1 + sum of children counts`, markers included. this feeds
  the `--min-nodes` filter in `duplicate_finder::scan_file`.

- `fingerprints()`: a pre-order `HashSet<String>` of `self` and every
  descendant. duplicate subtrees collapse to one entry -- it is a set, not a
  multiset. [CRITICAL] INVARIANT: identical repeated subtrees count once. the
  Jaccard score is set overlap, `|both| / |either|`; `1.0` means the two
  normalized shapes are indistinguishable.

## filtering and reporting (src/duplicate_finder.rs, src/candidate.rs)

- entries below `--min-lines` (the source line span `end_line - start_line + 1`)
  or below `--min-nodes` are dropped in `scan_file` before any pairing.

- every surviving entry is paired O(n^2), cross-file and intra-file. a pair is
  skipped when `Location::overlaps` is true (same file, intersecting line
  ranges) -- so a candidate is never matched against one that overlaps its own
  span, e.g. a class against its own nested method. pairs scoring
  `>= --threshold` become `Candidate`s.

- `Candidate::compare` gives the stable output order: score DESC via
  `f64::total_cmp` (so non-finite thresholds like `Infinity`/`NaN` never
  panic), then `left.file` / `left.start_line` / `right.file` /
  `right.start_line` ASC. pair it with the stable `slice::sort_by`
  (`candidates.sort_by(Candidate::compare)`) to match the reference's stable
  sort -- do not switch to `sort_unstable_by`.

## editing guidance

- when adding a kind to `is_dropped` or `is_candidate_root`, or a new marker,
  add a `#[cfg(test)] mod tests` unit test in `src/normalizer.rs` proving the
  relevant invariant: rename-invariance, literal-invariance, or marker-survival
  (see `invariant_under_identifier_renaming`,
  `invariant_under_literal_value_renaming`, `distinguishes_operators_via_markers`
  for the existing shapes).

- consider a proptest (proptest is the dev-dependency; there is no insta, no
  snapshots) over generated TS asserting the invariant across many inputs --
  e.g. `fingerprints_invariant_under_renaming` already asserts that
  alpha-renamed sources produce identical fingerprint sets. add to the
  `mod properties` block when the invariant should hold for all inputs.

- the text and json output strings are a pinned contract. changing tags,
  marker prefixes, or counts shifts scores and node counts. update the affected
  tests deliberately -- do NOT loosen assertions (e.g. `>=` instead of
  `assert_eq!`, or widening a tolerance) just to make the suite pass.

- verify with the same checks CI runs: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`.

cross-reference: CLAUDE.md for errors-as-values (thiserror enums, no anyhow/
`.context()`), no regex (this is AST-based via oxc), and no async.
