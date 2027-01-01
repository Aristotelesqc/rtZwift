# ADR 0002: OpenGL Interception Surface, Measured Coverage, and One-Shot Binary Frame Tracer

- **Status:** Accepted
- **Date:** 2026-12-29
- **Related issues:** #1, #3, #4
- **Amended by:** [ADR 0003](0003-gl-state-guard-and-pre-hud-proof.md), §6 only
- **Amended by:** [ADR 0004](0004-config-control-logging-and-measurement-contracts.md#amendments-to-accepted-adrs) (§4, trace trigger and file names; §6, scope of ADR 0004)
- **Amended by:** [ADR 0005](0005-tracer-window-replacement.md), §4, tracer scope only (proposed)

## Context

Building on the accepted proxy forwarding and FFI foundation in [ADR 0001](0001-export-forwarding.md), Milestone 2 (#3) is split into two focused pull requests with separate ADRs:

- **ADR 0002 (this document, PR 2a):** OpenGL interception surface, lock-free per-context modern dispatch, measured coverage reporting, and the one-shot binary frame tracer needed to capture clean-stock #3 evidence.
- **ADR 0003 (deferred, gates PR 2b):** `GLStateGuard` Compatibility Profile 4.6 contract, fail-closed incompatible-state skipping, prospective pre-HUD boundary, `identity`/`tint` proofs, and the Linux Wine + Mesa llvmpipe (4.5 Compatibility) CI tier.
- **ADR 0004 (planned, #23–#25):** Observability, CLI, and automated benchmarking.

Scoped strictly to PR 2a, ADR 0002 addresses five concrete technical requirements:

1. **Two distinct OpenGL entrypoint mechanisms:** OpenGL 1.1 functions are exported statically by `opengl32.dll`, whereas OpenGL 1.2–4.6 and WGL extension entrypoints are resolved dynamically via `wglGetProcAddress` against the current rendering context and pixel format. Multi-context hosts can invoke a wrapped pointer resolved on context A while context B is current.
2. **True zero-cost idle fast path and extended safety rules:** Any work bit that stays set while `enabled = true` defeats the idle fast path. Active hooks that query GL, allocate, or log must preserve `GetLastError()` and contain panics without paying TLS overhead on warm, idle GL 1.1 calls.
3. **Measured coverage instead of assumed completeness:** No finite starting hook list covers every Compatibility-profile or modern OpenGL call. Clean-stock #3 traces must report their own unhooked GL 1.1 and `wglGetProcAddress` gaps before supporting a boundary claim.
4. **End-of-frame preservation, readback fidelity, and non-colliding timing:** Bounded event buffers must not silently truncate the end of a frame where HUD composition typically happens; `glReadPixels` must neutralize PBO, pack, clamping, and pixel-transfer state (and never run on MSAA sources); and GPU timing must not collide with host `GL_TIME_ELAPSED` queries.
5. **Honest off-Zwift verification scope:** A Rust mock validates only the proxy's own logic, not OpenGL semantics or driver behavior. Standard Windows CI (`windows-latest`) provides Microsoft GDI Generic (OpenGL 1.1), which can verify real compiled-DLL export forwarding under GDI 1.1 while real Compatibility-profile GL tests live in ADR 0003 (PR 2b).

## Decision

### 1. Two-tier OpenGL interception surface, fast path, and ADR 0001 §5 extension

- **Static exports (`exports/opengl32_exports.txt`, `forward` → `hook`):**
  - **WGL hooks (6):** Keep the four Milestone 1 hooks (`wglDeleteContext`, `wglGetProcAddress`, `wglMakeCurrent`, `wglSwapBuffers`). Add `wglSwapLayerBuffers` (treated as a present when `WGL_SWAP_MAIN_PLANE` is included) and `wglSwapMultipleBuffers` (treated as unsupported and logged once).
  - **Initial GL 1.1 hooks (23):**
    - State & pass delimiters (11): `glEnable`, `glDisable`, `glViewport`, `glScissor`, `glClear`, `glDepthFunc`, `glDepthMask`, `glDepthRange`, `glClearDepth`, `glReadBuffer`, `glDrawBuffer`
    - Stencil & blend (4): `glStencilFunc`, `glStencilOp`, `glStencilMask`, `glBlendFunc`
    - Copies & legacy/state-mutating calls (6): `glCopyTexSubImage2D`, `glCopyTexImage2D`, `glBegin`, `glCallList`, `glCallLists`, `glPopAttrib`
    - Draws (2): `glDrawArrays`, `glDrawElements`
  - **`glBegin` and display-list invariant:** OpenGL raises `GL_INVALID_OPERATION` for nearly all `glGet*` queries between `glBegin` and `glEnd`, and `glCallList`/`glCallLists` are legal inside that block. The `glBegin`, `glCallList`, and `glCallLists` hooks MUST NEVER call `glGet*`; they may only record a lightweight binary event or increment a counter. After `glPopAttrib`, `glCallList`, or `glCallLists`, mark the traced state as unknown and query it again at the next hooked `glDrawArrays`, `glDrawElements`, or modern draw.
- **Near-zero idle fast path (`HOT_HOOK_MASK`):** Gate interception work behind a single relaxed atomic bitmask `HOT_HOOK_MASK` holding **only active work bits** (`tracing`, `proof_active`). `enabled` is **not** a bit in the mask: when `enabled = false`, the mask is always `0`. When `HOT_HOOK_MASK == 0`, each warm GL 1.1 hook loads the cached pointer from `RTZ_DISPATCH_TABLE` and calls the real function directly with no mutex, allocation, or logging.
- **`LastErrorGuard`, panic containment, and unresolved exports (extends ADR 0001 §5 to GL hooks):** Apply `LastErrorGuard` to cold lazy resolution, the WGL hooks, and all active proxy work done when `HOT_HOOK_MASK != 0`, but **never** on the warm GL 1.1 fast path. Proxy work in any hook runs inside `catch_unwind`; a panic disables tracing and proof passes for the remainder of the session and still forwards the host's call. If a GL 1.1 export cannot be resolved, its typed hook returns safely without calling anything (ADR 0001 §4). All other ADR 0001 invariants remain intact (`Option<NonNull<c_void>>` typed resolution, zero leaked internal symbols, `.pdata` `0x88` SEH unwind coverage, `+crt-static`).

### 2. Per-context (`HGLRC`) modern OpenGL dispatch and lifecycle

- When `enabled = false`, `wglGetProcAddress` remains a pure passthrough.
- When `enabled = true`:
  - **Per-context table + lock-free TLS cache:** Maintain per-`HGLRC` `ModernGlTable` entries (`HashMap<usize, ModernGlTable>`) paired with a **lock-free thread-local dispatch cache** (`CURRENT_HGLRC`, generation/epoch, and cached table pointer) refreshed whenever the active context or table generation changes, so warm modern wrappers (`glUseProgram`, `glDrawElementsBaseVertex`, etc.) never acquire a global mutex during `Idle` frames.
  - **Refresh from real `wglGetCurrentContext()`:** After every `wglMakeCurrent`, `wglMakeContextCurrentARB`, and `wglDeleteContext` — successful or failed — refresh `CURRENT_HGLRC` from the real `wglGetCurrentContext()` rather than inferring context state from arguments or return values.
  - **Pre-forward `wglDeleteContext(hglrc)` teardown order:** Forwarding `wglDeleteContext` on the calling thread's current context makes that context non-current first. Therefore, delete any proxy-owned GL objects (VAO, shaders, scratch textures, query objects) **before** forwarding `wglDeleteContext`, and **only** when `hglrc == real_wglGetCurrentContext()`. If `hglrc` is non-current (or owned by another thread), evict CPU-side map entries only and issue zero GL delete calls.
  - **Lazy resolution on per-context cache miss & sentinel filtering:** If a wrapped pointer originally resolved on context A is invoked while context B is current and context B has no cached slot, lazily resolve the target through the real `wglGetProcAddress` rather than dropping or ignoring the call. Always filter Windows failure sentinel values (`0`, `1`, `2`, `3`, and `-1` / `usize::MAX`) and return them untouched without wrapping. If context B returns a failure sentinel on a miss, skip the call, return the type's zero value, and log it once.
  - **Kill-switch after wrapping:** Wrappers already handed to the host stay valid for the process lifetime and forward directly while disabled. Changing `enabled` from `false` to `true` takes effect only after a host restart (including once #4 adds hot-reload).

### 3. Initial modern interception set and measured coverage

- **Initial wrapped modern GL / WGL entrypoints:**
  - Framebuffers, attachments, copies & compute: `glBindFramebuffer`, `glBindFramebufferEXT`, `glBlitFramebuffer`, `glBlitFramebufferEXT`, `glBlitNamedFramebuffer`, `glDrawBuffers`, `glClearBufferfv`, `glClearBufferiv`, `glClearBufferuiv`, `glClearBufferfi`, `glFramebufferTexture`, `glFramebufferTexture2D`, `glFramebufferTextureLayer`, `glFramebufferRenderbuffer`, `glCopyImageSubData`, `glDispatchCompute`
  - Depth, clip, indexed enable/blend, stencil & conditional render: `glClipControl`, `glDepthRangef`, `glEnablei`, `glDisablei`, `glBlendFuncSeparate`, `glBlendFunci`, `glBlendFuncSeparatei`, `glStencilFuncSeparate`, `glStencilOpSeparate`, `glStencilMaskSeparate`, `glBeginConditionalRender`, `glEndConditionalRender`, `glBeginConditionalRenderNV`, `glEndConditionalRenderNV`
  - Programs, UBOs, modern draws & debug markers: `glUseProgram`, `glBindBufferBase`, `glBindBufferRange`, `glDrawRangeElements`, `glDrawRangeElementsBaseVertex`, `glDrawElementsBaseVertex`, `glDrawElementsInstanced`, `glDrawElementsInstancedBaseVertex`, `glDrawArraysInstanced`, `glMultiDrawArrays`, `glMultiDrawElements`, `glMultiDrawElementsBaseVertex`, `glDrawArraysIndirect`, `glDrawElementsIndirect`, `glPushDebugGroup`, `glPopDebugGroup`, `glObjectLabel`
  - WGL ARB context management: `wglCreateContextAttribsARB`, `wglMakeContextCurrentARB`
- **Coverage is measured, not assumed:** This set is a starting point. Every completed trace reports:
  1. `forward` GL 1.1 exports called by the host, read from filled `RTZ_DISPATCH_TABLE` slots minus the proxy's own probes; and
  2. every distinct unwrapped name requested by the host through `wglGetProcAddress`.
- A clean-stock trace cannot support a boundary predicate in `docs/frame-anatomy.md` until every listed draw, clear, copy, framebuffer, or state call is either hooked or explained. Adding an entrypoint of the same kind to this set does not require a new ADR.

### 4. One-shot binary frame tracer, readback safety, and `GL_TIMESTAMP` timing

- **Bounded state machine & triggers:** `Idle → Armed → Capturing → Finalizing → Idle`, scoped to one presenting `(context, window)` pair and reset only by a successful present of that pair (`wglSwapBuffers` or `wglSwapLayerBuffers` including `WGL_SWAP_MAIN_PLANE`).
  - `trace_hotkey`: polled once per presenting swap on rising edge only while the presenting window is in the foreground; default `""` (no key bound). Zwift already binds `F9` to video capture and `F10` to screenshot, so polling `F9` by default would contaminate clean-stock captures.
  - `trace_on_frame`: `0` = off (default); `N >= 1` = successful presenting frame `N`.
  - Invalid values for either setting fail closed to off.
- **Bounded capture preserving the end of the frame:** Preallocate a fixed-size binary event buffer. When capacity runs low, collapse consecutive draws sharing the same state into one counted event before dropping anything, always retaining framebuffer, clear, blit, program, and depth/stencil/blend transitions. If events are still lost, set `truncated = true`, the dropped count, and the lost `seq` range. A truncated trace is invalid as boundary evidence.
- **Mid-ride initial state snapshot:** On entering `Capturing`, immediately query and record an initial GL state snapshot (active read/draw FBOs, viewport, scissor, depth/stencil/blend enables, clip control, depth range, active program/VAO) so mid-ride captures do not rely on continuous state shadowing while `Idle`.
- **Resize detection & resource sizing rule:** Record window/client dimension changes (such as `1920×1080 → 3840×2160`) during presenting swaps as trace events only. Proxy resources must always be sized and reallocated from queried scene attachment dimensions, format, and sample count — **never** from window dimensions.
- **Ordered capture (`seq`) of the five critical signals:**
  1. FBOs, attachments, and MSAA (`GL_TEXTURE` `2D` vs `2D_MULTISAMPLE` distinguished explicitly from `GL_RENDERBUFFER`, dimensions, internal formats, sample counts).
  2. Empirical color domain (`GL_FRAMEBUFFER_SRGB`, `GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING`, plus traced-frame aggregate RGB `min`, `p50`, `p99`, `max`, and `% > 1.0`).
  3. Depth clip range and direction recorded independently (`glClipControl`, `glDepthRange*`, `glClearDepth`, `glDepthFunc`, `glDepthMask`, and empirical near/mid/far/sky samples).
  4. Viewport, scissor, and dynamic resize transitions.
  5. Stencil/blend transitions, debug groups/object labels, and read-only uniform/UBO introspection (never dumping shader source code).
- **Readback safety & zero proxy-caused GL errors:** Any diagnostic `glReadPixels` executed by the tracer must save, **force to known values**, and restore:
  - `GL_PIXEL_PACK_BUFFER_BINDING` (forced to `0`), the read framebuffer binding, and that framebuffer's `GL_READ_BUFFER`;
  - all 8 pixel-pack parameters: `GL_PACK_ALIGNMENT`, `GL_PACK_ROW_LENGTH`, `GL_PACK_IMAGE_HEIGHT`, `GL_PACK_SKIP_PIXELS`, `GL_PACK_SKIP_ROWS`, `GL_PACK_SKIP_IMAGES`, `GL_PACK_SWAP_BYTES`, and `GL_PACK_LSB_FIRST`;
  - `GL_CLAMP_READ_COLOR` (forced to `GL_FALSE`) and Compatibility pixel-transfer state (scale, bias, `GL_MAP_COLOR`, and `GL_MAP_STENCIL`).
  - **Multisampled sources:** Never call `glReadPixels` while the read framebuffer has `GL_SAMPLE_BUFFERS > 0`. Resolve color into a proxy-owned single-sample target first. Record multisampled depth samples as unavailable until the depth-resolve ADR exists. The resolve must save, neutralize, and restore everything it touches: the draw framebuffer binding, `GL_SCISSOR_TEST` for index 0 (`glDisablei`, so other indices are untouched), `GL_FRAMEBUFFER_SRGB`, and any texture binding or pixel-unpack state used to create the target. While host conditional rendering is active, skip the resolve and record the sample as unavailable.
  - **Pre-validation:** Validate proxy GL calls beforehand so no proxy-caused GL error is ever left queued for the host (never drain `glGetError()` in production paths).
- **Non-stalling GPU timing via `GL_TIMESTAMP`:** Use `glQueryCounter(..., GL_TIMESTAMP)` pairs in an `N >= 4` ring buffer — **never** `GL_TIME_ELAPSED`, avoiding `0x502` (`GL_INVALID_OPERATION`) collisions with host queries. Force `GL_QUERY_BUFFER_BINDING = 0` when reading results (`GL_QUERY_RESULT_AVAILABLE != 0`), recording missed samples and timing coverage.
- **Privacy and off-thread trace output:** Record fixed-size binary events during `Capturing`. In `Finalizing`, hand the complete buffer to the background worker thread in one message so all text formatting and `src/logging.rs::scrub_pii` scrubbing run off the render thread into a dedicated trace file (independent of the 256-line `rtzwift.log` queue).

### 5. Verification scope for ADR 0002 (PR 2a)

- **Rust mock host (proxy logic only):** Validates the proxy's own logic — tracer state machine, event ordering, draw collapsing/truncation, `GL_TIMESTAMP` ring-buffer bookkeeping, per-context dispatch, cache-miss resolution, and sentinel handling. It is **not** evidence of OpenGL behavior, pixel parity, or driver compatibility.
- **Compiled MSVC DLL forwarding checks (`scripts/test_proxy_dll.py` on `windows-latest`):** Validates real exported hook forwarding for the promoted GL 1.1 hooks on the compiled `rtzwift.dll` under Microsoft GDI Generic 1.1, alongside existing PE32+/SEH/`+crt-static`/`GetLastError`/`FreeLibrary` checks.
- Real OpenGL Compatibility state and rendering verification belongs in ADR 0003 (PR 2b).

### 6. Explicit deferrals

- **ADR 0003 (gates PR 2b, incorporating clean-stock `#3` findings):**
  - `GLStateGuard` Compatibility Profile 4.6 contract (covering `GL_ALPHA_TEST`, `GL_POLYGON_STIPPLE`, `GL_CLIP_DISTANCE0..N`, `GL_RASTERIZER_DISCARD`, `GL_SAMPLE_MASK`, `GL_SAMPLE_COVERAGE`, `GL_SAMPLE_ALPHA_TO_ONE`, `GL_SAMPLE_SHADING`, `GL_POLYGON_SMOOTH`, `GL_PROGRAM_PIPELINE_BINDING`, `GL_CLAMP_FRAGMENT_COLOR`, `GL_DEPTH_CLAMP`, `GL_POLYGON_MODE`, `GL_COLOR_LOGIC_OP`, `GL_SAMPLE_ALPHA_TO_COVERAGE`, per-index viewport/scissor/blend/color-mask save/restore, `GL_QUERY_BUFFER_BINDING`, `GL_PIXEL_UNPACK_BUFFER_BINDING`, and hostile-state tests).
  - Fail-closed incompatible-state skipping (`GL_TRANSFORM_FEEDBACK_ACTIVE`, `GL_LIST_INDEX != 0`, conditional rendering tracked via `glBeginConditionalRender`/`glEndConditionalRender` + `NV` aliases, and open host queries).
  - Prospective, engine-agnostic pre-HUD boundary scoped to one presenting `(context, window)` pair.
  - Reversible `identity` (multisampled color via per-sample `gl_SampleID` copy/composite or fail-closed skip, raw sRGB encoding preservation, in-frame Zwift parity method, and `glQueryCounter(..., GL_TIMESTAMP)` timing) and `tint` (separate opaque `0-LSB` vs. translucent `(1 − α)ΔB` checks).
  - Verification tiers for real OpenGL rendering: Linux Wine + Mesa llvmpipe (4.5 Compatibility) CI job (specifying MSVC `+crt-static` artifact handoff vs. GNU target ABI strategy) and native Windows WGL 4.6 host (`scripts/mock_gl46_host.py`).
- **ADR 0004 (planned):** Observability, CLI, and automated benchmarking (`#23`–`#25`).
- **Post-`#3` empirical ADRs:** Concrete Zwift pre-HUD trigger predicate and MSAA depth-resolve strategy once clean-stock `#3` captures populate `docs/frame-anatomy.md`.

## Consequences

### Positive

- Preserves every ADR 0001 invariant while delivering a genuine zero-work warm GL 1.1 fast path (`HOT_HOOK_MASK` holds work bits only; no `LastErrorGuard` on warm GL 1.1 calls).
- Eliminates global mutex contention on warm modern GL wrappers via the lock-free TLS dispatch cache while handling multi-context cache misses and pre-forward `wglDeleteContext` teardown safely.
- Makes interception coverage auditable on every trace instead of relying on an assumed-complete hook list.
- Preserves end-of-frame HUD transitions via draw collapsing and explicit truncation signaling, prevents HDR/endian readback corruption and host GL error leakage, avoids `GL_TIME_ELAPSED` collisions via `GL_TIMESTAMP`, and moves formatting/PII scrubbing off the render thread into a dedicated trace file.
- Unblocks PR 2a cleanly without prematurely locking PR 2b proof or `GLStateGuard` details before clean-stock `#3` findings are available.

### Negative / Trade-offs

- Promotes 23 GL 1.1 exports and 2 WGL exports (`wglSwapLayerBuffers`, `wglSwapMultipleBuffers`) from assembly thunks to Rust hooks (still fast-path gated by one atomic load and direct table call).
- Per-context dispatch with TLS epoch caching adds minor complexity on context creation, switching, and deletion.
- Binary event collapsing can reduce individual draw granularity on extreme peloton frames, though transition events remain intact and any hard loss explicitly flags `truncated = true`.
- Turning `enabled` from `false` to `true` still requires a host restart even after #4 adds hot-reload.

## Alternatives considered

1. **Keeping `enabled` inside `HOT_HOOK_MASK` or running `LastErrorGuard` on every GL 1.1 call:**
   - *Pros:* Slightly simpler guard code.
   - *Cons:* Defeats the idle fast path whenever `enabled = true` and adds unnecessary per-draw Win32 TLS overhead in CPU-bound pelotons.
2. **Monolithic ADR 0002 covering both tracer (PR 2a) and `GLStateGuard`/pre-HUD proof (PR 2b):**
   - *Pros:* Single document to approve.
   - *Cons:* Delays clean-stock `#3` frame-tracer work behind PR 2b proof details (MSAA `gl_SampleID`, sRGB, hostile Compatibility state, Wine CI ABI) that benefit directly from `#3` measurements.
3. **Using `GL_TIME_ELAPSED` queries instead of `glQueryCounter(..., GL_TIMESTAMP)` pairs:**
   - *Pros:* Single query per measured span.
   - *Cons:* OpenGL allows only one active `GL_TIME_ELAPSED` query per context, risking `0x502` (`GL_INVALID_OPERATION`) collisions with host timing queries.
4. **Tail-dropping raw text events through the 256-line `rtzwift.log` channel:**
   - *Pros:* Reuses the existing log channel directly.
   - *Cons:* Discards the end-of-frame HUD transition, risks silent queue overflows, and spends tens of milliseconds formatting/scrubbing on the render thread.
5. **Defaulting `trace_hotkey` to `F9`:**
   - *Pros:* Matches the example in #3.
   - *Cons:* Collides with Zwift's built-in `F9` video-capture binding (`F10` is screenshot), contaminating clean-stock captures.
