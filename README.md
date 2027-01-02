# rtZwift

A standalone Rust `opengl32.dll` proxy and pre-HUD GLSL rendering pipeline for modernizing Zwift's visuals on Windows — without ReShade or modifying any Zwift binary or game asset.

## Current status

`rtZwift` is in early development. It does not change Zwift's image yet. What exists today is a passthrough proxy, a diagnostic frame tracer, and a first shader pass that only draws in our own OpenGL test program. None of them has been verified in Zwift so far (#2, #3).

- **`dev`:** the day-to-day integration branch, and the one to read.
- **`main`:** held at the initial bootstrap commit until a first build is ready for broader testing.
- **Next steps:** the [roadmap (#1)](https://github.com/Aristotelesqc/rtZwift/issues/1) holds the milestones, the order of work and the research tracks.

## Goals

- **Zero ReShade dependency:** Drop a single compiled `opengl32.dll` (plus `config.toml` and GLSL shaders) beside `ZwiftApp.exe`, with a clean kill-switch and instant rollback.
- **Pre-HUD 3D injection:** Intercept the transition between Zwift's 3D world rendering and its 2D HUD overlay so lighting, ambient occlusion, and tone mapping improve the 3D scene while keeping power numbers, leaderboards, and menus crisp and untouched.
- **Modern screen-space lighting:** Depth linearization and view-space normal reconstruction, Ground Truth Ambient Occlusion (GTAO), Screen-Space Global Illumination (SSGI) with an À-Trous spatial denoiser, and AgX/ACES tone mapping.
- **Fast iteration:** Live hot-reload of `.glsl` shaders and `config.toml` without restarting Zwift.
- **Reference performance:** 4K (3840×2160) @ 60 Hz is the qualification reference (≤ 5 ms GPU budget for V1 GTAO + AgX; ≤ 8–9 ms with SSGI + denoiser). Static quality profiles and per-effect scaling are being researched (#19–#21) so that other hardware can favor fidelity, frame rate or a balance. A reduced profile does not count as meeting the reference budget.

## Architecture

The proxy exposes 339 runtime `x86_64` jump thunks and 29 hooks (6 WGL + 23 GL 1.1), following ADR 0001 and ADR 0002:

```text
ZwiftApp.exe
  └─► opengl32.dll (Rust cdylib proxy, +crt-static, Win64 SEH)
        ├── 339 runtime x86_64 jump thunks ──► system opengl32.dll (GetSystemDirectoryW)
        └── 29 WGL / GL hooks
              ├── Per-context modern GL dispatch + one-shot frame tracer (off by default)
              ├── Strict RAII GLStateGuard + proof passes, identity and tint (off by default, test host only)
              ├── [Planned: separate ADR] Recognize Zwift's pre-HUD boundary
              ├── [Planned: #4–#6] Depth/normals -> GTAO -> SSGI -> À-Trous -> AgX/CAS/LUT
              ├── [Planned: ADR 0004 / #23, #41, #42] Local control pipe, structured logging & headless measurement
              ├── [Planned: #4] Shader & config.toml hot-reload
              └── [Planned: #43, separate ADR to write] On-screen overlay & hardware telemetry
```

See the [ADR index](docs/adr/README.md) for Accepted decisions ([ADR 0001](docs/adr/0001-export-forwarding.md) on export forwarding, Win64 SEH, FFI, and module lifetime; [ADR 0002](docs/adr/0002-gl-interception-and-frame-tracer.md) on OpenGL interception, `GL_TIMESTAMP` timing, and the one-shot frame tracer; [ADR 0003](docs/adr/0003-gl-state-guard-and-pre-hud-proof.md) on the OpenGL state guard and pre-HUD proof passes; [ADR 0004](docs/adr/0004-config-control-logging-and-measurement-contracts.md) on configuration, local control, logging, and headless measurement). ADR 0003 has its state guard and its two proof passes (`src/proof`). It has no way yet to recognize where Zwift starts to draw its HUD, so `proof_pass` changes nothing in Zwift. ADR 0004 has its shared settings (`crates/rtzwift-schema`) and its first commands (`rtzwift-ctl`, below).

## Configuration & quick safety check

The shipped `config.toml` sets `enabled = true`, so the hooks and diagnostic logging are active as soon as the files are in place. Without a valid `config.toml` (missing, unreadable, non-UTF-8 or malformed), the hooks stay off.

To turn `rtZwift` off, set `enabled = false` **and restart Zwift**: the file is read once at startup, and a change made while Zwift is running has no effect until live reload exists (#4). Deleting `opengl32.dll` while Zwift is closed restores stock OpenGL loading.

Logs are scrubbed of user names and paths. They go beside the DLL, or to `%LOCALAPPDATA%\rtZwift\` and then `%TEMP%\` when that folder is not writable.

## Checking an installation with `rtzwift-ctl`

`rtzwift-ctl.exe` is a small command-line program. CI publishes it as its own download, `rtzwift-ctl-<revision>`. Keep it **outside** the Zwift directory. It needs neither Zwift nor a running proxy, and it never installs anything.

```powershell
.\rtzwift-ctl.exe schema
.\rtzwift-ctl.exe config validate "C:\path\to\config.toml"
.\rtzwift-ctl.exe config init .\config.toml
.\rtzwift-ctl.exe doctor "C:\path\to\Zwift"
```

- `schema` lists every setting, what it accepts and its default.
- `config validate` reports each mistake with its line, and the values rtZwift would use. An unknown setting counts as a mistake, because rtZwift ignores it and only says so in its log.
- `config init` writes the commented `config.toml` shipped with the DLL. It never overwrites a file.
- `doctor` looks at a Zwift directory and says what the next launch would do: start without rtZwift, with its hooks on or off, or with another program's `opengl32.dll`. It names the revision of the installed DLL and reports a damaged or unrenamed DLL, and a missing or faulty `config.toml`. It only reads files, so it does not prove that rtZwift works in Zwift.

Add `--json` for one JSON object without local paths or text from your file. Exit codes: 0 success, 1 the operation failed, 2 invalid usage or a problem found in the files, 4 not available in this version, 6 something could not be checked. The other commands of ADR 0004 (#41, #42) return 4 for now.

## Build provenance

Local builds embed the short Git revision. The `-dirty` suffix covers staged, unstaged, or untracked changes to `.cargo/config.toml`, `Cargo.toml`, `Cargo.lock`, `build.rs`, `config.toml`, `crates/`, `exports/opengl32_exports.txt`, `rust-toolchain.toml`, and `src/`. A failed Git revision or status check produces `unknown`. CI supplies the exact revision it checks out through `RTZ_GIT_SHA`.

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
