# Review Comment Template

Use this template to generate GitHub PR review comments. Fill in each section based on the code-reviewer agent output. Comments are posted in **English** (international audience).

---

## Template

```markdown
## Review

**Scope**: Correctness, code quality, error handling, test coverage, architecture

### Summary

{1-2 sentences: overall assessment. Be direct -- what's the main takeaway?}

### [CRITICAL]

{List blocking issues that must be fixed before merge. For each:}
{- `file.rs:42` -- Description of the problem. Why it matters. Suggested fix.}

{If none: "None found."}

### [IMPORTANT]

{List significant issues that should be fixed. For each:}
{- `file.rs:42` -- Description. Why it matters. Suggested fix.}

{If none: "None found."}

### [SUGGESTION]

{List nice-to-haves and minor improvements. For each:}
{- Description. Context. Optional fix.}

{If none: omit this section.}

### [GOOD]

{Always include at least 1 positive point. Be specific -- what works well and why.}
{- Description of what's done right.}
```

---

## Formatting Rules

**Citation format**: `file.rs:42` or `` `code snippet` `` for inline references

**Issue severity**:
- [CRITICAL] : panic on untrusted or malformed TS input, broken functionality, incorrect similarity results, directory-walk path handling that escapes the target, missing test for new behavior
- [IMPORTANT] : error-handling gap (thrown error where an errors-as-values enum belongs), validation bypassed at a boundary, scope creep, resource use on huge inputs left unbounded
- [SUGGESTION] : naming, DRY opportunity, documentation, style

**dry4ts-specific checks to mention if relevant**:
- Errors as values via enums (`options::ParseResult`, `duplicate_finder::FindResult`) with `thiserror` -- not `anyhow`, not `.context()?`, no `.unwrap()`/`.expect()` on expected paths (tests may use `expect` with a reason)
- Parse/validate at boundaries: `Format` and the similarity threshold are validated at the parse boundary so illegal states are unrepresentable
- No regex -- structure is matched via the oxc AST (parser, normalizer, fingerprint), so no `Regex::new()` or `lazy_static!`
- No async -- single-threaded blocking; no `tokio`/`futures`
- `proptest` covers invariants for the normalizer, fingerprint, and similarity (for example: identical input scores 1.0, similarity is symmetric)
- Integration coverage in `tests/cli_integration.rs` (inline TS strings or temp-dir files; no insta snapshots, no token-savings assertions)
- Panic-resistance: parsing arbitrary or syntactically broken TS must return a `FindResult` variant, never unwind

**Tone**: Professional, constructive, factual. Challenge the code, not the person.
No superlatives ("great", "amazing", "perfect"). No filler ("as mentioned", "it's worth noting").

**Length**: Aim for 200-400 words. Long enough to be useful, short enough to be read.
