# ADR 0003: OpenGL State Guard, Fail-Closed Injection, and Pre-HUD Proof Passes

- **Status:** Accepted
- **Date:** 2026-12-31
- **Related issues:** #1, #3, #27, #29
- **Amends:** [ADR 0002 §6](0002-gl-interception-and-frame-tracer.md#6-explicit-deferrals), in three places: its expectation that this ADR incorporates clean-stock #3 findings (§7), its choice of Linux with Wine as the software OpenGL platform (§5), and its rule to skip on any open host query (§2 allows `GL_TIME_ELAPSED`). Everything else in [ADR 0001](0001-export-forwarding.md) and ADR 0002 stays in force.

## Context

PR 2b (#3) is the first change that draws inside the host's frame. ADR 0002 §6 defers to this document the state guard, the skip rules, the pre-HUD boundary, the `identity` and `tint` proofs, and the verification tiers.

It also expects this document to use findings from clean Zwift captures. None exist yet, and native sessions depend on the owner's availability. Most of the decision does not need them: how to leave OpenGL untouched, when to refuse to draw, and how to prove both are properties of OpenGL. Only the place where Zwift switches from the 3D scene to its HUD, and the shape of its render targets, must be observed in Zwift. This ADR therefore separates **firm** rules from **provisional** choices (§7).

### Behavior reproduced for this ADR

These cases ran on Mesa 25.2.8 llvmpipe, OpenGL 4.5 Compatibility, with stand-alone C probes. They are level A evidence for that software driver only. They extend the list in ADR 0002 §6, which does not cover them unless noted.

| Case | Result |
| :--- | :--- |
| The host deletes its current program, then the proxy binds its own and restores | `GL_INVALID_VALUE`; the host's program is destroyed |
| A sharing context deleted the texture still bound here, then the proxy rebinds it by name | No error; an empty texture replaces the original |
| A sharing context deletes the bound texture, then creates another that gets the same name | `glIsTexture` is true, and the proxy's restore binds the wrong texture without an error |
| The host's current program failed a later link but still draws | `GL_DELETE_STATUS` is false; binding it again fails with `GL_INVALID_OPERATION`, and the proxy's program stays current |
| `glCopyImageSubData` from a scene texture that is not mipmap-complete | `GL_INVALID_OPERATION` on all six formats of §4; `glBlitFramebuffer` changes no bit and raises no error |
| `GL_MULTISAMPLE` disabled during a per-sample draw | All four samples receive the value of sample 0 |
| `glBeginConditionalRender` compiled in a display list | `glCallList` starts conditional rendering, also in a sharing context, and no begin hook sees it |
| A proxy FBO keeps a scene texture attached after the host deletes it | The old storage stays alive; a new texture can reuse the name, and the FBO still reports itself complete |
| sRGB scene copied to an sRGB scratch texture and drawn back with `GL_FRAMEBUFFER_SRGB` off | Every texel changes; an `RGBA8` scratch texture changes none |
| `glPushAttrib(GL_ALL_ATTRIB_BITS)` / `glPopAttrib` | Does not restore the program, VAO, sampler, FBO, or `GL_RASTERIZER_DISCARD`; the stack holds 16 levels |
| Compatibility-only queries (`GL_ALPHA_TEST`, `GL_CLAMP_FRAGMENT_COLOR`) in a Core context | `GL_INVALID_ENUM`, left queued for the host |
| Host query open during a proxy draw (`GL_SAMPLES_PASSED`, `GL_PRIMITIVES_GENERATED`, shader invocations) | The result changes; `glGetQueryiv(..., GL_CURRENT_QUERY)` detects each one (ADR 0002) |

A prototype of the §1 baseline was then run with every listed state set to a hostile value at once. The guarded pass wrote every sample correctly at 1x and 4x, and none of 314 recorded state values changed. The same pass without the guard wrote no correct sample.

## Decision

### 1. `GLStateGuard`: a known baseline, restored exactly

`GLStateGuard` is an RAII guard around every injected pass. It first saves all host state, then exists as a value before the first state write, then sets the baseline below. It restores on drop, including when a panic unwinds inside `catch_unwind` (ADR 0002 §1). The drop never panics: it allocates nothing and uses no `unwrap` or unchecked indexing, because a second panic would abort the host.

**Invariant:** a pass may depend on or change a state only if this table covers it. A new pass that needs another state extends the guard and its hostile-state test in the same pull request. That does not require a new ADR.

| State | Value inside the guard |
| :--- | :--- |
| Draw and read framebuffer bindings | Proxy-owned FBOs |
| Current program | Proxy program. A bound program pipeline is left alone: a current program overrides it |
| VAO | Proxy-owned empty VAO, never the host's VAO `0` |
| Active texture unit; `GL_TEXTURE_2D`, `GL_TEXTURE_2D_MULTISAMPLE`, and sampler bindings of each unit used | A unit where all three bindings are `0` (§2), set back to `0` afterwards |
| Viewport, scissor enable, blend enable, and color mask at **index 0** | Full target, off, off, as the pass requires |
| Depth test, stencil test, face culling, color logic op, rasterizer discard, depth clamp, primitive restart (both forms), dither | Off |
| Polygon mode, front and back read as two values | `GL_FILL` |
| Polygon smooth; user clip distances `0..GL_MAX_CLIP_DISTANCES` | Off |
| `GL_MULTISAMPLE` | **On** |
| Sample mask, sample coverage, alpha-to-coverage, alpha-to-one, sample shading | Off |
| `GL_FRAMEBUFFER_SRGB` | Off, unless a later pass states otherwise |
| Clip control origin and depth mode | `GL_LOWER_LEFT`, `GL_NEGATIVE_ONE_TO_ONE` |
| Compatibility only: alpha test, polygon stipple, `GL_CLAMP_FRAGMENT_COLOR` | Off, off, `GL_FALSE` |
| `GL_QUERY_BUFFER_BINDING` when reading timings; `GL_PIXEL_UNPACK_BUFFER_BINDING` and unpack parameters when uploading; pack and transfer state when reading back | As ADR 0002 §4 requires |

The scissor box, depth mask, and blend, depth, and stencil functions are not touched: with their tests off, they have no effect on the pass.

Rules:

- **Write indexed state at index 0 only** (`glViewportIndexed*`, `glDisablei`, `glColorMaski`). The non-indexed calls overwrite every index.
- **Select the table by context profile.** Compatibility-only state is never queried in a Core or forward-compatible context.
- **Never change a host-owned object.** Draw-buffer lists, read buffers, attachments, and texture parameters of host objects are not modified. Writes reach the scene through a proxy-owned FBO that attaches only the scene color image. This also protects the other attachments of a multi-target host FBO.
- **Hold no host object between passes.** Attach the scene image for the pass, then detach it. Cache names only as keys, and validate them against the queried size, format, and sample count each time.
- **Proxy calls use the resolved driver pointers**, so they never enter the proxy's own hooks. The proxy pushes no debug groups.
- **Never drain `glGetError()`** (ADR 0002 §4). The proxy validates its calls first. `GL_OUT_OF_MEMORY` while allocating a proxy texture cannot be ruled out this way and remains a known limit.

### 2. Fail-closed skipping

All checks run before the first state write, except the texture-unit search, which changes only `GL_ACTIVE_TEXTURE` and restores it. If one fails, the proxy draws nothing for that frame, forwards the host call unchanged, and counts the reason. Each reason is logged once per context, then only counted. Skipping is not configurable.

Skip when any of these holds:

- **Context:** no current context, a context or window other than the presenting pair (§3), a version below 4.5, a missing entrypoint, or a profile that cannot be determined. If `GL_CONTEXT_PROFILE_MASK` names no profile, `GL_ARB_compatibility` decides.
- **Recording or feedback:** `GL_LIST_INDEX != 0` (Compatibility) or `GL_TRANSFORM_FEEDBACK_ACTIVE`.
- **Conditional rendering:** active according to the begin/end hooks, which track it whenever the proxy is enabled. OpenGL has no query for it. If a begin or end call arrives while a display list is being compiled, the hooks can no longer know the real state. Contexts can share display lists, so injection then stays off for **every** context until the process ends.
- **Open host queries** that a draw would alter: `GL_SAMPLES_PASSED`, both `GL_ANY_SAMPLES_PASSED` targets, `GL_PRIMITIVES_GENERATED` (every stream), and pipeline statistics. An open `GL_TIME_ELAPSED` query is allowed and reported. This narrows ADR 0002 §6, which skips on any open host query. The pass adds its own time to the host's measurement and changes no pixel by itself, but a host that adapts its resolution to that measurement could react.
- **State that cannot be restored by name.** Restoring binding `0` is always exact, so the guard avoids replacing other bindings where it can:
  - **Textures and samplers:** use a unit, searched from the last one down, whose three bindings in the §1 table are all `0`. Skip if none is found within a small fixed number of units. A name that a sharing context deleted and reused passes `glIsTexture` but designates another object, so a name check is not enough.
  - **Program:** skip if the current program has `GL_DELETE_STATUS` true or `GL_LINK_STATUS` false.
  - **Buffers:** follow ADR 0002 §4, but skip the timing read, upload, or readback if the binding it replaces is not `0` and `glIsBuffer` returns false for it.
- **Target:** framebuffer `0` (§4), incomplete framebuffer, no single color image identified, integer or unlisted format, layered image, nonzero mip level, or a sample count the proxy cannot reproduce.
- **Vendor state:** an enabled extension state that can discard fragments, or change their coverage, samples, shading rate, or position, and that the guard does not cover, where the driver exposes it. Examples are depth bounds, window rectangles, shading rate, coverage to color, conservative rasterization, mixed raster samples, and viewport swizzle. PR 2b lists the exact states that it checks.

**Known limit: reused names.** OpenGL cannot reveal that a sharing context deleted a buffer, or the scene texture itself while it was attached, and that a new object took the same name. The proxy would then restore or modify the wrong object. The format, size, and sample-count check reduces this risk for the scene and does not remove it.

### 3. Pre-HUD boundary: injectable, prospective, once per frame

- **Mechanism separate from predicate.** A `BoundaryPredicate` receives the ordered events of ADR 0002 hooks and may return one candidate: the target to modify and the event that triggered it. Guard, skip rules, and passes know nothing about Zwift.
- **Prospective.** The pass runs before the triggering host call is forwarded, and never relies on later events in the frame.
- **Allowed triggers.** `glBegin`, `glCallList`, and `glCallLists` never trigger a pass (ADR 0002 §1).
- **Scope.** One presenting `(context, window)` pair, reset only by a successful present of that pair.
- **Once per frame.** The first valid candidate fires. A later candidate in the same frame is counted, never drawn, and disqualifies the predicate.
- **Qualification.** Injection starts only after consecutive complete frames with exactly one candidate each. A frame with none or several candidates, or a skip under §2, stops injection until the predicate qualifies again.
- **No repeated flicker.** A loss is the moment when a qualified predicate stops being qualified. Frames that pass while it is not qualified, such as a loading screen, are not further losses. Each loss doubles the number of frames needed to qualify again, up to a limit. After a few losses within ten seconds, injection stays off until the next launch, and the reason is logged once. An effect must never switch on and off repeatedly: that is unpleasant for any player and unsafe for people with photosensitive epilepsy.
- **Cheap while waiting.** Observing events takes no global lock, allocates nothing, and issues no OpenGL query until a candidate appears.

Two predicates are part of this decision:

- `none`, the default: nothing is ever injected.
- `test_marker`: fires on a debug group with a reserved rtZwift name, which only the test host emits. The hook compares the label with that name and never records it.

**No Zwift predicate ships with PR 2b.** It needs clean-stock evidence in `docs/frame-anatomy.md` and its own ADR (ADR 0002 §6). Until then, enabling a proof pass in Zwift changes nothing on screen.

### 4. Reversible `identity` and `tint` proofs

- **Settings.** `proof_pass = "off" | "identity" | "tint"` and `boundary = "none" | "test_marker"`. Defaults are `"off"` and `"none"`; invalid values fall back to them. `enabled = false` overrides both. Both are read at launch only in PR 2b. The `proof_active` work bit of ADR 0002 §1 is set only when a proof pass and a boundary are both selected, and it does not activate tracer work: each path tests its own bit. They ship in the normal release DLL, so the tested binary is the deployed one.
- **Copy out.** For a single-sample scene, use `glBlitFramebuffer` at the same size, inside the guard, from a proxy-owned FBO. For a multisampled scene, use `glCopyImageSubData`, which copies raw samples. `glCopyImageSubData` is not used on single-sample host textures, because it fails when they are not mipmap-complete. The test host covers such a texture.
- **Framebuffer `0` is skipped in PR 2b.** OpenGL cannot report its size, and a copy depends on the host's read and draw buffers, which may name different images. If the first clean trace shows that Zwift draws its scene there, an amendment defines the size source and requires both buffers to name the same back buffer.
- **sRGB.** The scratch texture for an sRGB scene uses the linear format of the same layout (`SRGB8_ALPHA8` → `RGBA8`), with `GL_FRAMEBUFFER_SRGB` off. Encoded values then pass through unchanged.
- **Multisampling.** Read and write per sample with `gl_SampleID`. Never resolve a scene and write it back.
- **Accepted formats at first:** `RGBA8`, `SRGB8_ALPHA8`, `RGB10_A2`, `R11F_G11F_B10F`, `RGBA16F`, and `RGBA16`. Each needs a passing `identity` test before it is enabled.
- **`identity`** draws the copy back unchanged. **0-LSB** means that the raw bits of every sample are equal before and after. NaN payloads in float formats may change and are counted separately.
- **`tint`** mixes a conspicuous color into RGB and leaves alpha unwritten. Nothing persists in the proxy: with the setting off, the pass does not run.
- **HUD check on the test host.** Opaque HUD pixels must differ by **0 LSB**. Translucent pixels must match `(1 − α)ΔB` within 1 LSB at 8 bits, where `ΔB` is the change of the background. This case blends with `GL_FRAMEBUFFER_SRGB` off. If a case with it on is added, the comparison uses linear values and its own measured tolerance.
- **Parity check in Zwift.** Compare the raw bits of two proxy-owned copies of the scene, taken just before and just after the pass, within one frame and on request. Two separate live frames never match, so they prove nothing. HUD evidence is an ordered trace with no HUD draw before the pass, plus captures of static opaque HUD areas chosen before the test.
- **Resources and timing.** Sizes come from the queried target (ADR 0002 §4). Programs compile before the predicate can qualify; a failure keeps clean passthrough. GPU time uses `GL_TIMESTAMP` pairs. The CPU time of the guard is recorded separately.

### 5. Verification tiers

Levels are those of [the hybrid development guide](../agents/hybrid-development.md). No tier stands in for a higher one.

| Tier | Proves | Role for PR 2b |
| :--- | :--- | :--- |
| Rust mocks, Windows CI on GDI 1.1 (below level A) | Skip order, once-per-frame latch, restore on panic, export forwarding | Required in CI |
| Level A, software: the CI-built MSVC DLL on Mesa llvmpipe, OpenGL 4.5 Compatibility or later, on Windows first | Hostile-state restoration, skip cases, `identity` at 1x and 4x, `tint` with a synthetic HUD, on that driver | Required in CI |
| Level A, native: Windows OpenGL 4.6 Compatibility test host | The same tests on a real GPU driver | One recorded run on the final commit |
| Level B: Zwift without riding (Just Watch) | The Zwift predicate, in-frame parity, unchanged HUD | Not required for PR 2b; required for the Zwift predicate |
| Level C: ride and human review | Remaining ride-specific behavior and visual acceptance | Closes #3 where level B is not enough |

- **Software platform (amends ADR 0002 §6).** The preferred platform is a separate Windows CI job where Microsoft's `opengl32.dll` loads Mesa as its installable driver. It tests the shipped MSVC `+crt-static` DLL through the same Microsoft layer that a real driver uses. ADR 0002 planned Linux with Wine instead. That route becomes the fallback, and stays available for local runs.
- **What the Windows route has shown.** A [trial run](https://github.com/Aristotelesqc/rtZwift/actions/runs/52905478603) on a GitHub Windows runner obtained an OpenGL 4.6 Compatibility context on llvmpipe (Mesa 26.3.3) through Microsoft's `opengl32.dll`. The CI-built proxy has run there since #38: [22 cases pass](https://github.com/Aristotelesqc/rtZwift/actions/runs/52977422779/job/164028566485) on `dev` at `28c4c6b`. They exercise today's hooks and frame tracer, not the guard or the proof passes of this ADR. If the proxy cannot run there, the required job moves to Linux with Wine and Mesa, without a new ADR.
- **Third-party Mesa build.** The Windows job pins one Mesa package version and verifies its SHA-256 before use. It has read-only permissions, and is separate from the job that publishes the DLL and from the existing GDI 1.1 checks.
- **One host for both level A tiers.** The same source and cases run in CI and on the development PC. #29 owns its design and name. `scripts/mock_gl46_host.py` in ADR 0002 is a placeholder: this host uses real OpenGL and is not a mock.
- **Binary under test.** The software job loads the MSVC DLL that CI built from the same commit. In the Linux fallback, loading that DLL under Wine has not been tried. If Wine cannot run it, the job builds the GNU target from that commit and its report says so, because that is not the shipped binary.
- **Every guard entry has a negative control.** The test must fail when that entry is removed, or the entry is recorded as defensive for that driver.
- **Honest results.** A job that cannot create its context fails. It never reports a skipped suite as passed.
- **Zwift runs** keep needing the owner's approval for each run (AGENTS.md).

### 6. Scope limits

Depth capture and MSAA depth resolve, the lighting pass pipeline (#4), and any Zwift-specific trigger stay out of this ADR. Performance targets do not change.

### 7. Accepting before the captures, and what stays provisional

ADR 0002 §6 describes this ADR as "incorporating clean-stock #3 findings". **That expectation is replaced:** this ADR can be accepted before those findings exist, and the choices below remain provisional until they do.

| Provisional choice | What would settle it |
| :--- | :--- |
| Where Zwift's boundary is, and whether one exists that qualifies | #3 captures across scenes and menus; separate ADR |
| Whether the scene is a texture, a renderbuffer, or framebuffer `0`, and its format and sample count | The attachment data of the first clean trace |
| Whether a skip condition is permanently true at the boundary, such as an open host query | Skip counters in Zwift |
| Whether a clean Zwift session gives an OpenGL 4.5 or later context | The first clean trace; the only 4.6 report comes from a customized session |
| Number of qualifying frames, initially 3, and the loss limits of §3 | Boundary stability in loading, menus, and camera changes |
| Whether Zwift reuses the modified image later, which would accumulate a tint | The ordered trace after the boundary |
| CPU cost of the guard's queries on a hardware driver | Native level A run, then Zwift |
| Whether the software job runs on Windows or on the Linux fallback | Settled by #38: the proxy runs on the Windows job (§5) |
| Which vendor extension states need guarding rather than skipping | Extensions exposed by tested drivers |

The rest is firm: state restoration, fail-closed skipping, no error draining, per-sample handling, one prospective pass per frame, and no injection in Zwift without an accepted predicate.

`docs/frame-anatomy.md` records the answer to each row about Zwift when #3 findings arrive. Pull requests record the others. A finding that confirms a row needs no ADR. One that contradicts a rule here needs an amending ADR.

## Consequences

### Positive

- PR 2b can be built and tested remotely now, without Zwift and without risk to the owner's session: the default injects nothing.
- State bugs are caught on every pull request instead of first appearing in the game.
- An unknown frame structure, or a Zwift update that changes it, produces stock rendering and a counted reason.
- The same guard and pass code later serve #4 to #6.

### Negative / Trade-offs

- The guard issues several dozen OpenGL queries per injected frame. Some drivers may stall on them, and the cost is unmeasured on hardware.
- Fail-closed rules can make the effect unavailable in some scenes, or until the next launch if a boundary is unstable.
- If Zwift draws its scene directly to framebuffer `0`, nothing can be injected before an amendment.
- CI gains a job that depends on a third-party Mesa build, or on Wine and Mesa in the fallback. A failure of those tools can hold up an unrelated pull request.
- Accepting this before the captures means some provisional rows may need an amendment.

## Alternatives considered

1. **Wait for clean #3 captures before writing or accepting this ADR:**
   - *Pros:* Fewer provisional rows.
   - *Cons:* Blocks work that does not depend on Zwift, against the remote-development requirement in AGENTS.md.
2. **`glPushAttrib` / `glPopAttrib`:**
   - *Pros:* Two calls.
   - *Cons:* Misses most modern state, can overflow the host's stack, and does not exist in Core.
3. **Render in a separate shared context:**
   - *Pros:* Isolates most context state without a guard.
   - *Cons:* Two context switches per frame, new synchronization and object-lifetime rules, and a context the host does not expect. Cost not measured. Worth revisiting if the guard proves too slow.
4. **Shadow all host state from the hooks instead of querying it:**
   - *Pros:* No queries at the boundary.
   - *Cons:* Display lists, `glPopAttrib`, and unhooked calls change state unseen, so a wrong value could be restored.
5. **Ship a best-guess Zwift predicate now:**
   - *Pros:* Something visible sooner.
   - *Cons:* The only startup log came from a customized session. A wrong guess tints the HUD or an intermediate image.
6. **Keep proof passes in a separate test build:**
   - *Pros:* No proof code in the release DLL.
   - *Cons:* The tested binary would differ from the deployed one, for code that is off by default.
7. **Make the software OpenGL job informational, or drop the native run:**
   - *Pros:* No pull request waits for a test tool, or for the development PC.
   - *Cons:* An ignored failure protects nothing, and a software driver alone cannot represent a GPU driver.
8. **Keep Linux with Wine as the first choice for the software job (ADR 0002 §6):**
   - *Pros:* Mesa and Wine come from distribution packages, and OpenGL 4.5 Compatibility already works there.
   - *Cons:* Wine replaces Microsoft's `opengl32.dll`, so a failure can come from Wine, and the shipped DLL may not load.
