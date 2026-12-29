# Rendering research backlog — shared research prompt

> Prompt prepared for Gemini Deep Research on 2026-12-28.
> Research scope: [rtZwift roadmap](https://github.com/Aristotelesqc/rtZwift/issues/1)
> and optional research tracks #11–#17. This prompt changes no architecture decision.

## Research reports

The project owner supplied the model names. Each report uses the English prompt below.

| Model | Research environment | Report | Editorial checks |
| --- | --- | --- | --- |
| Gemini Helium | Google AI Studio | [Edited report](2026-12-29-rendering-research-backlog-ai-studio.md) | [Review notes](2026-12-29-rendering-research-backlog-ai-studio-notes.md) |
| Claude Opus 5.6 | Anthropic research agent | [Edited report](2026-12-29-rendering-research-backlog-claude-opus-5-6.md) | [Review notes](2026-12-29-rendering-research-backlog-claude-opus-5-6-notes.md) |
| GPT-6.3 Astra | Codex | [Edited report](2026-12-29-rendering-research-backlog-gpt-6-3-astra.md) | [Review notes](2026-12-29-rendering-research-backlog-gpt-6-3-astra-notes.md) |
| Gemini Neon | Deep Research in the Gemini app | [Edited report](2026-12-29-rendering-research-backlog-gemini-neon.md) | [Review notes](2026-12-29-rendering-research-backlog-gemini-neon-notes.md) |

## Research prompt

~~~~text
# Deep Research — Which rendering improvements can rtZwift sustain at 4K and 60 Hz?

## 0. Your task

Investigate seven optional research tracks for rtZwift, an independent Windows OpenGL proxy for Zwift. Write the entire report in English, including the executive summary, tables, figure captions, technical briefs and proposed GitHub comments.

Answer three questions in order.

1. What can improve the moving image if the proxy can access only pre-HUD color and, at best, reliable depth?
2. Which additional observations would change the answer for each effect? Identify the smallest experiment that would settle each uncertainty.
3. Which combination would you choose when the base game leaves little GPU time? Include the option of leaving the image untouched.

Work as a real-time rendering researcher and a critical reviewer of GPU performance claims. Look for evidence against the most promising ideas. Conduct a literature and repository review. Design reproducible experiments. Do not modify files, install software, publish comments, make project decisions or claim to have run Zwift.

## 1. Establish the project baseline

Repository: https://github.com/Aristotelesqc/rtZwift

Record the research date, the Git revisions inspected and the date of the most recent relevant evidence. Read AGENTS.md, README.md, docs/adr/README.md and docs/adr/0001-export-forwarding.md on dev. Compare main, dev and PR #7 where relevant. Distinguish proposed work, merged code, isolated Windows tests and measurements taken inside Zwift.

Read the issues, acceptance criteria and discussion threads below. Treat owner decisions, accepted ADRs, reviewer hypotheses and external benchmarks as distinct sources of evidence.

- Roadmap: https://github.com/Aristotelesqc/rtZwift/issues/1
- Owner direction: https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8157759097
- Native passthrough qualification: https://github.com/Aristotelesqc/rtZwift/issues/2
- Frame anatomy: https://github.com/Aristotelesqc/rtZwift/issues/3
- Preliminary engine observations: https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8165986468
- Measurement recommendations: https://github.com/Aristotelesqc/rtZwift/issues/3#issuecomment-8193782129
- Pass infrastructure and profiling: https://github.com/Aristotelesqc/rtZwift/issues/4
- V1 visual foundation: https://github.com/Aristotelesqc/rtZwift/issues/5
- Indirect lighting and denoising: https://github.com/Aristotelesqc/rtZwift/issues/6
- Earlier research triage: https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8165199373
- Independent backlog review: https://github.com/Aristotelesqc/rtZwift/issues/1#issuecomment-8193774566

If a source is inaccessible, identify the gap and proceed using the constraints below. Never infer implementation or owner approval from a proposal alone.

## 2. Design constraints

- The target is a standalone Rust opengl32.dll proxy for x86_64-pc-windows-msvc with a native GLSL pipeline. Leave Zwift binaries, preferences, assets and configuration untouched.
- No ReShade runtime, add-on API, FX module or proprietary runtime dependency. Public documentation and visible results of commercial products may inform comparisons. Do not reproduce proprietary code, shaders or assets. Check licenses and attribution separately for source code, lookup textures, LUTs and other resources before proposing reuse in an AGPL-3.0-only project.
- Affect only the 3D scene before HUD composition. Restore every touched OpenGL state through RAII. Preserve the kill-switch, last valid program and clean passthrough. Skip injection when the boundary or a required input is uncertain.
- Exclude usernames, machine identifiers, local user paths, rider information, personal telemetry and private traces from all output.
- Target 3840 × 2160 at 60 Hz. The whole frame has 16.67 ms. The cumulative injected GPU targets are at most 5 ms for normals, GTAO and AgX, and 8–9 ms with SSGI and denoising. Charge optional effects against the remaining time. Keep the original V1 acceptance criteria intact.
- Reports of an OpenGL 4.6 Compatibility context, negative-one-to-one clip depth, startup resizing and NoesisGUI initialization came from a customized session with ReShade present. Treat them as leads for testing. Verify depth direction independently of clip range, color encoding independently of floating-point storage, and the HUD boundary independently of stencil transitions.

## 3. Investigate all seven tracks

For each track compare the stock image, the simplest viable method, a more advanced method and the option of dropping the effect. Explain assumptions, units, coordinate spaces, required inputs, failure modes, costs and the smallest experiment that could disprove the recommendation.

### #11 — Textured normals, surface detail and parallax
https://github.com/Aristotelesqc/rtZwift/issues/11

Compare depth-derived normals, discontinuity-aware neighbor selection, bilateral filtering, Mikkelsen-style surface gradients and stable procedural detail. Explain how painted markings and baked shadows can become false relief. Separate Track A, which operates in screen space, from Track B, which requires material-level information. Identify the missing data for true parallax mapping. Keep Track B outside the current scope unless a stable interface is demonstrated and the owner approves a separate ADR.

### #12 — Shared ray traversal and adaptive sampling
https://github.com/Aristotelesqc/rtZwift/issues/12

Compare linear stepping, McGuire and Mara’s perspective-correct DDA, hierarchical depth, adaptive thickness, stochastic sampling, multi-scale occlusion and bent normals. Separate the needs of GTAO, SSGI, reflections and contact shadows. Derive a break-even model for building a depth pyramid using ray count, steps saved, resolution, reuse across passes, memory traffic and cache assumptions. State when simple traversal wins.

### #13 — Motion estimation and temporal reconstruction
https://github.com/Aristotelesqc/rtZwift/issues/13

Start from spatial À-Trous denoising. Compare camera reprojection, native motion vectors if available, computed optical flow and SVGF. Analyze static scenery, packs of riders, rotating wheels, pedaling limbs, vegetation and disocclusions separately. Define confidence, history rejection and reset behavior across camera cuts, context changes, resizing, world transitions and menus. Exclude frame generation and temporal upscaling from the proposed scope.

### #14 — Selective reflections and specular lighting
https://github.com/Aristotelesqc/rtZwift/issues/14

Compare simple and stochastic screen-space reflections on water, dry and wet-looking roads, and night scenes. Compare classification from color and depth with a verified material mask. Address missing roughness, off-screen objects, screen edges, false gloss and double reflections. Specify when to suppress reflections completely.

### #15 — Directional and localized relighting
https://github.com/Aristotelesqc/rtZwift/issues/15

Compare contact shadows, directional occlusion and restrained local relighting. Distinguish incident lighting, albedo, emission and light already baked into the scene color. Explain what remains ambiguous without a reliable sun direction or material separation. Test for conflicting shadows and duplicated lighting in daylight, dense shade and night scenes.

### #16 — Edge-aware detail, antialiasing and debanding
https://github.com/Aristotelesqc/rtZwift/issues/16

Compare native antialiasing, SMAA 1x, CAS, local contrast, debanding and dithering. Evaluate ordering relative to the color transform and opportunities to combine passes. Use spokes, fences, road markings, sky gradients and moving foliage to assess blur, halos, ringing, banding and shimmer.

### #17 — Exposure, bloom and atmospheric depth
https://github.com/Aristotelesqc/rtZwift/issues/17

Provide separate pipelines for scene-linear HDR and already tone-mapped LDR. Examine AgX, ACES, LUTs, robust luminance histograms, slow exposure adaptation, multi-scale bloom, fog and aerial perspective. Consider double tone mapping, exposure pumping at tunnel exits, loss of neon contrast and conflicts with native weather effects.

## 4. Research standards

Start with the references in each issue and search independently for newer work and counterexamples. Prefer original papers, supplementary materials, Khronos specifications, technical conference presentations and documented public implementations. Seek at least two relevant technical sources per track where available. Identify shared sources and gaps.

Place citations next to material claims. Include author or organization, title, year, stable URL or DOI and the relevant section. Use commit permalinks for repository evidence. Distinguish marketing demonstrations, published measurements, analytical estimates, local observations and hypotheses. Never invent references, scores or GPU timings.

For techniques developed for DirectX, Vulkan or a deferred renderer, identify engine-only inputs, corresponding OpenGL and GLSL capabilities, minimum extensions and external proxy limitations. Explain disagreements between sources and where a method fails to transfer.

## 5. Deliverables

Return one self-contained English Markdown report suitable for docs/research/. Begin with a provenance note naming the research tool, model version if disclosed, date, repository revisions, limitations and the companion prompt filename 2026-12-28-rendering-research-backlog-prompt.md. State that recommendations are research inputs and change no ADR. Do not publish the report.

1. **One-page decision summary.** Rank all seven tracks by visible improvement in motion, GPU cost, integration risk, maintenance burden, engine dependence and evidence strength. Explain uncertainty and what would change the ranking. Challenge the initial preference for #11 A, #12 and #16. Avoid unsupported numerical precision.

2. **Input availability matrix.** Cover color alone, color with reliable depth, camera matrices, native motion data, material masks and lighting signals. Account for inputs that may be available independently. Include a missing or ambiguous HUD boundary. Mark each technique feasible, experimental, deferred or excluded in each applicable case and explain why.

3. **Frame-anatomy protocol for #3.** Draft a section suitable for docs/frame-anatomy.md. Include presenting versus bootstrap contexts, read and draw FBOs, attachments, formats, MSAA, viewport, sRGB state, depth, stencil, pass ordering and resizing. Identify false positives for HUD detection and propose a reversible scene-only proof. Distinguish absent, intermittent and unobserved signals.

4. **Seven technical briefs.** Give each candidate a pass diagram, concise original pseudocode where useful, transient and persistent resources, texture accesses, synchronization, conservative settings and measurable criteria for continuing or stopping. Include the outcome where the stock or simpler pipeline wins.

5. **Reproducible 4K cost model.** Cover full, half and quarter resolution. Define whether each factor applies per axis or to pixel count. Show formulas for pixels, bytes per pixel, MiB, reads and writes, mip chains, histories, ping-pong buffers and estimated traffic per second at 60 Hz. Separate theoretical estimates from published measurements and name the hardware and resolution of each published result. Show the remaining GPU time when the base game takes 8, 12 or 15 ms. Explain overlap and bottlenecks. Never infer GPU time solely from nominal bandwidth.

6. **Motion-based comparison protocol.** Compare stock, disabled proxy, diagnostics, the reference pipeline and one changed variable at a time. Include daytime Watopia, dense shade, Neokyo, tunnels, rider groups, camera rotation, menus and resolution changes. Specify warm-up, repetitions, asynchronous GPU timing, p50/p95/p99 frame times, frames over 16.67 ms, temporal stability, HUD integrity and privacy controls. Explain biases when scenes cannot be synchronized.

7. **Next experiments and handoff.** Propose the first three experiments after #2 and #3. State prerequisites, relative effort, expected outcome, stopping rule and any decision requiring an ADR. Finish with short English comments ready for #3 and each of #11–#17. Do not post them.

Before submitting, check every recommendation against a cited source, a verifiable observation or a clearly marked hypothesis. End with the most consequential unknown and the single measurement most likely to change your recommendation.
~~~~
