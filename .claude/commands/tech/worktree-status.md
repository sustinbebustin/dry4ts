---
model: haiku
description: Worktree Cargo Check Status
argument-hint: "<branch-name>"
---

# Worktree Status Check

Check the status of the background cargo check for a git worktree.

This command only reads the log file written by `/tech:worktree`. It does not run
cargo itself.

## Usage

```bash
/tech:worktree-status feature/normalizer-tweak
/tech:worktree-status fix/walk-symlink
```

## Implementation

Execute this script with branch name from `$ARGUMENTS`:

```bash
#!/bin/bash
set -euo pipefail

BRANCH_NAME="$ARGUMENTS"
LOG_FILE="/tmp/worktree-cargo-check-${BRANCH_NAME//\//-}.log"

if [ ! -f "$LOG_FILE" ]; then
  echo "[FAIL] No cargo check log found for branch: $BRANCH_NAME"
  echo ""
  echo "Possible reasons:"
  echo "1. Worktree was created with --fast / --no-check flag"
  echo "2. Branch name mismatch (use the exact branch name)"
  echo "3. Cargo check hasn't started yet (wait a few seconds)"
  echo ""
  echo "Available logs:"
  ls -1 /tmp/worktree-cargo-check-*.log 2>/dev/null || echo "  (none)"
  exit 1
fi

LOG_CONTENT=$(head -n 1000 "$LOG_FILE")

if echo "$LOG_CONTENT" | grep -q "Cargo check passed"; then
  TIMESTAMP=$(echo "$LOG_CONTENT" | grep "Cargo check passed" | sed 's/.*at //')
  echo "[DONE] Cargo check passed"
  echo "   Completed at: $TIMESTAMP"
  echo ""
  echo "Worktree is ready for development."

elif echo "$LOG_CONTENT" | grep -q "Cargo check failed"; then
  TIMESTAMP=$(echo "$LOG_CONTENT" | grep "Cargo check failed" | sed 's/.*at //')
  echo "[FAIL] Cargo check failed"
  echo "   Completed at: $TIMESTAMP"
  echo ""
  echo "Errors:"
  echo "---"
  grep "^error" "$LOG_FILE" | head -20
  echo "---"
  echo ""
  echo "Full log: cat $LOG_FILE"
  echo ""
  echo "WARNING: You can still work on the worktree - fix errors as you go."

elif echo "$LOG_CONTENT" | grep -q "Cargo check started"; then
  START_TIME=$(echo "$LOG_CONTENT" | grep "Cargo check started" | sed 's/.*at //')
  CURRENT_TIME=$(date +%H:%M:%S)
  echo "(running) Cargo check still running..."
  echo "   Started at: $START_TIME"
  echo "   Current time: $CURRENT_TIME"
  echo ""
  echo "Check again in a few seconds, or view live progress:"
  echo "  tail -f $LOG_FILE"

else
  echo "WARNING: Cargo check in unknown state"
  echo ""
  echo "Log content:"
  cat "$LOG_FILE"
fi
```

## Output Examples

### Success

```
[DONE] Cargo check passed
   Completed at: 14:23:45

Worktree is ready for development.
```

### Failed

```
[FAIL] Cargo check failed
   Completed at: 14:24:12

Errors:
---
error[E0308]: mismatched types
  --> src/normalizer.rs:45:12
---

Full log: cat /tmp/worktree-cargo-check-fix-walk-symlink.log
```

### Still Running

```
(running) Cargo check still running...
   Started at: 14:22:30
   Current time: 14:22:45

Check again in a few seconds, or view live progress:
  tail -f /tmp/worktree-cargo-check-fix-walk-symlink.log
```
