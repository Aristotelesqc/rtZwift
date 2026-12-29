# Which rendering improvements can rtZwift sustain at 4K and 60 Hz?

> **Provenance.** Claude Opus 5.6 (Anthropic), 29 December 2026. The project owner
> supplied the model name. The research session did not expose its exact version.
> [Shared prompt](2026-12-28-rendering-research-backlog-prompt.md) ·
> [Repository checks and review notes](2026-12-29-rendering-research-backlog-claude-opus-5-6-notes.md)
>
> **Scope.** GitHub rate limits restricted Claude to mostly indexed issue and PR text.
> Claude ran no code and took no measurements in Zwift. This edited English edition
> preserves the proposed ranking, tests and thresholds. The accompanying notes record
> corrections to the original repository claims and calculations. No recommendation
> changes an ADR, issue status or project decision.

## Bottom line

Start with a color transform suited to the actual input, dithering at output quantization and geometric normals reconstructed from depth for half-resolution GTAO. Add spatial À-Trous filtering when AO or indirect lighting introduces visible noise. With less than about 2 ms of GPU time available, prefer clean passthrough or test one fused grade-and-dither pass.

Defer selective reflections, directional relighting, procedural relief and shared hierarchical ray traversal until the necessary inputs and performance gains are demonstrated. A published 4K AO timing suggests that AO alone is worth testing. The full pipeline still needs native qualification.

- [1. Project baseline](#1-project-baseline)
- [2. Decision summary](#2-decision-summary)
- [3. Input availability](#3-input-availability)
- [4. Frame anatomy](#4-frame-anatomy)
- [5. Technical briefs](#5-technical-briefs)
- [6. Cost model](#6-cost-model)
- [7. Motion tests](#7-motion-tests)
- [8. Experiments and handoff](#8-experiments-and-handoff)

## 1. Project baseline

### Evidence available to the research agent

Claude reported a two-commit [main branch](https://github.com/Aristotelesqc/rtZwift) and identified `e18b9d4` ([PR #9](https://github.com/Aristotelesqc/rtZwift/pull/9)) and `42726bf` ([PR #10](https://github.com/Aristotelesqc/rtZwift/pull/10)) on dev. Claude could not confirm the branch heads or retrieve the head SHA of [PR #7](https://github.com/Aristotelesqc/rtZwift/pull/7). The latest evidence it identified was the [measurement discussion on #3](https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8193782129).

The three owner-direction and review comments on [#1](https://github.com/Aristotelesqc/rtZwift/issues/1), `AGENTS.md`, the ADR index and ADR 0001 on dev were inaccessible to the agent. It inferred no owner position from those comments. Two indexed claims about ADR status and crate licensing were stale. See the [revision checks](2026-12-29-rendering-research-backlog-claude-opus-5-6-notes.md#repository-evidence).

| Evidence | Interpretation |
| --- | --- |
| [License](https://github.com/Aristotelesqc/rtZwift/pull/9) and [export forwarding](https://github.com/Aristotelesqc/rtZwift/pull/10) | Check accepted repository text before treating a proposal as binding. |
| [V1](https://github.com/Aristotelesqc/rtZwift/issues/5) and [SSGI](https://github.com/Aristotelesqc/rtZwift/issues/6) | Preserve the 5 ms and 8–9 ms cumulative targets and native Windows qualification. |
| [Proxy PR](https://github.com/Aristotelesqc/rtZwift/pull/7) | The 368-export proxy, tests and Windows CI establish a build baseline. Frame tracing, the HUD boundary and visual costs remain open. |
| Engine observations | Leads from a customized session that require a clean baseline. |
| External measurements | Useful for selecting experiments. Different hardware and rendering pipelines limit transferability. |
| Analytical estimates | Storage and traffic calculations require confirmation against actual allocations and GPU counters. |

### Engine observations

[Gemini’s startup-log note](https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8165986468) described a Zwift 1.127.0 session with ReShade and a customized graphics profile. It reported OpenGL 4.6 Compatibility, `GFX_ZMapping_NegativeOneToOne`, a resize from 1920 × 1080 to 3840 × 2160 after login, NoesisGUI initialization and a backbuffer depth-format change from 12 to 15.

The profile reportedly disabled MSAA and enabled `gSSAO` and `gFXAA`. Additional AO might double existing occlusion. SMAA could soften an already filtered image. Determine whether each native pass actually runs and where it occurs relative to the candidate hook. Leave Zwift preferences untouched.

## 2. Decision summary

These rankings reflect Claude’s judgment about visual gain in motion. Costs are qualitative and conditional.

| Rank | Track | Expected gain | GPU cost | Proposed decision |
| ---: | --- | --- | --- | --- |
| 1 | #16 — Debanding and dither | Moderate on skies and fog | Very low if fused | Keep CAS from #5 under evaluation. Test SMAA only if native AA is absent. |
| 2 | #11 A — Geometric normals | Indirect through AO and GI | Low | Use geometric normals. Keep procedural detail off. |
| 3 | #13 — Temporal reconstruction | High if flicker is visible | Medium | Experiment with static-world reprojection and strict rejection. |
| 4 | #17 — Exposure, bloom and fog | Low to moderate, strongest at night | Low to medium | Test HDR processing separately. Use restrained grading or skip on LDR. |
| 5 | #12 — Shared traversal | No direct visual gain | Conditional | Reuse a suitable linear-depth mip chain. Defer dedicated Hi-Z. |
| 6 | #15 — Contact shadows and relighting | Moderate with reliable sunlight | Medium | Defer until light direction is verified. |
| 7 | #14 — Selective SSR | High on correct surfaces, harmful elsewhere | Medium to high | Exclude without a verified material mask. |

| Track | Integration risk | Maintenance | Decisive input | Evidence cited by Claude |
| --- | --- | --- | --- | --- |
| #16 | Low | Low | Output precision | Gjøl and CAS documentation |
| #11 A | Low to medium at edges | Low | Depth and projection | Wu and Turánszki |
| #13 | High on moving riders | High | Matrices or motion | Engine research with limited proxy evidence |
| #17 | Medium | Medium | Verified color domain | Exposure and bloom literature |
| #12 | Medium | Medium | Depth and ray lengths | DDA and hierarchical traversal studies |
| #15 | High | Medium | Directional lighting | Bend-style shadows |
| #14 | Very high | High | Material classification | Stochastic reflection inputs |

### Why challenge the initial shortlist?

- **#11 A.** Changing a reconstructed normal affects only the injected shading terms. It cannot change direct lighting that the game has already evaluated. Separate geometric reconstruction from speculative microdetail.
- **#12.** GTAO searches horizons. Long-ray acceleration and depth prefiltering solve different problems. [XeGTAO](https://github.com/GameTechDev/XeGTAO) provides a useful example of a depth mip chain, while a [three.js experiment](https://github.com/bhouston/three.js/pull/204) illustrates a long shadow ray. Measure whether reuse actually helps short searches.
- **#16.** Historical [SMAA measurements](https://doi.org/10.1111/j.1467-8659.2012.03014.x) cannot settle the cost of layering another spatial filter on native AA. Compare thin edges in motion.

Claude would move #13 to first place if reliable native motion vectors emerged, raise #15 above #17 with a verified sun vector and reopen #14 as experimental with a material mask. Display-referred LDR would lower the priority of #17 and a scene tone transform. Near a 15 ms base frame, prioritize passthrough.

## 3. Input availability

**F** means feasible in principle, **E** experimental, **D** deferred and **X** excluded. The columns reproduce the source’s qualitative rankings. Each extra input assumes the technique’s basic prerequisites. Verify combinations individually. A missing or ambiguous HUD boundary forces **X for every row**.

| Technique | Color | Depth | Camera | Motion | Materials | Lighting |
| --- | --- | --- | --- | --- | --- | --- |
| Grade, AgX or LUT | F if known domain | F | F | F | F | F |
| Dither or deband | F | F | F | F | F | F |
| CAS | F | F | F | F | F | F |
| SMAA 1x | E | E | E | E | E | E |
| Depth normals | X | F | F | F | F | F |
| Procedural detail | X | E | E | E | E | E |
| Parallax | X | X | X | X | D | D |
| GTAO | X | F with projection | F | F | F | F |
| SSGI and À-Trous | X | E | F | F | F | F |
| Hi-Z traversal | X | D | D | D | D | D |
| Temporal accumulation | X | E | E | F | F | F |
| SVGF | X | X | E | F | F | F |
| SSR | X | X | X | X | E | E |
| Contact shadows | X | X | D | D | D | E |
| Local relighting | X | X | X | X | D | D |
| Exposure | E | E | E | E | E | E |
| Bloom | E | E | E | E | E | E |
| Fog or aerial perspective | X | E | E | E | E | E |

## 4. Frame anatomy

Proposed protocol for [#3](https://github.com/Aristotelesqc/rtZwift/issues/3). Use stable observations for gating. Document negative results and limit each conclusion to the tested scope.

| State | Meaning |
| --- | --- |
| Observed-stable | Present in every sampled frame of each relevant scene class. |
| Intermittent | Present only in some scenes or frames. |
| Absent | A validated probe looked for it and found no occurrence. |
| Unobserved | No valid probe has covered it yet. |

### Contexts and structural trace

Trace WGL creation, attribute-based creation, binding, deletion and presentation. Assign a creation sequence number to each context lifetime to handle recycled handles. Record the current context at each swap. Distinguish possible bootstrap contexts from the one presenting gameplay. Recheck version and profile on a clean session.

For a hotkey-triggered frame trace, record the following at draw-target transitions.

- Read and draw framebuffer identifiers, texture or renderbuffer attachments, formats, dimensions and MSAA samples.
- Viewport, scissor, framebuffer sRGB state and attachment color encoding.
- Depth test, comparison, write mask and clear value. Stencil functions, operations and blend state.
- Opaque program identifiers, draw counts, blit rectangles, source and destination, filter, masks and clear values.

### Three independent checks

1. **Depth.** Combine comparison function, clear value and known sky and near-scene samples. Record clip control separately. Either clip range may accompany either depth direction.
2. **Color.** Record format, encoding and sRGB state. Collect the fraction above 1.0, the maximum and the 99.9th percentile on the GPU. Claude proposes withholding HDR processing if values remain bounded in sunlight and neon. The review notes explain why the exact encoding can still be uncertain.
3. **HUD.** Locate the last scene draw, resolve or blit, program transition, blend and depth changes and projection change. Stencil transitions and NoesisGUI activity provide supporting evidence.

Check false positives from world labels, minimaps, elevation profiles, frozen menu backdrops, fades, drone views, startup resizing, companion overlays, native fullscreen filtering and early UI render-to-texture passes.

### Reversible proof and resize

Test a two-pixel checker tint at 10% opacity in alternating 30-frame blocks. Keep the kill-switch available. Claude proposes GPU-side differences in regions written after the candidate boundary, exporting only counts and maxima. The proposed threshold is one 8-bit code value across the eight scenarios in section 7. Validate the mask and scene alignment before interpreting differences.

Skip injection on missing or duplicate matches. Reset resources and history when presentation or attachment dimensions change. Start with two skipped frames and require the predicate to qualify again.

## 5. Technical briefs

Wrap all passes in an RAII guard covering every touched binding and state. Give each effect an independent switch. Retain the last valid program or fall back to passthrough. Half and quarter resolution scale each axis.

### 5.1 Geometric normals, detail and parallax — #11

[Track A and Track B](https://github.com/Aristotelesqc/rtZwift/issues/11) require different inputs.

```text
Full depth → linearize and downsample → half-resolution octahedral RG16
           → optional detail perturbation → GTAO or SSGI
```

Simple derivatives can cross silhouettes. Compare paired neighbors with [Wu’s extrapolation approach](https://atyuwen.github.io/posts/normal-reconstruction/), the [implementation comparison](https://gist.github.com/bgolus/a07ed65602c009d5e2f753826e8078a0) and the [shader illustration](https://www.shadertoy.com/view/fsVczR). Narrow bilateral smoothing can reduce faceting but soften creases.

```text
P(c) = reconstruct_view_pos(c, linear_depth(c), invProj)
dxL = P(c) - P(c - x)
dxR = P(c + x) - P(c)
dx = abs(depth_extrap_err(L)) < abs(depth_extrap_err(R)) ? dxL : dxR
Repeat the comparison along y to obtain dy.
N = normalize(cross(dx, dy))
Mark sky pixels invalid.
```

[Mikkelsen’s framework](http://mmikkelsen3d.blogspot.com/p/3d-graphics-papers.html) and [demo](https://github.com/mmikk/surfgrad-bump-standalone-demo) describe layering gradients. An image gradient from paint, baked AO, moving shadows, text or emission cannot establish height. Procedural relief can swim with lighting or texture LOD.

A half-resolution RG16 normal target takes 7.91 MiB with no history. Compare normal deltas on a striped road in dappled shade. Keep geometric normals if AO avoids silhouette halos. Reject detail that embosses paint or shadows. True parallax requires per-material UVs, tangent frames, height and view-dependent sampling. Track B needs a stable interface and separate owner-approved ADR.

### 5.2 Traversal and sampling — #12

[Research scope](https://github.com/Aristotelesqc/rtZwift/issues/12). Compare horizon slices for GTAO, stochastic short-to-medium rays for SSGI, long rays for reflections and short directional searches for contact shadows. Start with [McGuire and Mara’s DDA](https://jcgt.org/published/0003/04/04/paper.pdf). Compare thickness of the form `a + b × z`, jitter and the extra denoising required. [XeGTAO](https://github.com/GameTechDev/XeGTAO) also describes the cost of directional output.

Claude’s approximate model assumes R comparable passes with N rays **per pass**, cached tap cost c, and relative Hi-Z iteration cost k. The proposed range for k is 2–4.

```text
Build cost ≈ cost_per_byte × (bytes_read + bytes_written)
Bytes read ≈ 4 × full_pixels
Bytes written ≈ (full_pixels / 3) × (4 for R32F or 8 for RG32F)
Break-even per pass: N × c × (mean_linear_steps − k × mean_hiz_steps) > build_cost / R
```

The [three.js example](https://github.com/bhouston/three.js/pull/204) reports 123 versus 18 samples for a long 1080p shadow. At k = 4 this leaves 51 equivalent taps before construction cost. For 8–16 linear taps at k = 2, the hierarchy must average fewer than 4–8 iterations even before that cost.

A half-resolution R32F chain occupies about 10.5 MiB. A full RG32F hierarchy occupies about 84.4 MiB. First collect an SSGI step-count histogram. Claude suggests deferring when p95 is below 24 and reconsidering when the mean exceeds about 32. Treat the intervening cases as open.

### 5.3 Motion estimation and temporal reconstruction — #13

Start with two or three spatial À-Trous passes guided by depth and normals for [#6](https://github.com/Aristotelesqc/rtZwift/issues/6). For [#13](https://github.com/Aristotelesqc/rtZwift/issues/13), compare camera transforms, verified native velocities, optical flow, [SVGF](https://doi.org/10.1145/3105762.3105770) and [A-SVGF](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf). Treat public injector demonstrations as feasibility references only. Exclude frame generation and upscaling.

| Content | Camera reprojection | Native velocities | Optical flow |
| --- | --- | --- | --- |
| Static scenery | Useful with correct matrices | Useful | Usually plausible |
| Peloton | Reject independent motion | Check skinning | Partial |
| Spokes | Rotation missing | Check subpixel coverage | Aliasing risk |
| Pedaling limbs | Incorrect | Check skinning | Partial |
| Foliage | Wind breaks static assumption | Engine dependent | Noisy |
| Disocclusions | Reject by depth and normal | Same | Unreliable |

Verify motion units, sign and jitter. Combine depth agreement, normal dot product above 0.9, bounds and neighborhood clipping. Cap history at 0.9 and reduce it with confidence. Reject history on riders without verified motion. Reset on cuts, context changes, resize, world transitions, loading, menu transitions and any skipped frame.

Two R8 AO histories, two RGBA16F GI histories, RG16F moments, R32F depth and RG16 normals total about 59.33 MiB at half resolution. During a group ride, rotate the camera and inspect a confidence overlay against an independently checked rider mask. Prefer spatial filtering if beneficial history weights leave visible trails.

### 5.4 Selective reflections — #14

[Issue #14](https://github.com/Aristotelesqc/rtZwift/issues/14) and the [SSSR implementation discussion](https://interplayoflight.wordpress.com/2022/09/28/notes-on-screenspace-reflections-with-fidelityfx-sssr/) motivate testing roughness, normals and surface identity first. A horizontal, dark, low-variance patch may be shaded asphalt, a tunnel or a night road. Water may be absent from opaque depth. A native reflection may already occupy the same surface.

Suppress SSR without a verified mask, near unstable screen edges, on low-confidence misses, on surfaces with native reflections and during menus or transitions. A half-resolution RGBA16F hit buffer requires 15.82 MiB, plus 1.98 MiB for R8 confidence and any history. Inspect classification on water, dry roads, wet-looking streets, tunnels and night scenes before tracing a ray. Record false gloss separately from water coverage.

### 5.5 Directional and localized relighting — #15

The [relighting proposal](https://github.com/Aristotelesqc/rtZwift/issues/15) starts from pixels where albedo, direct light, ambient lighting, existing shadows and emission have already been combined. Added sun or contact shadows can duplicate those terms. Bent normals need environmental lighting information.

Bend-style shadow tracing needs a reliable light direction. Claude cited [coverage of Days Gone](https://wccftech.com/freak-o-system-days-gone-ps4-shadows/) and [two](https://github.com/qahtni/kcd1-far-contact-shadows/releases/tag/v2.0) [downstream implementations](https://github.com/fromsoftserve/BBFSS/releases). Check the upstream source and license independently.

Project the candidate direction as a debug arrow. Compare against native shadows in three worlds and at three times of day. Check dense shade and night scenes for spurious direct shadows. Defer the effect if orientation disagrees or the signal disappears. Retain AO as the simpler grounding candidate.

### 5.6 Edge-aware detail, AA and debanding — #16

For [#16](https://github.com/Aristotelesqc/rtZwift/issues/16), evaluate a domain-appropriate grade, CAS on compatible values and dither immediately before quantization. [Gjøl’s Banding in Games](https://loopit.dk/banding_in_games.pdf) is the source’s reference for triangular noise and endpoint clipping. Evaluate existing bands separately from new quantization artifacts.

A fused CAS pass may evaluate the grade for nine neighbors. Compare that ALU work with an intermediate target and a second pass. The [traffic correction](2026-12-29-rendering-research-backlog-claude-opus-5-6-notes.md#numerical-checks) accounts for both writing and reading the target.

[SMAA 1x](https://doi.org/10.1111/j.1467-8659.2012.03014.x) uses edge detection, blend weights and a neighborhood resolve. Review the area and search lookup assets separately. Test native filtering first. Use [Tu et al.](https://arxiv.org/pdf/2009.10804) as a video-domain reference for detecting bands, smoothing and applying new dither.

Inspect spokes for shimmer and ringing, fences for moiré, paint for halos, foliage for crawling noise and sky gradients for code-value steps. Sample a low-gradient sky region at 4K. Drop redundant filters if banding is absent or motion quality deteriorates.

### 5.7 Exposure, bloom and atmospheric depth — #17

[Issue #17](https://github.com/Aristotelesqc/rtZwift/issues/17) depends on identifying the color domain and upstream passes.

| Input | Proposed treatment |
| --- | --- |
| Verified scene-linear HDR | Quarter-resolution log-luminance histogram, robust percentile metering, bounded exposure, slow asymmetric adaptation and one display transform. |
| Display-referred LDR | Preserve native adaptation and tone mapping. Consider a gentle LUT and, at most, a narrow emissive-only night bloom test. |
| Unknown | Preserve native color until the evidence is sufficient. |

Try the 50th–90th percentile range with an emissive cap. Test faster darkening than brightening over seconds. For bloom, compare a 13-tap downsample with Karis weighting at the first level, tent upsampling and a small additive contribution. Claude cited [implementation discussion](https://github.com/VictorZakharov/last-stand/issues/1158), [another implementation](https://github.com/WrackedFella/moho/issues/503) and a [post-processing tutorial](https://mightyprofessionalgaming.com/tutorials/postfx-from-scratch.html).

Watch for repeated adaptation at tunnel exits, double fog and lost neon contrast. Stop automatic exposure if the host already supplies display-referred output.

Check the [minimal AgX discussion](https://github.com/MissingDeadlines/iolite/discussions/12), [downstream Filament reference](https://github.com/furbytm/SwiftLabGL) and [EaryChow port](https://github.com/allenwp/AgX-GLSL-Shaders/blob/main/EaryChow-AgX/earychow-agx-simplified-approximate.glsl) against the exact upstream revisions before reuse. Document the derivation of any independent implementation.

## 6. Cost model

### 6.1 Storage

Storage in MiB equals width × height × bytes per pixel divided by 2²⁰. A complete mip chain adds approximately one third. Full, half and quarter tiers contain 8,294,400, 2,073,600 and 518,400 pixels respectively.

| Format | Bytes/pixel | 3840 × 2160 | 1920 × 1080 | 960 × 540 |
| --- | ---: | ---: | ---: | ---: |
| R8 | 1 | 7.91 | 1.98 | 0.49 |
| R16F or RG8 | 2 | 15.82 | 3.96 | 0.99 |
| RGBA8, RGB10A2, R11G11B10F, R32F, RG16 or D24S8 | 4 | 31.64 | 7.91 | 1.98 |
| RGBA16F or RG32F | 8 | 63.28 | 15.82 | 3.96 |
| RGBA16F with four samples | 32 | 253.13 | — | — |

### 6.2 V1 first-touch traffic

The analytical model counts one read per distinct input texel per pass. Cache misses, compression, intermediate writes and actual fusion change physical traffic.

| Pass | Reads, MiB | Writes, MiB |
| --- | ---: | ---: |
| Linearize and downsample depth with mips | 31.64 | 7.91 + 2.64 |
| Half-resolution normals | 7.91 | 7.91 |
| Half-resolution GTAO | 10.55 + 7.91 | 1.98 |
| Denoise and bilateral upsample fused with composite | 1.98 + 7.91 + 31.64 | — |
| Composite, color transform, LUT, CAS and dither | 63.28 | 63.28 |
| Approximate total | 162.8 | 83.7 |

This represents about 246.5 MiB/frame or 14.4 GiB/s at 60 Hz. Switching both scene read and write from RGBA16F to RGBA8 saves about 63.3 MiB/frame. Use timer queries to determine execution cost.

### 6.3 Optional resources

- Temporal histories and guidance at half resolution use approximately 59.33 MiB for the proposed inventory.
- A bloom chain starting at half resolution uses approximately 21.1 MiB in RGBA16F or 10.5 MiB in R11G11B10F.
- A quarter-resolution R16F metering image uses 0.99 MiB plus a 256-bin histogram.
- A half-resolution RGBA16F SSGI hit target and a second ping-pong target use 15.82 MiB each.

### 6.4 External measurements reported by Claude

The figures below reproduce the supplied research claims. The sources, configurations and license terms have not been independently audited for this edition.

| Technique | Reported result | Context |
| --- | --- | --- |
| [XeGTAO High](https://github.com/GameTechDev/XeGTAO) | About 1.4 ms | RTX 3070, 4K, D3D12 compute |
| XeGTAO High | About 0.56 ms and 2.39 ms | RTX 2060 and i7-1195G7 integrated GPU respectively, 1080p |
| XeGTAO variants | Medium about two thirds of High, bent normals about 25% extra | Check the exact preset and baseline |
| [Original GTAO](https://www.iryoku.com/downloads/Practical-Realtime-Strategies-for-Accurate-Indirect-Occlusion.pdf) | 0.5 ms | PS4, paper’s half-resolution configuration |
| [SMAA 1x](https://doi.org/10.1111/j.1467-8659.2012.03014.x) | 1.02 ms | GTX 470, 1080p |
| [SVGF](https://doi.org/10.1145/3105762.3105770) | 4.4 ms at 720p and 10.2 ms at 1080p | TITAN X Pascal, OpenGL, path-traced GI |
| [A-SVGF temporal filter](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf) | 2 ms | 1080p, hardware unspecified in the supplied excerpt |
| [Hi-Z versus linear shadow walk](https://github.com/bhouston/three.js/pull/204) | 18 versus 123 samples per pixel | 1080p, three.js WebGPU |
| [WebGPU SSSR comparison](https://github.com/pmndrs/reflections/blob/main/docs/SPEC.md) | 0.56–1.1 versus 2.2–5.0 ms, raw flicker failed in three of four scenes | Hardware unspecified |
| [Bloom replacement](https://tobis.vision/notes/three-js-bloom-jimenez-dual-filter) | 8.2 to 0.9 ms | three.js, hardware unspecified |

### 6.5 Frame budget

Claude proposes reserving 1 ms for pacing variation. Validate this margin on the target system.

| Base GPU time | Raw headroom | After reserve | Candidate to test |
| ---: | ---: | ---: | --- |
| 8 ms | 8.67 ms | 7.67 ms | V1 plus half-resolution SSGI at four rays and two À-Trous steps only if the measured total fits 7.67 ms. |
| 12 ms | 4.67 ms | 3.67 ms | Reduced half-resolution GTAO and fused composite. |
| 15 ms | 1.67 ms | 0.67 ms | Passthrough or an exceptionally cheap output pass. |

At an 8 ms base, the full 8–9 ms target exceeds the proposed reserve. Measure frame pacing and GPU execution separately. CPU-bound scenes may hide GPU work while increasing latency. Assume no asynchronous overlap in planning.

## 7. Motion tests

1. Compare stock, disabled proxy, diagnostics, reference V1 and reference plus one change.
2. Cover daytime Watopia, dense shade, Neokyo at night, a tunnel round trip, a group of at least 20 riders, repeatable camera rotation, menus and resize without editing preferences.
3. Warm up for 120 seconds per scene. Run five randomized repetitions of at least 60 seconds per variant. Interleave comparisons to limit order effects.
4. Use asynchronous GPU timestamps or elapsed-time queries around injected work. Start with four or more slots, delay readback by at least three frames and skip unavailable results. Record presentation intervals independently.
5. Report p50, p95, p99 and the number and share of frames above 16.67 ms. Measure successive-frame luminance differences on static scenery with a stationary camera. Review wheels and riders in motion separately.
6. Validate HUD integrity with the reversible proof. Keep only anonymized measurements, crop or redact identifying overlays before retaining evidence and omit machine IDs, rider data, user paths and telemetry.

Report per-scene medians and baseline variability. Record confounders such as rider density, weather, time of day, thermal drift and boost behavior. Avoid claiming an improvement smaller than run-to-run variation.

## 8. Experiments and handoff

### First three experiments

| Experiment | Prerequisites and effort | Proposed stopping rule |
| --- | --- | --- |
| E1 — Stock headroom and color domain | Qualified passthrough, tracer, timing and no ReShade. Low to medium. | At base GPU p95 ≥ 14.5 ms, retain only passthrough or a fused grade experiment. |
| E2 — Native AO and AA, then GTAO | E1 and the #4 pass pipeline. Medium. | Check pre-existing SSAO in shade. Above 2.5 ms GTAO p95, try a lower preset or quarter resolution. |
| E3 — SSGI steps and temporal confidence | E2 and verified transforms for reprojection. Medium to high. | Defer Hi-Z below 24 linear steps at p95. Reject history on riders without verified motion. |

Claude proposes reviewing the boundary predicate as an architectural contract and recording reset and lifetime rules before introducing cross-frame state.

### Draft comments

These edited suggestions were not posted to the issue threads.

#### Issue #3 — Frame anatomy

> Measure stock 4K headroom, verify depth direction separately from clip range and characterize the color domain. Locate native AO and AA. Test the HUD predicate independently of stencil and UI middleware clues.

#### Issue #11 — Normals

> Separate geometric normals from procedural detail. Compare a detail-delta view on striped roads under moving shadows. Keep material parallax outside scope pending a stable interface and an ADR.

#### Issue #12 — Traversal

> Measure the distribution of linear steps before building a dedicated Hi-Z hierarchy. Compare depth prefiltering with conservative traversal data and include the cost of construction.

#### Issue #13 — Temporal reconstruction

> Begin with spatial À-Trous. Inspect history confidence during camera rotation in a group ride. Reject unsupported history on riders and measure whether static scenery actually flickers less.

#### Issue #14 — Reflections

> Require material evidence before adding SSR. Check whether water appears in opaque depth and whether dark roads produce false gloss.

#### Issue #15 — Lighting

> Compare projected light direction with shadows across three worlds and different times of day. Defer the effect if shadows conflict.

#### Issue #16 — Finishing

> Dither immediately before quantization. Compare the cost of repeated grade evaluations with an intermediate buffer. Check native AA and the provenance of lookup textures before adopting SMAA.

#### Issue #17 — Exposure

> Use a verified domain to choose the pipeline. Compare bounded exposure and restrained bloom for HDR. Preserve existing exposure and tone mapping for display-referred input.

### Decisive measurement

Measure the p95 GPU cost and presentation pacing of a dense group ride at 4K without ReShade. Keep stock and disabled-proxy observations distinct. Claude’s working hypothesis favors testing V1 plus spatial GI near 8 ms, a reduced V1 near 12 ms and passthrough near 15 ms. No native result in this report establishes those thresholds.
