# ADR 0004: Configuration Schema, Local Runtime Control, Structured Logging, and Headless Measurement Contracts

- **Status:** Proposed
- **Date:** 2026-12-30
- **Related issues:** #1, #3, #4, #19, #23, #24, #25, #28, #29, #32
- **Amends:** [ADR 0001 §7](0001-export-forwarding.md#7-deployment-and-milestone-1-configuration-lifecycle) (configuration lifecycle), [ADR 0002 §4](0002-gl-interception-and-frame-tracer.md#4-one-shot-binary-frame-tracer-readback-safety-and-gl_timestamp-timing) (trace triggers and file names) and [ADR 0002 §6](0002-gl-interception-and-frame-tracer.md#6-explicit-deferrals) (scope reserved for ADR 0004). See [Amendments](#amendments-to-accepted-adrs).

## Context

ADR 0002 §6 reserves ADR 0004 for observability, the CLI and automated benchmarking (#23 to #25). #25 requires this ADR before any implementation. [Hybrid development](../agents/hybrid-development.md) asks the CLI and any future launcher to share the same typed configuration, validation and control contracts.

On `dev` at `e9c1177`:

1. **Configuration has one consumer and no published schema.** `src/config.rs` hand-parses five keys. A second program would have to copy names, bounds and defaults. The file is read once and cached for the process lifetime.
2. **Logs lose evidence.** Each launch truncates the previous `rtzwift.log`. Lines dropped by the full 256-line queue are counted but never reported. One level applies to the whole DLL. `Logger::log` formats and scrubs on the calling thread, which is usually the render thread.
3. **Runs cannot be correlated.** Nothing links a log to a trace. Trace files are named by frame number alone, so a second launch overwrites the first (#32).
4. **Nothing can be controlled without a foreground hotkey or a restart.** That blocks most remote diagnosis (#27).
5. **There is nothing to benchmark yet.** Windows CI has only GDI Generic OpenGL 1.1, and the native OpenGL host (#29) does not exist.

These four areas are one decision because they share a schema, a session identity, a privacy rule and a result format. Settling them separately would produce incompatible contracts.

## Decision

### 1. Scope and sequencing

- This ADR fixes contracts for the configuration schema, the companion CLI `rtzwift-ctl`, local runtime control, logging, and headless measurement.
- Once this ADR is accepted, slices A to C below may start **before** the clean-stock captures of #3. #23, #24 and #25 currently place them after #3. Nothing in A to C depends on Zwift's frame structure, and they make those captures easier to run and diagnose.
- Each slice is its own issue and pull request, in this order:

| Slice | Content | Depends on |
| --- | --- | --- |
| A | Schema crate and offline `rtzwift-ctl` commands | This ADR |
| B | Logging core (#23) | A, because both change `src/config.rs` |
| C | Control pipe and live commands | A and B |
| D | Headless measurement | C, the host of #29, and something to measure (#4) |

- Some work shares files and must not run in parallel. C and the PR 2b code of ADR 0003 (proposed in #34) both change the present path in `src/hooks.rs`. A, B and PR 2b all add settings to `src/config.rs`; whichever lands after A declares its settings in the schema. B and the #32 follow-ups both change `src/trace_writer.rs`.

### 2. One typed schema

- `crates/rtzwift-schema` is the only definition of every setting: name, type, bounds, default, description and **apply mode**. It holds the validation rules and the control protocol types. It has no Windows dependency and performs no I/O.
- The apply mode has three values, because a yes/no `hot_reloadable` flag cannot describe the kill-switch:
  - `startup`: read at launch only;
  - `live`: may change while running;
  - `live-off-only`: may be turned off while running, and needs a restart to turn on. `enabled` is the only such setting (ADR 0002 §2).
- The DLL stays the root package, so existing paths, `build.rs` and #31 are unaffected. New crates live under `crates/`.
- Slice A must also make CI and provenance cover the new crates. With a root package, plain `cargo clippy --all-targets`, `cargo build` and `cargo check` skip other workspace members, so CI needs `--workspace`. `PROVENANCE_INPUTS` in `build.rs` must include `crates/`, or a locally modified schema would not mark the build `-dirty`. Build the shipped DLL with `-p rtzwift`, so that features enabled only for the CLI do not reach it.
- A test proves that the shipped `config.toml` parses without warnings and documents every setting. Startup parsing keeps the fail-closed rules of ADR 0001 §7: only an explicit `enabled = true` activates hooks, and diagnostics in logs are fixed text.
- Quality presets (#5, #6, #19) must fit the schema later. This ADR does not define them.

### 3. `rtzwift-ctl` contract

- The CLI is a separate executable that lives **outside** the Zwift directory. It never places, replaces or removes the proxy, never starts or stops Zwift, never sends input to it, and never edits Zwift's files.
- **Offline commands** need neither Zwift nor a running proxy: `schema`, `config validate`, `config init` and `doctor`. `doctor` is read-only and takes the directory to inspect as an argument. `config init` writes only to the path given, and refuses to overwrite.
- **Live commands** use the pipe of §4: `status`, `get`, `set`, `config save`, `panic-off` and `trace now`.
- `log tail --follow` reads the local log file directly instead of streaming it through the pipe. This keeps the server inside the game process small. The log file must allow shared reading.
- `config save` runs in the CLI, never in the DLL. It keeps the user's comments and unknown keys, writes a temporary file in the same directory, then renames it. It refuses if the file changed since it was read.
- **Automation rules.** No command ever prompts. Data goes to standard output and messages to standard error. `--json` prints one object with a format version. Every waiting command has a wall-clock timeout that does not depend on frames being presented. An unknown value is `null` with a reason, never a guess or a zero.
- **Exit codes** are stable:

| Code | Meaning |
| ---: | --- |
| 0 | Complete success |
| 1 | The operation failed |
| 2 | Invalid usage or rejected value |
| 3 | No running proxy with control enabled |
| 4 | Incompatible version or unsupported capability |
| 5 | Timed out |
| 6 | Partial or inconclusive result |

  A partial run never returns 0.
- A command that is planned but not implemented returns 4. It is never shown as available.

### 4. Local runtime control

- **Off by default.** `ipc_enabled = false` is a `startup` setting. With `enabled = false` at startup, no pipe is created even if `ipc_enabled = true`: the kill-switch wins.
- **Transport.** One Windows named pipe per process, `\\.\pipe\rtzwift-v1-<pid>`. No network socket. If several proxies run, the CLI lists them and requires `--pid`.
- **Access.** Create the pipe with `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE` and an explicit DACL that grants access to the current user's SID only. Never rely on the default security descriptor, which lets Everyone and the anonymous account read. If the pipe cannot be created this way, run without control and log it. The CLI connects at identification level, so the server cannot act as the caller.
- **User SID rather than logon SID.** A logon SID would be narrower. It would also lock out an authorized agent that runs as the same user in another session. Any process of the same user can therefore send commands when control is enabled. The commands are limited to rtZwift's own settings and traces.
- **Lifecycle.** The server thread starts lazily, outside `DllMain`, after the module is pinned (ADR 0001 §6). There is no shutdown work in `DLL_PROCESS_DETACH`: Windows closes the pipe when the process ends. `rtzwift-ctl` can also close it on request, until the next launch.
- **Isolation from rendering.** The server thread never calls OpenGL and never holds a lock that the render thread waits on. It serves one client at a time with bounded messages and timeouts. A client that disconnects, stalls or sends malformed data only loses its own connection. A panic in the server disables control and leaves rendering alone.
- **Versioning.** Messages carry a protocol version. A mismatch is refused with a clear error, never interpreted loosely.
- **Not transmitted:** shader or uniform names, file contents, local paths in `--json` output, or anything typed by the host.

### 5. Applying changes

- The server validates a request against the schema, then stages it. A rejected request changes nothing.
- The render thread applies staged changes **once, at a present**, after the real swap returns, so that a frame never mixes two configurations. When nothing is staged, the cost is one relaxed atomic load per present. No per-draw hook gains any work, and `HOT_HOOK_MASK` keeps its two bits (ADR 0002 §1). `LastErrorGuard` and `catch_unwind` cover this work as they do for other present-time work.
- `set` reports `applied` only after the present that applied it. If no present occurs before the timeout, the change is withdrawn and the command returns 5. Taking and withdrawing a staged change is one atomic step, so the reported outcome is always the real one.
- A live change lasts until the process exits. Only `config save` makes it permanent.
- The hot-reload of #4 must stage file changes through this same path. #4 keeps ownership of file watching, shader reload and its last-known-good rule.
- **`panic-off` does not wait for a present.** It immediately sets a disabled flag, then clears `HOT_HOOK_MASK`. While the flag is set, nothing may set a mask bit again. Proxy work checks that flag before it starts and never abandons a guarded section halfway, so restoration always completes. Remaining cleanup runs at the next present on the owning context. `set enabled false` does the same thing.
- After `panic-off`, `status` still answers. `set enabled true` is refused with "restart required".

### 6. Trace trigger and session identity

- `trace now` is a third trigger for the one-shot tracer, beside `trace_hotkey` and `trace_on_frame`. It uses the same state machine, bounds and privacy rules. It does not need the window in the foreground, because it is an explicit command. It returns an error if a capture is already running or if no presenting `(context, window)` pair is established.
- Each process gets one random **session ID**, created lazily outside `DllMain` from the system random generator. It is never derived from the user, machine, time or process ID.
- The session ID appears in the log header, every JSON log record, the trace header, trace file names, `status` and reports. Trace files are named by session ID, a per-process capture number and the frame number. This also resolves item 1 of #32. Whichever of #32 and slice B lands first introduces the ID, and the other reuses it.
- The trace header records which trigger fired.

### 7. Logging

- **Levels per module.** A fixed list of modules, each with an atomic threshold. `log_level` stays the base level and a new `log_filter` overrides it per module. An unknown module name is a validation error. A filtered-out call costs one relaxed atomic load: no formatting, no allocation.
- **Work moves off the render thread.** The caller enqueues a bounded record. Final formatting, `scrub_pii` and file I/O run on the logger thread. Every record in every format passes through `scrub_pii`.
- **Scrubbing is not enough by itself.** It knows the Windows identity, not rider names. Log fields are therefore limited to values rtZwift produces, plus the driver strings already logged. Text supplied by the host, such as debug labels, is never logged.
- **Loss is visible.** The queue never blocks. When it recovers, the logger writes how many records were lost, and `status` shows the total. Repeated per-frame events are limited by event key and keep an exact count.
- **Files.** The active file stays `rtzwift.log`. At startup and at the size limit, older files are renamed and the oldest is removed. Defaults: 10 MB per file, 5 files, both configurable. No launch truncates the previous log.
- **Formats.** `log_format = "text"` by default, or `"json"` with one object per line. Both carry the same information.
- **Flush.** Flush after each batch, after a trace completes and on request. A forced process termination can still lose the last batch, and rtZwift does not claim otherwise.

### 8. Local data and shareable reports

- **Raw traces keep the real names** of uniforms and uniform blocks, as today. They stay on the PC and are marked "local, not for sharing" in their header. These names are among the best evidence for finding the camera and light data that #3 looks for. Debug labels stay opaque in raw traces, as today.
- **Shareable output masks them.** Any report produced by `rtzwift-ctl` replaces each name with an alias that is stable inside that report, such as `uniform-3`. It may keep a neutral role such as "camera candidate". It also excludes local paths, machine identifiers and personal settings.
- A shareable report is built from an allow-list of fields, not by removing known-bad ones from a raw file.
- Publishing an actual name, for example in `docs/frame-anatomy.md`, needs the owner's explicit approval for that document.
- This settles item 3 of #32.

### 9. Headless measurement

- Every measurement runs and can be read without any on-screen display.
- Each result states its source, `synthetic` (#29) or `native` (Zwift). The two are never merged or compared as equals. Each result also records the revision, configuration, resolution, session conditions, coverage and missed samples.
- CPU time uses `QueryPerformanceCounter`. GPU time uses the `GL_TIMESTAMP` ring of ADR 0002 §4. Synchronous readback and tracing are not allowed during a performance run.
- Reports give percentiles and the share of frames over budget, not only an average. A/B runs alternate both configurations and discard a warm-up after each switch.
- A run has a wall-clock limit, can be cancelled, and restores the previous configuration when it ends, is cancelled, or loses its client.
- `bench` commands return 4 until slice D exists.

### 10. Verification

| Evidence | What it can prove here |
| --- | --- |
| Unit tests | Schema, parsing, filters, rotation, masking, protocol, timeouts |
| Compiled DLL on `windows-latest` (GDI Generic 1.1) | Pipe creation and access rules, live changes at a real present, `panic-off`, disconnected or malformed clients, log files. The existing `scripts/test_proxy_dll.py` host already loads the DLL and presents frames. |
| Native OpenGL host (#29) | `trace now` on a modern context, GPU timings, long runs |
| Native Zwift | Effect on frame pacing, behavior under the permissions Zwift runs with, usefulness of the logs in a real session |

No slice may claim the last row from the first three.

## Amendments to accepted ADRs

These take effect only when this ADR is accepted. Everything else in ADR 0001 and ADR 0002 stays in force.

| Accepted text | Change |
| --- | --- |
| ADR 0001 §7: `config.toml` is read once, and changes need a restart until hot-reload lands in #4 | The **file** is still read once until #4. Settings marked `live` or `live-off-only` may change earlier, through the pipe only. |
| ADR 0002 §4: a trace is triggered by `trace_hotkey` or `trace_on_frame` | `trace now` becomes a third trigger, without the foreground condition. |
| ADR 0002 §4: a dedicated trace file (named by frame number in the implementation) | The file name gains the session ID and a capture number. |
| ADR 0002 §6: ADR 0004 covers all of #23 to #25 | The on-screen overlay and hardware telemetry of #24 move to a separate ADR. |

ADR 0002 §2 is **not** changed: turning `enabled` from `false` to `true` still needs a restart.

## Explicit deferrals

- **On-screen overlay and hardware telemetry (#24, and `metric push` from #25):** a separate ADR. Drawing on the frame needs the state guard of ADR 0003 to be proven first.
- **Launcher (#28):** a separate ADR, after slices A to C and a first effect that works in Zwift. It must use these contracts and add no control logic of its own. Deploying or removing the proxy belongs to that ADR.
- **`debug.split`, shader reload and file watching:** #4.
- **Multi-frame capture and `validate --suite`:** decided with #29 and #27.

## Consequences

### Positive

- One definition of each setting, shared by the DLL, the CLI, tests and any later launcher.
- An agent can inspect, adjust, trace and stop rtZwift without a hotkey, a restart or the overlay.
- Logs survive a restart, report their own losses, and can be matched to a trace.
- Slices A to C can be built and tested in CI while native Zwift sessions are unavailable.

### Negative / Trade-offs

- Work on A to C is wasted if #3 shows that no usable pre-HUD boundary exists.
- The DLL gains a thread, a pipe and a JSON dependency, even though the pipe is off by default.
- With control enabled, any process of the same Windows user can change rtZwift's settings.
- Remote control needs one local step first: enable `ipc_enabled` and restart Zwift.
- Raw traces need care, because they hold real names and must not be attached to an issue as they are.
- Three crates make the build and CI slightly longer.

## Alternatives considered

1. **Keep the order of #23 to #25 and wait for #3:**
   - *Pros:* no effort spent before the central uncertainty is resolved.
   - *Cons:* the first captures would run with logs that erase themselves and no way to trigger a trace remotely.
2. **One ADR that also covers the overlay and telemetry, as #25 proposes:**
   - *Pros:* a single document.
   - *Cons:* it would fix how to draw over the frame before ADR 0003 is proven, and delay the parts that need no drawing.
3. **Mask shader names everywhere, raw traces included:**
   - *Pros:* a raw trace could be shared with less risk.
   - *Cons:* it removes the most direct evidence for camera and light data in #3.
4. **A local HTTP or WebSocket server:**
   - *Pros:* common tooling.
   - *Cons:* it opens a port inside the game process, can trigger firewall prompts, and needs its own authentication. #25 already excludes it.
5. **Control through a watched file only:**
   - *Pros:* no pipe and no extra thread for a server.
   - *Cons:* no confirmation that a change was applied, no `status`, and no reliable immediate `panic-off`.
6. **Pipe enabled by default:**
   - *Pros:* remote control works on first launch.
   - *Cons:* it opens a control channel that most users do not need. `AGENTS.md` asks for the most conservative default.
