# rtZwift

A standalone Rust `opengl32.dll` proxy and pre-HUD GLSL rendering pipeline for modernizing Zwift's visuals on Windows — without ReShade or modifying any Zwift binary or game asset.

## Current status

- **`dev` (primary development branch):** Active development happens here. Currently includes the Milestone 1 passthrough proxy (`#7`), `AGPL-3.0-only` license & ToS disclaimer (`#9`), Accepted [ADR 0001](docs/adr/0001-export-forwarding.md) (`#10`), Accepted [ADR 0002](docs/adr/0002-gl-interception-and-frame-tracer.md) (`#22`), and rendering research archives (`#18`). Native Zwift validation on Windows (`#2`) is still pending.
- **`main` (stable release branch):** Intentionally held at the initial governance bootstrap commit until a first build is ready for broader testing.
- **Open PR `#26` (Milestone 2a, in review):** Implements ADR 0002's 29-hook interception surface (6 WGL + 23 GL 1.1; 339 forward thunks), per-context modern GL dispatch, `GL_TIMESTAMP` deferred timing, and one-shot binary frame tracer (`Refs #3`).
- **Next milestones & optional tracks:** Native Zwift baseline capture & `docs/frame-anatomy.md` (`#3`), ADR 0003 / PR 2b (`GLStateGuard` Compatibility 4.6, pre-HUD boundary proofs), ADR 0004 / Milestone 2.5 observability & companion CLI (`#23`–`#25`), rendering pipeline milestones (`#4`–`#6`), and independent research tracks (`#11`–`#17`, `#19`–`#21`, `#27`–`#29`).

## Goals

- **Zero ReShade dependency:** Drop a single compiled `opengl32.dll` (plus `config.toml` and GLSL shaders) beside `ZwiftApp.exe`, with a clean kill-switch and instant rollback.
- **Pre-HUD 3D injection:** Intercept the transition between Zwift's 3D world rendering and its 2D HUD overlay so lighting, ambient occlusion, and tone mapping improve the 3D scene while keeping power numbers, leaderboards, and menus crisp and untouched.
- **Modern screen-space lighting:** Depth linearization and view-space normal reconstruction, Ground Truth Ambient Occlusion (GTAO), Screen-Space Global Illumination (SSGI) with an À-Trous spatial denoiser, and AgX/ACES tone mapping.
- **Fast iteration:** Live hot-reload of `.glsl` shaders and `config.toml` without restarting Zwift.
- **Reference performance & hardware flexibility:** 4K (3840×2160) @ 60 Hz is the modern reference for qualification (≤ 5 ms GPU budget for V1 GTAO + AgX; ≤ 8–9 ms with SSGI + denoiser), not a single rigid target — static quality profiles and per-effect scaling (`#19`–`#21`) let different hardware setups favor fidelity, higher frame rates (e.g., 1080p high refresh), or a balance of both.

## Architecture

On `dev`, the proxy exposes 364 runtime `x86_64` jump thunks and 4 WGL hooks (`#7` / ADR 0001). Open PR `#26` (ADR 0002) promotes 25 exports to reach 339 forward thunks and 29 hooks (6 WGL + 23 GL 1.1), plus per-context modern GL wrapping and a one-shot frame tracer:

```text
ZwiftApp.exe
  └─► opengl32.dll (Rust cdylib proxy, +crt-static, Win64 SEH)
        ├── Runtime x86_64 jump thunks ──► system opengl32.dll (GetSystemDirectoryW)
        │     (364 on dev; 339 in PR #26)
        └── WGL / GL hooks (4 on dev; 29 in PR #26)
              ├── [ADR 0002 / PR #26] Per-context modern GL dispatch + one-shot frame tracer
              ├── [Planned — ADR 0003 / PR 2b] Strict RAII GLStateGuard + pre-HUD proof pass
              ├── [Planned — #4–#6] Depth/normals -> GTAO -> SSGI -> À-Trous -> AgX/CAS/LUT
              └── [Planned — ADR 0004 / #4, #23–#25] Structured logging, IPC CLI, overlay & hot-reload
```

See the [ADR index](docs/adr/README.md) for Accepted decisions ([ADR 0001](docs/adr/0001-export-forwarding.md) on export forwarding, Win64 SEH, FFI, and module lifetime; [ADR 0002](docs/adr/0002-gl-interception-and-frame-tracer.md) on OpenGL interception, `GL_TIMESTAMP` timing, and the one-shot frame tracer).

## Configuration & quick safety check

`config.toml` ships with diagnostic logging enabled while code defaults fail closed (`enabled = false` when missing, unreadable, non-UTF-8, or malformed). Setting `enabled = false` bypasses proxy logic without removing `opengl32.dll`; deleting `opengl32.dll` restores stock OpenGL loading. Logs fall back from the DLL directory to `%LOCALAPPDATA%\rtZwift\` and `%TEMP%\`, with PII/path scrubbing.

## Build provenance

Local builds embed the short Git revision. The `-dirty` suffix covers staged, unstaged, or untracked changes to `.cargo/config.toml`, `Cargo.toml`, `Cargo.lock`, `build.rs`, `config.toml`, `exports/opengl32_exports.txt`, `rust-toolchain.toml`, and `src/`. A failed Git revision or status check produces `unknown`. CI supplies the exact revision it checks out through `RTZ_GIT_SHA`.

Run these checks from the worktree before a local qualification build.

```powershell
git --no-optional-locks status --porcelain=v1 --untracked-files=all
git rev-parse --short=12 HEAD
```

Require successful commands and empty status output. Keep the worktree unchanged through validation and pass the short revision to `scripts/test_proxy_dll.py` with `--expected-sha` to match the DLL's startup log to the checkout.

## Disclaimer

`rtZwift` is an independent, open-source visual post-processing and rendering experiment. It is not affiliated with, endorsed by, or supported by Zwift, Inc. It does not alter game physics, telemetry, network traffic, or game binaries.

**Use it at your own risk.** `rtZwift` is an unofficial mod, and Zwift has not authorized it. Zwift's [Terms of Service](https://support.zwift.com/en_us/terms-of-service-HJt7VBYyH) prohibit applications that interact with its platform without prior written authorization, so using `rtZwift` may breach those terms and could affect your Zwift account. Read the current terms and decide for yourself before installing it. `rtZwift` comes without warranty of any kind, as stated in its [license](LICENSE).

For context, as of December 2026 we found no public report of a Zwift account being penalized for graphics changes alone, such as edited graphics configuration files or ReShade. The documented sanctions we found involve falsified race data or the publication of a cheat. This is not a guarantee: Zwift's terms let it act on an account at its own discretion.

## Contributing & agent workflow

See [AGENTS.md](AGENTS.md) for repository rules, branching, issue tracking, skills, and build checks.

## License

`rtZwift`'s source code is licensed under the [GNU Affero General Public License, version 3](LICENSE) (`AGPL-3.0-only`).
