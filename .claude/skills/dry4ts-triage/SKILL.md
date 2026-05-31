---
name: dry4ts-triage
description: >
  Full dry4ts triage: runs issue-triage + pr-triage in parallel, then cross-references the data
  to detect double coverage, robustness gaps, P0s without a PR, and internal conflicts.
  Saves to claudedocs/dry4ts-YYYY-MM-DD.md. Args: "save" to force the save.
allowed-tools:
  - Bash
  - Write
  - Read
  - AskUserQuestion
effort: high
tags: [triage, orchestration, issues, pr, robustness, cross-analysis]
---

# /dry4ts-triage

dry4ts triage orchestrator. Merges issue-triage + pr-triage and produces a cross analysis.

---

## When to use

- Weekly or before each sprint
- When the PR/issue backlog grows fast
- To identify duplicates before reviewing

---

## Workflow in 4 phases

### Phase 0 -- Preconditions

```bash
git rev-parse --is-inside-work-tree
gh auth status
```

Make sure the current date is known (use `date +%Y-%m-%d`).

---

### Phase 1 -- Data gathering (parallel)

Run the two collections simultaneously:

**Issues**:
```bash
gh repo view --json nameWithOwner -q .nameWithOwner

gh issue list --state open --limit 150 \
  --json number,title,author,createdAt,updatedAt,labels,assignees,body

gh issue list --state closed --limit 20 \
  --json number,title,labels,closedAt

gh api "repos/{owner}/{repo}/collaborators" --jq '.[].login'
```

**PRs**:
```bash
# Fetch all open PRs -- paginate if needed (gh limits to 200 per call)
gh pr list --state open --limit 200 \
  --json number,title,author,createdAt,updatedAt,additions,deletions,changedFiles,isDraft,mergeable,reviewDecision,statusCheckRollup,body

# If the repo has >200 open PRs, rerun with --search to paginate:
# gh pr list --state open --limit 200 --search "is:pr is:open sort:updated-desc" ...

# For each PR, fetch modified files (needed for overlap detection)
# Prioritize candidate PRs (same area, same author)
gh pr view {num} --json files --jq '[.files[].path] | join(",")'
```

---

### Phase 2 -- Individual triage

Run the analyses from `/issue-triage` and `/pr-triage` separately (same logic as the individual skills) to produce:

**Issues**:
- Categorization (Bug/Feature/Enhancement/Question/Duplicate)
- Risk (Red/Yellow/Green)
- Staleness (>30d)
- Map `issue_number -> [PR numbers]` via scanning `fixes #N`, `closes #N`, `resolves #N`

**PRs**:
- Size (XS/S/M/L/XL)
- CI status (clean/dirty -- the workflow runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`)
- Our PRs vs external
- Overlaps (>50% files in common between 2 PRs)
- Clusters (author with 3+ PRs)

Display the standard tables for each skill (see issue-triage and pr-triage SKILL.md for the exact format).

---

### Phase 3 -- Cross-analysis (the core of this skill)

This is where this skill adds value beyond the two individual skills.

#### 3.1 Double coverage -- 2 PRs for 1 issue

For each issue linked to >=2 PRs (via body scan + file overlap):

| Issue | PR1 (info) | PR2 (info) | Recommended verdict |
|-------|------------|------------|---------------------|
| #N (title) | PR#X -- author, size, CI | PR#Y -- author, size, CI | Keep the most focused. Close/coordinate the other |

Verdict rules:
- Prefer the smaller (XS < S < M) if same scope
- Prefer clean CI over dirty CI
- Prefer "our PRs" if one is internal
- If file overlap >80% -> near-certain conflict, flag it

#### 3.2 Robustness coverage gaps

dry4ts only reads files -- it never spawns shells or runs user commands. Its real
threat surface is: parsing untrusted TS/TSX without panicking, directory-walk path
handling, and resource use on huge inputs. Treat issues touching these areas as red.

For each red issue (e.g. a parser-panic or path-traversal report):
- List the sub-findings mentioned in the body
- Cross with existing PRs (keywords in title/body)
- Identify findings without a PR

Format:
```
## Issue #N -- robustness review (finding by finding)
| Finding | Linked PR | Status |
|---------|-----------|--------|
| Malformed `.tsx` slips past oxc and panics the normalizer | PR#X | In review |
| **Symlink in walked dir escapes the target root** | **NONE** | [!] Gap |
```

#### 3.3 P0/P1 bugs without a PR

Issues labeled P0 or P1 (or keywords: "panic", "crash", "unwrap", "OOM", "hang",
"stack overflow", "path traversal") with no linked PR.

Format:
```
## Critical bugs without PR
| Issue | Title | Common pattern | Estimated effort |
|-------|-------|----------------|------------------|
```

Look for a common pattern (e.g. "panic on malformed TS", "unbounded memory on large
inputs", "directory walk follows symlinks") -- if 3+ bugs share a pattern, suggest a
grouped sprint. Recall dry4ts uses errors-as-values (`FindResult`, `ParseResult`), so
any reachable `panic!`/`unwrap`/`expect` outside tests is itself a finding.

#### 3.4 Our dirty PRs -- likely causes

For each internal PR with dirty CI or CONFLICTING:
- Check if another PR touches the same files
- Check if a recent merge on main could explain the conflict
- Note which CI step is red (`fmt`, `clippy -D warnings`, or `test`) -- `clippy`/`fmt`
  failures are usually a quick local fix; `test` failures need investigation
- Recommend: rebase, close, or wait

Format:
```
## Our dirty PRs
| PR | Issue(s) | Failing step | Likely cause | Action |
|----|----------|--------------|--------------|--------|
```

#### 3.5 PRs without a tracked issue

Internal PRs without `fixes #N` in the body -- flag them for traceability.

---

### Phase 4 -- Final output

#### Display the full cross analysis (sections 3.1 -> 3.5)

Then display the numerical summary:

```
## Numerical summary -- YYYY-MM-DD

| Category | Count |
|----------|-------|
| PRs ready to merge (ours) | N |
| External quick wins | N |
| Double coverage (conflicts) | N pairs |
| P0/P1 bugs without PR | N |
| Robustness findings without PR | N |
| Our dirty PRs to rebase | N |
| PRs to close (recommended) | N |
```

#### Save in claudedocs

```bash
mkdir -p claudedocs
date +%Y-%m-%d  # To build the file name
```

Save to `claudedocs/dry4ts-YYYY-MM-DD.md` with:
- The issues + PRs triage tables (Phase 2)
- The full cross analysis (Phase 3)
- The numerical summary

Confirm: `Saved to claudedocs/dry4ts-YYYY-MM-DD.md`

---

## Saved file format

```markdown
# dry4ts Triage -- YYYY-MM-DD

Cross of issues x PRs. {N} open PRs, {N} open issues.

---

## 1. Double coverage
...

## 2. Robustness gaps
...

## 3. P0/P1 without PR
...

## 4. Our dirty PRs
...

## 5. Our PRs ready to merge
...

## 6. External quick wins
...

## 7. Priority actions
(list ordered by impact/urgency)

---

## Numerical summary
...
```

---

## Rules

- Output is in English. GitHub comments stay in English.
- Never post GitHub comments without user validation (AskUserQuestion).
- If >200 issues or >200 PRs: warn the user and paginate (rerun with `--search` or `gh api` with pagination).
- The cross analysis (Phase 3) is always run -- that's the value-add of this skill.
- The claudedocs file is saved automatically unless the user says "no save".
