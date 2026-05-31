---
name: pr-review
description: >
  Batch-review dry4ts PRs in increasing complexity order (XS -> S -> M -> L).
  For each PR: check state (conflicts, reviews), read the full diff, analyze the
  code in context, present a summary with link + size + recommendation. Wait for
  explicit validation before any merge. Post direct, factual, kind comments on
  blocked PRs (conflict, CHANGES_REQUESTED).
  Args: "triage" to run a full triage before review. "from:<num>" to
  resume from a specific PR number.
allowed-tools:
  - Bash
  - Read
  - Grep
  - Glob
  - Write
  - AskUserQuestion
effort: medium
tags: [pr, github, review, code-review, dry4ts]
---

# /pr-review

Batch-review dry4ts PRs -- from simplest to most complex, one at a time, with user validation before each merge.

---

## When to use

- After a `/pr-triage` to act on the results
- Regularly to trim down the backlog
- Before a release to clear the quick-wins queue

---

## Workflow

### Phase 0 -- Preconditions

```bash
git rev-parse --is-inside-work-tree
gh auth status
gh repo view --json nameWithOwner -q .nameWithOwner   # derive owner/repo, never hardcode
date +%Y-%m-%d
```

If the `triage` argument is passed, run `/pr-triage` first and use its ready-for-review list as the sequence. Otherwise, build the list yourself.

---

### Phase 1 -- Build the PR list (if no triage)

```bash
gh pr list --state open --limit 200 \
  --json number,title,author,additions,deletions,changedFiles,mergeable,mergeStateStatus,isDraft,statusCheckRollup,reviewDecision,body \
  | jq 'sort_by(.additions + .deletions)'
```

**Size ranking**:

| Size | Criteria | Handling |
|------|----------|----------|
| XS | < 30 lines, 1 file | First |
| S | 30-100 lines, 1-3 files | Next |
| M | 100-200 lines, non-trivial logic | After |
| L | > 200 lines | Last or skip |
| XL | > 500 lines | Skip (dedicated session) |

**Filter out upfront**:
- Exclude draft PRs
- Exclude our own PRs (ours have a different review flow)
- If `from:<num>` passed as argument: start at that number

---

### Phase 2 -- For each PR (one at a time, in order)

#### Step A -- State check (BEFORE reading the diff)

```bash
# 1. Mergeable state
gh pr view <num> --json mergeable,mergeStateStatus,statusCheckRollup,reviewDecision

# 2. Existing reviews (CHANGES_REQUESTED?)
gh api "repos/{owner}/{repo}/pulls/<num>/reviews" \
  --jq '.[] | {author: .user.login, state: .state, body: .body}'

# 3. Inline comments (if CHANGES_REQUESTED)
gh api "repos/{owner}/{repo}/pulls/<num>/comments" \
  --jq '.[] | {author: .user.login, body: .body, path: .path, line: .line}'
```

**Quick decision based on state**:

| State | Action |
|-------|--------|
| MERGEABLE + no CHANGES_REQUESTED | -> read the diff |
| CONFLICTING | -> prepare rebase comment, skip diff |
| CHANGES_REQUESTED by a maintainer | -> skip (do not override), note |
| Draft | -> skip silently |

#### Step B -- Read the full diff

```bash
gh pr diff <num>
```

If the diff touches complex logic (AST normalization in `src/normalizer.rs`, fingerprinting or Jaccard similarity in `src/duplicate_finder.rs`, the normalized node model in `src/normalized_node.rs`) -> read the source file in context with `Read` to understand the actual impact.

#### Step C -- Present to the user

**Mandatory** presentation format for each PR:

```
**PR #<num>** -- https://github.com/<owner>/<repo>/pull/<num>

**Author**: <login> | **Size**: <XS/S/M/L> (+<add> -<del>, <N> files) | **Mergeable**: <clean/conflict> | **CI**: <pass/fail/?>

**What it does** -- [description in 2-4 sentences: the problem solved, the files touched, the logic modified, the tests added]

**Diff quality**: [honest analysis: clean / needs review / problem detected]

Merge #<num>?
```

**Presentation rules**:
- Always include the clickable GitHub link
- Always mention if tests cover the change (unit `#[cfg(test)] mod tests`, `tests/cli_integration.rs`, or proptest)
- If complex logic is touched (normalizer / fingerprint / similarity), explain the impact
- Don't embellish -- if the diff is mediocre, say so
- Language: English for the analysis

#### Step D -- Wait for validation

**NEVER MERGE WITHOUT EXPLICIT RESPONSE.** Expected responses:

| Response | Action |
|----------|--------|
| "ok" / "go" / "merge" | Merge with `gh pr merge <num> --squash` |
| "skip" / "next" | Move to the next PR without merging |
| "comment" | Post a comment (ask for the text if not provided) |
| "close" | Close the PR |
| Reply with instructions | Apply them and ask for confirmation again |

#### Step E -- Merge (if validated)

```bash
gh pr merge <num> --squash
```

Confirm immediately: `Merged #<num>. [DONE]`

Then **check that the next PR has not flipped to CONFLICTING** because of the merge (especially if both touch `src/duplicate_finder.rs`, `src/normalizer.rs`, `src/normalized_node.rs`, `src/main.rs`, or `Cargo.toml`).

---

### Phase 3 -- Blocked PRs: direct, factual, kind comment

For PRs with a conflict or needing a rebase, post an English comment.

**Tone**: direct, factual, kind. Thank the work sincerely, state the blocker plainly, give exact unblock steps.

**Comment rules**:
- **English only** (GitHub)
- Thank the contribution in the opening (sincerely, not in a generic way)
- Clearly state what's blocking (1-2 points max)
- Give the exact steps to unblock
- No em dash, no staccato, varied sentence lengths
- Don't sound like a bot

**Conflict template**:
```
Hey @<author>, thanks for the contribution! [specific mention of what the PR brings]

One thing before we can merge: the branch needs a rebase on `main` -- there's a conflict on [file]. A `git rebase origin/main` should resolve it cleanly.

Once that's sorted, this will move quickly.
```

**CHANGES_REQUESTED follow-up template** (only when the user explicitly asks to nudge):
```
Hey @<author>, thanks for [specific description]. There are a couple of review notes still open on [file] -- once those are addressed, ping us and we'll take another look.
```

---

### Phase 4 -- Session recap

After processing all PRs (or on request):

```
## Session recap -- YYYY-MM-DD

| PR | Title | Action | Reason |
|----|-------|--------|--------|
| #N | title | Merged [DONE] | -- |
| #N | title | Skip | CHANGES_REQUESTED (<reviewer>) |
| #N | title | Commented | Conflict on src/normalizer.rs |
| #N | title | Closed | Duplicate of #M |

Merged: N | Skipped: N | Commented: N
```

---

## Rules

- **One PR at a time** -- never present multiple PRs awaiting validation
- **Never merge without an explicit "ok"** -- "looks good" is not an ok
- **Do not override a maintainer's CHANGES_REQUESTED** without explicit user instructions
- **Check for post-merge conflicts** on the next PR if both touch the same files
- **Always derive owner/repo via `gh repo view`** -- never hardcode the repo path
- **Single merge strategy**: `gh pr merge <num> --squash`
- **Language**: analysis in English, GitHub comments in English
- **Tone**: direct, factual, kind. No AI markers (em dash, staccato, perfect closing punchline)

---

## Frequently conflicting files (watch out)

- `src/duplicate_finder.rs` -- walk, fingerprint, and pair-scoring logic
- `src/normalizer.rs` -- AST normalization (kind tags, sorted operator/modifier markers)
- `src/normalized_node.rs` -- the normalized node model and S-expression fingerprints
- `src/main.rs` -- CLI entry point
- `Cargo.toml` -- dependency and version bumps
