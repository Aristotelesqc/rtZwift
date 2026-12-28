# Worktrees, sync, and post-merge cleanup

These rules belong to [AGENTS.md](../../AGENTS.md#pull-requests-and-branches), which applies in full and links here.

## Primary checkout and worktrees

- Keep the primary checkout clean on `dev` (or `main`) and place every additional git worktree strictly under a single sibling directory `../rtZwift-worktrees/<short-topic>` (never inside the primary checkout or in scattered tool-managed folders).
- Remove temporary review, capture, build, or preview worktrees as soon as their task finishes.
- Before branching a new worktree, fetch and fast-forward local `dev` and `main` non-destructively to `origin` so agents read the latest `AGENTS.md`, skills, and ADRs on disk.

## Post-merge and close cleanup

Merging a pull request (or closing an abandoned one) is not complete until the merging agent or coordinator cleans up both remote and local state in this order:

1. **Stacked pull requests first:** Do not use `gh pr merge --delete-branch`, and keep repository auto-deletion off. Check whether any open pull request targets the merged branch; if so, retarget those pull requests to the merged pull request's base (usually `dev`) before deleting the remote branch.
2. **Remote branch:** Delete the merged or abandoned head branch on `origin` once no open pull request targets it. Never delete permanent branches (`main`, `dev`).
3. **Local worktree and branch:** Run `git status --untracked-files=all` inside the associated local worktree first — never force-delete untracked research files, traces, or captures blindly; move or confirm them with the owner first. Then remove the worktree (`git worktree remove <path>`), prune stale metadata (`git worktree prune`), and delete the local branch (`git branch -d <branch>`, or `-D` only after confirming the tip is merged or explicitly abandoned).
4. **Sync primary checkout:** Fast-forward local `dev` and `main` to `origin` in the primary checkout.
