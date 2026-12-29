# rtZwift rendering research — What can survive 4K at 60 Hz?

> **GPT-6.3 Astra · Codex · 29 December 2026.** The owner supplied the model name.
> The session identified the GPT-6 family without exposing the exact revision.
> [Shared prompt and index](2026-12-28-rendering-research-backlog-prompt.md) · [Editorial checks](2026-12-29-rendering-research-backlog-gpt-6-3-astra-notes.md)
>
> Astra reports using GitHub and web research, with project evidence through
> 17:27 UTC on 29 December 2026 and literature through 2026. This English edition
> restores Markdown formatting and adds repository links. All project states refer
> to the revisions below. The research session changed no files, installed no
> software, posted no comments and ran no Zwift session or GPU benchmark.
> Recommendations and draft comments leave project decisions and ADRs unchanged.

**Reading guide.** Start with the [decision summary](#1-decision-summary),
[4K cost model](#13-reproducible-4k-cost-model) or
[first experiments](#16-first-three-experiments-after-2-and-3).
The central test is whether an identity pass can preserve HUD composition
and leave enough GPU time for short-range occlusion.

## 1. Decision summary

#### What is worth pursuing?

The most promising improvement remains short-range, temporally stable ambient occlusion, supported by accurate geometric normals and a carefully characterized color pipeline.

Among the seven optional research tracks, the strongest immediate candidates are refinements to normal reconstruction and image finishing. More ambitious effects become attractive only once native frame observations establish that their inputs exist and profiling establishes that their cost is affordable.

The strongest argument against an extensive rendering stack is that several proposed techniques require information that a finished scene image has already discarded. Additional computation cannot reliably recover all of it.

### 1.1 Recommended research order

The following ranking estimates the value of investigating each track under a conservative external-proxy scenario. It does not assign GitHub priorities.

Evidence strength describes the underlying rendering literature and documented implementations. None of the seven techniques has demonstrated its benefit inside rtZwift.

| Rank | Track | Potential improvement in motion | Marginal GPU cost | Integration risk | Maintenance burden | Engine dependence | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | #11 A Geometric normal reconstruction | High when existing reconstruction is unstable | Low to moderate | Low | Low | Reliable depth and projection | Strong |
| 2 | #16 Selective image finishing | Moderate, highly scene-dependent | Low to moderate | Low | Low | Color encoding and native AA | Strong |
| 3 | #12 Traversal and sampling | Indirect, potentially substantial | Savings or additional cost | Moderate | Moderate | Depth and projection | Strong |
| 4 | #13 Temporal reconstruction | High if spatial SSGI flickers | Moderate to very high | High | High | Motion or camera history | Strong for engine-integrated methods, weaker for generic injection |
| 5 | #17 Exposure and atmosphere | Moderate with suitable HDR inputs | Low to high | Moderate | Moderate | Color domain, weather, depth | Strong, conditional transfer |
| 6 | #15 Directional and localized lighting | Moderate under favorable conditions | Moderate to high | High | High | Lighting and material signals | Moderate |
| 7 | #14 Selective reflections | High in isolated scenes | High and variable | Very high | High | Surface classification and lighting | Strong for deferred renderers, weak for this proxy |

#11 B, material-space parallax, is excluded from the current implementation scope. A stable material interface and separate owner-approved ADR would be prerequisites.

### 1.2 Why the original favorites deserve scrutiny

The previous research triage and independent backlog review identify #11 A, #12 and #16 as promising early investigations. That remains a defensible starting point, with three qualifications.

- #11 A: Better geometric reconstruction has a much stronger case than invented surface relief. A beautiful normal visualization can produce negligible improvement in the final image.
- #12: A hierarchy may cost more than the rays it accelerates. GTAO does not inherently require general-purpose ray traversal.
- #16: Native AA, the planned CAS pass and the high pixel density of 4K may leave very little useful work for an additional spatial filter.

The ranking would change substantially if #3 discovers reliable native motion vectors, a genuinely scene-linear HDR buffer, or a useful material attachment.

### 1.3 What I would choose with little GPU time

| Available evidence and budget | Recommended experimental configuration |
| --- | --- |
| HUD boundary uncertain | Untouched stock rendering |
| Reliable boundary, uncertain color encoding | Untouched stock rendering, diagnostics only |
| Known display-referred color, no depth | Test restrained CAS or debanding individually against stock |
| Reliable depth, approximately 2–4 ms available | Test geometric normals and short-radius half-resolution GTAO with bilateral reconstruction |
| Reliable depth and enough measured headroom for V1 | Full #5 reference pipeline, including its original acceptance requirements |
| Additional verified headroom beyond V1 | Test spatial SSGI and À-Trous before temporal reconstruction |
| Reliable native motion and demonstrated spatial flicker | Investigate #13 |
| Reliable material or lighting signals | Reconsider #14 and #15 individually |

These configurations describe experiments and possible static presets. A reduced experimental configuration does not satisfy the complete V1 acceptance criteria.

The stock image is a legitimate winning result. At a base GPU time of 15 ms, even an otherwise successful 2 ms enhancement would exceed the nominal 60 Hz frame budget.

---

## 2. Project baseline and evidence quality

### 2.1 Repository state

The following revisions were inspected directly.

| Revision | Date | Relevant findings |
| --- | --- | --- |
| main · [74cb36f](https://github.com/Aristotelesqc/rtZwift/tree/74cb36f8e45c9b904a8e08efce2d398e6f461412) | Dec. 28, 2026 | Initial governance and planned architecture. README still describes linker forwarding. |
| dev · [42726bf](https://github.com/Aristotelesqc/rtZwift/tree/42726bfd862db1e10e9ec50d6c8c59115a2abad8) | Dec. 28, 2026 | Six commits ahead of main. License, updated README and accepted ADR 0001. |
| PR #7 · [a0ee914](https://github.com/Aristotelesqc/rtZwift/tree/a0ee91407d7d7d1c7364d0ffdd7f3f502226d897) | Dec. 29, 2026 | Open implementation targeting dev. Eight commits ahead of the inspected base. Proxy, WGL diagnostics, configuration, tests and CI. |

The relevant governing documents on dev are:

- AGENTS.md
- README.md
- ADR index
- ADR 0001, Runtime x86_64 Export Forwarding, FFI Safety, and Module Lifetime

ADR 0001 is accepted. It establishes runtime export forwarding, loader and FFI invariants, static CRT linking, module lifetime and the initial configuration lifecycle.

It supersedes the original hardcoded forwarding approach described in #2. It does not establish a rendering interception predicate, depth resolve algorithm or pass architecture.

PR #7 contains 364 ordinary forwarding thunks and four typed WGL hooks, including wglDeleteContext. The proposed implementation can be inspected in the export manifest and WGL hooks.

The shipped diagnostic configuration explicitly enables diagnostics. Missing or invalid configuration fails closed. Milestone 1 configuration changes require a restart.

### 2.2 What is actually established?

| Evidence class | Established | Outstanding |
| --- | --- | --- |
| Owner direction | Independent Rust/GLSL implementation, no ReShade runtime or modules, optional research gated by evidence | Selection of individual optional features |
| Accepted architecture | Runtime forwarding and proxy safety invariants | Rendering architecture |
| Merged repository content | Governance, licensing and ADR 0001 on dev | Merged proxy and rendering implementation |
| Isolated Windows verification | Reported export parity, WGL lifecycle checks, configuration behavior and other integration checks | Compatibility with Zwift |
| Customized Zwift observations | Useful preliminary leads about context, resizing, clip range and UI initialization | Clean native frame anatomy |
| Native rtZwift rendering measurements | None established in the inspected evidence | All visual and GPU performance acceptance |

The latest PR verification reports successful independent Windows verification at a0ee914 and successful CI. The earlier audit of f8d0f41 distinguishes local builds from CI merge artifacts.

These are meaningful proxy engineering results. No report in that thread establishes an actual Zwift ride, native rendering parity or an injected GPU budget.

### 2.3 The required milestones remain intact

| Issue | Essential acceptance requirement |
| --- | --- |
| #1 Roadmap | All five milestones qualified natively, locked 4K/60, intact HUD and rollback |
| #2 Passthrough | Clean Windows launch and ride, diagnostic evidence and disabled/removed parity |
| #3 Frame anatomy | Documented framebuffer and signal observations, proven scene-only interception |
| #4 Infrastructure | Correct depth and normals, debug views, non-stalling profiling, safe hot reload |
| #5 V1 | Half-resolution GTAO, bilateral reconstruction, AgX/ACES, CAS and LUT support, cumulative GPU time ≤5 ms |
| #6 Indirect lighting | Half-resolution SSGI, spatial À-Trous, stable motion and cumulative GPU time ≤8–9 ms |

An important accounting detail is that #5 explicitly includes CAS and LUT processing in its 5 ms acceptance target. The shorter descriptions elsewhere must not accidentally create an additional allowance.

The owner's research direction keeps #11–#17 separate from this chain.

### 2.4 Interpretation of preliminary engine observations

The preliminary engine report describes a customized session with ReShade present.

Its observations suggest testing for:

- An OpenGL 4.6 Compatibility context.
- Negative-one-to-one clip depth.
- Startup resolution changes from 1920 × 1080 to 3840 × 2160.
- NoesisGUI initialization and a changing backbuffer depth configuration.

None establishes a stock rendering invariant.

In particular, negative-one-to-one clip coordinates do not establish conventional depth direction. NoesisGUI initialization does not identify the first HUD draw. A floating-point attachment does not establish scene-linear HDR.

The measurement recommendations correctly identify these distinctions.

---

## 3. What information is available to a proxy?

A conventional game renderer can access scene geometry, material properties, skeletal motion, light sources, visibility information and intermediate lighting buffers.

A post-processing proxy may receive only the result of several of those operations.

A simplified image formation model illustrates the problem.

$$
C_{\mathrm{scene}} =
T\left(
\rho_d L_d +
L_s +
L_e +
L_{\mathrm{indirect}}
\right)
$$

Where:

- $\rho_d$ is diffuse surface reflectance.
- $L_d$ represents diffuse illumination.
- $L_s$ represents specular radiance.
- $L_e$ represents emission.
- $L_{\mathrm{indirect}}$ represents existing indirect lighting contributions.
- $T$ represents whatever exposure, atmospheric processing, grading, tone mapping and encoding the engine has already applied.

A single observed color generally admits many combinations of these terms.

A dark road pixel might be black asphalt, a painted stripe, a shadow, wet pavement, baked occlusion or a combination of them.

Depth narrows geometric uncertainty. It does little to resolve material ambiguity.

### 3.1 Input availability matrix

- F = feasible with the stated evidence.
- E = experimental, because a significant assumption remains.
- D = deferred until additional information is available.
- X = excluded under the present scope or safety constraints.

The additional-signal columns describe independent additions. A camera matrix does not imply native motion, and a material mask does not imply access to lighting decomposition.

| Technique | Ambiguous HUD | Known color only | Color + reliable depth¹ | + Camera history | + Native motion | + Material signals | + Lighting signals |
| --- | --- | --- | --- | --- | --- | --- | --- |
| CAS, restrained local contrast | X | F | F | F | F | F | F |
| SMAA 1x | X | F | F | F | F | F | F |
| Debanding and final dithering² | X | F | F | F | F | F | F |
| Display-referred grading | X | F | F | F | F | F | F |
| True AgX/ACES view transform³ | X | E | E | E | E | E | E |
| Geometric normals | X | D | F | F | F | F | F |
| Half-resolution GTAO | X | D | F | F | F | F | F |
| Luminance-derived detail | X | D | E | E | E | E | E |
| Stable procedural detail | X | D | D | E | D | E⁴ | E⁴ |
| Material-space POM | X | X | X | X | X | X | X |
| DDA and depth hierarchy | X | D | F | F | F | F | F |
| Spatial SSGI | X | D | E | E | E | E | E |
| Spatial À-Trous | X | D | F | F | F | F | F |
| Static-world reprojection | X | D | D | E | E | D | D |
| Native-vector temporal filter | X | D | D | D | E | D | D |
| Optical-flow estimation | X | E | E | E | E | E | E |
| Selective SSR | X | D | D | D | D | E | D |
| Directional contact shadows | X | D | D | D | D | D | E |
| Localized physical relighting | X | D | D | D | D | D | E⁵ |
| Adaptive exposure | X | E | E | E | E | E | E |
| Selective bloom | X | E | E | E | E | E | E |
| Distance fog | X | D | E | E | E | E | E |
| Height-dependent atmosphere | X | D | D | E | D | D | E⁴ |

1. Reliable depth includes the information needed to interpret depth geometrically. Raw depth samples with an unknown projection are insufficient for a trustworthy world-scale reconstruction.
2. Final dithering requires knowledge of the actual output conversion and quantization stage.
3. A verified scene-referred HDR input and documented output transformation make true tone mapping feasible independently of the other signals.
4. Requires a stable surface or world coordinate system in addition to the indicated signal.
5. Lighting alone can support limited experiments. Credible material-specific relighting additionally requires reflectance information and a defensible treatment of existing illumination.

A verified material-stage interface could reopen the #11 B architecture discussion. It would not independently authorize implementation.

### 3.2 The most valuable additional observations

| Observation | What it would unlock | Smallest useful experiment |
| --- | --- | --- |
| Genuine scene-linear HDR | Defensible tone mapping, exposure and bloom | Compare bounded luminance distributions and pass ordering before and after the suspected native output transform |
| Reliable projection | View-space normals, GTAO radius, ray thickness | Test reconstructed planes and depth continuity over camera changes |
| Stable inverse view transform | World-anchored detail and static reprojection | Check whether projected static landmarks remain registered during rotation |
| Native motion vectors | Dynamic temporal reconstruction | Inspect vector direction and magnitude on static scenery and independently moving geometry |
| Material classification | Selective SSR and procedural detail | Visualize an anonymized classification mask over water, roads, foliage and clothing |
| Reliable lighting direction | Directional shadows | Compare projected lighting direction with existing shadow orientation across several worlds |
| Existing native AO, fog or bloom | Avoid duplicated processing | Identify separate native passes and compare their spatial signatures |

---

## 4. Proposed section for docs/frame-anatomy.md

### 4.1 Objective

Identify a repeatable interception point after the intended three-dimensional scene has been rendered and before any protected two-dimensional user interface is composited.

Document the evidence required to recognize that point prospectively on subsequent frames.

The tracer must also describe the circumstances in which recognition fails.

### 4.2 Context and presentation discovery

Record, using transient anonymous context identifiers:

- Context creation, first successful activation and deletion.
- Actual context associated with successful presentation.
- Drawable association and pixel format.
- OpenGL version, profile and relevant capabilities.
- Changes of context, drawable or framebuffer dimensions.
- Successful and failed presentation counts separately.

An initialization context may load extensions and initialize resources without ever presenting the ride.

Resolve and cache modern GL entrypoints according to the current context and pixel-format requirements. Microsoft documents that wglGetProcAddress operates against a current rendering context and that extension addresses are associated with pixel formats.

Reference: Microsoft, wglGetProcAddress, Remarks, API documentation, accessed 2026.

### 4.3 Structural frame trace

Capture a bounded frame on explicit request. Retain structural observations and aggregated statistics.

| Category | Record |
| --- | --- |
| Framebuffer | Separate read and draw FBO bindings, default framebuffer usage, attachment changes |
| Color | Internal formats, dimensions, component precision, encoding, draw buffers, alpha behavior |
| Depth | Format, texture or renderbuffer, depth test/function, range, write mask, clear value |
| MSAA | Effective sample count, multisample textures, resolves and blits |
| Coordinates | Viewport, scissor, viewport changes, clip origin, clip depth convention |
| Stencil | Enable state, clear operations, functions, reference values, masks and operations |
| Composition | Blending, color masks, fullscreen operations and changes in target |
| Programs | Anonymous resource signatures and structural interface descriptions |
| Pass order | Clears, draws, resolves, copies, apparent post-processing and presentation |
| Lifecycle | Resize, minimize, restore, world entry, pause, menu and context replacement |

Track modern entrypoints obtained through wglGetProcAddress and applicable exported OpenGL functions. Include direct-state-access operations when available.

A CPU-side trace of commands does not prove when GPU operations finish. It establishes ordering and candidate resource dependencies.

### 4.4 Determine color semantics

For each candidate scene attachment, distinguish four independent properties.

1. Storage: normalized integer, floating point, packed or other format.
2. Sampling: whether texture sampling performs an sRGB decode.
3. Writing: whether framebuffer output performs an sRGB encode.
4. Meaning: scene-referred radiance, pre-exposed scene color, display-linear color or already encoded display output.

An RGBA16F texture could hold a tone-mapped image. A texture whose values rarely exceed one could still be scene-linear under a particular exposure.

Inspect the surrounding operations and collect privacy-safe aggregate luminance histograms. Check whether bright highlights respond like unclipped scene values, whether exposure changes have already occurred and whether a subsequent native transform compresses them.

Use a proxy-owned synthetic ramp to validate the proxy's conversion path. This validates the proxy's arithmetic. It cannot establish the semantics of the engine's input by itself.

Khronos specifies different conversion behavior for sRGB sampling and framebuffer writes. These mechanisms must be audited separately.

Reference: Khronos, OpenGL 4.6 Core Specification, 2022 revision, §§8.14–8.15, framebuffer attachment encoding and fragment color processing.

### 4.5 Determine depth semantics

Record independently:

- Conventional or reversed depth.
- Negative-one-to-one or zero-to-one clip depth.
- Actual glDepthRange values.
- Clear value and comparison function.
- Projection matrix or sufficient validated reconstruction parameters.
- Sky representation.
- Water, vegetation and transparent surface coverage.
- The resolution and sampling alignment of depth relative to color.

Let $d$ be the observed window depth and $n_r,f_r$ the current depth-range endpoints.

$$
u = \frac{d-n_r}{f_r-n_r}
$$

Then:

$$
z_{\mathrm{ndc}} =
\begin{cases}
2u-1 & \text{negative-one-to-one}\\
u & \text{zero-to-one}
\end{cases}
$$

With validated projection $P$:

$$
p_h=P^{-1}
\begin{bmatrix}
x_{\mathrm{ndc}}\\
y_{\mathrm{ndc}}\\
z_{\mathrm{ndc}}\\
1
\end{bmatrix}
\qquad
p_v=\frac{p_h.xyz}{p_h.w}
$$

Account for the active clip origin, viewport offset and pixel-center convention.

Do not reverse depth a second time if the actual projection matrix already incorporates reversal.

Use a consistent positive view-depth convention for traversal and comparisons once the reconstruction has been validated.

Reference: Khronos, OpenGL 4.6 Core Specification, 2022, §13.8.1, Coordinate Transformations.

### 4.6 MSAA depth resolution

This is a particularly important finding for #4.

OpenGL permits a multisampled depth resolve to return an implementation-dependent value between the minimum and maximum depth samples of a pixel.

Consequently, glBlitFramebuffer with GL_NEAREST does not guarantee selection of the nearest visible surface.

The filter requirement and the depth resolve behavior are separate matters.

Reference: Khronos, OpenGL 4.6 Core Specification, 2022, §18.3.1, Blitting Pixel Rectangles.

Compare:

| Method | Advantage | Failure mode |
| --- | --- | --- |
| Ordinary depth blit | Simple and potentially efficient | Implementation-dependent edge depth |
| Explicit nearest-surface resolve | Preserves foreground geometry | Foreground dilation and excessive occlusion |
| Explicit representative sample | Simple correspondence | Aliasing and instability |
| Depth range or coverage-aware resolve | Identifies ambiguous silhouette pixels | More storage and sampling |

When multisample depth is sampleable, compare individual samples in a proxy-owned diagnostic pass.

When it is a renderbuffer, investigate a compatible same-sample-count transfer to a proxy-owned multisample depth texture before an explicit resolve. Verify format and framebuffer compatibility first.

If neither approach gives reliable geometry, disable depth-dependent passes for that configuration.

A separate ADR should document the selected strategy and its edge behavior.

### 4.7 Candidate HUD boundary

A possible frame structure is:

```mermaid
flowchart TD
    A[World rendering] --> B[Transparency and native effects]
    B --> C[Candidate scene boundary]
    C --> D{Verified for this frame?}
    D -->|Yes| E[Proxy scene processing]
    D -->|No| F[Original scene]
    E --> G[Native HUD composition]
    F --> G
    G --> H[Presentation]
```

Figure 1. Hypothetical ordering to verify. No evidence currently establishes that Zwift follows this sequence.

A HUD detection predicate should consider the preceding sequence of world rendering, expected attachments, incoming draw state and destination.

Potential false positives include:

- Native fullscreen post-processing.
- Transparent objects and decals.
- Water rendering.
- Shadow-map or reflection passes.
- Stencil-based world effects.
- Minimap generation.
- Loading screens and transition fades.
- Off-screen UI surfaces rendered earlier and composited later.

A depth-test disable, an orthographic projection or a stencil transition can occur in several of these situations.

A successful SwapBuffers observation is useful for delimiting frames, but may occur after all protected HUD pixels have already been drawn.

### 4.8 Reversible scene-only proof

First characterize complete frames without injection. Build a candidate recognition rule from observed order and state.

On a separate diagnostic run:

1. Confirm the presenting context and current frame generation.
2. Require all positive recognition conditions.
3. Confirm that injection has not already fired in this frame.
4. Save every touched state.
5. Copy or sample the scene through a legal, separate processing target.
6. Apply a conspicuous but reversible scene tint.
7. Restore state before forwarding the original HUD operation.
8. Compare against an identity pass and disabled proxy.

The test must demonstrate that opaque HUD content remains unchanged and that translucent HUD elements retain their original blending behavior. A translucent HUD pixel can legitimately change because its background changed. Compare the UI contribution and composition behavior accordingly.

If the predicate can only be confirmed retrospectively by observing later draws, it is unsuitable for safe real-time interception unless a separate architecture demonstrates a reliable solution.

### 4.9 State isolation

The RAII guard must cover all state actually changed, including when applicable:

- Read and draw FBOs, read buffer and draw buffers.
- Current program, program pipeline and VAO.
- Viewport and scissor state.
- Blend equations, factors and color masks.
- Depth, stencil, culling and front-face state.
- Multisampling, sample masks, framebuffer sRGB and dithering.
- Active texture unit, touched texture bindings, sampler bindings and image units.
- Buffer bindings and pixel pack/unpack state.
- Relevant Compatibility-profile state.
- Any other modified indexed or non-indexed state.

Avoid modifying application-owned objects themselves when temporary bindings or proxy-owned samplers suffice.

Rendering to a texture while sampling the same overlapping image can produce undefined feedback. Use distinct source and destination images.

Reference: Khronos, OpenGL 4.6 Core Specification, 2022, framebuffer feedback loops and §8.14.2.1.

Do not consume the application's pending GL errors as a routine diagnostic mechanism. Qualify error handling in a controlled harness and use compatible debug facilities where available.

Skip injection during incompatible active query, conditional rendering, transform feedback or other unsupported application states.

### 4.10 Signal classification

Every optional signal should receive one of the following classifications.

| Classification | Meaning |
| --- | --- |
| Verified | Repeatable across the documented conditions, with validated semantics |
| Intermittent | Present in some scenes, passes or configurations |
| Ambiguous | Observable data exists, but its interpretation is uncertain |
| Absent in tested configuration | The relevant interface was investigated and the signal was unavailable |
| Unobserved | No adequate investigation has yet been performed |

An absent attachment does not prove that a renderer never computes the corresponding information internally.

An unobserved signal should never be documented as absent.

---

## 5. Technical brief #11: Textured normals, surface detail and parallax

[Issue #11](https://github.com/Aristotelesqc/rtZwift/issues/11)

### 5.1 Research conclusion

Prioritize accurate geometric normals. Treat smoothing as a separate option. Defer textured relief until a lighting consumer demonstrates a visible need.

The most likely successful result is an improvement in the quality and stability of GTAO and SSGI near discontinuities.

The most likely unsuccessful result is adding apparent texture relief everywhere and producing road markings that resemble raised plastic.

### 5.2 Method comparison

| Method | Required inputs | Expected benefit | Main objection |
| --- | --- | --- | --- |
| Stock image | None | Preserves all native intent | Existing shading limitations remain |
| Basic depth derivatives | Depth and projection | Very inexpensive normals | Cross-surface derivatives |
| Discontinuity-aware reconstruction | Additional surrounding depth samples | Better silhouettes | Thin geometry can still be ambiguous |
| Bilateral normal smoothing | Depth and normals | Reduced faceting and noise | Rounded curbs and lost geometric edges |
| Surface-gradient detail | Position and credible height function | Fine shading detail | Height information may be invented |
| World-anchored procedural detail | Stable world coordinates, scale and mask | Consistent detail under motion | Surface misclassification |
| Material-space parallax | Material-stage access | Perspective-dependent texture displacement | Outside scope |
| Drop enhancement | Existing geometric normals | Lowest cost and complexity | Potential detail improvements forgone |

### 5.3 Geometric reconstruction

The simplest normal estimate is:

$$
N_g=\mathrm{normalize}
\left(
\frac{\partial P}{\partial x}
\times
\frac{\partial P}{\partial y}
\right)
$$

GPU derivatives are economical, but neighboring fragments can belong to different surfaces.

János Turánszki's reconstruction selects more plausible adjacent positions. Yuwen Wu demonstrates cases where the nearest-depth rule also fails and proposes using second-neighbor evidence.

References:

- Turánszki, Improved Normal Reconstruction from Depth, 2019, improved reconstruction.
- Wu, Accurate Normal Reconstruction from Depth Buffer, 2020, extrapolation and implementation.

```mermaid
flowchart TD
    A[Validated depth] --> B[Reconstruct positions]
    B --> C[Select consistent neighbors]
    C --> D[Geometric normal]
    D --> E[Visibility and edge guides]
    D --> F[Optional smoothing or detail]
    F --> G[Injected shading]
```

Illustrative original pseudocode:

```text
p = reconstruct(center)

for axis in [horizontal, vertical]:
    negative = evaluate_one_sided_surface(axis, -1)
    positive = evaluate_one_sided_surface(axis, +1)

    choose the valid side with lower extrapolation error
    orient the resulting derivative consistently

if both derivatives are reliable:
    geometric_normal = normalize(cross(dx, dy))
else:
    mark reconstruction as uncertain
```

Perspective-consistent extrapolation should use the validated depth representation. Linear interpolation of view-space depth across screen coordinates is generally inappropriate for sloped perspective surfaces.

Compare a five-depth-sample cross against a nine-depth-sample variant with two neighbors per direction.

### 5.4 Smoothing

A bilateral filter may use:

$$
w_{ij}=
w_s(\|x_i-x_j\|)
w_z(z_i,z_j)
\max(0,N_i\cdot N_j)^p
$$

$$
\hat N_i =
\mathrm{normalize}\left(\sum_j w_{ij}N_j\right)
$$

Preserve geometric confidence. Avoid smoothing across large depth discontinuities.

Normal smoothing can conceal noise but cannot infer whether an edge was intentionally sharp.

A curb, sidewalk joint or angular building may become visibly worse when overly smoothed.

### 5.5 Surface gradients and false relief

Mikkelsen's framework allows surface-normal perturbation without a conventional pre-authored tangent basis.

Given a surface height function $h$ and its tangential gradient:

$$
N_s =
\mathrm{normalize}(N_g - k\nabla_S h)
$$

The difficult input for rtZwift is $h$.

Mikkelsen's method provides the mathematics for perturbation. It does not establish that image brightness is a credible height field.

References:

- Mikkelsen, Bump Mapping Unparametrized Surfaces on the GPU, 2010, surface derivatives.
- Mikkelsen, Surface Gradient-Based Bump Mapping Framework, 2020, §§3 and 4.4–4.7.

A luminance-derived height estimate can misinterpret:

| Observed feature | False geometric interpretation |
| --- | --- |
| Painted road stripe | Raised curb |
| Tree shadow | Asphalt depression |
| Painted brick texture | Arbitrary displaced masonry |
| Specular highlight | Moving bump |
| Neon lettering | Raised or glowing geometry |
| Native ambient occlusion | Additional creases |

Filtering the image into frequency bands can reduce some broad illumination contamination. It cannot identify what a high-frequency color difference represents.

Marty's Mods documents comparable smoothing, textured-normal and optical-flow capabilities in its Launchpad guide and RTGI diffuse guide, accessed 2026. These are useful commercial precedents. Their public descriptions do not establish Zwift compatibility or independent performance.

A more promising experiment would use low-amplitude procedural detail anchored in stable world coordinates, limited to verified appropriate surfaces.

That requires a trustworthy inverse view transform, consistent world scale, surface classification and footprint-dependent filtering.

Using view-space noise directly will make the texture appear attached to the camera.

### 5.6 Keep geometric and shading normals separate

Use $N_g$ for:

- Ray origin bias.
- Visibility calculations.
- Depth consistency tests.
- Denoising guides.
- Detection of geometric discontinuities.

Evaluate $N_s$ only for suitable injected shading contributions.

Perturbing an rtZwift-owned normal does not change the direct lighting that Zwift has already rendered.

### 5.7 Track B: True parallax mapping

Basic parallax offsets material coordinates according to a height estimate and view direction. Parallax occlusion mapping searches for a ray-height intersection in material space.

Required information includes:

- Coherent surface coordinates or UVs.
- A surface-relative view direction.
- A suitable height field.
- A matching tangent or derivative basis.
- Access to material sampling at displaced coordinates.
- Consistent treatment of normals, albedo and other surface attributes.
- Filtering, mip selection, grazing-angle behavior and distance LOD.

A post-process warp of the finished image has no reliable way to recover the hidden material samples needed for that operation.

Reference: Tatarchuk, Practical Parallax Occlusion Mapping for Highly Detailed Surface Rendering, GDC 2006, height-field intersection and surface rendering.

Recommendation: Keep Track B outside the current architecture. Record structural observations during #3 if readily available. Require a separate owner-approved ADR before any material-stage intervention.

### 5.8 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| Transient storage | RG16_SNORM octahedral geometric normals, optional confidence |
| Persistent storage | None for basic reconstruction |
| Accesses | Five or nine depth samples per reconstructed pixel |
| Optional smoothing | One restricted 3 × 3 neighborhood |
| Synchronization | Separate output texture before downstream sampling |
| Conservative setting | Geometric reconstruction enabled when validated, smoothing and relief disabled |
| Smallest experiment | Five versus nine samples in a moving silhouette test |
| Continue when | Reduced invalid normals and fewer visible AO discontinuities within the cumulative budget |
| Stop when | Added taps produce no visible improvement, or smoothing damages genuine edges |

The experiment should include a simple proxy-owned synthetic scene containing planar surfaces, narrow foreground geometry and depth discontinuities. That supplies ground truth unavailable in Zwift.

---

## 6. Technical brief #12: Shared ray traversal and adaptive sampling

[Issue #12](https://github.com/Aristotelesqc/rtZwift/issues/12)

### 6.1 Research conclusion

Implement the simplest reference traversal first. Evaluate perspective-correct DDA before committing to a reusable depth hierarchy.

GTAO, SSGI, reflections and directional shadows have overlapping infrastructure requirements but different sampling objectives.

Sharing depth conventions and confidence tests is immediately sensible. Sharing every traversal implementation is harder to justify.

### 6.2 Different effects need different queries

| Effect | Query type | Useful optimization |
| --- | --- | --- |
| GTAO | Horizon or visibility integration | Sample distribution, depth mip selection, edge-aware reconstruction |
| SSGI | Diffuse hemisphere visibility and radiance | Bounded rays, DDA, hierarchy, variance control |
| SSR | Directional reflection intersection | Hierarchical traversal, roughness classification |
| Contact shadows | Short ray toward a known light | Early termination, short fixed steps, directional coherence |

A general ray tracer may be unnecessary overhead for GTAO.

Jimenez et al. derive a horizon-based approximation under a depth-height-field representation. McGuire et al. demonstrate how prefetched depth mip levels can improve cache behavior for ambient obscurance.

References:

- Jimenez et al., Practical Real-Time Strategies for Accurate Indirect Occlusion, 2016, GTAO, multiple scattering approximation and directional occlusion.
- McGuire, Mara and Luebke, Scalable Ambient Obscurance, 2012, depth prefiltering and cache efficiency.

### 6.3 Traversal alternatives

| Method | Strength | Weakness |
| --- | --- | --- |
| No additional traversal | Minimal overhead | No ray-dependent effects |
| Uniform view-space stepping | Straightforward baseline | Oversampling nearby pixels and skipping others |
| Perspective-correct DDA | Better projected pixel coverage | Longer rays may require many samples |
| Hierarchical depth traversal | Can skip large empty regions | Pyramid construction, divergent control flow and refinement |
| Adaptive stepping | Fewer samples in favorable regions | More difficult error characterization |
| Stochastic sampling | Trades structured undersampling for noise | Requires effective reconstruction |

McGuire and Mara's perspective-correct DDA interpolates projected quantities in a manner consistent with perspective projection, traversing adjacent screen-space pixels at unit stride.

Reference: McGuire and Mara, Efficient GPU Screen-Space Ray Tracing, 2014, §§2–4.

A stride larger than one sacrifices the contiguous-pixel guarantee. Any comparison must distinguish unit-stride DDA from accelerated variants.

### 6.4 Conservative hit testing

Assume positive view-space depth $z$.

For a ray segment crossing a pixel, construct its depth interval:

$$
I_r=[\min(z_a,z_b),\max(z_a,z_b)]
$$

Represent the visible surface as an approximate interval:

$$
I_s=[z_s-\epsilon,z_s+\tau]
$$

A candidate intersection requires overlap, followed by validation.

Here $\epsilon$ accounts for numerical error and bias. The thickness $\tau$ is a hypothesis about the surface's extent along the view direction.

Neither parameter should be expressed as an arbitrary universal raw depth offset.

```text
clip ray to the camera frustum
bias origin using geometric position and normal

while ray remains valid and budget remains:
    advance to the next candidate cell
    obtain ray depth interval

    if cell is conservatively empty:
        advance or ascend
    else if a finer level exists:
        descend
    else if the intervals overlap:
        validate the hit and its confidence
        return accepted hit or continue

return miss
```

Thickness may depend on reconstructed pixel footprint, local depth variation and distance.

A larger thickness reduces some misses but creates false hits behind thin surfaces. A narrow wheel spoke and a solid concrete wall cannot be modeled perfectly by one visible depth sample.

### 6.5 The strongest counterexample to broad GTAO

Therrien, Levesque and Gilet demonstrate that conventional horizon representations can over-occlude thin structures, including fences. Their visibility bitmask replaces a single continuous occluded interval with discretized angular sectors.

Reference: Screen Space Indirect Lighting with Visibility Bitmask, 2023, §§3–4, especially the fence comparison in §4.1.

This is unusually relevant to Zwift.

Bicycles contain many thin structures against a much more distant background. Increasing the AO radius or smoothing the occlusion indiscriminately can create the appearance of a dark cloud around the bicycle.

A visibility bitmask deserves consideration if ordinary short-radius GTAO demonstrates this failure. It still assumes a thickness model and does not recover hidden geometry.

### 6.6 Depth-pyramid construction

```mermaid
flowchart TD
    A[Validated linear depth] --> B[Conservative reduction]
    B --> C[Depth hierarchy]
    C --> D[SSGI traversal]
    C --> E[Optional SSR]
    C --> F[Optional shadow traversal]
    A --> G[GTAO-specific depth sampling]
```

Figure 2. Possible resource sharing. A GTAO filtering pyramid and a conservative intersection hierarchy may require different reduction operators.

For positive view depth, a minimum reduction identifies the nearest surface represented by a cell. Min/max pairs represent a broader depth interval.

When working directly with reversed raw depth, the reduction operator must be adapted to the actual convention.

Ordinary averaged mipmaps are unsuitable as conservative intersection bounds.

Handle odd dimensions explicitly. A naïve floor-sized 2 × 2 reduction can silently discard edge texels.

### 6.7 Break-even model

Let:

- $N$ be the full-resolution pixel count.
- $s_j$ be the per-axis scale of pass $j$.
- $f_j$ be the fraction of pixels tracing rays.
- $r_j$ be rays per active pixel.
- $S_j$ be average baseline depth probes per ray.
- $H_j$ be average hierarchical probes per ray, including refinement.
- $C_b$ be hierarchy construction and synchronization cost.
- $c_s,c_h$ be measured effective costs per probe.
- $C_{d,j}$ be additional divergence and bookkeeping cost.

The ray count is:

$$
R_j=Ns_j^2f_jr_j
$$

The hierarchy is worthwhile only if:

$$
\sum_j R_j(S_jc_s-H_jc_h)
>
C_b+\sum_j C_{d,j}
$$

This model deliberately keeps the per-probe costs separate.

A hierarchical probe may involve different cache behavior, additional arithmetic, dependent reads and lower SIMD utilization.

#### Illustrative traffic-only break-even

For a full-resolution R32F depth hierarchy, excluding the already available base level, the idealized construction traffic is about 55.3 MB per frame when each source texel is read once and each generated texel is written once.

At half resolution:

$$
N_h=2,073,600
$$

For four rays per pixel:

$$
R=8,294,400
$$

At four bytes per saved probe:

$$
\Delta S_{\min}
=
\frac{55,294,836}{4\times8,294,400}
\approx 1.67
$$

Under these very restrictive assumptions, saving fewer than approximately two scalar depth reads per ray would not recover even the idealized pyramid construction traffic.

With only one ray per half-resolution pixel:

$$
\Delta S_{\min}\approx6.67
$$

With one ray and only 10% active surface coverage:

$$
\Delta S_{\min}\approx66.7
$$

These are traffic comparisons, not GPU-time predictions.

A hierarchy can still improve execution through cache locality, or lose despite lower traffic because of branch divergence and synchronization.

### 6.8 Multi-scale occlusion and bent normals

Compare short-radius GTAO against two controlled extensions.

Multi-scale AO: Add a second, wider radius with a weaker contribution. Avoid multiplying independent full-strength occlusion terms.

Bent normals: Estimate a predominant unoccluded direction for directional ambient lighting.

Bent normals are less useful if the proxy has no defensible directional illumination information.

Intel's XeGTAO implementation documents a full-resolution default, thin-occluder compromises, a depth-aware spatial filter and optional reliance on native TAA. It reports additional cost for bent normals.

Reference: Intel, XeGTAO, pinned implementation and README, particularly Resolution and sampling, Thin occluder conundrum, Memory bandwidth bottleneck and Bent normals.

The published preference for full-resolution AO deserves testing against #5's specified half-resolution design. Reducing resolution can shift the cost into edge reconstruction while losing important bicycle geometry.

The initial V1 requirement remains unchanged.

### 6.9 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| Baseline | Half-resolution SSGI, four rays per pixel |
| Comparison | Linear stepping, unit-stride DDA, hierarchical traversal |
| Resources | Optional R32F or RG32F mip hierarchy |
| Persistent storage | None beyond reusable allocation |
| Measurements | Actual depth probes, accepted hits, misses, false hits, divergence proxies and total GPU time |
| Synchronization | Explicit dependency between reduction levels and ray consumers |
| Continue when | Lower cumulative GPU time at comparable intersection quality |
| Stop when | Hierarchy construction absorbs savings, thin geometry degrades or short simple rays win |

Static sampling presets remain compatible with the roadmap. Per-pixel adaptive sampling inside an algorithm should be evaluated separately from dynamic mid-ride quality switching.

---

## 7. Technical brief #13: Motion estimation and temporal reconstruction

[Issue #13](https://github.com/Aristotelesqc/rtZwift/issues/13)

### 7.1 Research conclusion

Start with the spatial À-Trous baseline required by #6. Add temporal reconstruction only after demonstrating a residual motion problem.

The first candidate should be static-world reprojection if stable camera matrices exist.

Native object motion would greatly improve the case for temporal reconstruction. Generic optical flow should be investigated later.

### 7.2 Spatial reference

The À-Trous filter increases the distance between kernel taps on successive iterations.

For iteration $i$, a base offset $k$ becomes:

$$
\Delta_i=2^ik
$$

A depth- and normal-guided variant can smooth indirect illumination while rejecting unrelated surfaces.

Reference: Dammertz et al., Edge-Avoiding À-Trous Wavelet Transform for Fast Global Illumination Filtering, 2010, §2.2.

```mermaid
flowchart TD
    A[Raw SSGI] --> B[Spatial filter step 1]
    B --> C[Spatial filter step 2]
    C --> D[Optional step 4]
    D --> E[Edge-aware reconstruction]
```

Start with two iterations. Test the third separately.

A 5 × 5 kernel can require up to 25 radiance samples and corresponding guide reads per output pixel per iteration. Kernel footprint increases even though the number of taps remains fixed.

### 7.3 Temporal alternatives

| Method | Strength | Failure mode |
| --- | --- | --- |
| Spatial only | No historical ghosts | Residual noise and blur |
| Camera reprojection | Cheap correspondence on static geometry | Independent object motion |
| Native motion vectors | Potentially accurate object correspondence | Missing coverage or misunderstood conventions |
| Optical flow | Can estimate motion without engine velocity | Ambiguous matches and substantial cost |
| Hybrid | Better coverage in favorable scenes | Increased complexity and inconsistent confidence |
| SVGF-style filtering | Variance-aware accumulation and spatial reconstruction | Persistent memory, motion dependency, expensive disocclusion |

Schied et al.'s original SVGF implementation uses depth, object- and world-space normals, mesh identifiers and screen-space motion vectors.

This is materially more information than the assumed proxy can access.

Reference: Schied et al., Spatiotemporal Variance-Guided Filtering, 2017, §§4.1–4.3.

### 7.4 Static-world reprojection

With a current inverse view-projection matrix and previous view-projection matrix:

$$
p_w=(P_tV_t)^{-1}p_{\mathrm{clip},t}
$$

$$
p_{\mathrm{clip},t-1}=P_{t-1}V_{t-1}p_w
$$

Perform the appropriate homogeneous divisions and coordinate conversions.

The result is a candidate historical position for a world point assumed to remain stationary.

That assumption works for ordinary buildings and roads. It fails for a changing pose or independently moving object.

### 7.5 Zwift-specific motion cases

| Scene element | Camera-only reprojection | Native motion potential | Optical-flow risk |
| --- | --- | --- | --- |
| Static road | Favorable | Favorable | Low on textured surfaces |
| Buildings | Favorable | Favorable | Repetitive windows |
| Dense rider groups | Unreliable | Strong if object motion is included | Occlusion and correspondence swaps |
| Rotating wheels | Unreliable | Depends on animation representation | Repeated spoke patterns and aliasing |
| Pedaling limbs | Unreliable | Depends on deformation coverage | Rapid local rotation and deformation |
| Moving foliage | Conditional | Depends on wind animation coverage | High-frequency motion |
| Newly revealed background | Invalid history | Requires rejection | No valid previous correspondence |
| Specular reflections | Often wrong | Surface motion alone may fail | Apparent motion differs from geometry |

Even a perfect surface velocity vector need not describe the motion of a reflected object. AMD's reflection denoising documentation explicitly considers mirror parallax and additional distance checks.

Reference: AMD, FidelityFX Denoiser 1.3, accessed 2026, Reflection Denoiser and reprojection.

### 7.6 Optical flow

A plausible independent GLSL implementation would use a coarse-to-fine luminance pyramid and patch matching, followed by confidence estimation.

At each pixel:

$$
E(v)=
\sum_{q\in W}
\rho\left(
I_t(q)-I_{t-1}(q+v)
\right)
$$

The lowest-error displacement is not necessarily the true motion.

Brightness changes, repeated road markings, specular movement, limited texture and deformation all invalidate common matching assumptions.

Kroeger et al. discuss limitations of patch-based matching under changes in orientation, contrast and deformation.

Reference: Kroeger et al., Fast Optical Flow Using Dense Inverse Search, 2016, §§2–3.

A forward/backward consistency test can help:

$$
e_{fb}(p)=
\|v_f(p)+v_b(p+v_f(p))\|
$$

A small residual supports confidence but cannot guarantee correctness. Two consistent matches may still follow the wrong repeated feature.

The NVIDIA Optical Flow Accelerator provides a useful comparison point for hardware-assisted estimation, but its vendor-specific SDK falls outside the proposed standalone implementation.

Reference: NVIDIA, Optical Flow Accelerator Application Note, SDK 5.0, hardware capabilities.

### 7.7 Confidence and history rejection

```mermaid
flowchart TD
    A[Current indirect light] --> B[Find historical position]
    B --> C{Valid correspondence?}
    C -->|No| D[Spatial reconstruction]
    C -->|Yes| E[Validate and clip history]
    E --> F[Confidence-weighted blend]
    F --> G[Variance-guided filtering]
    D --> H[Output and history]
    G --> H
```

Illustrative pseudocode:

```text
if history_generation_changed:
    invalidate history

previous = reproject(current)

if outside_view(previous):
    reject history

if depth_inconsistent or normal_inconsistent:
    reject history

if moving_surface_without_reliable_motion:
    reject history

confidence = evaluate_motion_and_visibility()

bounded_history = clip_to_current_neighborhood(previous)

result = mix(current, bounded_history,
             maximum_history_weight * confidence)
```

Confidence should combine:

- Reprojection validity.
- Depth consistency in comparable coordinate systems.
- Normal agreement in a common orientation space.
- Motion plausibility.
- Exposure consistency.
- Neighborhood radiance consistency.
- Forward/backward error when using flow.
- Confidence history and disocclusion evidence.

Do not compare normals from two different view spaces without transforming them appropriately.

Use hard rejection for impossible correspondence and a gradual reduction in history weight for uncertain matches.

Reference: Yang, Liu and Salvi, A Survey of Temporal Antialiasing Techniques, 2020, §4, Validating History Data.

### 7.8 Reset conditions

Invalidate or safely reinitialize history on:

- Camera cuts or extreme projection changes.
- Context destruction or replacement.
- Resize and render-scale changes.
- World loading and world changes.
- Menus and interrupted rendering.
- Invalid frame timing or missing correspondence.
- Changes to the depth convention.
- Incompatible shader or history-format changes.
- Exposure discontinuities that cannot be compensated reliably.

History buffers should belong to a context and rendering generation. Never reuse an old history merely because newly allocated textures have the same dimensions.

### 7.9 Why the 2026 SVGF results matter

Pikulsky's Optimizing Spatiotemporal Variance-Guided Filtering for Modern GPU Architectures, published January 12, 2026, examines memory layout, cache behavior and filtering cost.

In the paper's initial 1920 × 1080 Sponza implementation, two spatial iterations produce the following complete filter times.

| GPU | Static camera | Dynamic camera |
| --- | --- | --- |
| Radeon RX 7800 XT | 2.27 ms | 3.93 ms |
| GeForce RTX 2080 Super | 2.68 ms | 3.98 ms |

The paper attributes substantial additional work in dynamic scenes to disocclusion and variance estimation. These are baseline results discussed before subsequent optimizations.

Reference: Pikulsky, 2026, Tables 1–3 and the associated performance analysis.

Those dimensions happen to equal rtZwift's proposed half-resolution SSGI target.

The workloads and implementations differ substantially. The transferable conclusion is that camera movement can change filtering cost enough to invalidate a decision based on static screenshots and stationary profiling.

### 7.10 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| Spatial reference | Two half-resolution À-Trous passes |
| Temporal prototype | Camera-only reprojection on verified static surfaces |
| Persistent resources | Radiance, moments, depth, normals and history confidence |
| Optional resources | Motion, flow pyramid, backward flow and confidence |
| Synchronization | Separate previous/current generations, swap only on valid completion |
| Conservative setting | Spatial-only |
| Continue when | Measurably reduced flicker without visible trails or a cumulative budget violation |
| Stop when | Dynamic regions consistently reject history, ghosts appear, or motion estimation consumes the benefit |

Frame generation and temporal upscaling remain excluded.

---

## 8. Technical brief #14: Selective reflections and specular lighting

[Issue #14](https://github.com/Aristotelesqc/rtZwift/issues/14)

### 8.1 Research conclusion

Defer reflection implementation until #3 establishes a reliable reflective-surface classification method.

Water is the best initial candidate if both its surface depth and classification survive to the interception point.

The aesthetic appeal of wet-looking roads is insufficient evidence that the road should reflect its surroundings.

### 8.2 The missing information

A mirror reflection vector can be computed from view direction $V$ and a surface normal $N$:

$$
R=\mathrm{reflect}(-V,N)
$$

This establishes where to search. It does not establish:

- Whether a surface is reflective.
- How rough it is.
- Its Fresnel response.
- The amount of native specular illumination already present.
- Whether a bright pixel represents emission or ordinary paint.
- What lies outside the screen.

The public qUINT effects overview explicitly describes the material-classification limitation of its generic SSR technique.

This is an important counterexample to treating a successful generic reflection demonstration as evidence of physically selective rendering.

### 8.3 Candidate methods

| Method | Required inputs | Assessment |
| --- | --- | --- |
| Stock | None | Preferred starting point |
| Global mirror-like SSR | Depth and normals | Reject for general use |
| Color/orientation heuristic | Color, depth and normals | Suitable for classification research |
| Verified-mask SSR | Reliable surface mask and depth | Worth a limited experiment |
| Stochastic rough SSR | Roughness, normals, sampling and reconstruction | Consider only after simpler SSR succeeds |
| Drop effect | None | Preferred if classification remains uncertain |

AMD's SSSR documentation describes a renderer with HDR direct-light color, roughness, motion vectors, an environment map and a BRDF lookup resource.

Those inputs solve problems that the proxy cannot assume away.

References:

- Stachowiak, Stochastic Screen-Space Reflections, SIGGRAPH 2015, importance sampling and reconstruction.
- AMD, FidelityFX Stochastic Screen-Space Reflections 1.5, accessed 2026, resource inputs, tile classification and intersection.

### 8.4 Screen visibility limitations

SSR cannot find an object outside the camera's visible depth field.

It can also return an incorrect hit when an opaque foreground object conceals the surface that should appear in a reflection.

A screen-edge fade reduces the visual severity of missing information. It does not restore it.

Wu, Xu and Wang's stereo SSR research shows how differences in screen-space geometry, sample visibility and fade boundaries produce inconsistent reflection cues across views.

Reference: Stereo-consistent Screen Space Reflection, 2024, analysis of geometric and sampling inconsistencies.

Although rtZwift targets a conventional display, the study illustrates the instability introduced when the available view changes.

### 8.5 Proposed experimental pipeline

```mermaid
flowchart TD
    A[Verified material mask] --> B[Select reflective pixels]
    B --> C[Trace bounded reflection ray]
    C --> D{Reliable visible hit?}
    D -->|No| E[Preserve original color]
    D -->|Yes| F[Evaluate confidence and roughness]
    F --> G[Bounded reflection composite]
```

Use a confidence product:

$$
w =
w_{\mathrm{material}}
w_{\mathrm{hit}}
w_{\mathrm{edge}}
w_{\mathrm{distance}}
w_{\mathrm{visibility}}
$$

An unknown material or invalid hit produces zero added contribution.

The composite must account for existing native reflections. When that cannot be established, preserve stock rendering.

### 8.6 Scene-specific assessment

| Scene | Main risk | Recommendation |
| --- | --- | --- |
| Water | Opaque depth may describe the riverbed or geometry behind water | Verify actual water coverage first |
| Dry asphalt | False gloss | Suppress |
| Wet-looking roads | Painted appearance may imitate wetness | Require reliable material evidence |
| Neokyo | Neon streaking and double reflections | Test only after daylight classification succeeds |
| Clothing and tires | Unintended reflective surfaces | Explicit negative controls |
| Screen edges | Reflection disappearance | Confidence fade and original-color fallback |

### 8.7 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| First experiment | Material-mask visualization only |
| First rendering experiment | One deterministic ray per eligible half-resolution pixel |
| Accesses | Classification, normals, variable depth probes, successful hit color |
| Transient resources | Mask, reflection radiance and confidence |
| Persistent resources | None initially |
| Synchronization | Read completed scene copies, composite into a distinct destination |
| Continue when | Intended surfaces are repeatably recognized and reflections improve motion |
| Stop when | Water depth is missing, dry roads become glossy or native reflections cannot be separated |

The smallest useful negative result is a mask that repeatedly selects dry asphalt or moving clothing.

That result would justify stopping before ray traversal work begins.

---

## 9. Technical brief #15: Directional and localized relighting

[Issue #15](https://github.com/Aristotelesqc/rtZwift/issues/15)

### 9.1 Research conclusion

A short directional contact-shadow experiment is more defensible than general relighting, provided a reliable light direction exists.

Without that information, short-range GTAO remains the better default research direction.

### 9.2 Separate the lighting terms

A simplified diffuse contribution is:

$$
L_o(x)=
\frac{\rho_d(x)}{\pi}
\int_{\Omega}
L_i(x,\omega)
V(x,\omega)
\max(0,N\cdot\omega)
d\omega
$$

Here $L_i$ is incident radiance and $V$ is directional visibility.

An already rendered color is outgoing radiance after some combination of these terms.

Using that final color as both albedo and incident illumination can multiply existing lighting, amplify saturation and exaggerate shadows.

The distinction matters especially in a stylized renderer where illumination may be baked into textures.

### 9.3 Alternatives

| Method | Required observation | Principal limitation |
| --- | --- | --- |
| Existing native shadows | None | May lack close-range detail |
| GTAO | Reliable geometric depth | No explicit light direction |
| Contact shadows | Reliable directional or local light | Screen-space visibility |
| Directional occlusion | Environment lighting information | Additional angular data |
| Localized relighting | Light position, falloff and plausible materials | Double lighting |
| Detail-normal relighting | Stable shading normals and illumination | False material response |

Ritschel et al. describe screen-space directional occlusion as an extension beyond scalar ambient visibility.

Reference: Ritschel, Grosch and Seidel, Approximating Dynamic Global Illumination in Image Space, 2009, directional occlusion and indirect illumination.

### 9.4 Contact shadows

Given a validated world-space light direction, transform it consistently into view space.

Trace a short ray from the reconstructed surface toward the light.

```mermaid
flowchart TD
    A[Geometric position and normal] --> C[Short light ray]
    B[Verified light direction] --> C
    C --> D[Depth visibility test]
    D --> E[Bounded shadow confidence]
    E --> F[Composite eligible contribution]
```

Illustrative pseudocode:

```text
if light_direction_invalid:
    return original

if surface_or_illumination_uncertain:
    return original

visibility = trace_short_ray_toward_light()

shadow_weight = bounded_strength * hit_confidence

return apply_supported_shadow_component(
    original, visibility, shadow_weight
)
```

If no separable direct-light contribution exists, any darkening of the complete scene is an approximation. The experiment must explicitly measure duplicated shadows and unintended darkening.

Bend Studio describes screen-space shadows as a way to add detail beyond conventional shadow maps. Epic documents the increase in noise when contact-shadow distance increases under a fixed sampling budget.

References:

- Bend Studio, Inside Bend: Screen Space Shadows, 2023, SIGGRAPH material.
- Epic Games, Contact Shadows in Unreal Engine, accessed 2026, algorithm and shadow length.

### 9.5 Localized relighting

A documented commercial product such as ReLight demonstrates the visual potential of point lights placed in a reconstructed scene. Its public guide emphasizes controllable lighting and close-up use cases.

An exercise application presents a different problem.

A camera-relative photographic light can look appealing on a stationary subject while producing an obviously artificial moving pool of light during an ordinary ride.

A useful prototype would require an actual, stable scene-local light or a verified emissive source.

A bright neon sign visible in the finished color buffer supplies some evidence of apparent brightness. It does not establish physical intensity, three-dimensional extent or emission direction.

Recent research also reinforces the importance of engine-side information. Kim et al.'s 2026 indirect illumination work augments camera information with reflective shadow maps captured from light sources.

Reference: Kim et al., Lightweight Attention-Based Indirect Illumination, August 20, 2026, Figure 1 and model inputs.

Its additional light-space observations are precisely what a color/depth-only proxy lacks.

### 9.6 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| First observation | Light direction stability across camera rotation and world conditions |
| First pass | Short, deterministic, bounded contact rays |
| Transient storage | R8 or R16F shadow confidence if a separate pass is needed |
| Accesses | Geometric normal, depth and bounded depth probes |
| Persistent storage | None |
| Continue when | Small contact detail improves without conflicting light directions or shadow duplication |
| Stop when | Inferred lighting changes incorrectly with camera rotation or darkens already shaded scenes |

Test direct sunlight, jungle shade and Neokyo separately.

A method that looks convincing in daylight and creates implausible night shadows should remain disabled in unsupported conditions.

---

## 10. Technical brief #16: Edge-aware detail, antialiasing and debanding

[Issue #16](https://github.com/Aristotelesqc/rtZwift/issues/16)

### 10.1 Research conclusion

Evaluate each operation against a demonstrated defect. Begin with the CAS already planned in #5.

An optional finishing pass should earn its place by improving a visible problem that survives the reference pipeline.

### 10.2 Candidate comparison

| Method | Primary purpose | Principal failure |
| --- | --- | --- |
| Native rendering | Preserve existing AA and detail | Existing artifacts remain |
| CAS | Restore attenuated local contrast | Sharpened shimmer, halos or noise |
| Edge-aware local contrast | Improve texture readability | Artificial texture and bright fringes |
| SMAA 1x | Reduce spatial staircase edges | Blur and limited temporal recovery |
| Debanding | Smooth false contours | Loss of real low-contrast texture |
| Dithering | Reduce newly introduced quantization artifacts | Visible grain or crawling noise |
| No additional pass | Preserve performance and image | Leaves confirmed defects unresolved |

### 10.3 Native AA comes first

Determine whether the scene already contains:

- MSAA.
- A native spatial post-process AA pass.
- Temporal AA or temporal upscaling.
- Native sharpening.
- Dynamic resolution or another resampling operation.

These observations govern the value of adding further spatial filtering.

A native antialiasing stage may already have removed information that sharpening cannot reconstruct.

### 10.4 SMAA 1x

SMAA 1x uses three conceptual stages.

```mermaid
flowchart TD
    A[Display-oriented edge signal] --> B[Edge detection]
    B --> C[Pattern search and weights]
    C --> D[Neighborhood blending]
    D --> E[Optional restrained CAS]
```

Jimenez et al. describe local contrast adaptation, morphological pattern classification and diagonal processing.

Reference: Jimenez et al., SMAA: Enhanced Subpixel Morphological Antialiasing, 2012, edge detection and pattern processing.

SMAA 1x can improve visible staircase patterns.

It cannot recreate spokes lost between samples or establish correct subpixel motion over consecutive frames.

The original implementation also makes a useful distinction between perceptually encoded edge detection and neighborhood blending. The official SMAA shader source documents those color-space assumptions.

### 10.5 CAS and local contrast

AMD's CAS documentation requires linear color input.

The original implementation further recommends sharpen-only use after tone mapping, operating on appropriate normalized linear values.

References:

- AMD, FidelityFX Contrast Adaptive Sharpening 1.2, accessed 2026, Color Space Conversion.
- AMD, Original CAS implementation, 2019–2021, integration notes.

This matters because display-linear values and encoded sRGB values are different inputs.

For an already tone-mapped sRGB scene, a valid candidate sequence is:

1. Decode to display-linear values when required.
2. Perform supported local filtering.
3. Encode appropriately for the destination.

Avoid decoding twice when the texture hardware has already performed the conversion.

A restrained depth-aware local contrast alternative could reduce enhancement across large geometric discontinuities.

Compare this directly with CAS. Stacking both is unlikely to be the best first design.

### 10.6 Debanding and dithering solve different problems

Debanding attempts to reduce existing false contours.

Dithering decorrelates quantization error when representing a higher-precision value at a lower output precision.

Dithering cannot reconstruct the gradient that existed before an earlier quantization operation.

A candidate debander should:

- Detect low-variance smooth regions.
- Reject strong edges and textured areas.
- Sample a small set of spatially separated neighbors.
- Require color similarity.
- Preserve local gradients.
- Avoid erasing distant road markings.

Tu et al. describe adaptive detection and filtering of banding artifacts in compressed imagery. Its transfer to real-time rendered gradients is plausible but requires validation.

References:

- Tu et al., Adaptive Debanding Filter, IEEE Signal Processing Letters, 2020, adaptive banding detection and filtering.
- libplacebo, Options documentation, accessed 2026, Debanding and Dithering.

For a verified 8-bit output conversion, a bounded dither on the order of one quantization interval is a reasonable starting hypothesis.

Prefer a stable spatial pattern in the initial experiment.

Temporal blue-noise sequences can improve sampling over time, but moving regions may receive little temporal averaging.

Reference: NVIDIA, Rendering in Real Time with Spatiotemporal Blue Noise Textures, Part 1, 2021, motion and temporal accumulation.

Check whether the native output path already dithers.

### 10.7 Pass ordering and fusion

A plausible HDR finishing sequence is:

```mermaid
flowchart TD
    A[Scene-linear lighting] --> B[View transform]
    B --> C[Display-oriented grading]
    C --> D[Optional AA]
    D --> E[Linear-domain sharpening]
    E --> F[Final encoding and dither]
```

The grading location must match each LUT's declared input and output domain.

Pointwise operations such as exposure, color matrices and a compatible output transform are good fusion candidates.

Neighborhood operations require more care.

For example, fusing a transform and CAS is only mathematically equivalent to separate passes if the same transform is applied to every neighborhood sample required by CAS.

Recomputing an expensive transform five or nine times per pixel can cost more than writing an intermediate image.

Applying CAS before a nonlinear transform changes the result.

Benchmark both alternatives.

### 10.8 Resource and experiment specification

| Item | Proposed starting point |
| --- | --- |
| CAS | Planned #5 implementation, sharpen-only, conservative strength |
| SMAA | Full-resolution edges RG8, blend weights RGBA8, lookup resources |
| Debanding | One restricted iteration with strong edge rejection |
| Dither | Final verified quantization stage only |
| Persistent storage | Small lookup resources where licensed and applicable |
| Synchronization | Separate edge, weight and neighborhood stages |
| First experiment | Stock versus V1 CAS versus CAS disabled |
| Continue when | Clearer detail or smoother gradients without increased shimmer and edge blur |
| Stop when | Native AA is preferable, fine geometry disappears or additional sharpening amplifies aliasing |

The highest-value targets are moving spokes, chain-link fences, road paint, foliage, sky gradients and fog.

A still image is inadequate for this decision.

---

## 11. Technical brief #17: Exposure, bloom and atmospheric depth

[Issue #17](https://github.com/Aristotelesqc/rtZwift/issues/17)

### 11.1 Research conclusion

The color-domain investigation belongs in #3 even if every optional photographic effect is ultimately rejected.

It can change the interpretation of the planned AgX/ACES stage in #5.

This makes #17's first observation more urgent than its overall optional-effect ranking suggests.

### 11.2 Two distinct pipelines

Pipeline A: Confirmed scene-linear HDR

```mermaid
flowchart TD
    A[Scene-linear HDR] --> B[Lighting and occlusion]
    B --> C[Optional atmosphere]
    C --> D[Metering and exposure]
    D --> E[Optional bloom]
    E --> F[AgX or ACES view transform]
    F --> G[Display-domain finishing]
    G --> H[Output encoding]
```

Pipeline B: Already tone-mapped LDR

```mermaid
flowchart TD
    A[Known display-referred image] --> B[Decode when required]
    B --> C[Optional restrained adjustment]
    C --> D[Defect-specific filtering]
    D --> E[Encode when required]
    B --> F[Identity control]
```

Figure 3. Alternative processing domains. The actual interception point determines which pipeline is technically defensible.

If #3 discovers only tone-mapped LDR, applying a second full view transform could produce a visually attractive stylization, but it should not be described as recovering HDR.

That result would create an issue for the original #5 requirement. Document it explicitly and seek an owner decision through the appropriate architecture process. Do not silently redefine #5.

### 11.3 AgX, ACES and LUTs

AgX is a view-transform approach designed to manage scene dynamic range and highly exposed colors.

ACES output transforms distinguish the rendering transformation from display encoding. ACES 2 also has an explicitly defined rendering architecture and color-space requirements.

References:

- Blender Foundation, Color Management, Blender 4.5 LTS Manual, 2025, View Transform and AgX.
- ACES Project, Output Transforms, ACES 2 documentation, accessed 2026, What Is an Output Transform? and Rendering Transform Structure.

Avoid confusing a short filmic curve fitted to an ACES-like appearance with implementation of the complete ACES output transform.

A LUT must have a declared domain, gamut, transfer function and interpolation policy.

For 3D LUTs:

$$
M_{\mathrm{LUT}}=L^3b
$$

A $33^3$ RGBA16F LUT occupies approximately 0.27 MiB. A $65^3$ equivalent occupies approximately 2.10 MiB.

Their storage is modest. Sampling and color-domain errors can still be significant.

A bounded display-oriented LUT that clips scene-linear highlights before the intended view transform is an incorrect integration.

### 11.4 Robust exposure

Only investigate automatic exposure when the existing pipeline does not already provide adequate adaptation.

A candidate meter:

1. Downsample or sparsely sample scene luminance.
2. Convert luminance to logarithmic units.
3. Populate a bounded histogram.
4. Reject extreme tails and unreliable samples.
5. Estimate a representative luminance.
6. Limit exposure displacement and rate of change.

$$
\ell=\log_2(\max(Y,\epsilon))
$$

$$
EV_{\mathrm{target}}=
\log_2\left(\frac{Y_{\mathrm{reference}}}{Y_{\mathrm{metered}}}\right)
$$

Use frame-time-independent adaptation:

$$
EV_{t+\Delta t}=EV_t+
\left(1-e^{-\Delta t/\tau}\right)
(EV_{\mathrm{target}}-EV_t)
$$

Clamp the permitted change independently of the time constant if necessary.

The reference luminance is a design parameter. Its physically meaningful interpretation depends on whether the engine exposes calibrated scene values.

Epic's documentation is particularly useful because it describes histogram percentile selection and pre-exposure applied to scene color before later processing.

Reference: Epic Games, Auto Exposure in Unreal Engine, accessed 2026, Histogram Metering, Pre-Exposure and Adaptation.

#### Tunnel-exit test

Repeatedly compare:

- Fixed exposure.
- Robust histogram without temporal adjustment.
- Slowly adapting exposure.
- Native exposure alone.

Measure overshoot, return time, highlight clipping and changes to surrounding midtones.

An automatic exposure system that pumps whenever the camera crosses tree cover should be rejected.

### 11.5 Bloom

The preferred HDR experiment uses a filtered downsample chain and progressive upsampling.

```mermaid
flowchart TD
    A[HDR scene] --> B[Filtered half resolution]
    B --> C[Quarter resolution]
    C --> D[Lower resolutions]
    D --> E[Progressive reconstruction]
    E --> F[Bounded HDR composite]
    F --> G[View transform]
```

Poor downsampling can produce pulsing when individual highlights move between pixel centers.

Reference: Physically Based Bloom, LearnOpenGL, 2022, downsampling, progressive upsampling and Karis averaging, drawing on Jimenez's 2014 Call of Duty presentation.

For Neokyo, examine whether bloom preserves the apparent contrast between neon sources and dark surroundings.

Visible hazards include:

- A bright haze that flattens night scenes.
- Bloom generated by ordinary white road paint.
- Double bloom from already processed light sources.
- Pulsing as a bright sign approaches a screen edge.
- Highlight desaturation after a second tone mapping operation.

For an LDR input, brightness alone does not reliably identify emission.

Prefer stock rendering unless a specific, supported source treatment demonstrates a worthwhile improvement.

### 11.6 Fog and aerial perspective

A simple homogeneous atmospheric approximation is:

$$
T(d)=e^{-\sigma d}
$$

$$
C_{\mathrm{out}}=
T(d)C_{\mathrm{scene}}+
(1-T(d))C_{\mathrm{fog}}
$$

Where:

- $d$ is distance along the viewing ray.
- $\sigma$ is extinction per scene-distance unit.
- $C_{\mathrm{fog}}$ represents an approximate in-scattered color.

Positive view-space axial depth and actual ray distance differ away from the center of the screen.

A height-dependent atmosphere additionally requires stable world coordinates, a height reference and appropriate environmental information.

Hillaire's production atmospheric model demonstrates how physical aerial perspective depends on scattering information and atmospheric representations beyond a simple scene-depth blend.

Reference: Hillaire, A Scalable and Production Ready Sky and Atmosphere Rendering Technique, 2020, aerial perspective and transmittance.

Adding a second atmosphere over native weather can destroy the intended contrast and visibility.

Suppress the effect on uncertain sky, transparency, world scale or weather conditions. Do not alter competitive visibility or obscure useful scene cues.

### 11.7 Resource and experiment specification

| Component | Resource requirements | Starting recommendation |
| --- | --- | --- |
| Histogram | Small histogram buffer, reduced-resolution luminance | Diagnostics first |
| Exposure | Persistent scalar or small adaptation buffer | Fixed exposure |
| Bloom | Half-resolution and smaller floating-point chain | Disabled |
| Distance fog | Depth and color, possible composite fusion | Disabled |
| Height fog | World-space position and atmospheric parameters | Deferred |
| LUT | Small 3D texture with verified domain | Follow #5 |
| Synchronization | Histogram completion before reduction, separate bloom levels | No synchronous CPU readback |

Continue only when a single optional treatment produces a repeatable improvement over native processing and the #5 reference.

---

## 12. OpenGL implementation and licensing considerations

### 12.1 Portability from engine-integrated techniques

The issue references include methods designed for DirectX, Vulkan and conventional deferred renderers.

The transferable component is usually the algorithm. The surrounding assumptions require independent verification.

| Engine feature | Native OpenGL route | Core version or extension | Proxy limitation |
| --- | --- | --- | --- |
| Off-screen pass | FBO and fragment shader | GL 3.0 / ARB_framebuffer_object | Legal scene access and restoration |
| Timer queries | GL_TIME_ELAPSED, timestamp queries | GL 3.3 / ARB_timer_query | Active application queries and delayed availability |
| Multisample texture access | sampler2DMS, texelFetch | GL 3.2 / ARB_texture_multisample | Attachment must be sampleable or transferred |
| Compute processing | GLSL compute shader | GL 4.3 / ARB_compute_shader | Dispatch and synchronization overhead |
| Writable images | Image load/store | GL 4.2 / ARB_shader_image_load_store | Explicit visibility dependencies |
| Histograms and queues | SSBOs and atomics | GL 4.3 / ARB_shader_storage_buffer_object | Contention and buffer restoration |
| Program interface inspection | Program resource queries | GL 4.3 / ARB_program_interface_query | Names and types do not establish semantics |
| Clip control | glClipControl state | GL 4.5 / ARB_clip_control | Existing convention must be preserved |
| Subgroup optimizations | Optional subgroup facilities | KHR_shader_subgroup or suitable extensions | Availability and subgroup characteristics vary |

The advertised Compatibility context remains a hypothesis until #2 and #3 confirm it.

For supported paths, start with the smallest suitable capability set. A compute implementation should be justified by measured benefits over a straightforward fragment implementation.

Microsoft HLSL wave operations or a vendor-specific single-pass downsampler cannot be assumed to translate into equivalent portable GLSL performance.

### 12.2 Synchronization rules

For ordinary ordered rendering into separate framebuffer images followed by later texture sampling, use the defined OpenGL ordering and avoid overlapping feedback.

For shader image and storage writes, use the barrier appropriate to the subsequent consumer.

Examples include:

- GL_TEXTURE_FETCH_BARRIER_BIT before sampling prior shader image writes.
- GL_SHADER_IMAGE_ACCESS_BARRIER_BIT before dependent image operations.
- GL_SHADER_STORAGE_BARRIER_BIT before dependent SSBO access.
- GL_COMMAND_BARRIER_BIT where GPU-written data becomes an indirect command.

A workgroup barrier cannot synchronize unrelated workgroups in a dispatch.

Use separate dispatches for globally dependent reduction levels unless the chosen algorithm demonstrably provides valid synchronization.

Reference: Khronos, OpenGL 4.3 Specification, 2013, Shader Memory Access Synchronization.

### 12.3 Licensing and resource audit

The project is AGPL-3.0-only. Algorithmic inspiration and redistribution of an implementation are separate questions.

No third-party component is proposed for automatic inclusion by this report.

| Resource inspected | Finding | Recommendation |
| --- | --- | --- |
| AMD CAS source and license | MIT-style permissive grant | Independent GLSL implementation or separately reviewed reuse with notices |
| SMAA source license | Permissive grant with explicit binary-distribution clarification | Preserve notices in source and attribution records |
| SMAA AreaTex | Explicit permissive header inspected | Verify exact packaged representation and provenance |
| SMAA SearchTex | Explicit permissive header inspected | Same separate resource review |
| XeGTAO | MIT license declared for implementation | Review specific files and external resources separately |
| ACES core transforms | Apache-2.0 | Review attribution, modifications and applicable notices before reuse |
| AgX configuration | Configuration inspected, including referenced contrast LUT | Redistribution permission was not established for this exact snapshot |
| AgX contrast LUT | Numerical data inspected separately | Do not bundle until provenance and license are verified |
| Commercial shader suites | Public descriptions and visible capabilities | Technical comparison only |
| qUINT and other ReShade modules | Excluded by owner direction | No module integration |
| Blue-noise textures | No particular asset selected | Generate independently or review the exact asset |
| Artistic .cube LUTs | No particular source selected | Prefer original, project-owned presets |

The AgX finding is an unresolved licensing question for the particular resources inspected. It is not a general conclusion that all AgX implementations or assets lack redistribution permission.

For an approved import, maintain a record containing the exact revision, selected files, authors, copyright, license, modifications, required notices and separate treatment of generated or bundled resources.

A paper's supplementary source and its illustrative assets can have different terms.

---

## 13. Reproducible 4K cost model

### 13.1 Resolution conventions

All resolution factors below apply per axis.

| Scale | Dimensions | Pixels | Fraction of 4K |
| --- | --- | --- | --- |
| Full | 3840 × 2160 | 8,294,400 | 100% |
| Half | 1920 × 1080 | 2,073,600 | 25% |
| Quarter | 960 × 540 | 518,400 | 6.25% |

$$
N(s)=\lfloor Ws\rfloor\lfloor Hs\rfloor
$$

A half-resolution effect processes one quarter of the pixels. The complete pipeline generally saves less than 75% because capture, reconstruction and final composition may still operate at full resolution.

### 13.2 Texture allocation

For an uncompressed image:

$$
M_{\mathrm{MiB}}=
\frac{N b m}{2^{20}}
$$

Where $b$ is bytes per pixel and $m$ is the sample count.

| Format | Bytes/pixel | Full MiB | Half MiB | Quarter MiB |
| --- | --- | --- | --- | --- |
| R8 | 1 | 7.91 | 1.98 | 0.49 |
| R16F, RG8 | 2 | 15.82 | 3.96 | 0.99 |
| R32F, RG16F, RGBA8 | 4 | 31.64 | 7.91 | 1.98 |
| RG32F, RGBA16F | 8 | 63.28 | 15.82 | 3.96 |
| RGBA32F | 16 | 126.56 | 31.64 | 7.91 |

These figures exclude alignment, driver allocation overhead, compression metadata and hidden application-owned resources.

A four-sample, 32-bit depth image at 4K represents approximately 126.56 MiB of nominal sample storage.

### 13.3 Mip chains

For conventional floor-sized mipmaps:

$$
N_{\mathrm{chain}}=
\sum_{i=0}^{L-1}
\max(1,\lfloor W/2^i\rfloor)
\max(1,\lfloor H/2^i\rfloor)
$$

For a sufficiently large image, the usual approximation is:

$$
N_{\mathrm{chain}}\approx\frac43N
$$

| Starting resolution | Levels | Total texels | R32F chain | Additional storage beyond base |
| --- | --- | --- | --- | --- |
| Full | 12 | 11,059,055 | 42.19 MiB | 10.55 MiB |
| Half | 11 | 2,764,655 | 10.55 MiB | 2.64 MiB |
| Quarter | 10 | 691,055 | 2.64 MiB | 0.66 MiB |

A full RG32F min/max hierarchy doubles the chain storage.

These are allocation calculations. Conservative reductions must still cover any odd-sized border texels.

### 13.4 Representative additional resource sets

These are illustrative allocations rather than a proposed mandatory resource layout.

| Resource set | Calculation | Nominal allocation |
| --- | --- | --- |
| Full-resolution scene copy | One RGBA16F | 63.28 MiB |
| Full-resolution geometric depth and normals | Two four-byte images | 63.28 MiB |
| Half-resolution AO ping-pong | Two R16F | 7.91 MiB |
| Half-resolution GI ping-pong | Two RGBA16F | 31.64 MiB |
| Additional full depth mip levels | R32F, base already available | 10.55 MiB |
| SMAA edges and weights | RG8 + RGBA8, full | 47.46 MiB |
| Half and quarter bloom buffers | RGBA16F | 19.78 MiB |
| Half-resolution motion | One RG16F | 7.91 MiB |

The memory footprint depends on resource lifetimes. Reuse compatible intermediate buffers where their lifetimes do not overlap.

The existing #4 preference for a simple pass structure remains appropriate.

### 13.5 Temporal history example

An illustrative half-resolution history generation:

| Resource | Bytes/pixel |
| --- | --- |
| Radiance RGBA16F | 8 |
| Luminance moments RG16F | 4 |
| Linear depth R32F | 4 |
| Normal RG16_SNORM | 4 |
| Confidence/history length RG8 | 2 |
| Total | 22 |

At half resolution:

$$
2,073,600\times22/2^{20}=43.51\ \mathrm{MiB}
$$

Two complete generations require approximately 87.01 MiB.

At full resolution the corresponding allocation is approximately 348.05 MiB.

This excludes velocity estimation, transient filtering and scene capture.

### 13.6 Texture-access and traffic model

For a pass that reads $k_i$ texels of format $b_i$ and writes $q_j$ texels of format $b_j$:

$$
B_{\mathrm{logical}}=
N\left(\sum_i k_i b_i+\sum_j q_j b_j\right)
$$

At 60 Hz:

$$
BW_{\mathrm{logical}}=
\frac{60B_{\mathrm{logical}}}{10^9}
$$

The following table uses decimal GB/s and binary MiB/frame.

| Illustrative operation | Logical bytes/output pixel | MiB/frame | GB/s at 60 Hz |
| --- | --- | --- | --- |
| Full RGBA8 read and write | 8 | 63.28 | 3.98 |
| Full RGBA16F read and write | 16 | 126.56 | 7.96 |
| Full five-tap depth normals, 4-byte output | 24 | 189.84 | 11.94 |
| Full nine-tap depth normals, 4-byte output | 40 | 316.41 | 19.91 |
| Half AO, 12 depth taps, center depth and normal, R16F output | 58 | 114.70 | 7.22 |
| Full bilateral composition, four guided half-resolution taps¹ | 64 | 506.25 | 31.85 |
| Full five-tap RGBA16F sharpen and write | 48 | 379.69 | 23.89 |
| Full nine-tap RGBA16F sharpen and write | 80 | 632.81 | 39.81 |
| Half GI, four rays × ten scalar depth probes² | 160 | 316.41 | 19.91 |
| Two half-resolution 5 × 5 À-Trous iterations³ | 816 | 1,613.67 | 101.52 |
| Two half-resolution nine-tap guided iterations³ | 304 | 601.17 | 37.82 |
| Half temporal history read and write | 44 | 87.01 | 5.47 |

1. Assumes four samples with 10 bytes of AO and guides each, eight bytes of full-resolution guides, and an eight-byte scene read and output write.
2. Depth traffic only. Hit colors, normals, sampling data and output are additional.
3. Assumes 16 bytes per guided sample and eight bytes per radiance output per iteration.

These are logical shader accesses. They should not be confused with measured physical DRAM traffic.

For example, two half-resolution À-Trous iterations under an idealized once-per-image streaming model would transfer approximately 94.92 MiB/frame, versus 1,613.67 MiB/frame when counting every requested neighborhood texel.

The difference illustrates why spatial locality, cache utilization and workgroup reuse matter so much.

### 13.7 Why bandwidth cannot predict milliseconds

A pass may be limited by:

- Memory bandwidth.
- Texture-unit throughput.
- Arithmetic.
- Register pressure and occupancy.
- Dependent texture reads.
- Branch divergence.
- Cache misses.
- Pipeline transitions.
- Synchronization and resource hazards.
- Work already occupying the GPU.

An ordinary texture fetch may hit a cache. A poorly coherent ray may require multiple memory transactions.

A bilinear texture instruction can access several underlying texels. It is not equivalent to one guaranteed external-memory read.

Compute and raster work may overlap internally, and timers at pipeline boundaries may include effects from preceding work.

Use the model to identify cost-sensitive designs and explain measurements. Do not divide the table by a GPU's advertised bandwidth and present the result as expected frame time.

### 13.8 Published performance evidence

| Source | Hardware | Resolution | Published result | Transfer limitation |
| --- | --- | --- | --- | --- |
| Jimenez et al., 2016 | PlayStation 4 | 1920 × 1080 | Approximately 0.5 ms GTAO | Engine-integrated spatiotemporal strategy |
| Intel XeGTAO | RTX 3070 | 3840 × 2160 | Approximately 1.4 ms, full-resolution high preset | DX12 implementation and different surrounding pipeline |
| Intel XeGTAO | RTX 2060 | 1920 × 1080 | Approximately 0.56 ms, high preset | Different implementation and workload |
| McGuire and Mara, 2014 | GeForce 650M | 1920 × 1080 | 2 ms example water reflection | Specific historic scene and reflection workload |
| Pikulsky, 2026 | RX 7800 XT | 1920 × 1080 | 2.27–3.93 ms, initial two-iteration SVGF configurations | Path-traced input and different reconstruction requirements |
| Pikulsky, 2026 | RTX 2080 Super | 1920 × 1080 | 2.68–3.98 ms, corresponding configurations | Same limitation |

Sources: Jimenez et al., Figure 1, Intel XeGTAO Introduction, McGuire and Mara Figure 1, Pikulsky Tables 1–3.

These examples establish feasibility on particular workloads. They do not supply a reliable additive forecast for rtZwift.

### 13.9 Remaining frame budget

At exactly 60 Hz:

$$
T_{\mathrm{frame}}=\frac{1000}{60}=16.6667\ \mathrm{ms}
$$

For a simplified additive model:

$$
T_{\mathrm{available}}=16.6667-T_{\mathrm{base}}
$$

| Base GPU time | Remaining nominal time | Margin after 5 ms V1 | Margin after 8 ms full | Margin after 9 ms full |
| --- | --- | --- | --- | --- |
| 8 ms | 8.67 ms | +3.67 ms | +0.67 ms | −0.33 ms |
| 12 ms | 4.67 ms | −0.33 ms | −3.33 ms | −4.33 ms |
| 15 ms | 1.67 ms | −3.33 ms | −6.33 ms | −7.33 ms |

The nominal base GPU ceilings are:

- 11.67 ms for a 5 ms injected pipeline.
- 8.67 ms for an 8 ms injected pipeline.
- 7.67 ms for a 9 ms injected pipeline.

These ceilings leave no safety margin.

A base game averaging 8 ms may regularly exceed that value. A base game averaging 12 ms may occasionally leave enough time for V1, but it cannot sustain a cumulative 5 ms addition under the simple additive model.

The complete decision requires the distribution of total frame times and presentation behavior.

### 13.10 Budgeting rule

For a candidate effect $E$:

$$
T_{\mathrm{reference}}+T_E
\leq
\min(T_{\mathrm{milestone}},T_{\mathrm{available}}-T_{\mathrm{reserve}})
$$

The reserve should come from observed timing variation, application behavior and the desired reliability.

Do not add independently calculated p99 values and identify the sum as the p99 of the complete pipeline. Measure the complete pipeline on the same frames.

CPU-bound pelotons can obscure GPU overhead in average FPS. They do not establish that the same effects are affordable in GPU-bound scenes.

---

## 14. Motion-based comparison protocol

### 14.1 Objective

Determine whether an effect improves the moving image at the actual rendering resolution while maintaining native behavior, HUD integrity, frame pacing and the applicable GPU budget.

Every proposed visual improvement should have a corresponding failure test.

### 14.2 Test configurations

| ID | Configuration | Purpose |
| --- | --- | --- |
| A | Stock, proxy absent | Native reference |
| B | Proxy present, disabled | Forwarding overhead and parity |
| C | Diagnostics enabled, no visual passes | Instrumentation overhead |
| D | Verified identity injection | Scene transfer and state-isolation cost |
| E | Reference #5 pipeline | V1 visual and performance baseline |
| F | Reference #6 spatial pipeline | GI and denoising baseline |
| G | Reference plus one changed variable | Candidate evaluation |
| H | Previous winning configuration with candidate removed | Confirm actual incremental value |

Before #5 or #6 exists, use the most advanced independently verified pipeline available and label its exact contents.

Do not use a hypothetical V1 result as a measured baseline.

### 14.3 Test scenarios

| Scenario | Primary visual concerns |
| --- | --- |
| Watopia daytime | Road contact, trees, buildings, bright highlights |
| Watopia dense shade or jungle | Black crushing, foliage shimmer, duplicate occlusion |
| Long road with painted markings | False relief, contrast ringing, texture swimming |
| Water and shorelines | Water depth, SSR classification and edge stability |
| Neokyo night | Neon contrast, saturation, bloom, false reflections |
| Tunnel entry and exit | Exposure pumping, history rejection and clipping |
| Dense group | Ghosting, wheel halos, temporal instability and frame pacing |
| Camera rotation | Screen-edge visibility, reprojection and disocclusion |
| Menus and pause overlays | HUD contamination and inappropriate injection |
| World changes | Resource and history invalidation |
| Resize and display-mode changes | Resource lifecycle and stale attachments |

### 14.4 Proposed run structure

The following is a reproducibility proposal, not an additional project acceptance requirement.

1. Record the exact proxy revision, shader revision and relevant static settings.
2. Record public GPU model, driver version, resolution and observed rendering configuration without identifying the machine.
3. Warm the application and shaders for at least 60 seconds after entering the intended scene.
4. Discard initial shader compilation, allocation and loading intervals from steady-state statistics. Report them separately.
5. Record at least three 60-second runs per principal scene and configuration.
6. Alternate or randomize candidate order where practical.
7. Repeat borderline comparisons with five or more runs.
8. Validate the final combined configuration in a longer uninterrupted ride.
9. Repeat A/B or B/A comparisons where the visual difference is uncertain.

At 60 Hz, three 60-second runs represent approximately 10,800 presented frames when the target is sustained.

Treat individual runs as meaningful experimental units. Consecutive frames are correlated and cannot be treated as thousands of independent reproductions.

### 14.5 GPU timing

Use a ring of timer queries.

```text
begin frame:
    inspect older query slots

    if completed results are available:
        retrieve them without blocking

    if a safe unused slot exists:
        issue timers for this frame
    otherwise:
        record missing timing coverage

render:
    measure individual passes
    measure complete injected work separately

end frame:
    associate measurements with anonymous frame generation
```

Use GL_TIME_ELAPSED for individual non-overlapping measurements where compatible with the active application.

Use timestamp pairs or separate measurement runs for cumulative timings. Do not nest incompatible elapsed-time queries.

Check availability before reading. Never overwrite a pending query simply because a fixed number of frames has elapsed.

Avoid glFinish, synchronous image readback and render-thread logging during normal profiling.

Khronos explicitly discusses GPU pipelining, variance, timer precision and the possibility that elapsed-time and timestamp measurements use different internal clocks.

Reference: Khronos, ARB_timer_query, approved 2010, revised 2014, Issues 8 and 11 and query result retrieval.

Measure the profiler's own overhead by comparing runs with timing disabled and enabled.

### 14.6 End-to-end presentation measurements

Record separately:

- GPU time per pass.
- Cumulative injected GPU time.
- Application frame interval.
- Displayed frame interval where observable.
- Presentation mode and refresh rate.
- Missing or discarded frames.
- CPU-side timing around relevant proxy operations.
- Timing coverage and unavailable samples.

PresentMon is a useful independent Windows reference if separately available and authorized for qualification. It does not need to become a runtime dependency.

Its documentation identifies reduced instrumentation for some OpenGL presentation paths, including limitations in CPU timing and derived latency metrics.

Reference: Intel, PresentMon, Analyzing OpenGL and Vulkan Applications, accessed 2026.

A swap interval near 16.67 ms can indicate a presentation cap while the GPU is idle for much of the interval. It can also conceal impending saturation.

### 14.7 Required statistical reporting

For each run and configuration, report:

| Metric | Purpose |
| --- | --- |
| p50 frame time | Typical performance |
| p95 frame time | Frequent slow frames |
| p99 frame time | Tail behavior |
| Maximum frame time | Severe isolated events |
| Percentage above 16.67 ms | Nominal budget violations |
| Percentage above 33.33 ms | Severe missed-refresh behavior |
| Consecutive slow-frame runs | Visible stutter |
| GPU p50/p95/p99 per pass | Cost distribution |
| Cumulative GPU distribution | Milestone qualification |
| Injection coverage | Frequency of successful interception |
| Unexpected bypasses | Detection instability |

Report display refresh cadence separately from the nominal 16.67 ms threshold. Actual 59.94 Hz displays, timing precision and scheduling jitter require contextual interpretation.

Do not hide periodic missed refreshes behind average FPS.

### 14.8 Temporal stability measurements

#### Static and reprojected regions

Where static correspondence is validated, calculate:

$$
E_t(x)=
|Y_t(x)-Y_{t-1}(W(x))|
$$

Where $W$ reprojects the current pixel into the previous frame.

Compare robust distributions of this residual across references and candidates.

Exclude genuine illumination changes and invalid correspondence from this metric.

#### Additional tests

| Defect | Measurement |
| --- | --- |
| Shimmer | Temporal variance of stable regions and high-frequency edge variation |
| Ghosting | Residual trails after a moving silhouette leaves a region |
| Halos | Overshoot or undershoot profiles across foreground/background edges |
| False relief | Shading response around painted or baked-lighting transitions |
| Lost detail | Edge contrast and persistence of thin structures |
| Banding | False contour density in independently identified smooth regions |
| Exposure pumping | Luminance and exposure trajectories across transitions |
| Reflection failure | False-positive surface area, hit confidence and screen-edge discontinuities |
| HUD corruption | Protected-region comparison, draw-order verification and state checks |

Lower temporal variance alone is insufficient. An excessively blurred image can score very well on a flicker metric.

Where practical, use blind randomized motion comparisons at normal viewing distance and playback speed. Include a preference for the untouched image and a no-visible-difference response.

### 14.9 Scene synchronization and bias

Two native rides can differ because of:

- Camera position and trajectory.
- Lighting and weather.
- Group size.
- Visible objects.
- Animation phase.
- Background loading.
- Application and driver scheduling.

A candidate run with fewer visible objects may appear faster for unrelated reasons.

Mitigate this by alternating configurations, matching comparable route segments, repeating runs and reporting the observed differences between scenes.

Where safely possible, an rtZwift-owned diagnostic may evaluate two spatial variants against the same current scene inputs. This improves visual comparison but changes the GPU workload. Do not use simultaneous A/B execution as a standalone performance estimate.

Synthetic test scenes provide exact repeatability for reconstruction, ray intersection and temporal failure modes. They complement native qualification.

### 14.10 Privacy and failure handling

- Retain anonymous frame counters and aggregated measurements.
- Do not retain rider identities, personal telemetry, local paths or persistent machine identifiers.
- Avoid raw uniform dumps and arbitrary application resource capture.
- Use proxy-owned synthetic data when exact diagnostic images are required.
- Prepare any required #5 or #6 visual evidence with protected content fully scrubbed.
- Document missed samples, incomplete instrumentation and ambiguous observations.
- Verify enabled = false, invalid shader recovery, invalid configuration behavior and removal rollback.
- Never accept a visual improvement that compromises the HUD or clean passthrough.

For #4, retain the original hot-reload acceptance requirement, including the expected update interval and preservation of the last valid program on deliberate shader failure.

---

## 15. Recommended design under constrained GPU time

### 15.1 Minimal useful rendering architecture

```mermaid
flowchart TD
    A[Recognized pre-HUD scene] --> B{Inputs verified?}
    B -->|No| C[Preserve original scene]
    B -->|Yes| D[Capture required inputs]
    D --> E{Depth reliable?}
    E -->|No| F[Optional color-only processing]
    E -->|Yes| G[Geometric reconstruction]
    G --> H[Short-range GTAO]
    H --> I[Optional spatial SSGI]
    I --> J[Color-domain appropriate composite]
    F --> J
    J --> K[Restore complete GL state]
    K --> L[Native HUD rendering]
    C --> L
```

Figure 4. Suggested experimental architecture. Optional components remain independently controllable and subject to the existing milestone requirements.

### 15.2 Candidate static configurations

| Configuration | Contents | Intended use |
| --- | --- | --- |
| Passthrough | No custom rendering | Unsupported inputs or insufficient budget |
| Color-only | One proven finishing treatment | Depth unavailable or very limited headroom |
| Grounding | Geometric normals, short-radius GTAO and required composition | Most promising constrained-depth experiment |
| V1 reference | Complete #5 requirements | Formal V1 qualification |
| GI reference | Complete #5 plus spatial #6 pipeline | Formal GI qualification |
| Temporal research | GI reference plus a verified reconstruction variant | Conditional investigation |

No dynamic mid-ride quality switching is proposed.

An unsupported or invalid input should trigger the appropriate safe bypass regardless of the selected preset. This is a correctness requirement, independent of performance adaptation.

### 15.3 What I would remove first

If a combined experimental pipeline exceeds its budget:

1. Remove additional atmosphere, bloom, relighting and reflections.
2. Remove optional textured or procedural detail.
3. Remove redundant sharpening or duplicate AA.
4. Remove temporal estimation if its benefit does not justify its cost.
5. Compare spatial GI against GTAO alone.
6. Reduce nonessential AO complexity while preserving contact stability.
7. Return to the original scene when no available configuration demonstrates an acceptable result.

Formal milestone qualification still requires measuring the complete specified pipeline.

### 15.4 What I would resist removing

- Reliable scene identification.
- Input validation.
- Correct depth interpretation.
- Geometric discontinuity handling.
- State restoration.
- Safe program replacement.
- Privacy controls.
- The ability to return to stock.

A visually impressive prototype that occasionally processes the HUD or corrupts the next frame is unsuitable for the intended use.

---

## 16. First three experiments after #2 and #3

### Experiment 1: Measure the minimum cost of intervention

Prerequisites

- Native passthrough qualification.
- Verified candidate pre-HUD boundary.
- Safe state guard.
- Basic asynchronous timing infrastructure.

Relative effort: Small to moderate.

Compare:

- Disabled proxy.
- Diagnostics only.
- Identity scene transfer.
- Identity transfer with the required color conversion.
- Depth acquisition and resolve where applicable.

Measure both the GPU cost and total frame-time effect.

Expected outcome: Establish how much of the apparent rendering budget remains after basic interoperability costs.

Stopping rule: If a correct identity path cannot preserve scene behavior and HUD integrity, stop effect development and resolve the architecture issue.

If the identity path consumes most available headroom, prioritize a more economical capture/composition path before adding lighting.

ADR implications: Interception predicate, framebuffer handling, MSAA strategy and significant pass-layout decisions.

### Experiment 2: Establish the geometric and GTAO reference

Prerequisites

- Validated depth direction and projection.
- Known resolution mapping.
- Basic debug views and GPU timings.
- Successful Experiment 1.

Relative effort: Moderate.

Compare:

1. Simple derivatives.
2. Five-tap geometric normals.
3. Nine-tap reconstruction.
4. Restricted bilateral smoothing.
5. Short-radius half-resolution GTAO.
6. Bilateral full-resolution reconstruction.

Use a synthetic thin-geometry scene and the representative native motion scenarios.

Evaluate a full-resolution AO diagnostic only if the required half-resolution implementation exhibits important reconstruction artifacts.

Expected outcome: Determine whether the most important geometric improvement comes from better normals, AO sampling or reconstruction.

Stopping rule: Drop optional smoothing and extra normal taps if motion quality does not improve. Investigate thin-surface visibility models only if the existing GTAO demonstrates the corresponding failure.

ADR implications: Reconstruction conventions and significant resource layout choices.

### Experiment 3: Establish the color and finishing reference

Prerequisites

- Verified color domain and destination encoding.
- Geometry reference from Experiment 2 where available.
- Reliable identity comparison.

Relative effort: Small to moderate for initial comparisons.

Compare:

1. Native scene.
2. Identity transformation.
3. Appropriate color transform alone.
4. CAS alone.
5. Color transform and CAS.
6. Optional LUT.
7. Individual defect-specific treatments where justified.

Use Watopia sunlight, foliage, sky gradients, road markings and Neokyo.

Expected outcome: Determine how much visual improvement can be obtained without additional ray traversal or temporal resources.

Stopping rule: Reject treatments that duplicate native processing, produce persistent halos or shimmer, or reduce neon and daylight readability.

If the only available input is already tone mapped, record the conflict with the intended AgX/ACES behavior explicitly.

ADR implications: Color-domain contract, output transformation and pass ordering.

### Why #12 is not one of the first three

A meaningful traversal comparison requires an actual ray workload.

After these experiments and the formal #5 reference, implement the minimal spatial SSGI baseline specified by #6.

Measure ray counts, traversal lengths and filtering costs.

That evidence determines whether the next investment should be DDA, a depth hierarchy, fewer rays, a better spatial filter or abandoning the additional GI configuration on constrained hardware.

---

## 17. Research decisions and unresolved gaps

| Track | Current recommendation | Observation that could change it |
| --- | --- | --- |
| #11 A | Investigate geometric reconstruction first | Reliable native normals or strong visible benefit from shading detail |
| #11 B | Outside current scope | Stable material-stage access and owner-approved ADR |
| #12 | Profile simple rays before hierarchy | Long average traversal or several profitable consumers |
| #13 | Spatial baseline first | Demonstrated flicker and reliable correspondence |
| #14 | Defer | Stable reflection mask, usable water depth and suitable color |
| #15 | Defer directional and local lighting | Verified light direction and defensible lighting separation |
| #16 | Investigate individual defects | Evidence that native AA and planned CAS already suffice |
| #17 | Investigate color semantics immediately, defer optional atmosphere | Genuine HDR and insufficient native exposure, bloom or weather processing |

### Source limitations

All requested project issues, their available discussion threads and the four specified dev documents were accessible through the GitHub connector.

Some originally linked external URLs could not be retrieved directly, including the older Activision PDF address, several Khronos wiki endpoints, the Arm guide and the atmospheric article linked in #17. Alternate primary publications, registry specifications or independent references were used where available.

The commercial sources supplied useful descriptions of their visible functionality. They did not establish independent performance measurements, detailed implementation equivalence or permission to reuse proprietary resources.

The largest evidence gap remains native Zwift rendering behavior.

---

## 18. Proposed GitHub comments

The following comments are drafts. None has been posted.

### Issue #3 — Frame anatomy

Please distinguish the presenting context from bootstrap contexts and record read/draw FBOs, attachment formats, sample counts, viewport, clip origin/range, depth direction, sRGB state and the ordering of native composition.

One important MSAA caveat: OpenGL permits an implementation-dependent depth resolve between the minimum and maximum samples. GL_NEAREST does not guarantee nearest-surface depth. Compare the ordinary blit with individual samples where accessible, especially around wheels and foliage.

Treat stencil transitions and NoesisGUI initialization as leads. Prove a prospective, once-per-frame interception predicate with a reversible scene-only tint, including menus, loading, camera changes and resize. Classify optional signals as verified, intermittent, ambiguous, absent in tested configurations or unobserved. Skip injection whenever recognition is uncertain.

### Issue #11 — Textured normals and parallax

I recommend separating geometric reconstruction, smoothing and invented microrelief into independent experiments. Compare a five-tap discontinuity-aware reconstruction against a nine-tap extrapolation variant before adding detail.

Preserve geometric normals for visibility, depth rejection and denoising. Test detail normals only through an actual shading consumer. Painted markings, baked shadows and moving highlights are particularly useful negative controls for luminance-derived height.

Mikkelsen's surface-gradient framework is promising when a credible height function and stable surface coordinates exist. True material-space POM remains outside the current post-process scope pending a demonstrated interface and separate owner-approved ADR.

### Issue #12 — Traversal and sampling

Establish the #6 spatial SSGI workload before choosing a hierarchy. Compare linear stepping, perspective-correct DDA and hierarchical traversal using identical rays and comparable hit quality.

A full-resolution R32F hierarchy adds approximately 10.55 MiB beyond its base and about 55.3 MB/frame of idealized build traffic. With four rays per half-resolution pixel, roughly 1.67 saved scalar depth reads per ray would offset that traffic under simplified assumptions. Actual break-even depends on caching, divergence, barriers and refinement.

Keep GTAO-specific depth filtering separate from conservative intersection bounds. Consider visibility bitmasks if thin bicycles and fences show excessive horizon-based occlusion.

### Issue #13 — Motion and denoising

Start with the required spatial À-Trous baseline and establish whether distracting flicker remains. Camera reprojection is a useful first temporal experiment for static scenery, but independently moving riders, wheels, limbs and vegetation require separate rejection or reliable object motion.

Original SVGF uses motion, depth, normals and mesh identifiers that an external proxy may lack. A 2026 JCGT study also shows substantial additional filtering cost during dynamic-camera disocclusion scenarios.

Measure persistent memory, correspondence failures, trails, flicker and complete GPU time. Reset history on cuts, context changes, resize, world transitions and invalid timing. Keep spatial-only operation available.

### Issue #14 — Selective reflections

The first experiment should visualize material eligibility without tracing reflections. Verify whether water actually contributes usable surface depth and whether reflective surfaces can be distinguished from ordinary asphalt, clothing, tires and vegetation.

AMD's SSSR reference assumes roughness, motion, HDR direct lighting and environment fallback resources. Their absence changes the problem substantially.

If classification succeeds, compare one deterministic reflection ray on verified surfaces against stock. Preserve the original scene on uncertain materials, misses, screen edges and unsupported transparency. Stop if false gloss or double reflections persist.

### Issue #15 — Directional and localized relighting

Verify a stable directional light before implementing contact shadows. Compare its projected direction against existing shadows across camera rotation, direct sunlight, dense shade and night scenes.

A short contact ray is the most defensible first experiment. The main risk is multiplying existing direct, ambient and baked lighting together because the available scene color does not separate those components.

Keep GTAO as the geometric grounding reference. Defer localized relighting unless credible light positions, material information and a bounded composition strategy are available.

### Issue #16 — Image finishing

Begin with native AA and the planned #5 CAS reference. Compare CAS disabled, restrained CAS, debanding alone and optional SMAA 1x separately.

CAS expects an appropriate linear input. SMAA's edge-detection and neighborhood-blending stages have distinct color-space assumptions. Dithering belongs at a verified quantization stage, while debanding addresses contours already present.

Evaluate moving spokes, fences, road paint, foliage and smooth gradients. Measure the complete cost of pass fusion and separate intermediates. Reject additional sharpening or AA when native rendering preserves more detail in motion.

### Issue #17 — Exposure, bloom and atmosphere

Establish the scene color domain in #3 before choosing exposure or bloom. Floating-point storage and framebuffer sRGB state alone cannot establish scene-linear HDR.

For verified scene-linear color, compare fixed exposure with bounded histogram adaptation and test subtle multiscale bloom independently. For an already tone-mapped image, compare restrained display-referred adjustments against identity and explicitly document the implications for #5.

Use tunnels, alternating shade, Neokyo and native weather as negative controls. Reject pumping, duplicate bloom, washed-out neon and atmospheric effects that conflict with native visibility.

---

## 19. Final assessment

The render improvements most likely to justify their cost are those that use information the proxy can actually verify.

Geometric depth can support better contact grounding. A known color pipeline can support selective finishing. Screen-space indirect illumination can approximate some missing light transport, provided a spatially stable implementation fits inside the actual frame budget.

The literature gives substantially weaker support to reconstructing material identity, true surface displacement, moving-object correspondence or physically meaningful direct lighting from a finished color image alone.

My preferred constrained configuration would therefore begin with accurate geometric normals, short-range GTAO and one appropriate color composite. Every additional treatment would compete against that reference and against stock.

The investigation should remain willing to conclude that a particular GPU, scene or rendering configuration is better served by untouched passthrough.

The most consequential unknown is whether Zwift exposes a repeatable, genuinely pre-HUD scene boundary with correctly aligned color and usable depth at the target resolution.

The single measurement most likely to change this recommendation is the observed distribution of remaining GPU time at that verified boundary during representative 4K rides, including the cost of a correct identity capture and composite. That measurement would determine whether rtZwift has room for substantial indirect lighting, a modest geometric improvement, or no additional rendering at all.
