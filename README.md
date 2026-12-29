# rtZwift

A standalone Rust `opengl32.dll` proxy and pre-HUD GLSL rendering pipeline for modernizing Zwift's visuals on Windows — without ReShade or modifying any Zwift binary or game asset.

## Goals

- **Zero ReShade dependency:** Drop a single compiled `opengl32.dll` (plus `config.toml` and GLSL shaders) beside `ZwiftApp.exe`, with a clean kill-switch and instant rollback.
- **Pre-HUD 3D injection:** Intercept the transition between Zwift's 3D world rendering and its 2D HUD overlay so lighting, ambient occlusion, and tone mapping improve the 3D scene while keeping power numbers, leaderboards, and menus crisp and untouched.
- **Modern screen-space lighting:** Depth linearization and view-space normal reconstruction, Ground Truth Ambient Occlusion (GTAO), Screen-Space Global Illumination (SSGI) with an À-Trous spatial denoiser, and AgX/ACES tone mapping.
- **Fast iteration:** Live hot-reload of `.glsl` shaders and `config.toml` without restarting Zwift.
- **Target performance:** Smooth 4K (3840×2160) @ 60 Hz with a tight GPU pass budget (≤ 5 ms for V1 GTAO + AgX; ≤ 8–9 ms with SSGI + denoiser).

## Architecture (planned)

```text
ZwiftApp.exe
  └─► opengl32.dll (Rust cdylib proxy)
        ├── 364 runtime x86_64 jump thunks ──► system opengl32.dll (GetSystemDirectoryW)
        └── 4 WGL hooks (wglDeleteContext, wglMakeCurrent, wglGetProcAddress, wglSwapBuffers)
              ├── Strict RAII GL state save/restore
              ├── Pre-HUD FBO + depth capture (MSAA resolve if needed)
              ├── Multi-pass GLSL pipeline (Normals -> GTAO -> SSGI -> À-Trous -> AgX)
              └── Hot-reload watcher (config.toml + shaders/*.glsl)
```

See [ADR 0001](docs/adr/0001-export-forwarding.md) for the export forwarding, Win64 SEH, FFI, and module-lifetime architecture.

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
