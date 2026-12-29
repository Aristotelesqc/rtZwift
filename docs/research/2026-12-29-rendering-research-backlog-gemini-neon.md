# Rendering Research Evaluation for `rtZwift` at 4K and 60 Hz

> **Provenance and Governance Note.** **Model & environment:** Gemini Neon (Deep Research in the Gemini app; model name supplied by the project owner, exact version undisclosed). **Date:** December 29, 2026. **Companion prompt:** [2026-12-28-rendering-research-backlog-prompt.md](2026-12-28-rendering-research-backlog-prompt.md). **Review notes:** [Editorial and arithmetic checks](2026-12-29-rendering-research-backlog-gemini-neon-notes.md).
>
> **Repository revisions inspected:** `main` at `74cb36f8e45c` (2026-12-28), `dev` at `42726bfd862d` (2026-12-28), and open PR #7 (`feat/milestone-1-proxy`) at `a0ee91407d7d` (2026-12-29, most recent repository evidence).
>
> **Limitations:** Zwift was not installed or executed, no native in-game GPU timings or screenshots exist yet, no repository files or issues were modified, and several external pages were inaccessible or truncated (documented explicitly under Evidence Gaps).
>
> **Editorial note:** This is a cleaned English Markdown edition of the raw pasted Deep Research export. Stray export span tags (`[span_*]`), unescaped table pipes, and bare LaTeX tokens were normalized for valid GitHub Markdown rendering, and three display equations stripped during clipboard export are flagged in the companion review notes. All recommendations, rankings, cost tables, GLSL sketches, and draft GitHub comments remain research inputs only and modify no Architecture Decision Record (ADR), V1 acceptance criterion, or issue priority.

## Contents

- [0. Executive Summary](#0-executive-summary)
- [1. Project Baseline, Governance, and Evidence Gaps](#1-project-baseline-governance-and-evidence-gaps)
- [2. Deliverable 1: One-Page Decision Summary](#2-deliverable-1-one-page-decision-summary)
- [3. Deliverable 2: Input Availability Matrix](#3-deliverable-2-input-availability-matrix)
- [4. Deliverable 3: Frame-Anatomy Protocol for #3](#4-deliverable-3-frame-anatomy-protocol-for-3)
- [5. Deliverable 4: Seven Technical Briefs](#5-deliverable-4-seven-technical-briefs)
- [6. Deliverable 5: Reproducible 4K Cost Model](#6-deliverable-5-reproducible-4k-cost-model)
- [7. Deliverable 6: Motion-Based Comparison Protocol](#7-deliverable-6-motion-based-comparison-protocol)
- [8. Deliverable 7: Next Experiments and Handoff](#8-deliverable-7-next-experiments-and-handoff)
- [9. The Most Consequential Unknown and the Decisive Single Measurement](#9-the-most-consequential-unknown-and-the-decisive-single-measurement)

## 0. Executive Summary

**1. What improves the moving image with pre-HUD color and reliable depth alone?** Under a strict color-and-depth-only external OpenGL proxy targeting 3840 × 2160 at 60 Hz, only a narrow set of techniques delivers consistent visual gains in motion without introducing shimmer, false embossed textures, duplicated native post-processing, or missed 16.67 ms deadlines. Discontinuity-aware depth-to-normal reconstruction (which belongs inside Milestone 3, #4, rather than optional research), short-range multi-radius horizon ambient occlusion (#5 / #12), boundary-safe triangular-PDF (TPDF) blue-noise output dithering fused into the final composite (#16), domain-matched color processing (true AgX only on verified scene-linear HDR; restrained display-referred contrast or 3D LUT adjustments on already tone-mapped LDR, #5 / #17), and linear-depth-gated Contrast Adaptive Sharpening (CAS) fused into that same composite pass (#5 / #16) provide the strongest motion quality per millisecond. Beyond V1, replacing separate GTAO and stochastic ray-marched SSGI with unified **Screen Space Indirect Lighting with Visibility Bitmask (SSILVB)** (#12) is a better-matched research candidate for Zwift's thin bicycle frames and wheels than building a shared Hi-Z depth pyramid upfront. Conversely, luminance-gradient microrelief normals (#11 A), custom GPU optical flow (#13), unmasked screen-space reflections (#14), localized or directional relighting (#15), standalone SMAA 1x over unverified native antialiasing (#16), and HDR-assumed auto-exposure, bloom, or fog (#17) carry high artifact or duplication risk when only pre-HUD color and depth are observable.

**2. Which additional observations change the answer, and what smallest experiment settles each?** Five independent native observations in #3 (clean stock Zwift, no ReShade) govern whether deferred tracks become viable or close as clean negative results. First, proving a deterministic, single-fire **3D-to-HUD boundary** via a reversible scene-only tint gates the entire proxy. Second, measuring the **actual dynamic range and native post-FX state** of the pre-HUD color target (pixel percentiles, fraction > 1.0, native bloom/fog/FXAA presence) settles #5, #16 standalone AA/debanding, and #17. Third, checking **depth attachment type, MSAA sample count, and opaque depth coverage on water and foliage** settles #4, #12, and #14. Fourth, inspecting read-only shader uniforms/UBOs for **stable camera View/Proj matrices or native motion vectors** settles static-world temporal reprojection in #13. Fifth, checking for **verified material masks (roughness, albedo, water) or a world-stable directional sun vector** is required before attempting #14, #15, or #11 B. Each technical brief below pairs its recommendation with a single-variable disproof experiment designed to fail fast before production shader work begins.

**3. Which combination fits when base Zwift leaves little GPU time?** Inside a hard 16.67 ms (60 Hz) frame budget, base-game GPU render time dictates the sustainable stack far more than theoretical shader elegance. If base Zwift consumes **8 ms** (8.67 ms remaining), V1 Foundation (≤ 5 ms) plus fused #16 dithering/depth-gated CAS fits comfortably, while full 8–9 ms SSGI sits directly on the 16.67 ms cliff — making unified #12 SSILVB (targeting ≤ 5.5–6.5 ms cumulative) preferable to preserve tail-frame headroom. If base Zwift consumes **12 ms** (4.67 ms remaining), even the 5 ms V1 budget overflows (−0.33 ms), forcing a lean half-resolution AO plus fused composite profile (≤ 3.0–3.5 ms) with zero SSGI and zero optional extra passes. If base Zwift consumes **15 ms** (1.67 ms remaining), **leaving the stock image untouched (`enabled = false`) is the primary recommendation**; a single fused color-only pass (domain-matched grade/LUT + mild CAS + TPDF dither, zero depth capture, ≤ 0.6–1.0 ms target) is justifiable only if p99 frame time stays strictly below 16.67 ms.

## 1. Project Baseline, Governance, and Evidence Gaps

As of December 29, 2026, `rtZwift` has an accepted low-level proxy architecture (ADR 0001) and an audited Milestone 1 implementation in open review (PR #7), but **no Rust rendering code has merged into `dev` or `main`, and zero measurements have been collected inside Zwift**. Separating merged owner decisions, proposed PR code, isolated Windows WGL tests, third-party customized logs, and external literature prevents building shader pipelines on unverified leads.

| Repository Artifact | Revision / Status (2026-12-29) | Verified Scope and Key Findings | Evidence Class |
| --- | --- | --- | --- |
| `main` | `74cb36f8e45c` (2026-12-28) | Governance (`AGENTS.md`), agent skills, PR template, initial `README.md` (planned `.def` linker forwarding), no `LICENSE`, no ADR 0001, no Rust crate. | Merged bootstrap docs only. |
| `dev` | `42726bfd862d` (2026-12-28) | Merges PR #9 (`AGPL-3.0-only` `LICENSE` + Zwift ToS disclaimer at `e18b9d4af45e`) and PR #10 (**Accepted** ADR 0001 at `0f3a1d03a6c3`, updating `docs/adr/README.md` and `README.md`). No Rust crate yet. | Merged owner decisions & Accepted ADR. |
| PR #7 (`feat/milestone-1-proxy`) | `a0ee91407d7d` (2026-12-29, Open) | 18 files (+3,996 / −2): standalone `rtzwift` (`cdylib` + `rlib`, `AGPL-3.0-only`, Rust `1.101.0`, `+crt-static`), 364 `x86_64` jump thunks + 4 WGL hooks (`wglDeleteContext`, `wglGetProcAddress`, `wglMakeCurrent`, `wglSwapBuffers`), Win64 SEH `.pdata=0x88`, `LastErrorGuard`, `GET_MODULE_HANDLE_EX_FLAG_PIN`, fail-closed `Config::default()`, explicit diagnostic opt-in `config.toml`, PII-scrubbed fallback logger. | Proposed unmerged code; passed 29 unit tests + isolated Windows PE/WGL suite (CI run `52574540153`). **Not run inside Zwift.** |
| Issues #1–#6, #11–#17 | Open roadmap & research backlog | #2–#6 define required V1 + SSGI milestones (≤ 5 ms V1; ≤ 8–9 ms with SSGI at 4K/60 Hz). Owner direction (`#1#issuecomment-8157759097`) forbids ReShade runtime/modules and keeps #11–#17 evidence-gated outside V1. | Owner constraints + reviewer hypotheses (GPT-6.2, Gemini, Codex). |
| Local Zwift `1.127.0` startup log | `#3#issuecomment-8165986468` (2026-12-28) | Reports OpenGL 4.6.0 Compatibility profile, `GFX_ZMapping_NegativeOneToOne`, 1920×1080 → 3840×2160 startup resize, `GFX_NoesisCreateDevice` + depth 12 → depth 15, `NO MSAA`, `gSSAO=1`, `gFXAA=1`. | **Contaminated local observation** (ReShade DLL + custom `ultra.txt` present). Lead for testing only. |

Because `rtZwift` is licensed under **`AGPL-3.0-only`**, every external code reference or lookup asset requires separate license verification prior to any reuse. Under the Free Software Foundation's compatibility guidance (*Various Licenses and Comments about Them*, `gnu.org/licenses/license-list.html`), **MIT**, **CC0 1.0**, and **Apache-2.0** works are one-way compatible with incorporation into an `AGPL-3.0-only` work provided copyright notices, license texts, and Apache `NOTICE` conditions are retained. In this report's preliminary inventory (pending independent pinned-revision verification before any reuse), that covers algorithmic inspiration or properly attributed selective reuse from Intel XeGTAO (MIT, `github.com/GameTechDev/XeGTAO`), AMD FidelityFX CAS, SPD, and SSSR (MIT, `github.com/GPUOpen-Effects/FidelityFX-CAS`), `iryoku/smaa` source and AreaTex/SearchTex LUTs (MIT, `github.com/iryoku/smaa`), Benjamin Wrensch's minimal polynomial AgX (MIT, `iolite-engine.com`), Stephen Hill's ACES fit (MIT, BakingLab), Krzysztof Narkowicz's ACES fit (CC0 / MIT, `knarkowicz.wordpress.com`), Christoph Peters' blue-noise textures (CC0 1.0, `momentsingraphics.de/BlueNoise.html`), and Bend Studio's screen-space shadows (Apache-2.0, Aldridge 2023). Conversely, Marty McFly's qUINT (All rights reserved, `github.com/martymcmodding/qUINT`), commercial iMMERSE Launchpad / ReLight / RTGI, and the proprietary NVIDIA Optical Flow SDK are strictly non-reusable. Furthermore, `github.com/sobotka/AgX` displays no explicit license on its main landing page, so its `.cube` or OCIO LUT files must not be copied without independent licensing clearance.

**Shared Sources and Evidence Gaps:** Several foundational references span multiple tracks — most notably Intel XeGTAO (#11, #12), McGuire & Mara 2014 (#12, #14), Jimenez et al. 2016 (#12, #15), Barrow & Tenenbaum 1978 / Weiss 2001 (#11, #15), and Khronos OpenGL 4.6 specifications (#3, #11–#17). Six specific external sources were inaccessible or lacked granular benchmark tables during review: (1) `playerunknownproductions.net` (referenced in #17) was unreachable; (2) Hillaire's EGSR 2020 full PDF failed direct fetch, so Section 7 GPU timings are absent even though Sections 4–5.5 architecture and 32×32×32 volume specs were verified; (3) AMD's FidelityFX CAS and SSSR SDK manual pages omitted per-pass ms timings and the external reflection-denoiser subpage; (4) `iryoku.com/smaa/` paper PDF and supplementary downloads were unavailable, so SMAA performance relies on Intel's independent 4K CMAA2 comparative whitepaper; (5) Pikulsky's JCGT 2026 SVGF optimization PDF and Dammertz et al. 2010 Table 1 per-pass timings were unavailable beyond abstract/summary speedup ranges (1.3–2.5×); and (6) Godot's post-processing snippet omitted the auto-exposure, bloom, and fog subsections. No missing numbers were extrapolated.

## 2. Deliverable 1: One-Page Decision Summary

Earlier backlog triage by Gemini (`#1#issuecomment-8165199373`) and Codex (`#1#issuecomment-8193774566`) grouped **#11 A, #12, and #16** together as the first optional tracks to evaluate. Examining GPU memory traffic, single-layer depth physics, and temporal behavior in motion **challenges that unsplit grouping**: #11 A and #16 each bundle a low-cost hygiene improvement with an expensive or artifact-prone filter, whereas #12's Hi-Z depth pyramid loses to simpler traversal or unified visibility-bitmask horizon sampling unless multiple long-ray passes amortize its build cost. Splitting bundled tracks produces the calibrated priority scorecard below without inventing arbitrary numerical scores.

| Rank | Track & Sub-Technique | Motion Visual ROI | 4K GPU Cost | Integration Risk | Maintenance Burden | Engine Dependence | Evidence Strength | Recommended Disposition |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **1** | **#16 (Fused):** Output TPDF blue-noise dither + depth-gated CAS inside #5 composite | **Med-High** (prevents 8-bit banding & silhouette halos) | **Negligible** (0 extra passes; 4 KiB LUT) | **Low** | **Low** | **Low** (color + depth only) | **Strong** (Gjøl 2014; Linelight 2022; AMD CAS) | **Fold into #5 / Test #1** |
| **2** | **#12 (Unified / Simple):** SSILVB bitmask AO+IL vs. multi-radius GTAO + strided 2D DDA | **High** (grounds thin bikes/spokes; lowers SSGI noise) | **Low-Med** (+0.01–0.02 ms bitmask ALU over GTAO at 1080p) | **Low-Med** | **Low-Med** | **Low** (color + depth only) | **Strong** (Therrien 2023; McGuire & Mara 2014; XeGTAO) | **Test #2 (before Hi-Z)** |
| **3** | **#13 (Static Reproj):** Half-res static-world camera reprojection + Salvi variance clip (spatial fallback on riders) | **Med-High** (only if spatial #6 SSGI flickers) | **Med** (~39.6 MiB pers.; 5.97 GB/s stream) | **Med-High** (cut & rider ghosting) | **Med** | **High** (needs stable View/Proj in #3) | **Strong** (Salvi 2016; Yang et al. 2020) | **Gated Test #3 (only if #6 flickers + matrices exist)** |
| **4** | **#11 A (Geo Normals):** Discontinuity-aware depth normals (move to #4) + optional half-res bilateral smooth | **Med** (reduces faceted AO only; cannot fix native shading) | **Low** (in #4) to **Med-High** (full-4K 5×5 smooth: 101.5 GB/s uncached) | **Low** (discont.) / **Med** (blurring thin frames) | **Low** | **Low** | **Strong** (Turánszki 2019; XeGTAO) | **Discont. in #4; smooth half-res only if faceting shown** |
| **5** | **#12 (Hi-Z Pyramid):** Shared single-pass (SPD) depth hierarchy for long rays | **Low-Med** (speedup only, not quality; NPOT/divergence bugs) | **Med** (build + barrier; loses on short SSGI rays) | **Med** (NPOT odd mips; stuck-ray bugs) | **Med** | **Low** | **Mixed** (Uludağ 2014 vs. Grenier 2017 & break-even model) | **Defer unless long-ray profiling shows net savings** |
| **6** | **#17:** Domain-gated adaptive exposure, 6-mip Jimenez bloom & aerial perspective | **Conditional** (High on HDR; **Negative** on LDR) | **Low-Med** (hist 0.25 GB/s; bloom 2.65 GB/s stream) | **High** (double tone map, tunnel pumping, weather clash) | **Med** | **Very High** (HDR vs. LDR & native bloom/fog) | **Strong** (Jimenez 2014; Opsenica 2019; Hillaire 2020) | **Defer pending #3 color-domain verdict; default OFF** |
| **7** | **#16 (Standalone AA/Deband):** Full-4K SMAA 1x and stochastic spatial debanding | **Low** (cannot recover subpixel spokes; duplicates FXAA) | **Med-High** (SMAA ~3× CMAA2 ≈ 0.7–1.5 ms 4K; 47.6 MiB) | **Med** (double-AA blur; texture softening) | **Low-Med** | **High** (depends on Zwift `gFXAA`/MSAA) | **Strong counter-evidence** (Intel CMAA2 whitepaper) | **Defer; reject if native AA/MSAA is active** |
| **8** | **#11 A (Microrelief) & #13 (Optical Flow):** Luminance-gradient detail normals; custom GLSL optical flow / SVGF | **Low / Negative** (painted lines become 3D bumps; leg/spoke smear) | **High** (flow + 5-pass SVGF: 153+ GB/s uncached) | **Very High** (ill-posed intrinsic & aperture failures) | **High** | **Med** (color+depth, lacks albedo/MVs) | **Strong counter-evidence** (Weiss 2001; NVOFA KITTI OCC 26–29%) | **Defer / Likely negative result** |
| **9** | **#15:** Directional contact shadows (Bend-style) and localized relighting | **Low-Med** (contact) / **Negative** (fake lights) | **Med** (full-4K 16-step march: 32.4 GB/s uncached) | **Very High** (double darkening in shadows; conflicting sun) | **High** | **Very High** (needs world sun vector + shadow separation) | **Strong counter-evidence** (ReLight docs; NVForever combiner) | **Defer; exclude local relighting without G-buffer** |
| **10** | **#14 & #11 B:** Selective SSR (without material mask) & per-draw material-space POM | **Negative** (wet dry roads; double water reflections) / **Out of Scope** | **High** (~4 ms 1440p community SSR ref; per-draw hooks) | **Very High** (false gloss; update-fragile shader hooks) | **Very High** | **Extreme** (roughness/water mask; UVs/tangents) | **Strong counter-evidence** (qUINT SSR; FFX SSSR; Tatarchuk 2006) | **Exclude #11 B (needs ADR); Exclude #14 without verified mask** |

### Why the Initial Preference for #11 A, #12, and #16 Needs Revision

Three specific counter-arguments show why treating #11 A, #12, and #16 as an undifferentiated Tier-1 block misallocates engineering effort. First, **#11 A lacks a legitimate high-frequency lighting consumer.** Discontinuity-aware geometric normals belong inside #4, not optional research. Beyond that, synthesizing detail normals from screen-space luminance (iMMERSE Launchpad public guide) treats already-lit color as surface height, turning painted lane lines, jersey graphics, and cast tree shadows into false embossed ridges (the classic ill-posed intrinsic-image problem formalized by Barrow & Tenenbaum 1978 and Weiss, ICCV 2001). Because Zwift's direct sunlight is already baked into the color buffer, GTAO integrates geometric depth horizons rather than micro-height relief, and half-resolution denoised SSGI blurs fine high-frequency detail, luminance microrelief has almost no valid lighting consumer unless direct relighting (#15) exists.

Second, **#12's shared Hi-Z depth pyramid is mismatched to `rtZwift`'s primary rays.** Horizon GTAO relies on a *weighted-average* depth mip chain (`XeGTAO_DepthMIPFilter`, Intel MIT), whereas a conservative min/max Hi-Z tree dilates foreground silhouettes and darkens AO. Moreover, 3840 × 2160 and 1920 × 1080 are non-power-of-two (NPOT) resolutions whose mips 3–6 produce odd dimensions (240×135, 120×67, 60×33), causing standard 2×2 AMD FidelityFX SPD reductions to omit the last row or column unless padded. Under realistic warp divergence (α ≈ 1.6×), a 16-step perspective-correct 2D DDA ray must finish in fewer than 10 Hi-Z steps just to break even on traversal before paying for pyramid construction and synchronization barriers. Testing **SSILVB** (Therrien, Levesque & Gilet, *The Visual Computer* 2022/2023, `arXiv:2301.11376`) directly targets thin bicycle-spoke over-occlusion and diffuse GI noise without a Hi-Z build pass.

Third, **#16's standalone SMAA 1x and spatial debanding duplicate native stages at high 4K cost.** Fusing boundary-safe TPDF blue-noise dithering and a depth-edge gate for CAS into #5's existing composite pass adds zero extra passes or DRAM traffic (see review notes regarding depth-read accounting for depth-gated CAS). By contrast, standalone SMAA 1x adds three full-4K passes, ~47.6 MiB of transient VRAM, and roughly 3× (2×–4×) the GPU cost of FXAA or CMAA2 according to Intel's CMAA2 benchmarks, cannot reconstruct missing subpixel rotating bicycle spokes, and risks double-blurring textures if Zwift's native `gFXAA=1` is already active.

**Uncertainty and What Would Change the Ranking:** Four native #3/#6 measurements would reorder this table immediately. If #3 confirms an **un-tonemapped scene-linear HDR** pre-HUD buffer (`RGBA16F` with values > 1.0 and no native bloom), #17 (robust histogram exposure and subtle 6-mip Jimenez bloom) advances into the top three. If #3 reveals **zero native antialiasing** (`gFXAA=0`, 0× MSAA) or severe source-level 8-bit sky banding, #16 standalone CMAA2/SMAA 1x and selective input debanding become viable. If #6 shows unacceptable spatial À-Trous flicker in motion *and* #3 exposes stable View/Proj matrices, #13 static camera reprojection becomes mandatory for SSGI. Finally, if #3 unexpectedly reveals genuine deferred G-buffer attachments (roughness, normals, albedo, or a sun-direction uniform), #14 and #15 move from Excluded/Deferred to Experimental.

## 3. Deliverable 2: Input Availability Matrix

Signals in an external OpenGL proxy may appear independently — for example, Zwift could expose camera matrices in a UBO while remaining strictly forward-rendered with no roughness attachment, or provide clean opaque depth while rendering water without depth writes. Status labels enforce strict gates: **Feasible** (well-posed with available inputs and bounded risk), **Experimental** (implementable as a diagnostic prototype, default OFF, high artifact/cost uncertainty), **Deferred** (blocked by missing primary inputs or outperformed by simpler baselines), and **Excluded** (mathematically ill-posed, violates pre-HUD or fail-closed invariants, or requires a separate owner-approved ADR).

| Technique / Sub-Track | Missing or Ambiguous HUD Boundary | Color Alone (LDR) | Color Alone (Verified Scene-Linear HDR) | Color + Reliable Depth (No Matrices / MVs / Masks / Lights) | + Camera View/Proj History (Independent) | + Native Motion Vectors (Independent) | + Verified Material Masks (Roughness / Albedo / Water) | + Verified Lighting Signals (Sun Dir / Env Probe) | Primary Technical Rationale |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Core Gate:** Any injected pass (#4–#17) | **Excluded (Skip)** | Proceed (color-only) | Proceed (color-only) | Proceed | Proceed | Proceed | Proceed | Proceed | Non-negotiable pre-HUD invariant; uncertain boundaries must pass stock frame untouched. |
| **#11 A:** Discontinuity-aware depth normals (in #4) | **Excluded** | **Excluded** | **Excluded** | **Feasible** | **Feasible** | **Feasible** | **Feasible** (skip if native normal G-buffer exists) | **Feasible** | Needs depth only (Turánszki 2019 / XeGTAO); native normals supersede reconstruction. |
| **#11 A:** Edge-aware bilateral normal smoothing | **Excluded** | **Excluded** | **Excluded** | **Experimental** (half-res only) | **Experimental** | **Experimental** | **Deferred** (redundant if smooth native normals exist) | **Experimental** | Only justified if #4 normals show faceting in GTAO/SSGI; full-4K 5×5 traffic (101.5 GB/s uncached) is too heavy. |
| **#11 A:** Luminance-gradient microrelief normals | **Excluded** | **Excluded** | **Excluded** | **Deferred** | **Deferred** | **Deferred** | **Experimental** (only with true albedo) | **Experimental** (needs direct relighting consumer) | Lit color conflates painted lines and cast shadows with height; no direct-light consumer without #15. |
| **#11 A:** World-anchored 3D procedural / triplanar detail | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Deferred** (leaks onto riders/skin without mask) | **Excluded** | **Experimental** (requires both `invViewProj` + road mask) | **Experimental** | Mikkelsen (2020) volumetric gradients need stable world position *and* surface masks to spare riders/jerseys. |
| **#11 B:** Material-space normal mapping / POM | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Excluded** (needs per-draw UVs/shader hooks + ADR) | **Excluded** | Breaks pre-HUD post-process scope; requires coherent UVs, height fields, and owner-approved ADR. |
| **#12:** Multi-radius GTAO + SSILVB bitmask AO+IL + strided 2D DDA | **Excluded** | **Excluded** | **Excluded** | **Feasible** | **Feasible** | **Feasible** | **Feasible** (true albedo unlocks Jimenez Eq. 33 multi-bounce) | **Feasible** (env probe unlocks bent normals) | Self-contained on color + depth; multi-bounce polynomial requires true albedo, not lit color. |
| **#12:** Shared Hi-Z depth pyramid (SPD) | **Excluded** | **Excluded** | **Excluded** | **Deferred** (unless long-ray profiling wins) | **Deferred** | **Deferred** | **Experimental** (if #14 SSR joins SSGI) | **Experimental** (if long contact rays join SSGI) | Break-even requires multi-pass long-ray reuse; hurts GTAO and adds NPOT odd-mip complexity. |
| **#13:** Spatial 2–3 pass À-Trous denoiser (baseline #6) | **Excluded** | **Excluded** | **Excluded** | **Feasible** | **Feasible** | **Feasible** | **Feasible** (albedo demodulation preserves texture) | **Feasible** | Zero motion dependency; safe baseline for moving pelotons and pedaling limbs. |
| **#13:** Static camera reprojection + variance clipping | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Experimental** (static world only; spatial fallback on riders) | **Feasible** (superseded by native MVs) | **Experimental** | **Experimental** | Requires verified View/Proj history; moving riders/limbs must reject history cleanly. |
| **#13:** Custom GLSL optical flow / NVOFA / Full SVGF | **Excluded** | **Excluded** | **Excluded** | **Deferred** (flow) / **Excluded** (NVOFA) | **Deferred** | **Feasible** (SVGF-lite if native MVs + albedo exist) | **Deferred** (still requires MVs) | **Deferred** | Flow fails on spokes/occlusions; NVOFA lacks OpenGL & vendor neutrality; SVGF needs MVs + albedo. |
| **#14:** Selective SSR (heuristic vs. material-gated) | **Excluded** | **Excluded** | **Excluded** | **Excluded** (heuristic false gloss) | **Excluded** | **Excluded** | **Experimental** (only with roughness + opaque water depth) | **Experimental** (env probe aids edge miss fallback) | Without roughness/material mask and water depth, SSR turns dry tarmac glossy and doubles water reflections. |
| **#15:** Directional contact shadows / local relighting | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Excluded** | **Deferred** (still needs sun direction) | **Experimental** (contact shadows only; **Excluded** for local lights) | Without verified sun vector, shadows contradict native sun; without shadow separation, dark interiors double-darken. |
| **#16:** Fused TPDF blue-noise dithering & depth-gated CAS | **Excluded** | **Feasible** (dither + standard CAS) | **Feasible** (dither + linear CAS) | **Feasible** (adds depth silhouette gate) | **Feasible** | **Feasible** | **Feasible** | **Feasible** | Zero extra passes; depth gate suppresses dark/bright halos around riders against sky. |
| **#16:** Standalone SMAA 1x & spatial debanding | **Excluded** | **Experimental** (only if native AA off / input banded) | **Deferred** (deband unneeded on 16F; AA conditional) | **Experimental** (depth-predicated SMAA if native AA off) | **Experimental** | **Experimental** | **Experimental** | **Experimental** | Duplicates native `gFXAA`/MSAA if active; spatial AA cannot reconstruct missing subpixel spokes. |
| **#17:** Auto-exposure histogram, 6-mip bloom, aerial fog | **Excluded** | **Excluded** (HDR exposure/bloom); **Feasible** (mild LDR grade) | **Experimental** (histogram + subtle bloom if native bloom absent) | **Deferred** (fog clashes with weather & transparents) | **Deferred** | **Deferred** | **Experimental** (emissive mask isolates neon bloom) | **Experimental** (sun dir + sky LUT for aerial perspective) | LDR double tone mapping & thresholded bloom degrade contrast; aerial fog requires sky/transparent separation. |

## 4. Deliverable 3: Frame-Anatomy Protocol for #3

The draft specification below is structured for direct inclusion in `docs/frame-anatomy.md`, synthesizing the five-signal discovery checklist (`#3#issuecomment-8165199749`), Codex's measurement discipline (`#3#issuecomment-8193782129`), and OpenGL 4.6 specification invariants.

### Draft Specification for `docs/frame-anatomy.md`: Native Discovery and Pre-HUD Verification Protocol

#### 1. Clean Baseline and Context Provenance

All measurements recorded in `docs/frame-anatomy.md` must come from a **clean stock Zwift installation** with zero third-party OpenGL injectors (no ReShade DLL, no overlays) and unmodified Zwift configuration files (`data/configs/*.txt` and `prefs.xml`). The preliminary Zwift `1.127.0(170035)` startup log (`#3#issuecomment-8165986468`) came from a customized session with ReShade and custom `ultra.txt` settings; treat its signals (OpenGL 4.6.0 Compatibility profile, `GFX_ZMapping_NegativeOneToOne`, 1920×1080 → 3840×2160 startup resize, and NoesisGUI depth/stencil transition) strictly as instrumentation leads to test independently, never as established stock behavior.

1. **Bootstrap versus presenting contexts:** Record every `HGLRC` created via `wglCreateContext` or `wglCreateContextAttribsARB`, bound via `wglMakeCurrent`, evicted via `wglDeleteContext`, and observed active at `wglSwapBuffers` (building on PR #7 `src/hooks.rs`). Verify that the presenting `HGLRC` is the same context issuing 3D world draws, and confirm whether Zwift presents through `opengl32.dll!wglSwapBuffers` or dispatches through `gdi32.dll!SwapBuffers`.
2. **Profile and capability audit on the presenting context:** Log `GL_VERSION`, `GL_MAJOR_VERSION`, `GL_MINOR_VERSION`, `GL_CONTEXT_PROFILE_MASK` (Core vs. Compatibility), `GL_CONTEXT_FLAGS`, and support for compute shaders (OpenGL 4.3+ core), `glClipControl` (OpenGL 4.5+ core), `GL_ARB_direct_state_access`, `GL_KHR_shader_subgroup`, and `GL_ARB_timer_query`. If the presenting context uses Compatibility Profile, `GLStateGuard` must avoid Core-only invariants (never assume a non-zero VAO is bound, and preserve fixed-function or client state if touched).

#### 2. Single-Frame Structural Trace Capture Matrix

Trigger a one-frame structural tracer via hotkey (`F9`) or `config.toml` flag so normal frames incur zero tracing overhead. Record every intercepted call in exact submission order with a monotonic event index `seq` on the presenting context:

| Trace Category | Hooked / Queried OpenGL Calls & State | Exact Fields Recorded per Event | Decision Settled |
| --- | --- | --- | --- |
| **FBO & Pass Ordering** | `glBindFramebuffer` (`GL_DRAW_FRAMEBUFFER`, `GL_READ_FRAMEBUFFER`, `GL_FRAMEBUFFER`), `glDrawBuffers`, `glReadBuffer`, `glBlitFramebuffer`, `glClear`, `glClearBuffer*` | Bound draw/read FBO IDs, active draw-buffer targets, blit source/dest rects, mask bits (`COLOR`/`DEPTH`/`STENCIL`), filter (`GL_NEAREST` vs. `GL_LINEAR`). | Separates shadow maps, native post-FX FBOs, MSAA resolves, 3D scene target, and FBO 0 HUD passes. |
| **Attachments & MSAA** | `glGetFramebufferAttachmentParameteriv` for `COLOR_ATTACHMENT0..7`, `DEPTH_ATTACHMENT`, `STENCIL_ATTACHMENT`, `DEPTH_STENCIL_ATTACHMENT` (or default `GL_BACK_LEFT`/`GL_DEPTH`/`GL_STENCIL`); `glGetTexLevelParameteriv` / `glGetRenderbufferParameteriv` | Object type (`TEXTURE` vs. `RENDERBUFFER`), object handle, width × height, internal format (`GL_RGBA8`, `GL_SRGB8_ALPHA8`, `GL_RGBA16F`, `GL_R11F_G11F_B10F`, `GL_DEPTH24_STENCIL8`, `GL_DEPTH32F_STENCIL8`), `GL_SAMPLES`, `GL_SAMPLE_BUFFERS`. | Determines forward vs. deferred G-buffer layout, MSAA sample count, and whether depth is directly sampleable. |
| **Color Encoding & Dynamic Range** | `glIsEnabled(GL_FRAMEBUFFER_SRGB)`, `GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING`, plus a **diagnostic GPU min/max/percentile readout** of the candidate scene color attachment | `GL_FRAMEBUFFER_SRGB` enable bit, reported color encoding (noting historical desktop NVIDIA WGL driver quirks that misreported `GL_LINEAR` on sRGB default framebuffers), empirical RGB min, p50, p99, max, % > 1.0, and visual check for native bloom/fog/vignette. | **Verifies color encoding independently of float storage or sRGB flags**; clamped `[0, 1]` values with baked bloom indicate already tone-mapped LDR. |
| **Depth Clip Range & Direction** | `glClipControl`, `glDepthRange` / `glDepthRangef`, `glClearDepth`, `glDepthFunc`, `glDepthMask`, `glEnable`/`glDisable(GL_DEPTH_TEST)`, plus sampled depth values on near rider, mid road, distant hill, and sky | Clip origin (`LOWER_LEFT`/`UPPER_LEFT`), depth mode (`NEGATIVE_ONE_TO_ONE` vs. `ZERO_TO_ONE`), clear value (`1.0` vs. `0.0`), compare func (`LESS`/`LEQUAL` vs. `GREATER`/`GEQUAL`), empirical near/far/sky samples, and whether water or foliage write depth. | **Verifies depth direction independently of clip range**; `GFX_ZMapping_NegativeOneToOne` alone does not establish standard-Z vs. reversed-Z. |
| **Viewport, Scissor & Resize** | `glViewport`, `glScissor`, `glEnable`/`glDisable(GL_SCISSOR_TEST)`, window client rect | `(x, y, w, h)` transitions across startup (1920×1080 → 3840×2160), alt-tab, windowed/fullscreen toggles, and any dynamic render scaling. | Ensures internal capture FBOs reallocate cleanly on resize without Frame-1 assumptions. |
| **Stencil & HUD Signals** | `glEnable`/`glDisable(GL_STENCIL_TEST)`, `glStencilFunc*`, `glStencilOp*`, `glStencilMask*`, `glEnable(GL_BLEND)`, `glBlendFunc*` | Pass index of stencil clears/enables, reference/mask values, and blend-mode transitions (including premultiplied alpha used by NoesisGUI). | Maps NoesisGUI vector clipping while exposing any earlier 3D stencil passes. |
| **Uniforms, UBOs & Programs** | Read-only program introspection on representative 3D draws (`glUseProgram`, `glBindBufferRange`, `glGetActiveUniform`, `glGetProgramInterfaceiv`) | Active uniform/UBO names and layouts matching `mat4` camera candidates, `vec3`/`vec4` sun candidates, and sampler bindings — **never redistributing shader source**. | Determines whether camera matrices (#13), sun direction (#15), or material metadata (#11 B, #14) are reliably observable. |
| **Native 4K GPU Baseline** | Non-stalling `GL_TIME_ELAPSED` ring query around native 3D + HUD passes at 3840 × 2160 | Clean-stock Zwift native GPU time (ms) in Watopia daytime, Jungle shade, Neokyo night, and a peloton. | Measures exact remaining headroom inside 16.67 ms before committing to #5/#6 budgets. |

#### 3. OpenGL 4.6 Multisample Depth Resolve Constraint

If #3 detects `GL_SAMPLE_BUFFERS > 0` on Zwift's 3D scene FBO, **`glBlitFramebuffer` must not be assumed to yield a deterministic resolved depth map**. Under OpenGL 4.6 Section 18.3.2 (*Blitting Pixel Rectangles*), blitting `GL_DEPTH_BUFFER_BIT` mandates `GL_NEAREST` filtering, identical source and destination dimensions when multisampled, and matching depth/stencil internal formats — raising `GL_INVALID_OPERATION` otherwise — and resolves multisampled depth in an **implementation-dependent manner** bounded only between the minimum and maximum sample depths per pixel. The #3 trace must therefore identify whether the multisampled depth attachment is a **texture** (`GL_TEXTURE_2D_MULTISAMPLE`, enabling deterministic custom GLSL `texelFetch` min/max/sample-0 resolve in #4) or a **renderbuffer** (`GL_RENDERBUFFER`, requiring `glBlitFramebuffer(..., GL_DEPTH_BUFFER_BIT, GL_NEAREST)` into a matching-format single-sampled FBO plus edge-stability inspection on thin bicycle silhouettes).

#### 4. False Positives for HUD Detection and Reversible Scene-Only Proof

No single OpenGL state toggle reliably separates 3D world rendering from 2D HUD composition. The tracer must test and reject four common false-positive triggers:

| Candidate Trigger | Known 3D False Positives | Disambiguation Check Required |
| --- | --- | --- |
| `glDisable(GL_DEPTH_TEST)` | Skybox/skydome passes, native full-screen post-processing (SSAO, bloom, FXAA, vignette), screen-space sun rays, and lens-flare passes. | Must fire *after* all 3D geometry and native 3D post-passes on the presentation target, immediately prior to UI draws. |
| `glEnable(GL_STENCIL_TEST)` / depth 12 → 15 | 3D shadow volumes, planar water reflections, decal masks, or NoesisGUI **offscreen** atlas/VisualBrush passes executed *before* binding the presenting framebuffer. | Verify presentation FBO ID, full presentation viewport, and confirm zero earlier 3D stencil usage across every Zwift world. |
| `glBindFramebuffer(0)` | Early backbuffer clears, native blits from scene FBO to backbuffer prior to native FXAA/tonemap, or intermediate passes. | Inspect draw-call sequence and attachment state before and after the bind to confirm 3D scene color and depth are finalized. |
| `glEnable(GL_BLEND)` | Transparent water, sunglasses, alpha-blended foliage, road decals, and hologram banners. | Occurs continuously during 3D rendering; useful only as a secondary corroborator alongside FBO, depth-test, and viewport state. |

**Reversible Scene-Only Proof:** Once a composite multi-condition predicate is formulated (for example: *presenting context active ∧ FBO matches resolved 3D target ∧ viewport equals presentation dimensions ∧ transition event fires once since last `wglSwapBuffers` ∧ valid color+depth attachments present*), prove it using a **reversible, conspicuous scene-only shader** (such as a translucent cyan tint or diagonal split-screen tint on the 3D target) inside an RAII `GLStateGuard` saving and restoring read/draw FBOs, program, VAO, viewport, scissor, blend state/equations, color/depth/stencil masks, depth/stencil/cull/sRGB enables, active texture unit, and texture/sampler bindings. Validate across **seven mandatory states**: (1) Watopia daytime ride, (2) Watopia Jungle shade, (3) Makuri Islands Neokyo night, (4) main menu / route selection, (5) world loading transition, (6) pause / settings overlay, and (7) ride summary plus live window resize. Proof passes only if: (a) the tint applies **exactly once** to the 3D world, (b) every opaque 2D HUD element (watts, cadence, minimap, leaderboard, chat, menus) shows **0 LSB pixel difference** against stock (evaluate translucent HUD overlays separately per review notes), (c) `glGetError()` introduces zero new errors, and (d) unrecognized frames (menus, loading screens, or post-update layout shifts) cleanly take the **fail-closed skip path** with a single rate-limited diagnostic log entry.

#### 5. Signal Classification Taxonomy and Privacy Controls

Every row in `docs/frame-anatomy.md` must classify each signal into one of four states so downstream work never confuses an untested signal with an absent one:

- **Verified Reliable:** Observed consistently across all 3D riding scenes, camera angles, and resizes on clean stock Zwift, with verified units/formats and passing scene-only proof.
- **Intermittent / Scene-Dependent:** Present only in specific worlds, graphics profiles, or frames (e.g., Ultra profile only, absent in menus, or missing on transparent water) — requires an explicit runtime fallback.
- **Unobserved:** Not yet instrumented or not exercised by captured traces — treated as **unavailable** by shaders until verified.
- **Verified Absent:** Explicitly instrumented and confirmed unavailable without invasive per-draw shader patching — sufficient to park dependent tracks cleanly.

All captured logs, uniform metadata, and screenshots must pass through `src/logging.rs` PII scrubbing (removing Windows usernames, `USERPROFILE` paths, hostnames, rider names/IDs, and personal telemetry) before storage or publication.

## 5. Deliverable 4: Seven Technical Briefs

Each brief below assumes a standalone Rust/GLSL OpenGL 4.6 proxy with RAII state isolation, zero ReShade runtime or proprietary shader copying, and pre-HUD-only execution. Every brief notes where DirectX 12, Vulkan, or deferred-engine methods fail to transfer directly and includes the outcome where the stock or simpler pipeline wins.

### #11 — Textured Normals, Surface Detail and Parallax

**Method Comparison:** Naive depth-derived normals via fragment derivatives (`normalize(cross(dFdx(P), dFdy(P)))`) operate on 2×2 pixel quads, crossing depth discontinuities at silhouettes and generating severe dark outlines around cyclists, wheels, and trees in AO/GI. **Discontinuity-aware neighbor selection** — either Turánszki's 5-tap minimum-difference cross (Wicked Engine Devblog, 2019, `turanszkij.wordpress.com`) or Intel's slope-adjusted 4-quadrant weighted cross product (`XeGTAO_CalculateEdges`/`XeGTAO_CalculateNormal`, MIT, `github.com/GameTechDev/XeGTAO`) — eliminates nearly all silhouette outlines in compute or fragment shaders using depth alone, though 1-pixel bicycle spokes remain degenerate because neither adjacent pixel lies on the spoke. **Edge-aware bilateral normal smoothing** (iMMERSE Launchpad public commercial docs illustrate this concept to hide polygonal blockiness) softens low-poly terrain facets for downstream AO/GI, but full-4K 5×5 bilateral filtering incurs ~101.52 GB/s uncached traffic, rounds sharp curbs, and *cannot* alter Zwift's already-shaded native direct lighting.

**Mikkelsen Surface Gradients and Procedural Detail (Track A):** Morten Mikkelsen's *Bump Mapping Unparametrized Surfaces on the GPU* (JGGT 15(1):49–61, 2010, DOI: `10.1080/2151237X.2010.10390651`) and *Surface Gradient–Based Bump Mapping Framework* (JCGT 9(3):60–90, 2020, `jcgt.org/published/0009/03/04/`, Sections 2–3) allow perturbing a base normal `n` without vertex tangent frames by projecting a 3D volume height gradient `∇H_e` onto the local tangent plane and combining surface-gradient layers linearly (note: the display equation was stripped in the source export; see review notes).

In a screen-space proxy lacking albedo or height maps, approximating `H` from pre-HUD luminance `Y(x, y)` triggers the ill-posed intrinsic-image ambiguity (`I = R · L`, Barrow & Tenenbaum 1978; Weiss, ICCV 2001, `cs.huji.ac.il/~yweiss/iccv01.pdf`, Section 1): high-contrast painted lane markings, jersey logos, and moving cast shadows from trees produce large `|∇Y|` with zero physical elevation, turning flat paint and moving shadows into fake raised 3D grooves. World-anchored 3D procedural noise or triplanar projection (Mikkelsen 2020, Section 3) stays stable under camera movement *only* if #3 supplies a reliable `invViewProj` matrix and a surface mask; without a material mask, procedural grain leaks onto rider skin, jerseys, and bicycles.

**Track B (Material-Space Normal Mapping / POM — Strictly Out of Scope):** True parallax occlusion mapping (Tatarchuk, *Practical Parallax Occlusion Mapping with Approximate Soft Shadows*, GDC/SIGGRAPH 2006, `advances.realtimerendering.com/s2006/Chapter5-Parallax_Occlusion_Mapping_for_detailed_surface_rendering.pdf`, Section 5.1; Arm *VR on Arm Developer Guide Unity v2*, p. 31) requires **coherent per-vertex UVs, a tangent frame, an authored or procedural height field, view direction in tangent space, distance/angle LOD control, explicit MIP-level selection (`textureQueryLod` / `textureLod` in GLSL 4.00+ to prevent `dFdx`/`dFdy` artifacts), and integration inside the direct-lighting fragment shader**. None of those exist in a finished pre-HUD buffer; per-draw shader interception breaks Zwift updates and violates the pre-HUD scope unless a remarkably stable interface is demonstrated and the owner approves a dedicated ADR.

**Coordinate Spaces, Pass Flow, Resources & OpenGL Notes:** Always maintain geometric view-space normals (`N_geo`, meters/engine units via `invProj`, octahedral-encoded `RG16F`, 4 B/px) separately from any experimental detail normal (`N_detail`) so GTAO horizons, SSGI ray origins, and denoiser edge weights never break. XeGTAO's DX12 SM6.3 FP16 shader translates directly to OpenGL 4.3+ compute (shared 10×10 tile cache, FP32 portable math).

| Stage | Inputs | Shader / Operation | Outputs & Allocation | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1 (#4 Core)** | `LinearDepth` (`R32F`) | Compute 8×8 (+1-px border in shared mem): 4-quadrant slope-adjusted cross normal | `N_geo` (Full `RG16F`, 31.64 MiB trans.; or Half 7.91 MiB) | `glMemoryBarrier(GL_TEXTURE_FETCH_BARRIER_BIT \| GL_SHADER_IMAGE_ACCESS_BARRIER_BIT)` |
| **Pass 2 (Exp. #11 A-2, default OFF)** | `HalfDepth` (`R32F`) + `HalfN_geo` (`RG16F`) | Half-res edge-aware 5×5 bilateral smooth (depth/normal stop) | `HalfN_smooth` (Half `RG16F`, 7.91 MiB trans.) | Same image/texture fetch barrier |

```glsl
// Discontinuity-aware 4-quadrant geometric normal reconstruction (original GLSL,
// adapting slope-adjusted discontinuity weighting from Intel XeGTAO / Turanszki 2019).
vec3 reconstructGeoNormal(ivec2 px, float zC, vec3 pC) {
    if (zC >= uFarMask) return vec3(0.0, 0.0, 1.0); // Sky / far-plane guard
    float zL = texelFetch(uLinDepth, px + ivec2(-1, 0), 0).r;
    float zR = texelFetch(uLinDepth, px + ivec2( 1, 0), 0).r;
    float zD = texelFetch(uLinDepth, px + ivec2( 0,-1), 0).r;
    float zU = texelFetch(uLinDepth, px + ivec2( 0, 1), 0).r;

    float slopeX = 0.5 * (zR - zL);
    float slopeY = 0.5 * (zU - zD);
    vec4 dRaw = vec4(zL, zR, zD, zU) - zC;
    vec4 dAdj = dRaw + vec4(slopeX, -slopeX, slopeY, -slopeY);
    vec4 w = clamp(1.25 - min(abs(dRaw), abs(dAdj)) / max(zC * 0.012, 1e-4), 0.0, 1.0);

    vec3 vL = viewPos(px + ivec2(-1, 0), zL) - pC;
    vec3 vR = viewPos(px + ivec2( 1, 0), zR) - pC;
    vec3 vD = viewPos(px + ivec2( 0,-1), zD) - pC;
    vec3 vU = viewPos(px + ivec2( 0, 1), zU) - pC;

    vec3 n = (w.x * w.w + 1e-3) * normalize(cross(vU, vL))
           + (w.y * w.w + 1e-3) * normalize(cross(vR, vU))
           + (w.y * w.z + 1e-3) * normalize(cross(vD, vR))
           + (w.x * w.z + 1e-3) * normalize(cross(vL, vD));
    return normalize(n);
}
```

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Fold Pass 1 into #4 (3.98 GB/s stream, 11.94 GB/s uncached at 4K); keep `normal_smooth_strength = 0.0` and `detail_normals = false`. **Smallest disproof experiment:** Inspect #4 discontinuity normals vs. half-res bilateral smoothed normals in Watopia cliffs, cobbled bridges, painted road lines, and 1-px bike spokes inside composited GTAO/SSGI motion clips. **The simpler #4 pipeline wins (stop #11)** if low-poly faceting is imperceptible once AO/GI is denoised and composited over Zwift's textured surfaces, or if smoothing halos rider silhouettes.

### #12 — Shared Ray Traversal and Adaptive Sampling

**Method Comparison:** Fixed view-space **linear stepping** oversamples distant pixels and skips adjacent pixels near the camera. McGuire & Mara's **perspective-correct 2D DDA** (*Efficient GPU Screen-Space Ray Tracing*, JCGT 3(4), 2014, `jcgt.org/published/0003/04/04/paper.pdf`, Sections 2–3) linearly interpolates reciprocal homogeneous `k = 1/w` and `Q · k` in screen space with axis permutation (eliminating 8-way branching), guaranteeing unique pixel visitation with FMA-only inner loops; adding **stride** and per-pixel **blue-noise jitter** (Peters CC0 or XeGTAO's Hilbert-indexed R2 sequence) cuts steps while trading banding for denoiser-friendly stochastic noise. **Constant thickness** (`sceneZMin = sceneZMax - zThickness`) lets rays pass behind thin geometry, while **adaptive thickness** (scaling `zThickness` mildly with view depth `z_v` so distant geometry does not appear paper-thin) reduces distant false misses — though single-layer depth still cannot distinguish a thin signpost from a thick wall behind it.

**Hierarchical Depth (Hi-Z) vs. Unified Visibility Bitmask (SSILVB):** Uludağ's **Hi-Z traversal** (*Hi-Z Screen-Space Cone-Traced Reflections*, *GPU Pro 5*, 2014) walks a conservative min/max depth mip pyramid in `O(log L)` steps, skipping empty space across long rays. However, real-world production ports documented subtle failure modes: Grenier (2017, `jpgrenier.org/ssr.html`) revealed half-resolution cell-edge precision stripes (requiring ray-origin snapping to Hi-Z cell centers) and axis-aligned stuck-ray loops in Uludağ's original plane-offset formula (requiring post-intersection axis-specific offsets); moreover, AMD FidelityFX SPD 2.2 (`gpuopen.com/manuals/fidelityfx_sdk/techniques/single-pass-downsampler/`) explicitly documents that odd dimensions omit the last row or column without padding, which hits 4K (3840×2160) and 1080p (1920×1080) at mips 240×135, 120×67, and 60×33. In contrast, **SSILVB** (Therrien, Levesque & Gilet, *The Visual Computer* 39(11), 2022/2023, `arXiv:2301.11376v2`) replaces GTAO's two horizon angles with a 32-bit visibility bitmask per hemisphere slice, computing thin-object-aware AO and 1-bounce diffuse GI in a **single horizon pass** with lower noise than stochastic screen-space ray tracing and only +0.01–0.02 ms published sampling overhead over GTAO (1.13 ms vs. 1.12 ms on RTX 2080 at 1080p, 16 samples, excluding denoising).

**Separating Consumer Needs:** Four lighting consumers require incompatible acceleration structures:

- **GTAO (#5):** Short-range horizon sweeps over a **weighted-average** depth mip chain (`XeGTAO_DepthMIPFilter`, 5 levels); **multi-radius AO** (blending a tight ~0.3–0.5 m tire/crank contact radius with a ~1.5–2.5 m crevice radius inside one pass, inspired by MXAO's double-layer concept) adds zero buffers. Jimenez et al.'s **multi-bounce polynomial** (SIGGRAPH 2016, Eq. 33: `G(A, ρ) = a(ρ)A³ − b(ρ)A² + c(ρ)A`) requires diffuse surface **albedo** `ρ` — feeding lit scene color over-brightens sunlit crevices and under-recovers shaded ones. **Bent normals** add ~25% cost to XeGTAO and require directional environment illumination (sky/SH probe) to yield benefit.
- **Diffuse SSGI (#6):** Short-to-medium incoherent hemisphere sampling — ideally served by **SSILVB** or short strided/jittered 2D DDA.
- **Specular SSR (#14):** Long, coherent screen-spanning rays where thin-blocker misses are glaring — the main consumer that genuinely needs conservative min/max Hi-Z.
- **Contact Shadows (#15):** Short parallel 1D rays along a uniform screen-space light vector — best served by Bend Studio's wave-parallel 1D scan, not 2D Hi-Z.

**Analytical Break-Even Model for a Hi-Z Depth Pyramid:** Let a conservative `R32F` (`B_d = 4 B`) depth pyramid have resolution ratio `ρ² = P_pyr / P_trace` relative to the tracing pass (`ρ² = 1` for half-res Hi-Z serving half-res traces; `ρ² = 4` for full-4K Hi-Z serving half-res traces). Single-pass SPD reads mip 0 once and writes 1.333× mip texels (`c_build = 9.33 B/pyr-px`; multi-pass = `10.67 B/pyr-px`). Let `m_eff ∈ [0.15, 0.35]` be the fraction of linear DDA depth taps missing L1/L2 cache, `ΔS = S_DDA − S_HiZ` be steps saved per ray, and `α = t_HiZ-step / t_DDA-step ∈ [1.3, 2.0]` be the ALU plus warp-divergence penalty per Hi-Z step. Hi-Z yields a net saving only when **both** per-ray traversal (`S_HiZ < S_DDA / α`) and total multi-pass DRAM amortization across `N_tot = Σ N_k` rays per trace pixel are satisfied (the display inequality was stripped in the source export; see review notes for the reproduced algebraic condition `N_tot ≥ (ρ² · c_build) / (ΔS · B_d · m_eff)` matching the figures below).

**When Simple Traversal Wins:** Simple strided/jittered 2D DDA (or unified SSILVB bitmask sweeps) wins whenever only #6 diffuse SSGI runs short-to-medium rays (≤ 16–24 steps at half-res), whenever a full-4K Hi-Z pyramid would serve half-res traces (requiring 3.89–7.78 rays/px at `m_eff = 0.15` just to match DRAM traffic), or when OpenGL lacks vendor-universal subgroup operations (`GL_KHR_shader_subgroup` is an extension, not OpenGL 4.6 core, forcing LDS-only SPD fallback). A 6-level **half-res** Hi-Z pyramid (10.54 MiB, 1.16 GB/s via SPD) clears break-even at 0.42–0.97 rays/px for `ΔS = 16`, making half-res Hi-Z reasonable *only* if long-range rays (> 32 px at half-res) or #14 SSR are later added.

**Pass Flow, OpenGL Capabilities & Concise SSILVB Pseudocode:** Uses OpenGL 4.3+ compute shaders, GLSL 4.00+ `bitCount()`, and a persistent 128×128 `RGBA8` CC0 blue-noise texture (64 KiB).

| Stage | Inputs | Shader / Operation | Outputs & Allocation | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1 (Half Prep)** | `SceneCopy`, `LinearDepth`, `N_geo` | Compute 8×8: box/depth-aware half-res downsample + optional 5-mip weighted depth | `HalfColor`, `HalfDepth`, `HalfNorm` (23.73–31.64 MiB trans.) | `GL_TEXTURE_FETCH_BARRIER_BIT` |
| **Pass 2 (SSILVB Candidate)** | `HalfColor`, `HalfDepth`, `HalfNorm`, `BlueNoise128` | Compute 8×8: 2 slices × 8 non-uniform samples, 32-bit visibility bitmask per slice | `HalfAO_GI` (Half `RGBA16F`: RGB=bounce, A=AO, 15.82 MiB trans.) | `GL_TEXTURE_FETCH_BARRIER_BIT` |
| **Pass 3 (Denoise & Upsample)** | `HalfAO_GI`, `HalfDepth`, `HalfNorm`, `LinearDepth`, `N_geo` | 2–3 pass Half À-Trous (31.64 MiB ping-pong) + bilateral upsample in Composite | `DenoisedAO_GI` fed to #5 Composite | `GL_TEXTURE_FETCH_BARRIER_BIT` |

```glsl
// Unified 32-bit horizon visibility bitmask step (original GLSL, concept: Therrien et al. 2022/2023).
// Computes thin-object-aware AO and 1-bounce diffuse indirect illumination in one half-res pass.
void accumulateBitmaskSample(vec3 pC, vec3 nC, vec3 vDir, vec3 sliceN, float thickness,
                             vec3 pS, vec3 radS, vec3 nS, inout uint mask, inout vec3 bounce) {
    vec3 delta = pS - pC;
    float dist2 = dot(delta, delta);
    if (dist2 < 1e-5 || dist2 > uMaxRadius2) return;
    vec3 lFront = delta * inversesqrt(dist2);
    vec3 lBack  = normalize((pS - vDir * thickness) - pC); // Assumed constant-thickness back face

    float a0 = clamp(sliceAngle(lFront, vDir, sliceN), -HALF_PI, HALF_PI);
    float a1 = clamp(sliceAngle(lBack,  vDir, sliceN), -HALF_PI, HALF_PI);
    int bMin = int(round((min(a0, a1) / PI + 0.5) * 31.0));
    int bMax = int(round((max(a0, a1) / PI + 0.5) * 31.0));
    uint sampleBits = ((bMax >= 31 ? 0xFFFFFFFFu : ((1u << (bMax + 1)) - 1u))
                      & ~((bMin <= 0) ? 0u : ((1u << bMin) - 1u)));

    uint newVisible = sampleBits & ~mask; // Only unoccluded sectors contribute indirect radiance
    if (newVisible != 0u) {
        float sectorFrac = float(bitCount(newVisible)) / 32.0;
        float cosRecv = max(dot(nC, lFront), 0.0);
        float cosEmit = max(dot(nS, -lFront), 0.0);
        bounce += radS * (sectorFrac * cosRecv * cosEmit);
    }
    mask |= sampleBits;
}
```

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Default `hiz_enabled = false`, `bent_normals = false`, `ssilvb_thickness = 0.25` (meters, tuned on bikes/curbs), `luminance_clamp = 2.5`. **Smallest disproof experiment:** Benchmark #5 GTAO + #6 4-ray×16-step 2D DDA against (a) unified SSILVB (2 slices × 8 steps, half-res) and (b) half-res SPD Hi-Z + Hi-Z trace on Watopia and Neokyo. **Simple 2D DDA (or SSILVB) wins and Hi-Z stops** if total pyramid build + barrier + trace time does not beat simple traversal by ≥ 0.5 ms at matched visual noise, or if odd-mip borders leak bright sky along the right/bottom edges.

### #13 — Motion Estimation and Temporal Reconstruction

**Method Comparison:** Starting from #6's **2–3 pass spatial Edge-Avoiding À-Trous denoiser** (Dammertz et al., HPG 2010, `jo.dreggn.org/home/2010_atrous.pdf`, Sections 2–3; 5 passes in the paper using Gaussian edge-stopping weights on radiance, normal, and world position with `σ_rt^i = 2^(-i) · σ_rt`), zero history guarantees zero ghosting on moving cyclists but can leave low-frequency boil in shaded Jungle or bright Neokyo neon. If #3 unexpectedly reveals **native motion vectors**, they supersede all reprojection heuristics and track both camera and animated rider meshes accurately — still requiring depth/normal disocclusion rejection and variance clipping on 1-px spokes and alpha-tested foliage. Without native velocity, **static-world camera reprojection** (`prevViewProj * currWorldPos`, Yang, Liu & Salvi, *A Survey of Temporal Antialiasing Techniques*, Computer Graphics Forum 2020, Section 3.2) paired with Salvi's **3×3 variance clipping** (*An Excursion in Temporal Supersampling*, GDC 2016, `developer.download.nvidia.com`, Slides 23–25: AABB centered at `μ ± γσ`, `γ = 1.0`) stabilizes static scenery while explicitly dropping back to spatial filtering on moving riders.

By contrast, **computed GPU optical flow** (coarse-to-fine Lucas-Kanade / SGD, illustrated in iMMERSE Launchpad public commercial docs) suffers from foundational vision failure modes documented in MIT *Foundations of Computer Vision* Ch. 48 (`visionbook.mit.edu/optical_flow.html`): the **aperture problem** leaves flow underdetermined on uniform asphalt and solid jerseys, while **brightness-constancy violations** (moving tree shadows, glossy reflections, flashing Neokyo neon, and disocclusions) generate false velocity fields. Hardware offloading via **NVIDIA Optical Flow Accelerator (NVOFA)** (`docs.nvidia.com/video-technologies/optical-flow-sdk/nvofa-application-note/`) fails project constraints on three counts: it is NVIDIA Turing+ proprietary, provides **no OpenGL interface** (CUDA, DX11, DX12, and Vulkan only), and still exhibits **25.44%–29.32% foreground/all error on KITTI 2015 occluded pixels** (compared to 16.14%–26.77% non-occluded). Finally, full **SVGF** (Schied et al., HPG 2017, DOI: `10.1145/3105762.3105770`, running in 10 ms ±15% at 1080p; accelerated 1.3–2.5× by Pikulsky, JCGT 15(1):20–43, 2026, `jcgt.org/published/0015/01/02/`) assumes a noise-free deferred G-buffer with **albedo demodulation** and exact motion vectors — without true albedo separation, multi-pass variance-guided À-Trous blurs surface textures and chrominance detail.

**Separate Analysis by Zwift Motion Feature:**

- **Static scenery (tarmac, cliffs, bridges, buildings):** Tracked accurately by `prevViewProj` camera reprojection once matrices are verified in #3; optical flow drifts across textureless tarmac.
- **Packs of riders (pelotons):** Independent translation speeds violate static camera reprojection, triggering depth/normal mismatch rejection so riders fall back cleanly to spatial À-Trous without bright or dark trails.
- **Rotating wheels & 1-px spokes:** Rapid angular motion displaces thin spokes 10–30 px/frame with severe spatial aliasing; both reprojection and optical flow fail here and must force `historyWeight = 0` via depth-gradient discontinuity and variance clamping.
- **Pedaling limbs (~80–100 rpm):** Reciprocating legs cross the bike frame and road roughly three times per second, opening continuous disocclusion pockets that smoothness-regularized optical flow smears across the pavement.
- **Vegetation (Watopia Jungle):** Swaying alpha-tested leaves introduce spatial aliasing that Salvi (2016, Slides 38–40) notes variance clipping can convert into temporal flicker if history clamping is too aggressive.
- **Disocclusions:** Newly uncovered background pixels behind moving riders or turning cameras lack valid history; they must reset sample count `N_t = 1` and substitute a 3×3 spatial variance estimate to guide À-Trous filtering (Schied et al. 2017).

**Confidence, Rejection, and Global Reset Contract:** Accept reprojected history only when `prevUV ∈ [0, 1]²`, relative depth error `|z_curr − z_prev| / max(z_curr, 0.1) < 0.03`, normal alignment `dot(n_curr, n_prev) > 0.90`, and history is clipped to the 3×3 YCoCg mean/variance AABB (`γ = 1.0`), capping effective history length at `N_max ≤ 8–16` (`α ≥ 0.0625–0.125`). Execute a **hard global history reset** (clearing history and setting `history_valid = false`) on: camera rotation > 15° or translation jump > 2 m (catching camera views 1–9), WGL context switch, viewport/FBO resize, world loading or menu transition, exposure jump > 0.5 EV, or abnormal frame delta (`dt > 100 ms` or `dt ≤ 0`). Frame generation and temporal upscaling remain strictly **excluded**.

**Pass Flow, Resources & Stop Criteria (Gated Static-Reproj SVGF-Lite, Half-Res):**

| Stage | Inputs | Shader / Operation | Persistent / Transient Resources | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1 (Temporal Accum)** | `HalfRawGI`, `HalfDepth`, `HalfNorm`, `PrevGI`, `PrevMoments`, `PrevDepth`, `PrevNorm`, `curr/prevViewProj` | Reproject, reject disocclusions, 3×3 YCoCg variance clip, update moments & `N_t` | **Persistent Half:** `PrevGI` (`RGBA16F`, 15.82 MiB) + `PrevMoments` (`RG16F`, 7.91) + `PrevDepth` (`R32F`, 7.91) + `PrevNorm` (`RG16F`, 7.91) = **39.55 MiB** | `GL_TEXTURE_FETCH_BARRIER_BIT` |
| **Passes 2–4 (À-Trous)** | `AccumGI`, `Moments`, `HalfDepth`, `HalfNorm` | 3-pass variance-guided À-Trous (step = 1, 2, 4); store iter-0 output as next frame's `PrevGI` (Schied 2017) | **Transient Half:** 2× `RGBA16F` ping-pong (31.64 MiB) | `GL_TEXTURE_FETCH_BARRIER_BIT` per pass |

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Default `temporal_accumulation = false`. **Smallest disproof experiment:** Record 60 fps motion clips of spatial-only #6 (and #12 SSILVB) in Watopia Jungle and a RoboPacer peloton. **Spatial-only wins (park #13)** if flicker is visually acceptable without temporal history, OR if #3 finds no stable camera matrices (do not invest in custom GLSL optical flow). If matrices exist and spatial SSGI flickers, test static reprojection and **stop/reject** if pedaling limbs or riders ghost > 2 frames or temporal+denoise cost exceeds 1.5 ms at 4K.

### #14 — Selective Reflections and Specular Lighting

**Method Comparison:** Production glossy reflections follow the Frostbite / AMD FidelityFX SSSR architecture (Stachowiak & Uludağ, *Stochastic Screen-Space Reflections*, SIGGRAPH 2015 Advances in Real-Time Rendering; AMD FidelityFX SSSR Docs, `gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/`): tile classification skips rough surfaces (`roughness > roughnessThreshold`), smooth tiles shoot GGX VNDF importance-sampled rays through a 7-mip `R32F` Hi-Z pyramid, assign a smooth hit confidence (screen-border vignette × thickness falloff, zero on backfaces/sky/self-hits within 2 px), blend misses smoothly into a prefiltered **environment cubemap fallback**, and denoise using **reflection-hit-depth temporal reprojection** (because reprojecting along surface depth smears moving reflections).

**Why Color-and-Depth Classification Fails Across Zwift Scenes:** A simple color+depth SSR proxy (analogous to qUINT SSR, whose own repository explicitly states *"it cannot distinguish between different materials, meaning it will apply reflections to everything"*) breaks across every target scene:

- **Dry vs. wet-looking roads:** Dry dark Watopia asphalt and shaded tarmac share the exact upward normal (`n.y ≈ 1.0`) and low luminance of wet pavement; any heuristic mask creates pervasive **false wet-road gloss** across dry routes, painted markings, and grass.
- **Water:** Zwift's Ultra configs already enable native reflections (`gReflectionActive=1`, `gSimpleReflections=0`). Furthermore, transparent water frequently **omits opaque depth writes** (leaving the riverbed depth instead of the water surface, as documented in Valheim's SSR mod where water never shows SSR); tracing over water either projects reflections onto the submerged floor or produces **double reflections** over Zwift's native water reflections.
- **Night scenes (Neokyo):** Bright neon signs sit above dark roads; without a verified roughness/puddle mask, off-screen neon signs pop in and out abruptly at screen edges with no environment probe fallback, creating distracting vertical streaks.

**Explicit Suppression Rules & OpenGL Transfer Gap:** While OpenGL 4.3+ compute shaders and `glDispatchComputeIndirect` can replicate FidelityFX SSSR's DX12/Vulkan compute mechanics, an external proxy cannot recover the three **engine-only inputs** SSSR requires: per-pixel roughness, HDR radiance, and a prefiltered environment probe. Suppress reflections completely (`ssr_mask = 0`) whenever: (1) #3 fails to verify a genuine roughness/specular/water mask, (2) water does not write opaque depth, (3) native reflections are already present on that surface, (4) a ray misses, hits a backface/sky, or enters the outer 10% screen border vignette (reverting to original scene color rather than invented radiance), or (5) GPU headroom is below 2 ms (a community Valheim RTX 4070 SUPER mod measured SSR at ~4 ms at 1440p and disabled it by default).

**Conditional Pass Flow (ONLY if #3 Verifies Material Mask + Opaque Water Depth) & Stop Criteria:**

| Stage | Inputs | Shader / Operation | Resources (Half-Res) | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1 (Tile Classify)** | `VerifiedRoughnessMask`, `HalfDepth` (6-mip Hi-Z) | Skip tiles where `roughness > threshold`; append trace tile list | `TileList` SSBO (~1 MiB) + atomic counter | `GL_COMMAND_BARRIER_BIT \| GL_SHADER_STORAGE_BARRIER_BIT` |
| **Pass 2 (Hi-Z Trace)** | `HalfHiZ`, `HalfNorm`, `SceneCopy` | Indirect dispatch: 1 ray/px × ≤ 32 Hi-Z steps + hit-confidence vignette | `HalfSSR` (`RGBA16F`, 15.82 MiB trans.; 3.48 GB/s stream / 19.41 GB/s uncached) | `GL_TEXTURE_FETCH_BARRIER_BIT` |
| **Pass 3 (Resolve & Mask)** | `HalfSSR`, `HalfDepth`, `VerifiedMask` | Bilateral resolve; blend `mix(stockColor, ssrColor, confidence * mask)` | Fused into Composite | `GL_TEXTURE_FETCH_BARRIER_BIT` |

**Conservative Settings, Stop Criteria & Stock-Wins Outcome:** Default `ssr_enabled = false`. **Smallest disproof experiment:** During #3, inspect whether Zwift exposes a verified roughness/reflection MRT and whether Watopia ocean/river surfaces write opaque depth. If either is absent (**expected result**), **stock + diffuse SSGI wins — document a clean negative result and park #14 with zero shader code written**.

### #15 — Directional and Localized Relighting

**Method Comparison and Radiometric Decomposition:** Physically consistent lighting separates four distinct quantities: **incident lighting** (`L_in`), **surface albedo** (`ρ`), **self-emission** (`L_emit`), and **visibility** (`V`). In a native deferred renderer, outgoing radiance is `L_out = ρ · (V_sun · L_sun + A · L_amb) + L_emit`. In `rtZwift`, the pre-HUD buffer delivers only the already-composited sum `C_in` (with native direct sun, shadow maps, ambient light, fog, and neon emission baked together).

1. **Directional Contact Shadows:** Graham Aldridge's wave-parallel 1D screen-space shadow scan (Bend Studio, *Days Gone*, SIGGRAPH 2023 Sony Creators Conference, `bendstudio.com/blog/inside-bend-screen-space-shadows/`; Apache-2.0) marches short depth rays toward the sun along screen-aligned epipolar waves. While compute-efficient (one unverified community mod measured 0.24–0.29 ms at 1080p 4× MSAA on RTX 4070 Ti SUPER), Bend Studio integrated it *inside* the deferred shadow projection pass before ambient lighting, and engine integrators note overlapping shadow masks must combine via `min(C, T, S)` rather than multiplication so shared creases are not darkened twice. Multiplying a post-process contact shadow onto already-lit `C_in` darkens native shadow interiors twice, dims emissive taillights/neon, and clips at screen edges.
2. **Directional Occlusion (SSDO / Bent Normals):** Ritschel, Grosch & Seidel (*Approximating Dynamic Global Illumination in Image Space*, I3D 2009, DOI: `10.1145/1507149.1507161`, `phaazon.net/media/uploads/SSDO.pdf`) and Jimenez et al. (SIGGRAPH 2016 directional GTAO) couple directional visibility with a known environment cubemap or SH probe. Without Zwift's real sky/ground irradiance and albedo separation, inventing directional sky colors clashes with Jungle shade, underwater tunnels, and Neokyo night.
3. **Restrained Localized Relighting:** Public commercial documentation for iMMERSE ReLight (`guides.martysmods.com/shaders/immerseultimate/relight/`) explicitly highlights why generic post-process relighting fails in a moving simulator: screen-space point lights **do not move with the game camera**, thickness must be guessed, low-poly depth normals create faceted shading, and 2D albedo estimation from lit color produces color artifacts on saturated or complex surfaces. Adding localized lights on top of Zwift's baked lighting creates **duplicated lighting, fake headlights, and shadows pointing away from Zwift's native sun**.

**Conditional Pass Flow (Directional Contact Shadows ONLY if #3 Verifies Sun Vector) & Stop Criteria:**

| Stage | Inputs | Shader / Operation | Resources | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1 (1D Sun March, Gated)** | `LinearDepth` (Full `R32F`), `VerifiedSunDir_View` | OpenGL 4.3+ compute wave-parallel 16-step depth march along screen-projected sun | `ContactShadow` (Full `R8`, 7.91 MiB trans.; 2.49 GB/s stream / 32.35 GB/s uncached) | `GL_TEXTURE_FETCH_BARRIER_BIT` |
| **Composite Modulation** | `SceneCopy`, `ContactShadow` | Attenuate only mid-to-bright non-emissive pixels (`lumaGate`) to curb shadow-interior double darkening | Fused into #5 Composite | None extra |

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Default `contact_shadows = false`; **exclude localized point relighting completely**. **Smallest disproof experiment:** Check #3 for a reliable world-space sun vector across Watopia daylight, Jungle shade, and Neokyo night. If absent, **stop and defer #15 immediately**. If present, compare #5/#12 short-range multi-radius GTAO alone vs. GTAO + sun-vector contact shadows across sunlit curbs (checking shadow alignment), Jungle shade (checking double-darkening), and Neokyo night (checking false darkening on emissive roads); **GTAO + SSGI wins (stop #15)** if any conflicting shadow, double-darkened shade, or > 0.6 ms 4K cost occurs.

### #16 — Edge-Aware Detail, Antialiasing and Debanding

**Method Comparison Across Thin Geometry, Gradients, and Motion:**

| Method | Mechanism & License | Spokes (1-px) | Fences & Road Paint | Sky Gradients | Moving Foliage | Blur / Halos / Ringing / Shimmer |
| --- | --- | --- | --- | --- | --- | --- |
| **Stock / Native AA** | Zwift `gFXAA=1` observed in `ultra.txt` profiles; stock MSAA unverified. | Subpixel breakup unless MSAA active. | FXAA softens road paint slightly. | May band in 8-bit skies. | Moderate shimmer. | Baseline reference; FXAA lowers source sharpness (PSNR 37.84 dB vs. source in Intel Bistro 1080p test). |
| **SMAA 1x** (Jimenez et al., Eurographics 2012, MIT) | 3 full-4K passes: edge detect (`RG8`, optional depth predicate), blend weights (`RGBA8` via AreaTex 160×560 `RG8` + SearchTex `R8`), neighborhood blend. OpenGL/GLSL compatible. | **Cannot reconstruct missing subpixel spokes**. | Strong static diagonal smoothing (PSNR 39.31 dB vs. source). | No effect. | Limited temporal stability. | Low blur, zero halos, **but ~3× (2×–4×) CMAA2/FXAA cost** (~0.7–1.5 ms 4K on Pascal/Vega) + 47.6 MiB VRAM; compounds blur if native FXAA runs. |
| **CMAA2** (Intel Whitepaper) | Compute morphological AA; measured 0.37 ms (GTX 1080) & 0.24 ms (Vega 64) at **4K**. | Same spatial subpixel limit as SMAA. | Preserves sharpness best (40.82 dB vs. source; 36.86 dB vs. 36× SS). | No effect. | Cleans shader aliasing on leaves. | Much cheaper than SMAA at 4K; still redundant if native FXAA/MSAA suffices. |
| **Depth-Gated CAS** (AMD MIT + depth edge gate) | 5-tap linear-space contrast-adaptive sharpen attenuated across linear depth discontinuities (inspired by qUINT DELC anti-halo goal). | Attenuates sharpening at spoke/frame silhouettes so spokes do not ring. | Crispens tarmac & painted markings cleanly. | Zero amplification if contrast is flat. | Avoids harsh white halos on canopy edges. | Eliminates dark/bright silhouette halos without stacking a second local-contrast filter; fused in #5 (0 extra passes). |
| **Stochastic Spatial Debanding** (`mpv` / `f3kdb`) | Multi-tap random-offset thresholded average over wide radius (15–20 px). | Risks softening spoke contrast if threshold too high. | Can erode subtle tarmac grain. | Smooths pre-existing 8-bit sky steps. | Minor softening. | Heavy at 4K (31.6–63.3 MiB ping-pong + 35.8 GB/s uncached); unneeded if input is 16F or unbanded. |
| **Fused TPDF Blue-Noise Dithering** (Gjøl 2014; Linelight 2022; Peters CC0) | 2-LSB triangular-PDF noise from 64×64 blue-noise LUT, tapered near 0 and 1 so pure blacks/whites stay clean. | Zero impact. | Zero impact. | **Prevents new 8-bit quantization banding** from AgX/LUT/GTAO. | Zero shimmer (imperceptible high-frequency blue noise). | Zero blur, zero halos, **0.00 GB/s extra traffic**, 4 KiB LUT. Cannot fix bands baked into an 8-bit input. |

**Exact Pass Ordering and Fusion Relative to Color Transform:**

1. *Optional Input Debanding* (only if #3 proves severely banded 8-bit input): must run **before** grading and CAS so sharpening never accentuates quantization edges.
2. *Optional Spatial AA* (CMAA2 preferred over SMAA 1x at 4K; only if #3 proves native AA is off): runs **after** tone mapping (on perceptual luma) and **before** sharpening (matching AMD's guidance to apply post-AA before CAS).
3. *Fused Composite Pass (#5 + #16):* Apply GTAO/SSGI → Color Transform (AgX on HDR or display grade/3D LUT on LDR) → **Depth-Gated CAS** (AMD's EGO guide places CAS in linear space immediately prior to the display transfer function and UI) → sRGB EOTF (unless `GL_FRAMEBUFFER_SRGB` handles it) → **Boundary-Safe 2-LSB TPDF Blue-Noise Dithering strictly last** before 8-bit output write (never before grading or CAS).

```glsl
// Fused composite epilogue: linear-depth discontinuity gate for CAS + boundary-safe TPDF dither
float depthEdgeSuppression(ivec2 px, float zC) {
    float zL = texelFetch(uLinDepth, px + ivec2(-1, 0), 0).r;
    float zR = texelFetch(uLinDepth, px + ivec2( 1, 0), 0).r;
    float zD = texelFetch(uLinDepth, px + ivec2( 0,-1), 0).r;
    float zU = texelFetch(uLinDepth, px + ivec2( 0, 1), 0).r;
    float maxDiff = max(max(abs(zL - zC), abs(zR - zC)), max(abs(zD - zC), abs(zU - zC)));
    return 1.0 - smoothstep(0.015, 0.05, maxDiff / max(zC, 0.1));
}

vec3 applyBoundarySafeTPDFDither(vec3 srgbColor, ivec2 px, uint frameIdx) {
    ivec2 tile = (px + ivec2(frameIdx * 17u, frameIdx * 31u)) & 63;
    float u1 = texelFetch(uBlueNoise64, tile, 0).r;
    float u2 = texelFetch(uBlueNoise64, (tile + ivec2(37, 19)) & 63, 0).r;
    float triNoise = (u1 + u2) - 1.0; // Triangular PDF in [-1, +1]
    // Taper to 0 at pure black/white boundaries (Linelight 2022)
    vec3 edgeScale = min(min(srgbColor * 255.0, (1.0 - srgbColor) * 255.0), vec3(1.0));
    return clamp(srgbColor + (triNoise / 255.0) * edgeScale, 0.0, 1.0);
}
```

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Defaults: `output_dither = true` (fused), `cas_depth_gate = true`, `cas_strength = 0.25`, `smaa_enabled = false`, `deband_enabled = false`. **Smallest disproof experiment:** Compare Stock, #5 raw CAS, #5 fused depth-gated CAS + TPDF dither, and (only if #3 shows native AA is off) CMAA2/SMAA 1x across spokes, fences, road stripes, Watopia sky gradients, and Jungle foliage in 4K motion. **Fused composite alone wins (drop standalone SMAA 1x and debanding)** if native FXAA/MSAA is active, if spoke shimmer worsens, or if standalone AA exceeds 0.5–0.6 ms at 4K.

### #17 — Exposure, Bloom and Atmospheric Depth

Because public Zwift `ultra.txt` logs already reference native `gBloom=1`, `gVignette=1`, and `gSunRays=1`, #17 requires **two mutually exclusive pipelines** dictated by #3's empirical color-domain measurement so `rtZwift` never double tone maps or triggers LDR bloom washout.

| Stage | Pipeline A: Verified Scene-Linear HDR (`RGBA16F`/`R11F_G11F_B10F` with values > 1.0, un-tonemapped) | Pipeline B: Already Tone-Mapped LDR (`RGBA8`/`SRGB8_ALPHA8`, or float clamped/graded to `[0, 1]`) |
| --- | --- | --- |
| **View Transform & LUT (#5)** | True scene-referred **AgX** (Wrensch MIT 6th/7th-order polynomial fit: Rec. 709 linear → inset `agx_mat` → log2 clamp `[-12.47393, 4.026069]` → sigmoid → outset `agx_mat_inv`, `iolite-engine.com`) or **ACES** (Stephen Hill MIT fit, avoiding Narkowicz's simple luminance-fit bright oversaturation). Godot docs note AgX preserves bright hues better than ACES but is the slowest curve. Apply optional 33³ `.cube` LUT (`GL_TEXTURE_3D`, 280.8 KiB `RGBA16F`) post-tonemap in display sRGB. | **No second filmic AgX/ACES curve** (prevents double tone mapping, crushed blacks, and flattened neon highlights). Use restrained display-referred contrast/vibrance or a conservative 33³ `.cube` 3D LUT (off or natural default), respecting `GL_FRAMEBUFFER_SRGB` to avoid double gamma. |
| **Luminance Histogram & Adaptation (#17)** | Quarter-res 256-bin compute histogram (Opsenica 2019, `bruop.github.io/exposure/`: 16×16 workgroups, shared-memory `atomicAdd`, `log2` bins, discard black < 0.005 + top 5–10% sky/emissive percentiles), **bounded EV** (±0.75 EV), asymmetric slow eye adaptation (`τ ≈ 1.0 s` brightening / `2.5 s` darkening) to avoid **tunnel-exit pumping**, plus hard reset on camera/world cuts. Static manual exposure remains default. | **Excluded.** Adapting exposure on already tone-mapped LDR stretches 8-bit quantization noise, blows out sunlit tarmac, and induces severe pumping exiting Watopia tunnels. |
| **Multi-Scale Bloom (#17)** | **Skip if native bloom is active.** If absent: 6-mip half-res `GL_R11F_G11F_B10F` (10.54 MiB trans.) **Jimenez (SIGGRAPH 2014)** 13-tap downsample with **Karis average** on mip 0 to suppress fireflies + 3×3 tent additive upsample (`iryoku.com`; Christensen, LearnOpenGL 2022), **threshold-free**, mixed linearly at 0.02–0.04 **before** AgX. (Dual Kawase, Bjørge SIGGRAPH 2015, is a lighter alternative if 13-tap is too costly.) | **Excluded by default.** Thresholded LDR bloom cannot separate emissive Neokyo signs from white road paint, white jerseys, or clouds, producing screen-wide haze and loss of neon contrast (Christensen 2022, "The bloom disaster"). |
| **Atmospheric Depth / Aerial Perspective (#17)** | **Default OFF.** Optional sky-masked (`z < 0.999 * zFar`) gentle distance haze; Hillaire (*A Scalable and Production Ready Sky and Atmosphere Rendering Technique*, EGSR 2020, DOI: `10.1111/cgf.14050`) uses a 32×32×32 aerial perspective volume over 32 km and notes **transparent surfaces require per-vertex evaluation** unavailable in a single-depth proxy. Suppress in tunnels, Neokyo night, and native rain/fog. | **Default OFF / Deferred.** Overlaying haze onto pre-graded LDR clashes with Zwift's native weather/fog, lowers competitive visibility, and creates hard depth cutouts around non-depth-writing foliage and water. |

**Pass Flow (Pipeline A HDR Only), Resources & Synchronization:**

| Stage | Inputs | Shader / Operation | Resources | Synchronization |
| --- | --- | --- | --- | --- |
| **Pass 1–2 (Histogram, Optional)** | `QuarterSceneColor` (HDR) | Compute 16×16 shared-mem `atomicAdd` → 256-thread parallel log-avg reduction + temporal lerp | 256×`uint32` SSBO (1 KiB) + 1×1 `R16F` pers. (0.25 GB/s stream) | `GL_SHADER_STORAGE_BARRIER_BIT` between Pass 1 & 2 |
| **Passes 3–14 (6-Mip Bloom, Optional)** | `HalfSceneColor` (HDR) | 6× Jimenez 13-tap downsample (Karis avg on mip 0) + 6× 3×3 tent additive upsample (`glBlendFunc(GL_ONE, GL_ONE)`) | 6-mip Half `R11F_G11F_B10F` (10.54 MiB trans.; 2.65 GB/s stream / 15.92 GB/s uncached) | FBO / `GL_TEXTURE_FETCH_BARRIER_BIT` per mip |
| **Fused Composite (#5)** | `SceneCopy`, `AdaptedLum`, `BloomMip0`, `LinearDepth` | Exposure → `mix(scene, bloom, 0.03)` → AgX → Depth-CAS → optional 3D LUT → TPDF Dither | Shared with #5 Composite | None extra |

**Conservative Settings, Stop Criteria & Simpler-Pipeline Win:** Defaults: `auto_exposure = false`, `bloom_enabled = false`, `aerial_perspective = false`. **Smallest disproof experiment:** Run #3's pre-HUD color-domain percentile probe across Watopia bright sun, Jungle shade, tunnel exit, and Neokyo night. **Baseline #5 color grading alone wins (park #17)** if > 99.9% of pre-HUD pixels lie inside `[0.0, 1.0]` (LDR) or if native Zwift bloom and weather fog are already present.

## 6. Deliverable 5: Reproducible 4K Cost Model

All analytical estimates below define scale factors explicitly per axis (`s`) versus pixel count (`s²`) to eliminate ambiguity. Let base resolution be `W = 3840`, `H = 2160`, refresh rate `F = 60 Hz` (total frame budget `T_frame = 1000 / 60 = 16.667 ms`), bytes per pixel `B_px`, and bytes read/written per output pixel `B_R`, `B_W` (`1 MiB = 1,048,576 B`; `1 GB/s = 10⁹ B/s`; `1 GiB/s = 1,073,741,824 B/s`; display formula block was stripped during export and is reproduced in the companion review notes).

### Exact Single-Surface Footprints and Single-Read/Write Traffic (60 Hz)

| Resolution Scale (Per-Axis / Pixel Count) | Dimensions (`W × H`) | Pixel Count `P` | `R8` (1 B/px) | `RG8` / `R16F` (2 B/px) | `RGBA8` / `R32F` / `RG16F` / `R11G11B10F` / `D24S8` (4 B/px) | `RGBA16F` (8 B/px) | `RGBA32F` (16 B/px) |
| --- | --- | ---: | --- | --- | --- | --- | --- |
| **Full (1.0× / 1.0000×)** | 3840 × 2160 | 8,294,400 | 7.91 MiB (0.50 GB/s) | 15.82 MiB (1.00 GB/s) | 31.64 MiB (1.99 GB/s) | 63.28 MiB (3.98 GB/s) | 126.56 MiB (7.96 GB/s) |
| **Half (0.5× / 0.2500×)** | 1920 × 1080 | 2,073,600 | 1.98 MiB (0.12 GB/s) | 3.96 MiB (0.25 GB/s) | 7.91 MiB (0.50 GB/s) | 15.82 MiB (1.00 GB/s) | 31.64 MiB (1.99 GB/s) |
| **Quarter (0.25× / 0.0625×)** | 960 × 540 | 518,400 | 0.49 MiB (0.03 GB/s) | 0.99 MiB (0.06 GB/s) | 1.98 MiB (0.12 GB/s) | 3.96 MiB (0.25 GB/s) | 7.91 MiB (0.50 GB/s) |

*Parenthetical values show a single 1× read or 1× write at 60 Hz (GB/s, decimal); multiply by 0.9313 for GiB/s.*

**Exact Mip-Chain Totals (`w_{i+1} = max(1, ⌊w_i / 2⌋)`):** At **Full 4K (3840×2160)**, 5 levels (mips 0–4, XeGTAO-style) total 11,048,400 px (1.3320× base: **42.15 MiB** `R32F` / **21.07 MiB** `R16F`) and 7 levels (mips 0–6, FFX SSSR-style) total 11,058,420 px (1.3332× base: **42.18 MiB** `R32F` / **84.37 MiB** `RG32F` min+max), hitting odd dimensions at mips 4 (240×135), 5 (120×67), and 6 (60×33). At **Half 1080p (1920×1080)**, 5 levels total 2,762,040 px (**10.54 MiB** `R32F` / **5.27 MiB** `R16F`) and 7 levels total 2,764,500 px (**10.55 MiB** `R32F` / **21.09 MiB** `RG32F`), hitting odd dimensions at mips 3 (240×135), 4 (120×67), and 5 (60×33).

### Reconciled Pass-by-Pass Analytical Resource and Bandwidth Model (4K at 60 Hz)

Because GPU L1/L2 caches absorb coherent local stencils while incoherent long rays miss caches heavily, each pass reports two analytical bounds: **Streaming (Ideal-Cache)** traffic (one DRAM read per input surface + one write per output surface) and **Uncached-Tap** traffic (every shader texture tap counted at full width). Where a pass depends on Zwift's pre-HUD scene color format, both `RGBA8` (4 B/px) and `RGBA16F` (8 B/px) figures are reported as `RGBA8 / RGBA16F`.

| Pipeline Pass | Scale | Allocation (Transient / Persistent) | Streaming Traffic (`RGBA8 / RGBA16F`) | Uncached-Tap Traffic (`RGBA8 / RGBA16F`) | Dominant Bottleneck |
| --- | --- | --- | --- | --- | --- |
| **Core:** Pre-HUD Scene Color Copy | Full | 31.64 / 63.28 MiB trans. | 3.98 / 7.96 GB/s | 3.98 / 7.96 GB/s | ROP / DRAM bandwidth |
| **#4:** Depth Resolve + Linearize (`R32F`) | Full | 31.64 MiB trans. | 3.98 GB/s | 3.98 GB/s | DRAM / MSAA depth resolve |
| **#4/#11 A:** Discontinuity Normals (`RG16F`, 5 taps) | Full | 31.64 MiB trans. | 3.98 GB/s | 11.94 GB/s | L1 / shared tile cache |
| **#5:** GTAO (4 dirs × 4 steps = 16 taps + center D/N) | Half | 3.96 MiB trans. (`RG8` AO + edge) | 1.24 GB/s | 9.21 GB/s | Texture cache & horizon ALU |
| **#5:** GTAO Bilateral Upsample (`R8`, 4 half taps) | Full | 7.91 MiB trans. | 4.73 GB/s | 16.42 GB/s | L2 / bilateral filtering |
| **#5+#16:** Fused Composite (AO + AgX/Grade + Depth-CAS + 3D LUT + TPDF Dither) | Full | 0.28 MiB pers. (33³ LUT 280.8 KiB + 64² blue noise 4 KiB) | 4.48 / 8.46 GB/s *(3.98 / 7.96 color-only)* | 12.44 / 24.39 GB/s *(11.94 / 23.89 color-only)* | ROP + 5-tap CAS + LUT texels |
| **#6:** Half-Res Color/Depth/Norm Downsample | Half | 23.73 / 31.64 MiB trans. | 7.47 / 9.95 GB/s | 7.47 / 9.95 GB/s | Full-res read bandwidth |
| **#6:** Half-Res SSGI (4 rays × 16 steps + 4 color hits) | Half | 15.82 MiB trans. (`RGBA16F`, ping-pong A) | 2.49 / 2.99 GB/s | 35.83 / 37.82 GB/s | **Uncached depth/color reads & divergence** |
| **#6:** 3-Pass À-Trous Denoise (5×5 = 25 taps/pass, GI+D+N) | Half | 15.82 MiB trans. (`RGBA16F`, ping-pong B) + 0.06 MiB 128² BN | 8.96 GB/s | 152.29 GB/s | **Wide-stride L2 misses** |
| **#6:** Composite Half-SSGI Read Overhead | Full | 0.00 MiB extra | 1.00 GB/s | 3.98 GB/s | Texture cache |
| **#11 A:** Full-Res Bilateral Normal Smooth (5×5) | Full | 31.64 MiB trans. (`RG16F` ping-pong) | 5.97 GB/s | 101.52 GB/s | 4K L1/L2 cache thrashing |
| **#12:** Hi-Z Pyramid (1-pass SPD, 7 Full / 6 Half mips) | Full / Half | 42.18 MiB (Full) / 10.54 MiB (Half) trans. | 4.64 / 1.16 GB/s | 4.64 / 1.16 GB/s | LDS + global atomic barrier |
| **#13:** Static Reproj + Variance Clip | Half | **39.55 MiB pers.** (GI+Mom+Depth+Norm) | 5.97 GB/s | 13.93 GB/s | Persistent history DRAM reads |
| **#13:** Custom Optical Flow (4-level pyramid) | Half | ~24 MiB trans./pers. (`RG16F` + luma pyr.) | 5.47 GB/s | 21.40 GB/s | Multi-pass sync & ALU |
| **#14:** Selective SSR (1 ray × 32 Hi-Z steps) | Half | 15.82 MiB trans. (`RGBA16F`) | 3.48 GB/s | 19.41 GB/s | Warp divergence & cache misses |
| **#15:** Directional Contact Shadows (16 steps) | Full | 7.91 MiB trans. (`R8`) | 2.49 GB/s | 32.35 GB/s | Coherent 1D cache reads |
| **#16:** Standalone SMAA 1x (3 passes) | Full | 47.46 MiB trans. (`RG8`+`RGBA8`) + 0.17 MiB LUTs | 15.93 GB/s | 43.79 GB/s | 3 full-4K pass barriers + LUT latency |
| **#16:** Standalone Stochastic Deband (8 taps) | Full | 31.64 / 63.28 MiB trans. ping-pong | 7.96 GB/s | 35.83 GB/s | Wide-radius 4K reads |
| **#17:** Luminance Histogram (256 bins) | Quarter | 1 KiB SSBO + 1×1 `R16F` pers. | 0.25 GB/s | 0.25 GB/s | Shared-memory atomics |
| **#17:** 6-Mip Jimenez / Dual-Kawase Bloom | Half | 10.54 MiB trans. (`R11F_G11F_B10F`) | 2.65 GB/s | 15.92 GB/s | 12 mip barriers (6 down + 6 up) |

### Cumulative Configurations and 4K @ 60 Hz Budget Dashboard

| Cumulative Configuration | Transient VRAM (`RGBA8 / RGBA16F`) | Persistent VRAM | Streaming Traffic (`RGBA8 / RGBA16F`) | Uncached-Tap Traffic (`RGBA8 / RGBA16F`) |
| --- | --- | --- | --- | --- |
| **Config 0:** Stock / Disabled Proxy (`enabled = false`) | 0.00 / 0.00 MiB | 0.00 MiB | 0.00 / 0.00 GB/s | 0.00 / 0.00 GB/s |
| **Config 1A:** Color-Only Fused (Grade/AgX + CAS + Dither) | 31.64 / 63.28 MiB | 0.28 MiB | 7.96 / 15.93 GB/s | 15.93 / 31.85 GB/s |
| **Config 2:** V1 Foundation (#4 + #5 GTAO + Fused Composite) | 106.79 / 138.43 MiB | 0.28 MiB | 22.39 / 30.36 GB/s | 57.98 / 73.90 GB/s |
| **Config 3:** V1 + SSGI (#6: + Half C/D/N + SSGI + 3× À-Trous) | 162.16 / 201.71 MiB | 0.34 MiB | 42.30 / 53.25 GB/s | 257.54 / 277.95 GB/s |
| **Config 4:** Heavy Stack (Config 3 + #11A + #12 Half Hi-Z + #13 Reproj + #16 SMAA + #17 Bloom/Hist) | 262.34 / 301.89 MiB | 40.06 MiB | 74.23 / 85.18 GB/s | 434.11 / 454.52 GB/s |

*All rows reconcile directly to the Pass-by-Pass table above; see companion review notes for depth-read accounting in Fused Composite, half-res prep placement in Config 2, and unrounded Config 4 totals.*

### Published Hardware Measurements, Overlap, and Bottlenecks

**Never infer GPU execution time solely by dividing analytical traffic by nominal GPU memory bandwidth.** Real execution time is governed by L1/L2 cache hit rates, texture-unit throughput, warp divergence across variable-length ray marches, register occupancy, framebuffer compression efficiency, and inter-pass memory barriers. Moreover, OpenGL exposes no cross-vendor explicit async-compute queue scheduling comparable to DirectX 12 or Vulkan — so unlike engine-native async-compute passes (such as AMD SPD or Frostbite SSSR), `rtZwift`'s injected compute and fragment passes execute largely serially on the graphics queue with limited overlap. The published measurements below calibrate realistic millisecond expectations strictly for their tested hardware and resolutions:

| Technique & Source | Evidence Class & Published Timing | Hardware & Resolution | API / Engine Conditions | Transfer Caveat for `rtZwift` (4K OpenGL) |
| --- | --- | --- | --- | --- |
| **Intel XeGTAO** (GitHub README) | Vendor measurement: 1.4 ms (4K) / 0.56 ms (1080p) / 2.39 ms (1080p iGPU) | RTX 3070 (4K); RTX 2060 (1080p); i7-1195G7 (1080p) | DX12 SM6.3, FP16 math, native normals, High preset AO only (+25% bent normals) | Half-res at 4K equals 1080p pixel count (~0.56 ms class on RTX 2060 before 4K bilateral upsample & OpenGL overhead). |
| **Jimenez et al. GTAO + GI** (SIGGRAPH 2016) | Peer/conference measurement: 0.5 ms | Sony PS4 (GCN), 1080p (half-res AO buffer) | Native deferred engine + TAA | Half-res of 1080p (960×540) is quarter-res relative to 4K; do not scale linearly. |
| **Therrien et al. SSILVB vs. GTAO** (`arXiv:2301.11376`) | Peer-reviewed measurement: 1.13 ms vs. 1.12 ms (+0.01–0.02 ms bitmask delta) | NVIDIA RTX 2080, 1080p (32 sectors, radius 2, 16 samples) | Sampling pass only (excludes denoiser); bandwidth-limited | Indicates half-res (1080p) unified bitmask AO+IL adds minimal sampling overhead over GTAO on RTX-class GPUs. |
| **McGuire & Mara 2D DDA SSR** (JCGT 2014) | Peer-reviewed measurement: ~2 ms | NVIDIA GeForce GT 650M, 1080p | Water SSR (masked pixels) | Legacy mobile GPU; illustrates algorithmic compactness rather than modern 4K timing. |
| **Schied et al. SVGF** (HPG 2017) & **Pikulsky** (JCGT 2026) | Peer-reviewed: 10 ms (±15%) base (1080p); **1.3–2.5× faster** (2026) | 2017 GPU (1080p); modern GPUs (2026; exact card breakdown unavailable) | Full G-buffer (albedo, exact MVs, 5 À-Trous passes) | Even with Pikulsky's speedup at half-res (1080p), full 5-pass SVGF consumes heavy headroom and lacks true albedo/MVs. |
| **Intel CMAA2 vs. SMAA** (Intel Whitepaper) | Vendor measurement: CMAA2 0.37 ms (GTX 1080), 0.24 ms (Vega 64); **SMAA ~3× (2×–4×)** | GTX 1080 & AMD Vega 64 at **4K** (3840×2160) | Post-AA over native color | Implies SMAA 1x costs ~0.7–1.5 ms at 4K on Pascal/Vega GPUs — heavy if native FXAA is already running. |
| **AMD FSR 1.0 (EASU + RCAS)** (GPUOpen) | Vendor upper-bound measurement: ≤ 0.40 ms / ≤ 0.60 ms / ≤ 1.0 ms | RX 6800 XT / RTX 3080; RX 6700 XT / RTX 3060 Ti; RX 5700 XT / RTX 2060S at **4K** | DX12, includes upscaler + RCAS | Fused CAS without upscaling is strictly cheaper than full FSR 1.0, confirming low 4K cost. |
| **Bjørge Dual Kawase Blur** (SIGGRAPH 2015) | Conference measurement: 2.8 ms (8 passes) vs. 4.5 ms Kawase vs. 41.9 ms Gaussian | ARM Mali-T760 MP8, 1080p | Mobile tiled GPU | Confirms pyramid dual filtering is ~15× faster than naive Gaussian; absolute mobile ms do not map to desktop GPUs. |
| **Unverified Community Refs:** Bend SSS & Valheim SSR | Community mod measurements: Bend SSS 0.24–0.29 ms (1080p); SSR ~4 ms (1440p) | RTX 4070 Ti SUPER (1080p 4×MSAA); RTX 4070 SUPER (1440p) | Community engine mods (unverified methodology) | Context only: 1D wave-parallel shadows are lightweight; full SSR is heavy enough to default OFF on RTX 4070 SUPER. |

### Remaining GPU Time and Recommended Stack Under Tight Budgets

| Base Zwift 4K GPU Time | Remaining Budget (< 16.67 ms) | Margin After V1 (5.0 ms) | Margin After V1+SSGI (8.5 / 9.0 ms) | Recommended Configuration |
| --- | --- | --- | --- | --- |
| **8.0 ms** | **8.67 ms** | **+3.67 ms** | **+0.17 / −0.33 ms** | **V1 Foundation + Fused #16 Dither/Depth-CAS + Test #12 SSILVB.** Standard 8–9 ms SSGI leaves almost zero tail margin for p99 spikes; unified SSILVB (targeting ≤ 5.5–6.5 ms cumulative) keeps ≥ 2 ms safety buffer. |
| **12.0 ms** | **4.67 ms** | **−0.33 ms** | **−3.83 / −4.33 ms** | **Lean Half-Res V1 (≤ 3.0–3.5 ms target):** Resolve/linearize depth and discontinuity normals directly at half-res (skip full-4K normal buffer), 2-slice half-res GTAO, bilateral upsample fused into Composite (Domain-matched Grade/AgX + Depth-CAS + TPDF Dither). **Drop SSGI and all optional tracks #11–#17**. |
| **15.0 ms** | **1.67 ms** | **−3.33 ms** | **−6.83 / −7.33 ms** | **Primary Choice: Leave Stock Image Untouched (`enabled = false`).** Any depth/AO pipeline breaks 60 Hz VSync once DWM composition and peloton variance are included. **Optional fallback (only if p99 < 16.67 ms):** Config 1A color-only fused pass (0.6–1.0 ms target: domain-matched grade/LUT + mild CAS + TPDF dither, zero depth capture). |

## 7. Deliverable 6: Motion-Based Comparison Protocol

Static screenshots conceal temporal boil, spoke shimmer, peloton ghosting, and tail-frame stutter. Every candidate track must pass a single-variable motion evaluation at native 3840 × 2160 and 60 Hz.

### Five Controlled Evaluation Arms

1. **Arm 0 — Stock Zwift:** No `opengl32.dll` beside `ZwiftApp.exe`; unmodified Zwift settings. Establishes native visual and frame-time ground truth.
2. **Arm 1 — Disabled Proxy (`enabled = false`):** Deployed `rtzwift` `opengl32.dll` with kill-switch disabled. Verifies 0-LSB visual parity and negligible thunk overhead.
3. **Arm 2 — Diagnostic View:** Linearized depth, `N_geo` view-space normals, and split-screen modes to verify silhouette integrity and absence of NaNs or depth-inversion errors before evaluating composited lighting.
4. **Arm 3 — Reference Pipeline:** V1 Foundation (#5, and separately #6 V1+SSGI once available) with conservative natural defaults.
5. **Arm 4 — Single-Variable Treatment:** Reference Pipeline plus **exactly one** candidate toggle or pass changed (e.g., + fused TPDF dither, or GTAO + DDA → SSILVB), never stacking unvalidated effects together.

### Mandatory Scene Suite and Visual Watchpoints

| Scene / Transition | Visual & Performance Stress Tested | Failure Criteria / Watchpoints |
| --- | --- | --- |
| **Watopia Daytime (Flat & Cobble Bridge)** | Bright sunlit tarmac, white/yellow lane paint, open sky gradients, shallow-angle road textures. | Painted lines turning into 3D bumps (#11 A), sky banding (#16), wet-asphalt false gloss (#14), clipped highlights (#17). |
| **Watopia Jungle (Dense Shade)** | Dappled canopy shadows, alpha-tested swaying leaves, dark ambient interiors. | Double-darkened shadows (#15), foliage shimmer (#16), SSGI boil/flicker (#6/#13). |
| **Makuri Islands Neokyo (Night)** | High-contrast emissive neon signs, dark road surfaces, native glow. | Blown-out SSGI bounce (#6), neon halo washout (#17), false wet-road mirror streaks (#14). |
| **Watopia Underwater / Rock Tunnels** | Rapid bright-to-dark and dark-to-bright luminance shifts. | Exposure pumping at exits (#17), history lag on sudden lighting changes (#13), indoor aerial fog (#17). |
| **Dense Rider Group (RoboPacer Peloton)** | 30–100+ moving cyclists, 80–100 rpm pedaling limbs, spinning 1-px spokes, high CPU load. | Ghost trails (#13), bright/dark silhouette halos (#5/#6/#16), spoke breakup (#16). |
| **Camera Rotation & View Cuts (Views 1–9)** | Discontinuous viewpoint jumps and rapid panning. | 1-frame ghost flash after cut (#13), screen-edge SSGI/SSR popping (#6/#14). |
| **Menus, Pause, Ride Summary & Live Resize** | UI-only screens, world load, 1080p ↔ 4K and windowed ↔ fullscreen switches. | Fail-closed passthrough engagement, zero GL errors, clean FBO resize, 0-LSB HUD integrity. |

### Timing Methodology, Unsynchronized-Scene Biases, and Privacy Controls

Run a **≥ 120 s in-world warm-up** to stabilize GPU boost clocks and Zwift's shader cache, discarding the first 300 frames (5 s) after every reload or camera change. Execute **≥ 3 repetitions per arm** in counterbalanced A-B-B-A order to detect thermal drift or periodic background GPU surges (Zwift forum users have documented ~10-minute 4K GPU load spikes recurring roughly every 40 minutes). Measure per-pass GPU time using a non-stalling ring buffer of depth `N ≥ 4` `GL_TIME_ELAPSED` query objects (`GL_QUERY_RESULT_AVAILABLE` checked before reading frame `f − N`, never stalling the pipeline). Over each 60 s segment (3,600 frames), report **p50, p95, and p99** wall-clock present-to-present frame times and cumulative injected GPU times, exact count and percentage of frames exceeding **16.67 ms**, per-pass GPU timings (ms), VRAM allocation delta (MiB), and `glGetError()` count. Review 20 s high-bitrate 4K 60 fps clips per scene at both 1.0× and 0.25× speed for flicker, trails, ringing, and shimmer, and verify **0-LSB HUD integrity** via exact pixel diffing on cropped static opaque HUD widgets (testing translucent HUD overlays separately).

**Correcting Unsynchronized Online-World Biases:** Because live Zwift worlds vary in rider count, weather, and draft dynamics across runs, wall-clock FPS comparisons across separate rides are heavily confounded. Critically, **Zwift is frequently single-thread CPU-bound in crowded pelotons**: when CPU frame time is 14 ms and base GPU time is 8 ms, injecting a 4 ms shader pass produces **0 ms wall-clock FPS change**, masking real GPU overhead until the rider enters a GPU-bound vista or runs on a weaker card. Recording **asynchronous GPU `GL_TIME_ELAPSED` per pass** alongside wall-clock frame times isolates GPU cost cleanly; complement active RoboPacer runs with fixed-camera roadside spectate viewpoints to average rider traffic consistently. Before storing or sharing any capture, mask or crop rider names, leaderboard text, chat, heart rate, and wattage overlays, and route all logs through `src/logging.rs` PII scrubbing.

## 8. Deliverable 7: Next Experiments and Handoff

### First Three Experiments After #2 and #3

| Priority | Experiment & Track | Prerequisites | Relative Effort | Expected Outcome | Quantitative Stopping Rule | ADR Required? |
| --- | --- | --- | --- | --- | --- | --- |
| **Exp 1** | **Color-Domain Calibration & Fused Composite Finishing** (#5 + #16 TPDF Dither + Depth-Gated CAS) | #2 parity, #3 color-domain + pre-HUD proof, #4 linear depth & `N_geo` | **Low** (1–2 days; 0 new passes) | Locks true HDR AgX vs. LDR display-grade path, prevents 8-bit grading banding, and suppresses cyclist silhouette sharpening halos at zero extra memory traffic. | Stop depth-gate or CAS if silhouette halos persist or composite exceeds 0.8 ms at 4K; park #17 HDR exposure/bloom immediately if #3 shows clamped LDR. | Only if #3 proves LDR and #5 formally amends its default "AgX tone mapping" wording. |
| **Exp 2** | **Unified SSILVB Bitmask AO+IL vs. Half-Res GTAO + 2D DDA SSGI** (#5 / #6 / #12) | #4 linear depth + `N_geo` + async GPU profiler | **Medium** (3–5 days; 1 unified half-res compute pass vs. 2 baseline passes) | Tests whether 32-bit visibility-bitmask horizon sampling avoids thin bike-spoke over-occlusion and yields low-noise 1-bounce GI at ~GTAO cost — potentially retiring separate stochastic SSGI and Hi-Z. | Stop SSILVB if thin-geometry light leaks are unacceptable, or if SSILVB + denoiser fails to beat GTAO + DDA in motion stability or GPU time (target ≤ 6.5 ms cumulative at 4K). | **Yes** (if replacing #6's stochastic ray-march architecture with unified horizon bitmask sampling). |
| **Exp 3** | **Spatial À-Trous Flicker Audit & Gated Static Camera Reprojection** (#6 / #13) | Exp 2 baseline in motion; #3 verified View/Proj matrix result | **Medium** (3–4 days if matrices exist; 0.5-day audit if absent) | Quantifies whether spatial-only 2–3 pass À-Trous already passes 60 fps motion review; if flicker fails and #3 verified matrices, tests static-world reprojection + Salvi variance clipping with spatial fallback on riders. | **Stop immediately** if spatial-only shows no distracting flicker, OR if #3 finds no stable matrices (park #13; do not write custom optical flow), OR if rider/leg ghosts last > 2 frames or cost exceeds 1.5 ms. | **Yes** (only if persistent multi-frame history buffers and matrix-hook contracts are adopted). |

### Ready-to-Post GitHub Comments (Drafts Only — Not Published)

#### Proposed Comment for #3

> **Research input on #3 frame-anatomy measurements (research note only — no ADR or scope change):**
> To settle #5, #6, and #11–#17 in one clean-stock capture (no ReShade, unmodified Zwift configs), please add four checks alongside the five-signal checklist:
> 1. **Measure pre-HUD color domain empirically:** Log `GL_FRAMEBUFFER_SRGB` and `GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING` (noting desktop NVIDIA WGL quirks), *plus* actual RGB min/p50/p99/max and % > 1.0, and record whether native bloom, vignette, fog, or `gFXAA` are already baked in.
> 2. **Record MSAA depth attachment type:** Distinguish `GL_TEXTURE_2D_MULTISAMPLE` (allows deterministic shader resolve) from `GL_RENDERBUFFER` (`glBlitFramebuffer` depth resolve is implementation-defined under OpenGL 4.6 §18.3.2 and requires `GL_NEAREST` + matching format).
> 3. **Capture clean-stock 4K GPU render time:** Measure native Zwift `GL_TIME_ELAPSED` at 3840 × 2160 in Watopia daytime and a peloton so remaining headroom inside 16.67 ms is known before tuning #5/#6.
> 4. **Disambiguate HUD triggers & classify signals:** Check for 3D stencil/depth-test-off false positives (skybox, native post-FX, NoesisGUI offscreen atlas passes) and label every signal as *Verified Reliable*, *Intermittent*, *Unobserved*, or *Verified Absent*.

#### Proposed Comment for #11

> **Research input on #11 (research note only — no ADR change):**
> Splitting Track A clarifies ROI and risk:
> - **Discontinuity-aware depth normals** (5-tap minimum-difference / XeGTAO slope-adjusted 4-quadrant cross) belong inside #4 as baseline silhouette hygiene, not optional research.
> - **Edge-aware bilateral normal smoothing** should be tested *only* at half-res (full-4K 5×5 hits ~101.5 GB/s uncached) and only if #4 normals show visible polygonal faceting inside composited GTAO/SSGI — keeping in mind it cannot alter Zwift's already-shaded direct lighting.
> - **Luminance-gradient microrelief normals** risk turning painted road stripes, jersey text, and cast shadows into false 3D bumps (ill-posed intrinsic decomposition) while lacking a direct-relighting consumer without #15. Recommend deferring luminance microrelief and world-anchored 3D noise (which needs both `invViewProj` and a material mask).
> - **Track B (material-space POM)** stays excluded pending a stable material interface and a separate owner-approved ADR.

#### Proposed Comment for #12

> **Research input on #12 (research note only — no ADR change):**
> Analytical break-even modeling and recent literature argue against building a shared Hi-Z depth pyramid first:
> - **Consumer mismatch & NPOT cost:** GTAO needs a weighted-average depth mip chain (`XeGTAO_DepthMIPFilter`), whereas conservative min/max Hi-Z biases AO dark. Moreover, 3840 × 2160 and 1920 × 1080 hit odd mip dimensions (240×135, 120×67, 60×33) where naive 2×2 SPD drops border rows, and warp divergence (`α ≈ 1.3–2.0×`) makes Hi-Z lose to strided/jittered 2D DDA on short 12–16 step diffuse SSGI rays unless amortized across multiple long-ray passes.
> - **Stronger first experiment:** Compare **SSILVB** (*Screen Space Indirect Lighting with Visibility Bitmask*, Therrien et al. 2022/2023) against #5 GTAO + #6 perspective-correct 2D DDA. Published RTX 2080 1080p results show only +0.01–0.02 ms sampling overhead over GTAO while handling thin bike geometry and reducing diffuse GI noise in one pass. Defer Hi-Z unless long-ray profiling proves ≥ 0.5 ms net savings including build and barriers.

#### Proposed Comment for #13

> **Research input on #13 (research note only — no ADR change):**
> Measure real 60 fps flicker of spatial-only 2–3 pass À-Trous (#6) before adding temporal history:
> - Only if spatial flicker fails motion review *and* #3 verifies stable View/Proj matrices, test **half-res static-world camera reprojection + Salvi 3×3 variance clipping + strict depth/normal disocclusion rejection** (~39.6 MiB persistent VRAM), intentionally falling back to spatial filtering on moving riders, pedaling limbs, and spinning spokes, with hard resets on camera cuts, resizes, and world loads.
> - Recommend **against** custom GLSL optical flow (aperture and brightness-constancy failures on flat asphalt, shadows, and 90 rpm legs/spokes) and **excluding** NVIDIA NVOFA (vendor-locked, no OpenGL interface, 25–29% KITTI 2015 occluded-region error). Full 5-pass SVGF also loses texture sharpness without true albedo demodulation.

#### Proposed Comment for #14

> **Research input on #14 (research note only — no ADR change):**
> Recommend keeping SSR **deferred/excluded** unless #3 verifies both a genuine per-pixel roughness/reflection mask and opaque depth coverage on water:
> - Color + depth + normal heuristics cannot distinguish dry dark tarmac or shaded road from wet pavement or water (the exact documented failure mode of generic qUINT SSR), causing pervasive false gloss and double reflections over native water.
> - Without roughness and an environment probe fallback (required by Frostbite / FidelityFX SSSR), off-screen misses pop sharply at screen borders at high 4K GPU cost.
> - Smallest experiment: check during #3 whether any roughness/water mask exists and whether water writes opaque depth; if not, record a clean negative result and park #14.

#### Proposed Comment for #15

> **Research input on #15 (research note only — no ADR change):**
> Recommend deferring #15 pending #3 lighting-signal results:
> - **Localized relighting** (iMMERSE ReLight-style) requires separating albedo from already-lit color (ill-posed in 2D) and risks double lighting, washed shadows, and camera-unanchored lights; exclude unless a full deferred G-buffer is unexpectedly discovered.
> - **Directional contact shadows** (Bend Studio wave-parallel 1D scan) are the only plausible candidate, *strictly gated* on #3 proving a world-stable directional sun uniform. Even then, multiplying contact shadows onto already-composited scene color double-darkens native shadow interiors and dims neon unless guarded tightly. Evaluate whether short-range multi-radius GTAO (#5/#12) already grounds wheels and curbs cleanly first.

#### Proposed Comment for #16

> **Research input on #16 (research note only — no ADR change):**
> Splitting #16 separates an immediate zero-pass gain from costly standalone passes:
> - **Test first (fused into #5 composite):** Add **boundary-safe 2-LSB TPDF blue-noise output dithering** (CC0 64×64 LUT, 0 extra passes/traffic) as the final step before 8-bit output, and test a **linear-depth discontinuity gate on #5's existing AMD CAS** (linear space, pre-EOTF) to suppress cyclist silhouette halos without stacking a second sharpener.
> - **Defer standalone SMAA 1x and spatial debanding:** Intel's 4K benchmarks put SMAA at ~3× CMAA2/FXAA cost (~0.7–1.5 ms on Pascal/Vega + 47.6 MiB VRAM), spatial AA cannot reconstruct missing subpixel spokes, and Zwift Ultra configs already reference `gFXAA=1`. Only revisit CMAA2/SMAA 1x or input debanding if clean-stock #3 confirms native AA is off or pre-HUD input has visible 8-bit banding.

#### Proposed Comment for #17

> **Research input on #17 (research note only — no ADR change):**
> #17 splits cleanly into two mutually exclusive paths gated by #3's pre-HUD color-domain probe (especially since public Zwift `ultra.txt` profiles list `gBloom=1` and `gVignette=1`):
> - **If #3 verifies un-tonemapped scene-linear HDR (`RGBA16F` with values > 1.0 and no native bloom):** Optional quarter-res 256-bin compute luminance histogram (bounded EV, slow adaptation, cut reset) and subtle threshold-free 6-mip Jimenez bloom (Karis average + 0.02–0.04 mix pre-AgX) are technically sound, still default OFF.
> - **If #3 finds already tone-mapped LDR (`[0, 1]`):** Exclude auto-exposure (pumps at tunnel exits and stretches 8-bit noise) and LDR bloom (blooms white road paint/jerseys and erodes Neokyo neon contrast), and pivot #5 from full AgX to restrained display-referred contrast/LUT grading to prevent double tone mapping. Keep depth/aerial fog OFF by default to avoid clashing with native weather and transparent foliage/water.

## 9. The Most Consequential Unknown and the Decisive Single Measurement

**Most consequential unknown:** Assuming #3 confirms a reliable pre-HUD boundary exists at all, the single most consequential technical unknown governing every decision above is **the coupled state of Zwift's clean-stock 4K GPU render time and its pre-HUD color domain** — how many milliseconds of the 16.67 ms (60 Hz) frame Zwift consumes natively at 3840 × 2160, and whether the intercepted pre-HUD color attachment is un-tonemapped scene-linear HDR or already tone-mapped LDR with native bloom, fog, and FXAA baked in.

**Single measurement most likely to change these recommendations:** A **clean-stock (zero ReShade, unmodified config) #3 single-frame OpenGL anatomy plus asynchronous `GL_TIME_ELAPSED` capture at native 3840 × 2160** in daytime Watopia and Neokyo night recording both (1) Zwift's native GPU frame time (ms) and (2) the empirical min/p50/p99/max pixel distribution and native-FX state of the pre-HUD color attachment. Measuring ≤ 9 ms base GPU time on an un-tonemapped `RGBA16F` HDR buffer immediately promotes #17 (subtle HDR bloom and bounded histogram exposure) and keeps unified #12 SSILVB comfortably inside budget; measuring ≥ 12–15 ms base GPU time on an already tone-mapped `RGBA8` LDR buffer with native `gFXAA=1` and `gBloom=1` immediately eliminates #17, standalone #16 AA, and #6 SSGI, collapsing the sustainable 4K/60 Hz design to either lean half-res GTAO plus a display-referred fused composite or clean passthrough.
