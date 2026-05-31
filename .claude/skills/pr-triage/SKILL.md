---
name: pr-triage
description: >
  PR triage: audit open PRs, deep review selected ones, draft and post review comments.
  Args: "all" to review all, PR numbers to focus (e.g. "42 57"), no arg = audit only.
allowed-tools:
  - Bash
  - Read
  - Grep
  - Glob
effort: medium
tags: [triage, pr, github, review, code-review]
---

# PR Triage

## When to use

| Skill | Usage | Output |
|-------|-------|--------|
| `/pr-triage` | Sort, review, comment on PRs | Action table + reviews + posted comments |
| `/repo-recap` | General recap to share with the team | Markdown summary (PRs + issues + releases) |

**Triggers**:
- Manually: `/pr-triage` or `/pr-triage all` or `/pr-triage 42 57`
- Proactively: when >5 PRs are open without review, or a stale PR (>14d) is detected

---

Workflow in 3 phases: automatic audit -> opt-in deep review -> comments with mandatory validation.

## Preconditions

```bash
git rev-parse --is-inside-work-tree
gh auth status
```

If either fails, stop and explain what's missing.

---

## Phase 1 -- Audit (always run)

### Data Gathering (commands in parallel)

```bash
# Repo identity
gh repo view --json nameWithOwner -q .nameWithOwner

# Open PRs with full metadata (add body for issue cross-reference)
gh pr list --state open --limit 50 \
  --json number,title,author,createdAt,updatedAt,additions,deletions,changedFiles,isDraft,mergeable,reviewDecision,statusCheckRollup,body

# Collaborators (to distinguish "our PRs" from external ones)
gh api "repos/{owner}/{repo}/collaborators" --jq '.[].login'
```

**Collaborators fallback**: if `gh api .../collaborators` fails (403/404):
```bash
# Extract authors of the last 10 merged PRs
gh pr list --state merged --limit 10 --json author --jq '.[].author.login' | sort -u
```
If still ambiguous, ask the user via `AskUserQuestion`.

For each PR, fetch existing reviews AND modified files:

```bash
gh api "repos/{owner}/{repo}/pulls/{num}/reviews" \
  --jq '[.[] | .user.login + ":" + .state] | join(", ")'

# Modified files (needed for overlap detection)
gh pr view {num} --json files --jq '[.files[].path] | join(",")'
```

**Rate-limiting note**: fetching files is N API calls (1 per PR). For repos with 20+ PRs, prioritize PRs likely to overlap (same module, same author).

**Note**: `author` is an object `{login: "..."}` -- always extract `.author.login`.

### Analysis

**Size classification**:
| Label | Additions |
|-------|-----------|
| XS | < 50 |
| S | 50-200 |
| M | 200-500 |
| L | 500-1000 |
| XL | > 1000 |

Size format: `+{additions}/-{deletions}, {files} files ({label})`

**Detections**:
- **Overlaps**: compare file lists between PRs -- if >50% files in common -> cross-reference
- **Clusters**: author with 3+ open PRs -> suggest review order (smallest first)
- **Staleness**: no activity for >14d -> flag "stale"
- **CI status**: via `statusCheckRollup` -> `clean` / `unstable` / `dirty`
- **Reviews**: approved / changes_requested / none

**PR <-> Issue links**:
- Scan each PR's `body` for `fixes #N`, `closes #N`, `resolves #N` (case-insensitive)
- If found, show in the table: `Fixes #42` in the Action/Status column

**Categorization**:

_Our PRs_: author in the collaborators list

_External -- Ready_: additions <= 1000 AND files <= 10 AND `mergeable` != `CONFLICTING` AND CI clean/unstable

_External -- Problematic_: any of the following:
- additions > 1000 OR files > 10
- OR `mergeable` == `CONFLICTING` (merge conflict)
- OR CI dirty (statusCheckRollup contains failures)
- OR overlap with another open PR (>50% common files)

### Output -- Triage Table

```
## Open PRs ({count})

### Our PRs
| PR | Title | Size | CI | Status |
| -- | ----- | ---- | -- | ------ |

### External -- Ready for review
| PR | Author | Title | Size | CI | Reviews | Action |
| -- | ------ | ----- | ---- | -- | ------- | ------ |

### External -- Problematic
| PR | Author | Title | Size | Problem | Recommended action |
| -- | ------ | ----- | ---- | ------- | ------------------ |

### Summary
- Quick wins: {XS/S PRs ready to merge}
- Risks: {overlaps, XL sizes, dirty CI}
- Clusters: {authors with 3+ PRs}
- Stale: {PRs with no activity >14d}
- Overlaps: {PRs touching the same files}
```

0 PRs -> display `No open PRs.` and stop.

### Auto-copy

After displaying the triage table, copy to clipboard:
```bash
# Cross-platform clipboard
clip() {
  if command -v pbcopy &>/dev/null; then pbcopy
  elif command -v xclip &>/dev/null; then xclip -selection clipboard
  elif command -v wl-copy &>/dev/null; then wl-copy
  else cat
  fi
}

clip <<'EOF'
{full triage table}
EOF
```
Confirm: `Triage table copied to clipboard.`

---

## Phase 2 -- Deep Review (opt-in)

### PR selection

**If argument passed**:
- `"all"` -> all external PRs
- Numbers (`"42 57"`) -> only those PRs
- No argument -> propose via `AskUserQuestion`

**If no argument**, display:

```
question: "Which PRs do you want to review in depth?"
header: "Deep Review"
multiSelect: true
options:
  - label: "All external"
    description: "Review {N} external PRs with code-reviewer agents in parallel"
  - label: "Problematic only"
    description: "Focus on the {M} risky PRs (dirty CI, too large, overlaps)"
  - label: "Ready only"
    description: "Review {K} PRs ready to merge"
  - label: "Skip"
    description: "Stop here -- audit only"
```

**Note on drafts**:
- Draft PRs are EXCLUDED from "All external" and "Ready only" options
- Draft PRs are INCLUDED in "Problematic only" (since they need attention)
- To review a draft: type its number explicitly (e.g. `42`)

If "Skip" -> end of workflow.

### Running the reviews

For each selected PR, launch a `code-reviewer` agent via the **Task tool in parallel**:

```
subagent_type: code-reviewer
model: sonnet
prompt: |
  Review PR #{num}: "{title}" by @{author}

  **Metadata**: +{additions}/-{deletions}, {changedFiles} files ({size_label})
  **CI**: {ci_status} | **Reviews**: {existing_reviews} | **Draft**: {isDraft}

  **PR Body**:
  {body}

  **Diff**:
  {gh pr diff {num} output}

  This is dry4ts: a single Rust crate (edition 2024) that finds structural
  duplicate code in TypeScript/TSX by parsing with oxc, normalizing the AST,
  fingerprinting subtrees, and scoring pairwise Jaccard similarity. It only
  reads files -- it never spawns shells or runs user commands.

  Apply the dry4ts convention checklist:
  - Errors as values via enums + thiserror (e.g. options::ParseResult,
    duplicate_finder::FindResult). No anyhow, no .context()?, no panic!/
    unwrap()/expect() on expected failure paths (tests may expect() with a reason).
  - Make illegal states unrepresentable: parse/validate at the boundary
    (the Format enum and similarity threshold reject bad values up front).
  - No regex -- structure comes from the oxc AST (parser, normalizer,
    fingerprint), never from pattern-matching source text.
  - No async -- single-threaded blocking I/O only; no tokio/futures.
  - Tests: proptest property tests for normalization/fingerprint/similarity
    invariants, plain #[cfg(test)] mod tests units per module, and integration
    tests in tests/cli_integration.rs (inline TS strings or temp-dir files).
    No insta/snapshots, no token-savings assertions.
  - Threat surface to weigh: directory-walk path handling, parsing untrusted or
    malformed TS without panicking, resource use on huge inputs.

  Return structured review:
  ### [CRITICAL]
  ### [IMPORTANT]
  ### [SUGGESTION]
  ### [GOOD]

  Be specific: quote the file:line, explain why it's an issue, suggest the fix.
```

Fetch the diff via:
```bash
gh pr diff {num}
gh pr view {num} --json body,title,author -q '{body: .body, title: .title, author: .author.login}'
```

Aggregate all reports. Display a summary after all reviews are done.

---

## Phase 3 -- Comments (mandatory validation)

### Draft generation

For each reviewed PR, generate a GitHub comment using the `templates/review-comment.md` template.

**Rules**:
- Language: **English** (international audience)
- Tone: professional, constructive, factual
- Always include at least 1 positive point
- Cite code lines when relevant (`file.rs:42` format)

### Display and validation

**Display ALL drafted comments** in this format:

```
---
### Draft -- PR #{num}: {title}

{full comment}

---
```

Then ask for validation via `AskUserQuestion`:

```
question: "These comments are ready. Which ones do you want to post?"
header: "Post"
multiSelect: true
options:
  - label: "All ({N} comments)"
    description: "Post on every reviewed PR"
  - label: "PR #{x} -- {title_truncated}"
    description: "Post only on this PR"
  - label: "None"
    description: "Cancel -- post nothing"
```

(Generate one option per PR + "All" + "None")

### Posting

For each validated comment:

```bash
gh pr comment {num} --body-file - <<'REVIEW_EOF'
{comment}
REVIEW_EOF
```

Confirm each post: `[DONE] Comment posted on PR #{num}: {title}`

If "None" -> `No comment posted. Workflow done.`

---

## Edge cases

| Situation | Behavior |
|-----------|----------|
| 0 open PRs | `No open PRs.` + stop |
| Draft PR | Show in the table, skip for review unless explicitly selected |
| Unknown CI | Show `?` in the CI column |
| Review agent timeout | Show partial error, continue with the others |
| Empty `gh pr diff` | Skip this PR, notify the user |
| Very large PR (>5000 additions) | Warn: "Partial review, diff truncated" |
| Collaborators API 403/404 | Fall back to authors of last 10 merged PRs |

---

## Notes

- Always derive owner/repo via `gh repo view`, never hardcode
- Use `gh` CLI (not raw GitHub API via `curl`) except for the collaborators list
- `statusCheckRollup` may be null -> treat as `?`
- `mergeable` may be `MERGEABLE`, `CONFLICTING`, or `UNKNOWN` -> treat `UNKNOWN` as `?`
- Never post without explicit user validation in chat
- Drafted comments must be visible BEFORE any `gh pr comment`
