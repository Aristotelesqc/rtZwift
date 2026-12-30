# AGENTS.md

Repository rules for humans and coding agents working on `rtZwift`.

## Purpose and non-negotiable constraints

`rtZwift` is a standalone Rust `opengl32.dll` proxy (`cdylib`, `x86_64-pc-windows-msvc`) and GLSL rendering pipeline for Zwift on Windows (OpenGL).

- **Non-invasive proxy only:** Never modify Zwift binaries, configuration files, or game assets. Deploying `rtZwift` means placing the compiled `opengl32.dll`, `config.toml`, and `shaders/` beside `ZwiftApp.exe`; deleting `opengl32.dll` must return Zwift to stock behavior.
- **Kill-switch and fail-safe rendering:** `config.toml` must always keep an `enabled = false` kill-switch that bypasses all custom passes. A shader compile error or missing asset must log the error and keep the last valid program (or fall back to clean passthrough) — never crash Zwift or produce a black screen.
- **Strict OpenGL state isolation:** Every injected pass must save and restore all touched OpenGL state via an RAII guard (active FBO, program, VAO, viewport, scissor, blend, depth test/mask, cull face, active texture unit, and texture bindings).
- **Pre-HUD boundary:** Lighting, occlusion, GI, and tone mapping apply only to the 3D scene before Zwift draws its 2D HUD, never corrupting HUD legibility.
- **Performance budget:** Target 4K (3840×2160) @ 60 Hz (16.6 ms total frame budget). Keep the V1 pipeline (normals + GTAO + AgX) within ≤ 5 ms GPU time and the full pipeline (adding SSGI + denoiser) within ≤ 8–9 ms.
- **No machine-specific data or PII:** Never commit or post machine names, user paths (`C:\Users\...`), hardware serials, Zwift rider names/IDs, or personal telemetry in source, logs, traces, captures, issues, or pull requests. Do not hardcode settings, defaults, or paths to a single machine or GPU.

## Settings and defaults

- **When two or more behaviors are good, offer them as a setting** in `config.toml`: make the most conservative behavior the default (acts least, preserves compatibility, easiest to undo) and expose the alternative as a documented option.
- Never make safety, kill-switch, state-restoration, or fail-safe passthrough behavior optional.

## Hybrid development and validation

Remote, asynchronous development is a permanent project requirement. Prefer workflows that let contributors and agents build, run, diagnose and verify changes without physical access to the development PC. Control and evidence must remain useful without an interactive GUI; make results concise, reproducible, machine-readable where appropriate, and safe to inspect remotely.

Build the smallest useful validation tools alongside the rendering work. Use the real proxy and shader implementations in deterministic hosts where possible, and distinguish synthetic evidence, native non-riding Zwift validation and human-led qualification. Do not make complete automation a prerequisite for every feature, and never bypass Windows session security or Zwift's supported startup and account flows.

Follow [docs/agents/hybrid-development.md](docs/agents/hybrid-development.md) for the development model, evidence boundaries and remote-work safeguards.

## Architecture decisions (ADRs)

Record significant architectural choices (for example: FBO/pre-HUD detection predicates, MSAA depth resolve strategy, shader pass layout, unsafe FFI boundaries) under [docs/adr/](docs/adr/README.md) as numbered ADRs (`0001-<topic>.md`).

- An ADR pull request carries documentation only (no mixed code changes).
- Never silently contradict an accepted ADR; propose a superseding or amending ADR first.

## Issues and labels

GitHub Issues are the only tracking system. Follow [docs/agents/issues-and-labels.md](docs/agents/issues-and-labels.md) for status/area/priority labels, parent workstreams, and one-level sub-issues (`Parent #N`).

## Pull requests and branches

- **Permanent branches:** `main` (promoted, stable) and `dev` (day-to-day integration). Feature pull requests target `dev`.
- **Branch naming:** `<type>/<short-topic>` where `type` is one of `feat`, `fix`, `docs`, `adr`, `chore`, `proto`, `ci`, or Claude Code's `claude/<topic>`.
- **Worktrees, sync, and post-merge cleanup:** Follow [docs/agents/pr-workflow.md](docs/agents/pr-workflow.md). Read it at session start, before creating a worktree, and before merging or closing a pull request — a merge or close is not complete until cleanup is done.
- **Pull request body:** Follow `.github/pull_request_template.md` and name the issue advanced (`Refs #N`) or closed (`Closes #N`, only when every acceptance criterion is verified), or state `No issue: <reason>`.
- **Stacked pull requests:** State `Stacked on #<base>` in the summary and never merge before the base. Merge with a merge commit (no squash, no rebase-merge) and retarget dependent pull requests before deleting the merged branch.
- **Review and promotion:** Every non-trivial change requires an independent review before merge. Merging into `main` requires explicit owner approval for that specific pull request. Never force-push, rewrite, or reset `main` or `dev`.

## Evidence and verification

- **Real OpenGL/Zwift behavior requires native Windows evidence.** Static code reading, unit tests, and cross-model agreement prove Rust logic and shader syntax, not that Zwift's OpenGL context, FBO bindings, or visual output behave as expected on hardware.
- State clearly in every pull request and review what was verified natively in Zwift versus what was verified only by unit tests or CI.

## Repository skills

Canonical skills live under `.agents/skills/` with thin Claude Code routing stubs under `.claude/skills/`:

- [rtzwift-pr-ops](.agents/skills/rtzwift-pr-ops/SKILL.md): Windows, PowerShell quoting, git worktrees, and stacked-branch cleanup traps.
- [rtzwift-native-validation](.agents/skills/rtzwift-native-validation/SKILL.md): Building `opengl32.dll` safely, testing with Zwift, rollback, capturing visual/trace evidence, and scrubbing PII/machine data.

## Build, lint, and test

Once the Rust crate exists (`Cargo.toml` at repository root):

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

On Windows, prefer a short external `CARGO_TARGET_DIR` (for example `C:\rtz-target\<topic>`) when building from worktrees to avoid long-path issues and keep worktrees clean.
