# Issues and labels

GitHub Issues are the single tracking system for `rtZwift`.

## Labels

- **Status (mutually exclusive — every open issue has exactly one):**
  - `status:backlog`: scoped or parked, not yet picked up;
  - `status:ready`: acceptance criteria clear and unblocked;
  - `status:in-progress`: active implementation underway;
  - `status:review`: pull request open and awaiting review;
  - `status:blocked`: blocked on an external dependency or decision (must state why in a comment);
  - `status:verified`: acceptance evidence posted in a comment, awaiting owner close.
  - Closing an issue removes its `status:*` label.
- **Area (at least one per issue):**
  - `area:proxy` (DLL exports, linker forwarding, WGL entrypoints, loading/lifecycle)
  - `area:gl` (OpenGL hooks, frame tracing, FBO/depth capture, MSAA resolve, state guards)
  - `area:shaders` (GLSL passes: normals, GTAO, SSGI, À-Trous denoiser, AgX/ACES tone mapping)
  - `area:config` (`config.toml`, hot-reload, keybinds, debug views, profiling overlay)
  - `area:platform` (Windows build, CI workflows, toolchain, packaging)
  - `area:docs` (README, architecture docs, frame anatomy, ADRs)
  - `area:governance` (AGENTS.md, skills, issue/PR automation)
- **Priority (owner-only):** `priority:p0` to `priority:p3` are set only by the repository owner. An agent may propose a priority in a comment, never assign it directly.

## Parent issues and sub-issues

- Workstreams (such as the main roadmap) are parent issues.
- A slice deliverable in one pull request (or a tight sequence of pull requests) is a native GitHub sub-issue of its parent, one level deep.
- Every sub-issue body must name its parent (`Parent #N`).
- A parent issue is closed only when all of its sub-issues are closed and its own acceptance criteria are met.

## Lifecycle

- Starting work sets `status:in-progress`; opening a pull request sets `status:review`.
- When a slice needs multiple pull requests, use `Refs #N` on intermediate PRs (returning the issue to `status:in-progress` after partial merges) and `Closes #N` only on the final PR that satisfies every acceptance criterion.
