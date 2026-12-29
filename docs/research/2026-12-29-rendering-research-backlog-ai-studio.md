# Which rendering improvements can `rtZwift` sustain at 4K and 60 Hz?

> **Provenance.** Gemini Helium in Google AI Studio, 29 December 2026. The project owner
> supplied the model name. The research session did not disclose its exact version.
> Gemini reported using Google Search and a Python interpreter.
> [Companion research prompt](2026-12-28-rendering-research-backlog-prompt.md).
>
> **Scope.** Gemini could not access the repository, branches, PR #7, issues or comments.
> This assessment uses the supplied prompt and external literature. It contains no
> native Zwift measurements. It changes no ADR, issue status or project decision.
>
> **Editorial note.** This is an edited English edition of the supplied AI Studio response.
> Repeated passages have been consolidated, wide tables split and cross-references repaired.
> Recommendations are presented as hypotheses. The [review notes](2026-12-29-rendering-research-backlog-ai-studio-notes.md)
> preserve disputed figures, incomplete citations and questions for independent verification.
> The proposed GitHub comments remain drafts.

## Contents

- [0. Direct answers](#0-direct-answers)
- [1. Evidence and access](#1-evidence-and-access)
- [2. Decision summary](#2-decision-summary)
- [3. Input availability](#3-input-availability)
- [4. Frame anatomy](#4-frame-anatomy)
- [5. Technical briefs](#5-technical-briefs)
- [6. Cost model](#6-cost-model)
- [7. Motion tests](#7-motion-tests)
- [8. Experiments and handoff](#8-experiments-and-handoff)
- [9. Licenses and assets](#9-licenses-and-assets)
- [10. Decisive measurement](#10-decisive-measurement)

## 0. Direct answers

### What can improve the moving image with color and depth alone?

**Start by looking for a visible defect.** If the HUD boundary is uncertain, leave the image untouched. Once the boundary is reliable, compare each candidate with stock rendering in motion.

1. **Color alone — #16.** If gradients show banding, test one edge-protected debanding iteration and dithering at final quantization. Inspect skies, tunnel walls and fog. Check for grain, flicker and loss of fine detail.
2. **Reliable depth — #11 A.** Reconstruct geometric normals from neighboring samples. These normals support later lighting passes. They cannot recover authored material detail. Road paint and shadows are particularly poor height cues.
3. **Depth with usable projection and scale — #12.** Compare half-resolution ground-truth ambient occlusion (GTAO) and a finite-thickness visibility bitmask against native shading. Skip additional occlusion when it duplicates the existing effect.
4. **Verified scene-linear HDR — #17.** Compare a single tone transform and restrained glare. If the scene is already display-referred, preserve its existing highlight mapping. Consider only a mild grade or an unchanged image.

Defer material-level parallax, temporal reconstruction, reflections and relighting until their inputs are demonstrated. Test sharpening and antialiasing independently against existing filtering.

### Which observations would change the recommendation?

| Track | Missing evidence | Smallest useful comparison |
| --- | --- | --- |
| #11 | Depth precision, projection, material access | Inspect geometric normals across road paint, tree shadows and spokes. |
| #12 | Existing AO, depth direction and traversal cost | Compare simple stepping with a depth pyramid at matched quality, including construction. |
| #13 | Camera history, jitter and object velocities | Compare reprojection residuals on buildings, riders and wheels. |
| #14 | Surface masks, roughness and existing reflections | Inspect a classification mask on water, dry roads and wet-looking streets. |
| #15 | Per-frame light direction and existing shadows | Compare daylight, a hairpin, deep shade and neon lighting for conflicting shadows. |
| #16 | Native AA and visible quantization | Inspect 400% crops and moving footage with each filter enabled alone. |
| #17 | Color domain and upstream effects | Compare histograms and pass order in sunlight, at a tunnel exit and under neon. |

### What if the game leaves little GPU time?

The following are proposed experiment tiers. The timings are targets to test.

| Tier | Conditions | Candidate |
| --- | --- | --- |
| 0 — Passthrough | Uncertain scene boundary, unreliable inputs or roughly 15 ms already spent on the GPU | Preserve stock output. |
| 1 — Output only | Approximately 0.5–1.5 ms available for a measured experiment | Deband only where justified, dither at quantization and apply a tone transform only for verified HDR. |
| 2 — Spatial AO | Base GPU time around 11.5 ms or less, reliable depth and weak or absent native AO | Add geometric normals and half-resolution spatial AO. Exclude history, Hi-Z and SSGI from this first comparison. |

Even an 8 ms base frame leaves only 8.67 ms at 60 Hz. Avoid enabling every research track together.

## 1. Evidence and access

### 1.1 Repository access

AI Studio reported that its browser rejected the supplied GitHub URLs and that its search returned no matching repository results. It supplied no inspected commit SHA. These links identify the intended sources for the next review.

| Requested material | Missing evidence |
| --- | --- |
| [Repository](https://github.com/Aristotelesqc/rtZwift), `main`, `dev`, [PR #7](https://github.com/Aristotelesqc/rtZwift/pull/7) | Code and branch state |
| `AGENTS.md`, `README.md`, `docs/adr/README.md`, `docs/adr/0001-export-forwarding.md` | Rules, accepted decisions and implementation details |
| [Roadmap #1](https://github.com/Aristotelesqc/rtZwift/issues/1), [owner direction](https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8157759097), [triage](https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8165199373), [review](https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8193774566) | Priority and scope decisions |
| [#2](https://github.com/Aristotelesqc/rtZwift/issues/2), [#3](https://github.com/Aristotelesqc/rtZwift/issues/3), [engine observations](https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8165986468), [measurement recommendations](https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8193782129) | Native validation and frame structure |
| [#4](https://github.com/Aristotelesqc/rtZwift/issues/4), [#5](https://github.com/Aristotelesqc/rtZwift/issues/5), [#6](https://github.com/Aristotelesqc/rtZwift/issues/6) | Infrastructure, V1 acceptance and GI baseline |
| [#11](https://github.com/Aristotelesqc/rtZwift/issues/11) through [#17](https://github.com/Aristotelesqc/rtZwift/issues/17) | Individual briefs and acceptance criteria beyond the prompt |

### 1.2 Evidence categories

- **Prompt constraints.** Standalone Rust `opengl32.dll` proxy for `x86_64-pc-windows-msvc`, independent GLSL, untouched game files, pre-HUD rendering, RAII state restoration, kill-switch and last valid program or passthrough. The prompt gives 5 ms for V1 and 8–9 ms including GI and denoising.
- **Literature.** The linked papers, specifications and public implementations provide algorithm references. Check their underlying assumptions before transferring results to a proxy.
- **Reported benchmarks.** Section 6.5 preserves the hardware and resolution supplied where known. No reported timing establishes performance in Zwift.
- **Analytical estimates.** Storage and traffic calculations use stated formats and sample counts. Actual allocation and memory traffic require measurement.
- **Community leads.** The source describes public reports from 2019 through January 2026 about Compatibility contexts, NoesisGUI, heavier Neokyo scenes and graphics profiles. It gives no direct forum-post links. Investigate `gSSAO`, `gFXAA`, `gSunRays`, `gBloom`, `gVignette`, `gHeadlight`, `gHeadlightShadows`, `gCloudShadows` and `gSimpleReflections` as possible signs of overlapping native work.
- **Session-specific observations.** The prompt describes a customized ReShade session. Verify the reported OpenGL 4.6 Compatibility profile, negative-one-to-one clip range, startup resizing and UI transitions on a clean baseline.

## 2. Decision summary

### 2.1 Proposed order of investigation

The ranking assumes pre-HUD color and potentially reliable depth. It expresses Gemini’s judgment about the first experiments. No priority label or V1 commitment follows from it.

| Rank | Candidate | Expected benefit in motion | What would change the ranking |
| --- | --- | --- | --- |
| 1 | #16 — Debanding and dithering | Cleaner sky and tunnel gradients | Skip debanding if native output is already smooth. Evaluate SMAA separately if edges break up. |
| 2 | #11 A — Geometric normals | Better inputs for AO and filtering | Prefer reliable native normals. Drop the depth branch if reconstruction is unstable. |
| 3 | #17 — Exposure, bloom and atmosphere | Potentially substantial for linear HDR | Promote a single color transform if HDR is verified. Defer exposure and fog if native processing overlaps. |
| 4 | #12 — Simple AO before shared traversal | Contact grounding near riders and curbs | Raise priority if native AO is inadequate and the frame has headroom. |
| 5 | #13 — Spatial filtering before history | Lower noise from stochastic passes | Revisit temporal methods if moving-object data and persistent noise justify them. |
| 6 | #14 — Selective reflections | Water or genuinely glossy surfaces | Require a stable surface mask and evidence that the native effect is insufficient. |
| 7 | #15 — Local lighting | Possible short contact shadows | Require reliable lighting inputs and a way to avoid double lighting. |
| Outside scope | #11 B — Material parallax | Requires material-stage access | Reconsider only with a demonstrated interface and an owner-approved ADR. |

| Track | Relative GPU cost | Integration and maintenance risk | Main dependency |
| --- | --- | --- | --- |
| #16 | Very low for simple dither, higher for SMAA | Low for dither, higher for stacked filters | Color encoding and native AA |
| #11 A | Low | Low to medium | Depth, projection and edge validity |
| #17 | Low to medium | High integration risk, moderate tuning burden | HDR evidence and ordering |
| #12 | Medium to high | Medium | Depth, scale, existing AO and reuse |
| #13 | Low to very high | High | Motion confidence, history lifecycle |
| #14 | Medium to high | Very high | Materials and missing off-screen information |
| #15 | Low to high | High to very high | Light direction and shading separation |
| #11 B | Per-material cost unknown | Extreme | Material resources and draw-level access |

### 2.2 Challenges to the initial shortlist

- **#11 A.** Depth samples describe visible geometry. A painted stripe, logo or moving shadow can dominate image gradients without corresponding relief. Test the normal buffer before synthesizing detail.
- **#12.** The simplified 4K hierarchy model costs about 42.19 MiB per build in the single-pass approximation or 52.73 MiB across separate levels. A short AO search may save too few samples. Multiple consumers improve the case for reuse, but the break-even calculation also allows a single sufficiently costly consumer.
- **#16.** Native filtering may already soften spokes. Additional SMAA can blur thin features, while CAS can amplify residual aliasing. Compare each filter independently, including an unchanged control.

## 3. Input availability

Each row states the minimum useful experiment and any extra inputs it needs. Motion, materials and lighting can be available independently. **If the pre-HUD boundary is ambiguous, bypass every injected effect.**

| Technique | Color alone | With reliable depth | Additional evidence or decision |
| --- | --- | --- | --- |
| Geometric normals | Excluded | Experimental | Projection and aspect enable view-space reconstruction. |
| Color-derived detail | Experimental | Depth can constrain edges | Albedo alone cannot establish height. |
| Material normals and POM | Excluded | Excluded | Requires UVs, tangent basis, height, bindings and ADR. |
| Simple AO | Excluded | Experimental | Verify projection, scale and native occlusion. |
| Hi-Z | Excluded | Experimental | Measure total savings across consumers. |
| SSGI | Excluded | Deferred | Projection, radiance domain and emissive separation matter. |
| Bent normals | Excluded | Experimental with projection | Need a directional ambient term for compositing. |
| Depth-guided À-Trous | Excluded | Feasible candidate | A noisy signal and compatible normals improve relevance. |
| Camera reprojection | Excluded | Deferred | Current and previous camera transforms cover static geometry. |
| Optical flow | Experimental | Experimental | Estimate confidence near occlusions and thin features. |
| SVGF or A-SVGF | Excluded | Deferred | Assess motion, surface identity, history and shading access. |
| SSR | Excluded | Deferred | Verify normals, projection, roughness and selective masks. |
| Contact shadows | Excluded | Deferred | Require a reliable light vector. |
| Directional occlusion | Excluded | Deferred | Requires meaningful direction and shading separation. |
| Local relighting | Excluded | Deferred | Albedo, direct light and emission must be distinguishable. |
| SMAA 1x | Experimental | Optional depth edges | Check native AA and working color space. |
| CAS or local contrast | Experimental | Experimental | Inspect halos and shimmer after the color transform. |
| Debanding and dither | Feasible candidate | Same | Quantize once in the intended output domain. |
| AgX, ACES or PBR Neutral | HDR only | Same | Skip a second scene-to-display transform on LDR. |
| Histogram exposure | Experimental for HDR | Depth can help mask sky | Check existing adaptation. |
| Bloom | Conditional for HDR | Same | Check native glare and highlight range. |
| Fog and aerial perspective | Excluded | Experimental | Distance, sky, sun and weather data constrain quality. |
| Frame generation and upscaling | Excluded | Excluded | Outside scope. |

## 4. Frame anatomy

Proposed material for issue #3. The sample counts and acceptance rules below are suggestions from the report.

### 4.1 Recording rules

Use an isolated proxy session without ReShade or changes to Zwift files. Keep passive tracing separate from reversible visual tests. Retain only structural GL events, opaque context and program identifiers, relative thread IDs, dimensions, sanitized enums and aggregate statistics. Exclude source dumps, raw user data, window titles, rider identities, machine identifiers and session tokens.

### 4.2 Signal status

| Status | Proposed interpretation |
| --- | --- |
| Verified | Consistent across at least three clean sessions, two worlds, resize and menu transitions. |
| Intermittent | Varies by phase, scene, graphics tier or world. |
| Absent | Validated instrumentation detected no occurrence within the tested scope. |
| Unobserved | Instrumentation, coverage or access is insufficient. |

### 4.3 Capture checklist

1. **Contexts.** Trace `wglCreateContext`, `wglCreateContextAttribsARB`, `wglShareLists`, `wglMakeCurrent`, presentation and deletion. Assign short-lived IDs. Record pixel format, double buffering, version, profile and sanitized renderer class. Distinguish bootstrap, presenting and possible secondary UI contexts. Record resource-sharing relationships and context-local bindings.
2. **Framebuffer inventory.** At binds, blits, clears and presentation, reconstruct read and draw bindings. Record texture or renderbuffer attachments, depth and stencil, dimensions, formats, mip levels, sample count and fixed sample locations. Track resolves and the ordering of writes to reused targets. A possible sequence is MSAA scene → resolve → native processing → default framebuffer.
3. **Viewport and resize.** Record viewport, scissor rectangle and enable state around major passes. Cover login, world entry, focus loss, DPI changes and mode changes. Invalidate stale resources when dimensions, format or sample count change.
4. **Depth.** Check clip origin and depth mode where supported by [ARB_clip_control](https://github.com/KhronosGroup/OpenGL-Registry/blob/main/extensions/ARB/ARB_clip_control.txt). Record clear value, comparison function, depth range, projection and sanitized near/far sample statistics. Clear 1 with LESS or LEQUAL and a distant sky near 1 suggests standard depth. Clear 0 with GREATER or GEQUAL and a distant sky near 0 suggests reversed depth. Resolve contradictory evidence before enabling depth passes.
5. **Color.** Record storage format, attachment encoding, `GL_FRAMEBUFFER_SRGB` and upstream/downstream passes. Collect GPU-side channel and luminance statistics including min, p1, p50, p99, p99.9, max, fractions at 0 and 1, above 1 and non-finite. Check a known gray reference if available. Bright values above 1 suggest extended range. Values within [0, 1] do not settle the transfer function. Determine lighting ratios and transform order separately.
6. **Stencil and draw order.** Track tests, functions, operations, write masks, clears, depth writes, blend state, active framebuffer, program changes and draw clusters. Look for atlas uploads, scissors, orthographic UI batches and stencil clipping as independent clues.

### 4.4 False positives

| Candidate event | Alternative explanation | Cross-check |
| --- | --- | --- |
| First stencil change | Shadows, decals, road masks or mirrors | Look for later perspective geometry and scene effects. |
| Depth clear | Sky, reflections, overlays or minimap | Check dimensions, destination and scene completeness. |
| Depth test disabled | Particles, flares, fog or translucent effects | Inspect subsequent UI geometry and blending. |
| Default framebuffer bound | Native post-processing or final blit | Locate fullscreen draws before UI batches. |
| UI-like program bound | World labels or route markers | Observe the effect on each label type in a controlled proof. |

### 4.5 Reversible proof

Use an opt-in scene tint or depth checkerboard behind the configuration kill-switch. For example, multiply green and blue by 0.25 while preserving red. Restore all touched GL state. Treat the following as separate observations.

- Watopia daylight — scene changes while text, minimap and leaderboard remain legible and unchanged.
- Peloton — classify floating badges separately from fixed HUD elements.
- Neokyo — identify transparent surfaces, particles and neon rendered after the candidate point.
- Tunnel — locate fog, sun rays and adaptation relative to the marker.
- Pause, garage and settings — verify menus, text, icons and sliders.
- Resize — recreate resources safely or bypass during transition frames.

Disable the test and compare with stock output. Avoid consuming the host’s GL error state during tracing. Require two independent signals around the candidate boundary and a clean visual proof. Bypass ambiguous states.

## 5. Technical briefs

The following designs assume a desktop OpenGL implementation with the required capabilities. Check support per context for compute shaders, image load/store, timer queries, direct state access, clip control and texture barriers. Do not assume portable subgroup behavior or asynchronous compute overlap. Maintain RAII restoration of bindings, viewport, scissor, blend, depth, stencil and pixel-store state.

The GLSL excerpts are research sketches from the supplied response. Helper functions, bounds checks and resource declarations are incomplete. See the [review notes](2026-12-29-rendering-research-backlog-ai-studio-notes.md) before using them.

### 5.1 Geometric normals and parallax — #11

**Baseline.** Retain native shading. Compare [Turánszki’s depth reconstruction](https://wickedengine.net/2019/09/22/improved-normal-reconstruction-from-depth/) with a second-order neighbor test and an optional bilateral filter. Investigate [Mikkelsen’s surface gradients](https://jcgt.org/published/0009/03/04/) separately.

```text
Scene depth → discontinuity-aware reconstruction → octahedral RG16F normals
            → optional 3 × 3 bilateral filter → AO, denoising or SSR
```

Reconstruct view positions using verified clip conventions, projection and depth scale. The sketch assumes a symmetric projection, right-handed coordinates and negative view-space Z.

```glsl
vec3 viewPos(vec2 uv) {
    float d = texelFetch(uDepth, ivec2(uv * uRes), 0).r;
    float z = linearizeDepth(d, uNear, uFar, uReversedZ, uZeroToOne);
    vec2 ndc = uv * 2.0 - 1.0;
    return vec3(ndc * vec2(uInvProjX, uInvProjY) * (-z), z);
}

vec3 reconNormal(vec2 uv, vec2 px) {
    vec3 c = viewPos(uv);
    vec3 l = viewPos(uv - vec2(px.x, 0.0));
    vec3 r = viewPos(uv + vec2(px.x, 0.0));
    vec3 d = viewPos(uv - vec2(0.0, px.y));
    vec3 u = viewPos(uv + vec2(0.0, px.y));
    vec3 dx = (abs(l.z - c.z) < abs(r.z - c.z)) ? c - l : r - c;
    vec3 dy = (abs(d.z - c.z) < abs(u.z - c.z)) ? c - d : u - c;
    return normalize(cross(dx, dy));
}
```

- **Resources.** Five depth reads, or nine with a second-order test using `2*p1 - p2`. A full-resolution RG16F target occupies 31.64 MiB. A second target doubles that. Use half resolution if all consumers allow it.
- **Failure cases.** Quantized distant terrain, flipped silhouettes, far-plane samples and degenerate cross products. A luminance gradient can emboss paint, logos and moving shadows. Procedural detail needs a stable surface anchor.
- **Decision.** Inspect normals on roads, mountains, cables and spokes. Keep the five-tap method if filtering adds no visible benefit. Start with zero color-driven perturbation.
- **Track B.** True parallax requires a tangent basis, UV derivatives, height data, material bindings and access before shading. No screen-space treatment can expose hidden texels. Require an independently demonstrated interface and a separate architecture decision.

### 5.2 Ray traversal and adaptive sampling — #12

Compare existing occlusion with half-resolution [GTAO](https://blog.selfshadow.com/publications/s2016-shading-course/) and [screen-space indirect lighting with a visibility bitmask](https://arxiv.org/abs/2301.11376). Evaluate [perspective-correct DDA](https://jcgt.org/published/0003/04/04/) and [FidelityFX SPD](https://github.com/GPUOpen-Effects/FidelityFX-SPD) as alternative building blocks.

| Consumer | Proposed screen range at 4K | First comparison |
| --- | --- | --- |
| GTAO or SSILVB | 16–128 px | Radial slices with finite thickness versus simple falloff |
| One-bounce diffuse GI | 64–512 px | Linear or DDA stepping versus hierarchical tracing |
| SSR | Up to screen width | Conservative depth hierarchy and hit refinement |
| Contact shadows | 8–48 px | Short fixed walk versus perspective-correct DDA |

A homogeneous DDA interpolates position divided by clip W and reciprocal W. Compare stride and miss rate on narrow geometry. For odd mip dimensions, test coverage of every source edge. A naive 2 × 2 reduction from 240 × 135 to 120 × 67 loses a row. The proposed edge treatment includes a third row or column in the final footprint. Verify consistency with traversal coordinates and the chosen depth convention.

#### Break-even model

Let N be the full-resolution pixel count and b = 4 bytes per R32F sample. An idealized single-pass builder reads level zero once and writes all lower levels. Separate passes reread intermediate levels.

```text
Single-pass bytes per frame ≈ N × b × (1 + 1/3)
Multi-pass bytes per frame  ≈ N × b × (1 + 2/3)

Break-even on modeled traffic:
sum(pixel_ratio[k] × rays_per_pixel[k] × saved_taps_per_ray[k])
    ≥ build_bytes / (N × effective_bytes_per_saved_tap)
```

The pixel ratios are 1, 0.25 and 0.0625. The examples below assume one ray per half-resolution pixel and equal savings across consumers.

| Effective bytes saved per tap | Taps saved per full pixel | One half-res consumer, taps/ray | Two half-res consumers, taps/ray each |
| ---: | ---: | ---: | ---: |
| 4 | 1.33 | 5.33 | 2.67 |
| 8 | 0.67 | 2.67 | 1.33 |
| 16 | 0.33 | 1.33 | 0.67 |
| 32 | 0.17 | 0.67 | 0.33 |
| 64 | 0.08 | 0.33 | 0.17 |

These are scenarios for effective traffic. Cache reuse, extra hierarchy lookups, divergent rays and synchronization can change the result. Measure the complete GPU cost.

```text
Depth + normals + noise → half-resolution horizon slices and 32-bit mask
                        → R8 AO → edge-aware upsample and blur → restrained composite
```

The source proposes two slices and four steps per side, 16 depth taps per half-resolution pixel, one normal and one noise fetch. Two R8 targets occupy 3.96 MiB. Start with a 0.5–1 m radius and 0.15–0.3 m thickness only after verifying scale. The proposed blend limit is 0.35–0.50. Check for duplicated native AO before blending.

```glsl
// Source sketch. Review the upper endpoint before implementation.
uint updateSectorMask(uint mask, float frontCos, float backCos, float nAngle) {
    float a0 = clamp((acos(frontCos) - nAngle + 1.5707963) / 3.1415926, 0.0, 1.0);
    float a1 = clamp((acos(backCos)  - nAngle + 1.5707963) / 3.1415926, 0.0, 1.0);
    uint lo = uint(floor(min(a0, a1) * 32.0));
    uint hi = uint(ceil(max(a0, a1) * 32.0));
    uint span = (hi >= 32u) ? (0xFFFFFFFFu << lo)
                            : (((1u << (hi - lo)) - 1u) << lo);
    return mask | span;
}
```

Compare stock, simple half-resolution AO and the same AO with Hi-Z under canopy and in a peloton. Reject double darkening, halos and excess frame cost. Bent normals need a meaningful directional ambient term to avoid attenuating direct highlights.

### 5.3 Motion estimation and temporal reconstruction — #13

Start with one or two depth- and normal-guided À-Trous passes on a noisy half-resolution signal. Skip denoising if the input is already clean. Compare camera reprojection, [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/), [A-SVGF](https://doi.org/10.1145/3233301) and dense or block-based optical flow only after measuring residual noise. Frame generation and temporal upscaling remain outside scope.

| Scene element | Camera reprojection | Color-based flow | Native velocity |
| --- | --- | --- | --- |
| Static scenery | Useful with exact transforms | Weak on flat sky or asphalt | Useful |
| Peloton | Independent motion leaves trails | Overlap complicates matching | Check skinned motion |
| Spokes | Rotation is missing | Subpixel aliasing | Still requires rejection |
| Pedaling limbs | Smearing | Thin-object errors | Check skeletal deformation |
| Foliage | Wind breaks static assumption | Repeated patterns | Check vertex animation |
| Disocclusion | Test depth and normals | Newly revealed pixels lack history | Surface identity can help |

```text
Noisy AO or GI + matched depth and normals → 5 × 5 À-Trous, stride 1
                                         → optional stride 2 → filtered signal
Temporal candidate → reprojection → moments and variance → 3–5 filter passes
```

```glsl
const float K[5] = float[5](1.0, 4.0, 6.0, 4.0, 1.0);
vec4 atrousStep(ivec2 p, int stepSize) {
    float z0 = texelFetch(uDepth, p, 0).r;
    vec3 n0 = unpackOct(texelFetch(uNormal, p, 0).rg);
    vec3 sum = vec3(0.0);
    float wsum = 0.0;
    for (int j = -2; j <= 2; ++j) {
        for (int i = -2; i <= 2; ++i) {
            ivec2 q = clamp(p + ivec2(i, j) * stepSize, ivec2(0), uRes - 1);
            vec3 cq = texelFetch(uSignal, q, 0).rgb;
            float zq = texelFetch(uDepth, q, 0).r;
            vec3 nq = unpackOct(texelFetch(uNormal, q, 0).rg);
            float wz = exp(-abs(zq - z0) / max(uSigmaZ * abs(z0), 1e-4));
            float wn = pow(max(dot(n0, nq), 0.0), uSigmaN);
            float w = K[i + 2] * K[j + 2] * wz * wn;
            sum += cq * w;
            wsum += w;
        }
    }
    return vec4(sum / max(wsum, 1e-5), 1.0);
}
```

**Candidate history rules**

- Reject out-of-bounds UVs and inconsistent surfaces. Test relative depth thresholds of 2–5% and a normal agreement threshold of cos(25°), about 0.906.
- Clamp to a local 3 × 3 range or a variance interval. Measure the exchange between ghosting and flicker.
- For valid history, try a current-frame weight of `max(alpha_min, 1 / history_length)` with a conservative lower bound of 0.25. For invalid history, take the current frame only.
- Clear history on cuts, context recreation, resize, loading, world changes and fullscreen menu transitions.

Compare against a rider pedaling past stationary trees. Reject visible trails behind limbs or wheels. Include motion estimation, prior depth and normals, moments and bandwidth in the cost.

### 5.4 Selective reflections — #14

Compare a single mirror ray with [stochastic SSR](https://h3.gd/stochastic-ssr/), including BRDF sampling, 2 × 2 hit reuse, previous-frame color and temporal filtering. Begin with a mask visualization and no reflection rays.

| Surface | Likely classification error |
| --- | --- |
| Water | Horizontal bridges, roofs and roads also pass a flatness test. |
| Dry asphalt | Dark patches can resemble wet surfaces. |
| Wet-looking roads | Painted sheen and baked highlights can duplicate reflection energy. |
| Neon streets | Off-screen sources disappear and riders can leave unstable trails. |

```text
Depth hierarchy + normals + prior color + verified material mask
  → half-resolution trace, 24–32 steps → neighbor reuse and filter
  → optional history with motion → bounded composite
```

```glsl
bool allowSSR(vec3 nWorld, float zView, float roughnessMask, float waterFlag) {
    if (uHasVerifiedMaterialMask == 0) return false;
    if (waterFlag < 0.5 && roughnessMask > 0.35) return false;
    if (zView < -uMaxSSRDist) return false;
    if (uNativeReflectionActive == 1 && waterFlag > 0.5) return false;
    return abs(nWorld.y) > 0.92;
}
```

Two half-resolution RGBA16F targets and a full-resolution packed previous color require 63.28 MiB before the hierarchy. Test dry Watopia roads, water and Neokyo streets. Reject false gloss, double images or edge popping. Keep SSR disabled without a verified mask.

### 5.5 Directional and localized relighting — #15

The observed pixel combines several unknowns. A simplified model is

```text
scene_color ≈ transform(albedo × (direct + indirect_or_baked)
                        + specular + emission)
```

A shaded road and dark material in sunlight can look similar. The brightest pixel may be a sign, cloud or reflection. Guessing the sun direction risks conflicting shadows. Additional light can wash out emissive signs.

Compare [Bend-style contact shadows](https://www.bendstudio.com/blog/inside-bend-screen-space-shadows/) with [directional occlusion](https://doi.org/10.1145/1507149.1507161). Require a verified view-space light direction before evaluating a short contact ray.

```text
Depth + light direction → 8–16 samples → R8 shadow mask → bounded composite
```

```glsl
float contactShadow(vec3 pView, vec3 sunDirView) {
    if (uSunDirVerified == 0) return 1.0;
    const int STEPS = 12;
    vec3 stepVec = sunDirView * (uMaxDist / float(STEPS));
    vec3 p = pView + stepVec * (0.5 + blueNoise());
    for (int i = 0; i < STEPS; ++i) {
        vec2 uv = projectToUV(p);
        if (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0)))) break;
        float dz = linearDepthAt(uv) - p.z;
        if (dz > 0.005 && dz < uThickness) return 0.0;
        p += stepVec;
    }
    return 1.0;
}
```

The proposed sketch assumes negative view-space Z. Try 0.05–0.15 m thickness, 0.25 m reach and a 0.25–0.35 blend limit only with a known scale. The R8 mask costs 1.98 MiB at half resolution or 7.91 MiB at full resolution. Compare a hairpin, shade and night scenes. Keep relighting off if the host’s lighting terms cannot be isolated.

### 5.6 Detail, antialiasing and debanding — #16

Compare native AA, [SMAA 1x](https://doi.org/10.1111/j.1467-8659.2012.03014.x), [FidelityFX CAS](https://github.com/GPUOpen-Effects/FidelityFX-CAS), local contrast, single-iteration debanding and [blue-noise dithering](https://momentsingraphics.de/BlueNoise.html).

| Feature | Check in motion |
| --- | --- |
| Wheel spokes | Subpixel breakup, ringing and shimmer |
| Fences and cables | Moiré, crawling edges and sky halos |
| Road paint | Softening near the camera and flicker at distance |
| Sky and tunnel gradients | Contour steps, grain and banding after contrast changes |
| Foliage | Loss of detail or sparkling noise |

```text
Lean candidate: color → optional HDR transform → optional deband → dither → output
AA candidate: color → RG8 edges → RGBA8 weights + LUTs → RGBA8 resolve → output
```

Test bloom and lighting in their appropriate linear domain. Evaluate perceptual edge detection after the display transform. Check the input assumptions of each CAS variant. Apply output dither at quantization. Compare a fused implementation against separate passes, including neighborhood reads.

```glsl
vec3 applyDeband1Iter(sampler2D tex, vec2 uv, vec2 px, float thresh, float radius) {
    vec3 c0 = texture(tex, uv).rgb;
    float ang = hash12(gl_FragCoord.xy + uFramePhase) * 6.2831853;
    float rad = radius * (0.25 + 0.75 * hash12(gl_FragCoord.yx + uFramePhase * 1.7));
    vec2 off = vec2(cos(ang), sin(ang)) * rad * px;
    vec2 other = vec2(-off.y, off.x);
    vec3 avg = 0.25 * (texture(tex, uv + off).rgb + texture(tex, uv - off).rgb
                     + texture(tex, uv + other).rgb + texture(tex, uv - other).rgb);
    return all(lessThan(abs(c0 - avg), vec3(thresh))) ? avg : c0;
}

vec3 applyTPDFDither8Bit(vec3 encodedSrgb, ivec2 pix) {
    float r1 = texelFetch(uBlueNoise, ivec2(pix.x & 63, pix.y & 63), 0).r;
    float r2 = texelFetch(uBlueNoise, ivec2((pix.x + 37) & 63, (pix.y + 17) & 63), 0).r;
    return clamp(encodedSrgb + (r1 + r2 - 1.0) / 255.0, 0.0, 1.0);
}
```

Try one iteration, threshold 0.012 and radius 12 px. Compare CAS off with 0.15 separately. Test the spatial and temporal noise distribution before calling the result triangular probability density function (TPDF) dither. SMAA working targets occupy approximately 79.10 MiB, plus 0.17 MiB for the proposed lookup textures. Reject redundant filtering, new shimmer and weakened edges.

### 5.7 Exposure, bloom and atmosphere — #17

```text
Verified scene-linear HDR
  → log-luminance histogram → slow exposure → optional bloom
  → one tone transform → required output encoding → optional deband → dither

Already display-referred LDR
  → optional mild grade or 32³ LUT → optional deband → dither

Unknown color domain
  → preserve native mapping
```

| Transform | Compare | Watch for |
| --- | --- | --- |
| [AgX](https://github.com/sobotka/AgX) or [minimal fit](https://iolite-engine.com/blog_posts/minimal_agx_implementation) | Highlight desaturation and midtones | Muted kits and repeated display encoding |
| [Khronos PBR Neutral](https://github.com/KhronosGroup/ToneMapping) | Saturated highlights and jersey colors | Changes below the compression knee |
| ACES 1.x, Hill fit and ACES 2.0 | Highlight rolloff and gamut behavior | Blue-to-purple hue shifts and shadow clipping |

**Bloom.** Compare the [Jimenez approach](https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare/) with stock glare. The proposal uses a six-level packed floating-point chain, a 13-tap downsample, first-level Karis weighting and a nine-tap tent upsample. Start at 0.02–0.05 strength only if the native image warrants it.

**Exposure.** Try a 256-bin log-luminance histogram over −8 to +6 EV. Trim the bottom 10% and top 5–10%, test center weighting and limit adaptation to ±0.75 EV. Compare asymmetric time constants of 1–1.5 s and 2–3 s. See [Filament](https://google.github.io/filament/Filament.html) and [automatic exposure](https://bruop.github.io/exposure/).

**Atmosphere.** Compare the requirements of [Hillaire’s atmospheric model](https://doi.org/10.1111/cgf.14050) with the available sun, altitude, weather and transmittance data. Defer extra fog if a simple depth cue washes out native conditions.

```glsl
vec3 outputPipelineA(vec3 hdrLinear, float exposureScale, ivec2 pix) {
    vec3 x = max(hdrLinear * exposureScale, vec3(0.0));
    vec3 bloom = texture(uBloomMip0, vUv).rgb;
    x = mix(x, bloom, uBloomStrength);
    vec3 mapped = applyAgXOrPBRNeutral(x);
    vec3 srgb = uToneMapperOutputsLinear ? linearToSrgb(mapped) : mapped;
    return applyTPDFDither8Bit(srgb, pix);
}
```

A 256-counter histogram uses 1 KiB. The proposed bloom chain uses 10.54 MiB and a 32³ RGBA16F LUT uses 0.25 MiB. Verify synchronization for image writes, texture fetches and shader-storage updates against the actual pass graph. Compare sun glare, tunnel exits and neon highlights. Skip the transform when the source domain remains uncertain.

## 6. Cost model

### 6.1 Units and resolution

Scale applies to each axis. A half-resolution pass touches one quarter of the full pixel count.

| Tier | Scale per axis | Pixel fraction | Dimensions | Pixels |
| --- | ---: | ---: | ---: | ---: |
| Full | 1 | 1 | 3840 × 2160 | 8,294,400 |
| Half | 0.5 | 0.25 | 1920 × 1080 | 2,073,600 |
| Quarter | 0.25 | 0.0625 | 960 × 540 | 518,400 |

```text
Storage in bytes = width × height × bytes per pixel
MiB              = bytes / 2^20
GB/s             = bytes per frame × 60 / 10^9
GiB/s            = bytes per frame × 60 / 2^30
```

### 6.2 Single-buffer footprint

| Format | Bytes/pixel | Full MiB | Half MiB | Quarter MiB |
| --- | ---: | ---: | ---: | ---: |
| R8 | 1 | 7.91 | 1.98 | 0.49 |
| RG8 | 2 | 15.82 | 3.96 | 0.99 |
| RGBA8, R11F_G11F_B10F, RG16F or R32F | 4 | 31.64 | 7.91 | 1.98 |
| RGBA16F | 8 | 63.28 | 15.82 | 3.96 |

### 6.3 Mip levels

The R32F model halves each dimension using integer division and clamps to at least one texel.

| Level | Dimensions | Pixels | MiB | Odd input edge |
| ---: | ---: | ---: | ---: | --- |
| 0 | 3840 × 2160 | 8,294,400 | 31.641 | Source |
| 1 | 1920 × 1080 | 2,073,600 | 7.910 | — |
| 2 | 960 × 540 | 518,400 | 1.978 | — |
| 3 | 480 × 270 | 129,600 | 0.494 | — |
| 4 | 240 × 135 | 32,400 | 0.124 | — |
| 5 | 120 × 67 | 8,040 | 0.031 | Height 135 |
| 6 | 60 × 33 | 1,980 | 0.008 | Height 67 |
| 7 | 30 × 16 | 480 | 0.002 | Height 33 |
| 8 | 15 × 8 | 120 | 0.00046 | — |
| 9 | 7 × 4 | 28 | 0.000107 | Width 15 |
| 10 | 3 × 2 | 6 | 0.000023 | Width 7 |
| 11 | 1 × 1 | 1 | 0.000004 | Width 3 |
| Derived levels | 1–11 | 2,764,655 | 10.546 | Six transitions |
| Full chain | 0–11 | 11,059,055 | 42.187 | Includes source |

A separate ceiling-based hierarchy has 13 levels including the source. It requires a different layout. The six proposed bloom levels correspond to levels 1–6 in the table and occupy 10.544 MiB at four bytes per pixel.

### 6.4 Resource and traffic estimates

The AI Studio model below describes illustrative operations. It omits allocator padding, driver bookkeeping and some intermediate reads. The output allocation depends on safe resource reuse. Treat mask, filtering and hierarchy traffic as scenarios requiring a pass-by-pass check.

| Resource | Lifetime | Allocation, MiB | Modeled MiB/frame | GB/s at 60 Hz |
| --- | --- | ---: | ---: | ---: |
| Full RGBA16F snapshot | Transient | 63.28 | 126.56 | 7.96 |
| Full RG16F normals | Transient | 31.64 | 63.28 | 3.98 |
| Two half-res R8 AO buffers | Ping-pong | 3.96 | 15.82 | 1.00 |
| Six-level packed bloom | Transient, optional | 10.54 | 63.28 | 3.98 |
| HDR input to LDR output | Transient | 0–31.64 | 94.92 | 5.97 |
| Full Hi-Z including level zero | Transient | 42.19 | 42.19 or 52.73 | 2.65 or 3.32 |
| Half-res SVGF, listed formats only | Mixed | 73.17 | 158.20 | 9.95 |
| Full-res SVGF, listed formats only | Mixed | 292.68 | 632.81 | 39.81 |
| Half-res SSR hit, history and prior color | Mixed | 63.28 | Scene dependent | — |
| Half-res contact shadow | Transient | 1.98 | 9.89 | 0.62 |
| SMAA targets and lookup tables | Mixed | 79.27 | 189.84 | 11.94 |
| Color LUT and noise | Static | About 0.25 | Cache dependent | — |

The first five rows including bloom sum to approximately 363.86 MiB/frame or 22.89 GB/s using the rounded source estimates. Without bloom, subtract 63.28 MiB/frame. Count simultaneous allocations separately from traffic. See the [arithmetic reconciliation](2026-12-29-rendering-research-backlog-ai-studio-notes.md#arithmetic) for corrected storage figures and the source values.

For a half-resolution AO pass with 16 depth reads per pixel, 60 frames per second imply 1,990,656,000 nominal reads per second. At four bytes per read this is 7.96 GB/s of requested data. If every read induces 32 bytes of traffic, the model gives 63.70 GB/s. Actual external traffic depends on reuse, compression, coalescing and cache misses. GPU time also depends on arithmetic, occupancy, divergence, texture throughput and synchronization.

### 6.5 External results reported by AI Studio

These values are transcribed from the supplied response for subsequent source checking. No row is an rtZwift result. A link identifies a starting point for review and may lack the exact measurement.

| Technique | Resolution and hardware as supplied | Reported result |
| --- | --- | --- |
| [XeGTAO](https://github.com/GameTechDev/XeGTAO), high | 4K, RTX 3070, DX12 | About 1.4 ms |
| XeGTAO, high | 1080p, RTX 2060, DX12 | About 0.56 ms, roughly 25% extra for bent normals |
| XeGTAO, high | 1080p, i7-1195G7 integrated GPU | About 2.39 ms |
| [Visibility bitmask versus GTAO](https://arxiv.org/abs/2301.11376), table 1 | 1080p, GPU unspecified in supplied excerpt | 0.51–1.13 versus 0.49–1.12 ms, denoising 0.3 ms |
| Bend-style contact shadows | RTX 3080, resolution missing | About 0.06 ms attributed to a secondary port, citation missing |
| [SMAA 1x](https://doi.org/10.1111/j.1467-8659.2012.03014.x) | 1080p, GTX 470 | 1.02 ms |
| [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) | 1080p, 2017-era GPU | About 10 ms ±15% |
| [FidelityFX optical flow](https://gpuopen.com/manuals/fidelityfx_sdk/) | 4K, DX12 or Vulkan | 26–28 MB storage, no timing supplied |
| AgX, PBR Neutral, CAS and SSSR | 4K, OpenGL proxy | No verified timing supplied |

### 6.6 Remaining frame time

All margins below use 16.67 ms and simple addition. A positive margin alone cannot guarantee frame pacing.

| Base GPU time | Remaining | After 5 ms | After 8 ms | After 9 ms |
| ---: | ---: | ---: | ---: | ---: |
| 8 ms | 8.67 ms | +3.67 ms | +0.67 ms | −0.33 ms |
| 12 ms | 4.67 ms | −0.33 ms | −3.33 ms | −4.33 ms |
| 15 ms | 1.67 ms | −3.33 ms | −6.33 ms | −7.33 ms |

At 8 ms, compare spatial AO and a minimal output pass. At 12 ms, isolate the smallest useful treatment. At 15 ms, favor passthrough. Measure CPU hook overhead and GPU execution separately. Do not budget for unverified overlap with native rendering.

## 7. Motion tests

### 7.1 Conditions

1. Establish stock frame pacing and visual quality without the proxy.
2. Load the proxy with `enabled = false` to isolate forwarding overhead.
3. Measure passive diagnostics and reversible visual overlays separately.
4. Establish a reference pipeline from the effects justified by available inputs.
5. Change one variable per comparison. Candidates include debanding, dither, CAS at 0.15, SMAA, half-resolution AO, Hi-Z, bloom and the choice of tone transform.

### 7.2 Scenario matrix

| Scenario | Inspect |
| --- | --- |
| Daytime Watopia | Asphalt, road paint, sky, water, false relief, excess AO and jersey color |
| Dense forest or jungle | Dappled shadows, foliage shimmer and lost shadow detail |
| Neokyo at night | Neon hue, glow, reflections, screen-edge popping and dark gradients |
| Tunnel entry and exit | Adaptation, banding and interference with native fog |
| Peloton | Occlusion halos, moving limbs, spoke trails and tail latency |
| Camera rotation and cuts | History resets, disocclusion and screen edges |
| Pause, garage and overlays | Text, icons, translucent panels and HUD contamination |
| Resize and display-mode transitions | Reallocation, stale history, black frames and context changes |

### 7.3 Timing and image comparison

- **Warm-up.** Start with 60 seconds or 3,600 frames at 60 Hz. Discard 300 frames after each treatment change. Check whether streaming, temperatures and exposure have stabilized.
- **Repetitions.** Run at least three independent passes per condition. Interleave A–B–B–A or A–B–C–C–B–A blocks and report the median and interquartile range across runs.
- **GPU queries.** For the instrumented path, try a four-slot timestamp ring. Mark entry, pass boundaries and restoration. Poll frame N−3 for availability and defer unavailable results without overwriting pending measurements. Avoid blocking readbacks and forced completion on the render path.
- **Metrics.** Separate GPU timestamp deltas, CPU hook duration and presentation intervals. Report p50, p95, p99, maximum hitch and the fraction over 16.67 ms. Record the actual render resolution. Use comparable external timing for the stock baseline.
- **Motion quality.** Inspect native-resolution motion clips and 400% crops of spokes, vegetation, fences, paint and gradients. Compare static opaque HUD regions where frames align. Evaluate translucent regions and changing text separately.
- **Privacy.** Keep only scrubbed evidence. Crop rider lists, names, chat and identifying overlays. Remove private metadata and retain only opaque frame indices, relative timings, dimensions and sanitized GL data.

### 7.4 Limits of live comparisons

Group size, weather, world time, speed, drafting, thermal conditions, desktop composition and background activity can change between passes. Separate stationary tests from moving group rides. Record confounders. A single 0.2 ms difference cannot establish a reliable improvement.

## 8. Experiments and handoff

### 8.1 Proposed first experiments after #2 and #3

These thresholds belong to the AI Studio proposal. They do not replace project acceptance criteria.

| Experiment | Prerequisites and effort | Proposed decision |
| --- | --- | --- |
| E1 — Signal and headroom audit | Qualified passthrough and a candidate boundary. Small. | Check encoding, depth, native effects and timing. Bypass unsafe states. Favor stock at base GPU p95 ≥ 15 ms. Seek at least 1.5 ms spare for E2. |
| E2 — Minimal output | E1, state restoration and kill-switch proof. Small to medium. | Isolate deband and dither. Test tone transforms only for confirmed HDR. Target injected p95 ≤ 1 ms, unchanged HUD and no new motion artifacts. |
| E3 — Geometric normals and half-resolution AO | Reliable depth and projection, stable E2 baseline, base GPU time ≤ 11.5 ms. Medium. | Compare against native occlusion. Seek visible grounding without halos, injected p95 ≤ 5 ms and frame p99 ≤ 16.67 ms. Benchmark Hi-Z separately if justified. |

Review architecture changes through the project’s ADR process. Check resource licensing independently. Defer material interception, temporal accumulation, unmasked SSR and relighting until their prerequisites are demonstrated.

### 8.2 Draft comments

These edited drafts are for discussion only. None were posted as part of this report.

#### Issue #3 — Frame anatomy

> Distinguish bootstrap and presenting contexts. Trace resize, attachments and pass order. Verify depth direction independently of clip range and color encoding independently of storage format. Check stencil false positives with a reversible scene-only proof across riding, groups, neon, tunnels, menus and resize. Label signals verified, intermittent, absent or unobserved.

#### Issue #11 — Normals and parallax

> Start with discontinuity-aware geometric normals. Compare five and nine taps against road markings, shadows and spokes. Reject false relief from luminance. Material parallax needs a stable interface, suitable data and a separate owner-approved ADR.

#### Issue #12 — Shared traversal

> Start with simple half-resolution slices. A 4K R32F hierarchy has six odd-edge transitions and its construction adds traffic. Compare matched-quality traces including construction and synchronization. Record a negative result if simpler traversal wins.

#### Issue #13 — Motion

> Use one or two spatial À-Trous steps only when a noisy signal warrants them. Test static scenery separately from animated riders. Require rejection and reset evidence before keeping history. Keep frame generation and upscaling outside scope.

#### Issue #14 — Reflections

> Start with a diagnostic mask on dry asphalt, water and wet-looking streets. Check for reflections already present. Suppress SSR if classification produces false gloss or the image becomes unstable near screen edges.

#### Issue #15 — Relighting

> Check for a reliable light direction and distinguish direct light from baked shading and emission. Compare contact shadows in a turn, dense shade and neon streets. Defer added lighting when the required inputs remain ambiguous.

#### Issue #16 — Finishing passes

> First establish whether banding or aliasing is visible. Compare a single deband iteration and final dither independently. Test SMAA and CAS against native filtering in motion. Report blur, ringing and shimmer alongside any gradient improvement.

#### Issue #17 — Exposure and atmosphere

> Determine the color domain from multiple signals before selecting a transform. Compare AgX and PBR Neutral on verified HDR. Preserve an existing display transform. Check for native bloom, tunnel pumping and lost night contrast before adding effects.

## 9. Licenses and assets

The following inventory records license labels supplied by Gemini. No license or compatibility determination has been independently verified in this edition. Inspect the exact revision, notices, asset terms and redistribution conditions before reuse.

| Resource | Reported label | Follow-up |
| --- | --- | --- |
| Intel XeGTAO | MIT | Check source notices and revision. |
| AMD FidelityFX SPD, CAS, CACAO and SSSR | MIT | Verify each component and any port. |
| iryoku SMAA | MIT | Check AreaTex and SearchTex separately from the shader. |
| Christoph Peters blue noise | CC0-1.0 | Identify the exact texture set and provenance. |
| Khronos PBR Neutral | Apache-2.0 | Verify the implementation and required notices. |
| Minimal AgX fit | MIT | Check OCIO configurations and LUTs separately. |
| Stephen Hill ACES fit | MIT | Inspect the original file and project license. |
| AMPAS ACES reference | Custom AMPAS terms | Review the applicable release and attribution. |
| libplacebo | LGPL-2.1-or-later | Verify version and obligations before considering reuse. |
| NVIDIA NRD | NVIDIA RTX SDK terms reported | Identify the actual revision and applicable terms. |
| McGuire and Mara paper | CC BY-ND 3.0 reported for the PDF | Check supplementary code independently. |

## 10. Decisive measurement

**What reaches the proxy immediately before HUD composition, and what frame time remains?**

For the first controlled session, collect pre-HUD color distributions, attachment encoding, upstream effects and asynchronous timings in Watopia sunlight, at a tunnel exit and under Neokyo neon. Establish a separate stock baseline and include a busy group ride.

If scene-linear HDR is confirmed and base GPU p95 is around 10–11 ms or lower, move the color-transform comparison higher in the experiment order. If the buffer is already display-referred, skip a second tone transform. If base GPU p95 approaches 15 ms, favor passthrough and test a minimal finishing pass only when a visible defect justifies it.

The report’s preferred first experiment is E1. Neither a histogram alone nor a literature benchmark settles the question.
