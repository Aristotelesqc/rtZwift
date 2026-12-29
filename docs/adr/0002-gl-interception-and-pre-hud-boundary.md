# ADR 0002: OpenGL Interception Surface, Compatibility State Isolation, and Prospective Pre-HUD Boundary Architecture

- **Status:** Proposed
- **Date:** 2026-12-29
- **Related issues:** #1, #3, #4

## Context

Building on the accepted proxy forwarding and FFI foundation in [ADR 0001](0001-export-forwarding.md), Milestone 2 (#3) introduces OpenGL frame tracing, Compatibility-profile state isolation, and reversible pre-HUD proof passes.

Implementing #3 without weakening ADR 0001 or assuming unverified Zwift internals introduces five architectural requirements:

1. **Two distinct OpenGL entrypoint mechanisms:** OpenGL 1.1 functions are exported statically by `opengl32.dll`, whereas OpenGL 1.2–4.6 and WGL extension entrypoints are resolved dynamically via `wglGetProcAddress` against the current rendering context and pixel format. Multi-context hosts can invoke a wrapped pointer resolved on context A while context B is current.
2. **Low steady-state overhead with accurate mid-ride captures:** Heavy tracing, state querying, or `LastErrorGuard` calls on every warm GL 1.1 draw call would waste CPU headroom in crowded pelotons. At the same time, triggering a one-shot trace mid-ride cannot depend on state shadowed continuously during idle frames.
3. **Safe readbacks and Compatibility-profile state isolation:** Diagnostic readbacks (`glReadPixels`) can read/corrupt application state if a Pixel Pack Buffer (`PBO`) or non-default pack parameters are bound. Furthermore, OpenGL 4.6 Compatibility Profile allows `VAO = 0`, legacy draw/polygon/logic-op state, and per-buffer draw/blend state not present in minimal Core-only guards.
4. **Prospective, fail-closed pre-HUD boundary (engine-agnostic):** Preliminary log clues are not verified stock behavior. The proxy must never freeze a Zwift-specific HUD trigger in an ADR before clean-stock capture evidence exists in `docs/frame-anatomy.md`, yet it must define the invariants any candidate predicate and reversible proof pass must satisfy.
5. **Reproducible off-Zwift verification:** Standard Windows CI runners (`windows-latest`) provide Microsoft GDI Generic (OpenGL 1.1) without hardware FBOs, GLSL 4.6, or `GL_TIME_ELAPSED`. Verification must therefore exercise both the real compiled `rtzwift.dll` exports/hooks under GDI 1.1 and full OpenGL 4.6 Compatibility behavior deterministically.

## Decision

### 1. Two-tier OpenGL interception surface (ADR 0001 preserved)

- **Static OpenGL 1.1 exports (`exports/opengl32_exports.txt`):** Keep the four Milestone 1 WGL hooks (`wglDeleteContext`, `wglGetProcAddress`, `wglMakeCurrent`, `wglSwapBuffers`) and promote only the minimal GL 1.1 observation set from `forward` to `hook`:
  - State & pass delimiters: `glEnable`, `glDisable`, `glViewport`, `glScissor`, `glClear`, `glDepthFunc`, `glDepthMask`, `glDepthRange`, `glClearDepth`, `glReadBuffer`
  - Stencil & blend: `glStencilFunc`, `glStencilOp`, `glStencilMask`, `glBlendFunc`
  - Draws: `glDrawArrays`, `glDrawElements`
- **Near-zero idle fast path:** Gate interception work behind a single relaxed atomic bitmask `HOT_HOOK_MASK` (`enabled`, `tracing`, `proof_active`). When inactive, each hook loads the cached pointer from `RTZ_DISPATCH_TABLE` and calls the real function directly with no mutex, allocation, or logging.
- **`LastErrorGuard` scope:** Apply `LastErrorGuard` only to cold lazy resolution and the WGL hooks — **never** on the warm, already-resolved GL 1.1 fast path. All ADR 0001 invariants remain intact (`Option<NonNull<c_void>>` typed resolution, zero leaked internal symbols, `.pdata` `0x88` SEH unwind coverage, `+crt-static`).
- **Modern OpenGL 1.2–4.6 & WGL ARB via `wglGetProcAddress`:** When `enabled = false`, `wglGetProcAddress` stays a pure passthrough. When `enabled = true`:
  - Maintain a **per-context (`HGLRC`) dispatch table** (`HashMap<usize, ModernGlTable>`, evicted on successful `wglDeleteContext`), indexed by thread-local `CURRENT_HGLRC` (updated on `wglMakeCurrent` and `wglMakeContextCurrentARB`, with `wglGetCurrentContext` fallback).
  - **Lazy resolution on per-context cache miss:** If a wrapped pointer originally resolved on context A is invoked while context B is current and context B has no cached slot, lazily resolve the target through the real `wglGetProcAddress` rather than dropping or ignoring the call.
  - **Sentinel filtering:** Always filter Windows `wglGetProcAddress` failure sentinel values (`0`, `1`, `2`, `3`, and `-1` / `usize::MAX`) and return them untouched without wrapping.
  - **Intercepted modern entrypoint set:**
    - Framebuffers & blits: `glBindFramebuffer`, `glBindFramebufferEXT`, `glBlitFramebuffer`, `glBlitFramebufferEXT`, `glBlitNamedFramebuffer`, `glDrawBuffers`, `glClearBufferfv`, `glClearBufferiv`, `glClearBufferuiv`, `glClearBufferfi`, `glFramebufferTexture2D`, `glFramebufferRenderbuffer`
    - Depth, clip, indexed enable/blend, stencil: `glClipControl`, `glDepthRangef`, `glEnablei`, `glDisablei`, `glBlendFuncSeparate`, `glBlendFunci`, `glBlendFuncSeparatei`, `glStencilFuncSeparate`, `glStencilOpSeparate`, `glStencilMaskSeparate`
    - Programs & modern draws: `glUseProgram`, `glBindBufferRange`, `glDrawRangeElements`, `glDrawElementsBaseVertex`, `glDrawElementsInstanced`, `glDrawArraysInstanced`, `glMultiDrawElements`
    - WGL ARB context management: `wglCreateContextAttribsARB`, `wglMakeContextCurrentARB`

### 2. One-shot frame tracer, mid-ride state snapshot, PBO safety, and async timing

- **Bounded state machine:** `Idle → Armed → Capturing → Finalizing → Idle`, triggered via `config.toml` (`trace_hotkey` polled once per `wglSwapBuffers` on rising edge, default `"F9"`, or deterministic `trace_on_frame = 0` for automated tests), with a hard per-frame event cap so peloton frames cannot cause unbounded memory growth or stalls.
- **Mid-ride initial snapshot:** On transitioning into `Capturing`, immediately query and record an initial OpenGL state snapshot (active FBOs, viewport, scissor, depth/stencil/blend enables, clip control, depth range, active program/VAO) so mid-ride traces do not rely on continuous state shadowing while `Idle`.
- **Resize detection on `wglSwapBuffers`:** Detect window/client dimension changes (such as `1920×1080 → 3840×2160`) during `wglSwapBuffers` so resize events are recorded and internal resources reallocate cleanly without paying steady-state `glViewport` overhead in `Idle`.
- **Ordered capture (`seq`) of the five critical signals:**
  1. FBOs, attachments, and MSAA (`GL_TEXTURE` `2D` vs `2D_MULTISAMPLE` distinguished explicitly from `GL_RENDERBUFFER`, dimensions, internal formats, sample counts).
  2. Empirical color domain (`GL_FRAMEBUFFER_SRGB`, `GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING`, plus traced-frame aggregate RGB `min`, `p50`, `p99`, `max`, and `% > 1.0`).
  3. Depth clip range and direction recorded independently (`glClipControl`, `glDepthRange*`, `glClearDepth`, `glDepthFunc`, `glDepthMask`, and empirical near/mid/far/sky samples).
  4. Viewport, scissor, and dynamic resize transitions.
  5. Stencil/blend state transitions, candidate HUD false-positive flags, and read-only uniform/UBO introspection (never dumping shader source code).
- **PBO and pixel-pack safety:** Any diagnostic `glReadPixels` executed by the tracer must save and restore `GL_PIXEL_PACK_BUFFER_BINDING` (forced to `0` during the readback) alongside `GL_PACK_ALIGNMENT`, `GL_PACK_ROW_LENGTH`, `GL_PACK_SKIP_PIXELS`, and `GL_PACK_SKIP_ROWS`.
- **Non-stalling GPU timing:** Use a `GL_TIME_ELAPSED` ring buffer (`N >= 4`), reading results only when `GL_QUERY_RESULT_AVAILABLE != 0` and explicitly recording missed samples and timing coverage.
- **Privacy and offloading:** Route all trace formatting/output through `src/logging.rs` PII scrubbing on the existing non-blocking background logger thread.

### 3. `GLStateGuard` Compatibility Profile 4.6 contract

- Provide an RAII `GLStateGuard` that saves touched state and restores it in reverse order, tolerating OpenGL 4.6 Compatibility Profile invariants (including `VAO = 0`):
  - Read and draw FBO bindings, `GL_READ_BUFFER`, and `GL_DRAW_BUFFER0..N` (on non-zero FBOs) / `GL_DRAW_BUFFER` (on FBO `0`)
  - `GL_CURRENT_PROGRAM`, `GL_VERTEX_ARRAY_BINDING`
  - `GL_VIEWPORT`, `GL_SCISSOR_BOX`, `GL_SCISSOR_TEST`
  - `GL_BLEND` (enable, RGB/Alpha factors, and blend equations), `GL_COLOR_WRITEMASK`, `GL_COLOR_LOGIC_OP`
  - `GL_DEPTH_TEST`, `GL_DEPTH_WRITEMASK`, `GL_DEPTH_FUNC`
  - `GL_STENCIL_TEST`, `GL_STENCIL_WRITEMASK`
  - `GL_CULL_FACE`, `GL_FRONT_FACE`, `GL_POLYGON_MODE`
  - `GL_MULTISAMPLE`, `GL_SAMPLE_ALPHA_TO_COVERAGE`, `GL_FRAMEBUFFER_SRGB`, `GL_DITHER`
  - `GL_ACTIVE_TEXTURE`, touched texture/sampler bindings, `GL_ARRAY_BUFFER_BINDING`, `GL_ELEMENT_ARRAY_BUFFER_BINDING`
  - Pixel-pack and `GL_PIXEL_PACK_BUFFER_BINDING` state when performing readbacks
- **No framebuffer feedback loops:** Use proxy-owned scratch resources and copy scene color into a distinct texture before sampling and compositing back, respecting OpenGL 4.6 §8.14.2.1.
- **No error draining & incompatible-state skip:** Never drain `glGetError()` in production paths, and skip injection fail-closed when incompatible host state (such as active transform feedback or conditional rendering) is present.

### 4. Prospective fail-closed pre-HUD boundary architecture (engine-agnostic)

This ADR intentionally **does not freeze any Zwift-specific pre-HUD trigger**. The concrete trigger remains empirical and will be established from clean-stock Zwift capture evidence in `docs/frame-anatomy.md` (#3). Any candidate predicate must satisfy four invariants:

1. **Prospective evaluation:** Evaluated solely from command order and GL state available *before* the protected HUD draw executes.
2. **Composite positive evidence:** Requires presenting context active, valid 3D scene pass observed on matching target/viewport, candidate boundary condition, and valid color/depth attachments (no single-flag heuristic).
3. **Once-per-frame latch:** Fires at most once per presenting frame (`injected_this_frame` reset on `wglSwapBuffers`), counting duplicate candidate triggers.
4. **Fail-closed skip on ambiguity:** Menus, loading screens, resizes, or post-update frame changes bypass visual processing cleanly to stock rendering with rate-limited diagnostics and `bypass_count`.

Reversible proof is controlled by `proof_mode = "off" | "identity" | "tint"` (conservative default: `"off"`):
- **`identity`:** Copies and recomposites the 3D target unchanged inside `GLStateGuard` to verify **0-LSB** parity on scene + HUD and measure the floor copy/composite GPU cost via `GL_TIME_ELAPSED`.
- **`tint`:** Applies a conspicuous, reversible tint solely to the 3D scene. Verification checks **0-LSB** diff on **opaque** HUD widgets separately from translucent HUD panels (where standard alpha blending shifts output by `(1 − α)ΔB` when background changes by `ΔB`).

### 5. Two-tier off-Zwift verification strategy

- **Tier 1 (always run in CI on `windows-latest`):**
  - Deterministic Rust mock OpenGL 4.6 Compatibility host validating the tracer (5 signals, mid-ride snapshot, resize, PBO-safe readback, `GL_TIME_ELAPSED` ring buffer), `GLStateGuard` restoration fidelity, prospective predicate latching, `identity` 0-LSB control, `tint` proof (opaque vs. translucent HUD), and fail-closed skip behavior.
  - Extended `scripts/test_proxy_dll.py` testing real forwarding of the promoted GL 1.1 hooks on the compiled `rtzwift.dll` even under Microsoft GDI Generic 1.1.
- **Tier 2 (native Windows GPU host):**
  - `scripts/mock_gl46_host.py` running against the compiled `rtzwift.dll` on a real OpenGL 4.6 Compatibility WGL context (cleanly reporting skip when run under GDI 1.1) for end-to-end pixel readback validation before Zwift deployment.

### 6. Explicit non-decisions (deferred to `#3` stock evidence)

- **Concrete Zwift pre-HUD trigger predicate:** Deferred until clean-stock Zwift traces are captured and documented in `docs/frame-anatomy.md` (if trade-offs arise, record them in a subsequent ADR).
- **MSAA depth-resolve strategy:** Deferred to a future ADR once `#3` verifies stock MSAA sample count and whether depth is a sampleable texture (`GL_TEXTURE_2D_MULTISAMPLE`) or a renderbuffer (`GL_RENDERBUFFER`).

## Consequences

### Positive

- Preserves every ADR 0001 invariant while keeping warm GL 1.1 forwarding overhead minimal via `HOT_HOOK_MASK` and omitting `LastErrorGuard` on warm GL 1.1 paths.
- Handles multi-context `wglGetProcAddress` calls cleanly via per-`HGLRC` caching with lazy resolution on cache miss and sentinel filtering.
- Eliminates blind spots on Compatibility Profile / vector UI engines (`*EXT`, indexed blend/enable, `glDrawRangeElements`, `GL_POLYGON_MODE`, `GL_COLOR_LOGIC_OP`, `GL_SAMPLE_ALPHA_TO_COVERAGE`, `GL_DRAW_BUFFER0..N`, and PBO-safe readbacks).
- Allows thorough off-Zwift validation in CI and on native GPUs without prematurely hardcoding unverified Zwift heuristics.

### Negative / Trade-offs

- Promotes 16 GL 1.1 exports from assembly thunks to Rust hooks (still fast-path gated by one atomic load and direct table call).
- Maintaining a per-context `wglGetProcAddress` map adds minor lookup/locking complexity during context creation, switching, and deletion.
- `GLStateGuard` saves a broad Compatibility Profile state set, slightly increasing CPU overhead on injected frames (never on idle/bypassed frames).

## Alternatives considered

1. **Single global `wglGetProcAddress` cache:**
   - *Pros:* Simpler data structure.
   - *Cons:* Violates Microsoft's WGL contract that extension addresses are context/pixel-format dependent and risks crashing or mis-dispatching across bootstrap and rendering contexts.
2. **Retrospective post-hoc HUD detection or single-flag trigger (`glDisable(GL_DEPTH_TEST)` / `glEnable(GL_STENCIL_TEST)`):**
   - *Pros:* Minimal predicate code.
   - *Cons:* High false-positive rate on skyboxes, native post-FX, and offscreen vector UI atlas passes; retrospective rules cannot intercept before a protected draw.
3. **Freezing a Zwift-specific pre-HUD trigger in ADR 0002 now:**
   - *Pros:* Lets code hardcode a single path early.
   - *Cons:* Violates `AGENTS.md` evidence discipline because preliminary local logs included ReShade and custom settings; clean-stock capture in `#3` has not yet occurred.
4. **Running `LastErrorGuard` on every GL 1.1 hook call or hooking all 368 exports:**
   - *Pros:* Uniform wrapper template.
   - *Cons:* Unnecessary per-draw Win32 TLS overhead in CPU-bound pelotons.
