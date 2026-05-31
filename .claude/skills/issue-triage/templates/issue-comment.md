# Issue Comment Templates

Use these templates to generate GitHub issue comments. Select the appropriate template based on the recommended action from Phase 2. Comments are posted in **English** (international audience).

---

## Template 1 — Acknowledgment + Request Info

Use when: issue is valid but missing information to act on it (reproduction steps, version, environment, context).

```markdown
## Issue Triage

**Category**: {Bug | Feature | Enhancement | Question}
**Priority**: {P0 | P1 | P2 | P3}
**Effort estimate**: {XS | S | M | L | XL}

### Assessment

{1-2 sentences: what this issue is about and why it matters. Be direct.}

### Missing Information

To move forward, we need the following:

- {Specific missing info 1 — e.g., "dry4ts version (`dry4ts --version` output)"}
- {Specific missing info 2 — e.g., "Exact command and flags used, e.g. `dry4ts ./src --threshold 0.85`"}
- {Specific missing info 3 — e.g., "A minimal `.ts`/`.tsx` repro file that triggers the behavior"}
- {Specific missing info 4 — e.g., "OS and arch (e.g. macOS arm64, Linux x64)"}
- {Specific missing info 5 — e.g., "How it was run: `npx dry4ts` or a locally built binary"}

### Next Steps

{What happens once the info is provided — e.g., "Once we can reproduce against the repro file, we'll prioritize this for the next release."}

```

---

## Template 2 — Duplicate

Use when: this issue is a duplicate of an existing open (or recently closed) issue.

```markdown
## Duplicate Issue

This issue covers the same problem as #{original_number}: **{original_title}**.

### Overlap

{1-2 sentences explaining the overlap — what's identical or nearly identical between the two issues.}

If your situation differs in an important way (different flags, different `.ts`/`.tsx` input, different OS/arch, different error message), please reopen and add that context. Otherwise, follow the original issue for updates.

```

---

## Template 3 — Close (Stale)

Use when: issue has had no activity for >90 days and there's been no engagement.

```markdown
## Closing: No Activity

This issue has been open for {N} days without activity. To keep the backlog actionable, we're closing it.

If this is still relevant:
- Reopen and add context about your current setup
- Or reference this issue in a new one if the problem has evolved

Thanks for taking the time to report it.

```

---

## Template 4 — Close (Out of Scope)

Use when: issue requests something that doesn't align with dry4ts's design goals (e.g., detecting duplication in non-TypeScript languages, applying automatic fixes, or adding a runtime/dependency that the design deliberately excludes).

```markdown
## Closing: Out of Scope

After review, this request falls outside dry4ts's current scope.

### Rationale

{1-2 sentences explaining why — be specific. Reference real constraints if relevant, e.g., "dry4ts only does structural duplicate detection for TypeScript and TSX; it parses via the oxc AST and has no support for other languages." Or: "dry4ts reports duplicate declaration pairs; it does not modify source, so autofix is out of scope."}

### Alternatives

{If applicable: what the user can do instead. E.g., "To surface more or fewer pairs, tune `--threshold`, `--min-lines`, and `--min-nodes` rather than changing core matching behavior."}

If the use case evolves or the scope changes in a future version, feel free to reopen with updated context.

```

---

## Formatting Rules

**Tone** : Professional, constructive, factual. Help the user move forward. Challenge the issue scope, not the person who filed it.

**Length** : 100-250 words per comment. Long enough to be useful, short enough to respect the reader's time.

**Specificity** : Always name the exact flag, file, or behavior in question. Vague comments waste everyone's time.

**No superlatives** : Don't write "great issue", "excellent report", "amazing catch". Just address the substance.

**Priority labels** :
- P0 — Critical: crash/panic on valid input, incorrect results that undermine trust in the tool, broken core scanning
- P1 — High: significant bug affecting common workflows, actionable this sprint
- P2 — Medium: valid issue, queue for backlog
- P3 — Low: nice-to-have, future consideration

**Effort labels** :
- XS : <1 hour
- S : 1-4 hours
- M : 1-2 days
- L : 3-5 days
- XL : >1 week

**dry4ts-specific context to include when relevant** :
- Ask for `dry4ts --version`, the exact command and flags (e.g. `dry4ts ./src --threshold 0.85`), a minimal `.ts`/`.tsx` repro, OS/arch, and whether it ran via `npx dry4ts` or a built binary as the first diagnostic steps for bug reports.
- Reference the relevant module when known: `src/normalizer.rs` (AST normalization — dropping identifiers and literal values, keeping kind tags and sorted markers), `src/duplicate_finder.rs` (path walk, parse, candidate collection, pairwise scoring), `src/candidate.rs` (a reported duplicate pair), `src/format.rs` (text and JSON rendering), `src/options.rs` (argv parsing and the `--threshold` / `--min-lines` / `--min-nodes` / `--format` flags).
- Failure modes are surfaced as values, not panics: parse and walk failures come back as `duplicate_finder::FindResult::{ParseError, WalkError}`, and argv problems as `options::ParseResult::Error`. When discussing a bug, identify which variant the user hit (a printed `file: message` parse error, a walk error, or a usage error) rather than assuming a crash. A genuine panic on valid input is itself a P0 bug.
- When rejecting out-of-scope requests, cite real constraints: dry4ts is AST-based via the oxc parser (TypeScript/TSX only, no regex matching), reports duplicate pairs without modifying source (no autofix), and is single-threaded and blocking by design (no async runtime).
