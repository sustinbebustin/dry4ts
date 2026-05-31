---
model: haiku
description: Remove a specific worktree (directory + git reference + branch)
argument-hint: "<branch-name>"
---

# Remove Worktree

Remove a specific worktree, cleaning up directory, git references, and optionally the branch.

## Usage

```bash
/tech:remove-worktree feature/jaccard-tuning
/tech:remove-worktree fix/normalizer-edge-case
```

## Implementation

Execute this script with branch name from `$ARGUMENTS`:

```bash
#!/bin/bash
set -euo pipefail

BRANCH_NAME="$ARGUMENTS"

if [ -z "$BRANCH_NAME" ]; then
  echo "[FAIL] Usage: /tech:remove-worktree <branch-name>"
  echo ""
  echo "Example:"
  echo "  /tech:remove-worktree feature/jaccard-tuning"
  exit 1
fi

echo "Checking worktree: $BRANCH_NAME"
echo ""

# Check if worktree exists in git
if ! git worktree list | grep -q "$BRANCH_NAME"; then
  echo "[FAIL] Worktree not found: $BRANCH_NAME"
  echo ""
  echo "Available worktrees:"
  git worktree list
  exit 1
fi

# Get worktree path from git
WORKTREE_FULL_PATH=$(git worktree list | grep "$BRANCH_NAME" | awk '{print $1}')

# Safety check: never remove main repo
if [ "$WORKTREE_FULL_PATH" = "$(pwd)" ]; then
  echo "[FAIL] Cannot remove main repository worktree"
  exit 1
fi

# Safety check: never remove protected branches
if [ "$BRANCH_NAME" = "main" ] || [ "$BRANCH_NAME" = "master" ]; then
  echo "[FAIL] Cannot remove $BRANCH_NAME (protected branch)"
  exit 1
fi

echo "Worktree path: $WORKTREE_FULL_PATH"
echo "Branch: $BRANCH_NAME"
echo ""

# Check if branch is merged
IS_MERGED=false
if git branch --merged main | grep -q "^[* ] ${BRANCH_NAME}$"; then
  IS_MERGED=true
  echo "[DONE] Branch is merged into main (safe to delete)"
else
  echo "WARNING: Branch is NOT merged into main"
fi
echo ""

# Ask confirmation if not merged
if [ "$IS_MERGED" = false ]; then
  echo "WARNING: This will DELETE unmerged work. Continue? [y/N]"
  read -r confirm
  if [ "$confirm" != "y" ] && [ "$confirm" != "Y" ]; then
    echo "Aborted."
    exit 0
  fi
fi

# Remove worktree
echo "Removing worktree..."
if git worktree remove "$WORKTREE_FULL_PATH" 2>/dev/null; then
  echo "[DONE] Worktree removed: $WORKTREE_FULL_PATH"
else
  echo "WARNING: Git remove failed, forcing removal..."
  rm -rf "$WORKTREE_FULL_PATH"
  git worktree prune
  echo "[DONE] Worktree forcefully removed"
fi

# Delete branch
echo ""
echo "Deleting branch..."
if [ "$IS_MERGED" = true ]; then
  if git branch -d "$BRANCH_NAME" 2>/dev/null; then
    echo "[DONE] Branch deleted (local): $BRANCH_NAME"
  else
    echo "WARNING: Local branch already deleted or not found"
  fi
else
  if git branch -D "$BRANCH_NAME" 2>/dev/null; then
    echo "[DONE] Branch force-deleted (local): $BRANCH_NAME"
  else
    echo "WARNING: Local branch already deleted or not found"
  fi
fi

# Delete remote branch (if exists)
echo ""
echo "Checking remote branch..."
if git ls-remote --heads origin "$BRANCH_NAME" | grep -q "$BRANCH_NAME"; then
  echo "WARNING: Remote branch exists. Delete it? [y/N]"
  read -r confirm_remote
  if [ "$confirm_remote" = "y" ] || [ "$confirm_remote" = "Y" ]; then
    if git push origin --delete "$BRANCH_NAME" --no-verify 2>/dev/null; then
      echo "[DONE] Remote branch deleted: $BRANCH_NAME"
    else
      echo "[FAIL] Failed to delete remote branch (may require permissions)"
    fi
  else
    echo "-> Skipped remote branch deletion"
  fi
else
  echo "NOTE: No remote branch found"
fi

echo ""
echo "[DONE] Cleanup complete."
echo ""
echo "Remaining worktrees:"
git worktree list
```

## Safety Features

- Never removes `main` or `master`
- Asks confirmation for unmerged branches
- Cleans git references, directory, and branch
- Optional remote branch deletion
- Fallback to force removal if git fails

## Manual Override

```bash
git worktree remove --force <path>
git branch -D <branch>
git push origin --delete <branch> --no-verify
```
