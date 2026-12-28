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
        ├── Linker-forwarded GL 1.1 exports ──► C:\Windows\System32\opengl32.dll
        └── WGL / GL hooks (wglMakeCurrent, wglGetProcAddress, wglSwapBuffers)
              ├── Strict RAII GL state save/restore
              ├── Pre-HUD FBO + depth capture (MSAA resolve if needed)
              ├── Multi-pass GLSL pipeline (Normals -> GTAO -> SSGI -> À-Trous -> AgX)
              └── Hot-reload watcher (config.toml + shaders/*.glsl)
```

## Disclaimer

`rtZwift` is an independent, open-source visual post-processing and rendering experiment. It is not affiliated with, endorsed by, or supported by Zwift, Inc. It does not alter game physics, telemetry, network traffic, or game binaries.

## Contributing & agent workflow

See [AGENTS.md](AGENTS.md) for repository rules, branching, issue tracking, skills, and build checks.
