---
name: rtzwift-pr-ops
description: Windows, PowerShell, git worktree, and stacked-branch pitfalls met while preparing, testing, merging, and cleaning up rtZwift pull requests. Use before creating or removing worktrees, quoting commands in PowerShell, or cleaning up a merged stacked branch.
---

# rtZwift pull request operations

The pull request rules live in [AGENTS.md](../../../AGENTS.md#pull-requests-and-branches), and the worktree, sync, and cleanup rules live in [docs/agents/pr-workflow.md](../../../docs/agents/pr-workflow.md). Where this skill and those files disagree, those files win. This skill captures practical Windows/PowerShell traps.

## Worktrees

- Run `git worktree list` and `git worktree prune` with full filesystem visibility — never inside a sandbox that cannot see the sibling `../rtZwift-worktrees/` directory. A worktree hidden from a sandbox looks deleted, causing `prune` to drop its `.git/worktrees/` metadata.
- Before removing any worktree, run `git status --untracked-files=all` inside it and move out any untracked captures, frame traces, or research notes first.
- On Windows, locked build artifacts can leave a leftover directory after `git worktree remove`. Confirm `git worktree list` no longer lists the path and inspect its contents before removing any leftover folder.

## PowerShell quoting

- Quote a bare `--` separator that must reach the underlying command as `'--'` (for example `cargo fmt --all '--' --check` or `cargo clippy --workspace --all-targets '--' -D warnings` if PowerShell consumes bare `--`).
- Avoid `python -c "..."` with embedded double quotes: PowerShell's native argument passing can strip or split them. Put code in a script file or pipe a here-string to `python -`.
- Prefer directory flags (`git -C <path>`, `cargo --manifest-path <path>`) over `Set-Location ...; ...` chains so agent command allowlists match cleanly.

## Stacked branch cleanup

After a stacked pull request merges into its base feature branch (not `dev`), `git branch -d` refuses the local branch because it is not merged into `dev` or `HEAD`. Do not reach for `-D` blindly. Confirm the local tip is an ancestor of the merge commit's second parent first:

```powershell
git merge-base --is-ancestor <local-branch> <merge-commit>^2
if ($LASTEXITCODE -eq 0) { git branch -D <local-branch> }
```

Always retarget open child pull requests before deleting a merged remote base branch.
