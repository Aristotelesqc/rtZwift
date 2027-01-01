---
name: rtzwift-native-validation
description: Build, deploy, test, and capture rtZwift natively against Zwift on Windows without modifying Zwift's own files or leaking machine/rider data. Use before building opengl32.dll for manual testing, capturing OpenGL frame traces, or attaching before/after screenshots to issues or pull requests.
---

# rtZwift native validation

Governing rules are in [AGENTS.md](../../../AGENTS.md) and [docs/agents/pr-workflow.md](../../../docs/agents/pr-workflow.md). Where this skill and `AGENTS.md` disagree, `AGENTS.md` wins.

## Isolated build and deployment

- Build with `CARGO_TARGET_DIR` set to a short absolute path outside the worktree (for example `C:\rtz-target\<topic>`) so build artifacts stay out of the checkout.
- Deploy only our own files (`opengl32.dll`, `config.toml`, `shaders/`) into Zwift's application directory alongside `ZwiftApp.exe`. Never overwrite, patch, or delete Zwift's own files or user configs (`ultra.txt`, `prefs.xml`).
- Never leave a broken `opengl32.dll` behind: verify rollback by confirming Zwift launches cleanly either with `enabled = false` in `config.toml` or after removing `opengl32.dll`.
- Stop only processes you started (by recorded PID). Never blindly kill running Zwift sessions without owner confirmation.

## Frame traces and GPU profiling

- When capturing an OpenGL frame trace (`trace_hotkey` or `trace_on_frame` in `config.toml`, both off by default; Zwift already uses `F9` and `F10`) or RenderDoc capture, note which trace file each run produced. A trace never overwrites an earlier one: capturing the same frame number again creates `rtzwift-frame-trace-f<N>-2.txt`, then `-3`, and so on, so `rtzwift-frame-trace-f<N>.txt` may come from an earlier run. Test across representative scenes:
  1. Bright daytime road (e.g., Watopia)
  2. Dense foliage / shaded section (e.g., Watopia Jungle or Titans Grove)
  3. Night / emissive lighting (e.g., Makuri Islands Neokyo)
  4. Non-3D screens (main menu, pause/settings overlay, ride summary)
- Once render passes exist (#4), record their GPU timings from non-stalling `glQueryCounter(..., GL_TIMESTAMP)` pairs (per Accepted [ADR 0002](../../../docs/adr/0002-gl-interception-and-frame-tracer.md); never `GL_TIME_ELAPSED`, which can collide with host queries) in milliseconds at 3840×2160, and note the commit SHA tested. Do not report the frame tracer's `gpu_timestamp_timing` line as a pass timing: it spans the whole captured frame, readbacks included.

## Visual evidence and privacy scrubbing

- Open and inspect every screenshot yourself before describing it in a PR or issue; never describe a visual result solely from code or logs.
- Before committing or posting any screenshot, log, or frame trace, scrub all machine-specific and personal data:
  - Windows usernames and `C:\Users\...` paths
  - Machine/host names and GPU serials/UUIDs
  - Zwift rider names, nearby riders list, chat messages, club names, or personal account/telemetry IDs visible on the HUD or in logs
- Check both visible pixels (crop or redact HUD rider lists if needed) and PNG metadata/text chunks.
