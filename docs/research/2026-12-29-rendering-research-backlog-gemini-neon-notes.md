# Review notes for Gemini Neon (Deep Research in the Gemini app)

> Companion to the [edited Gemini Neon report](2026-12-29-rendering-research-backlog-gemini-neon.md).
> [Prompt and report index](2026-12-28-rendering-research-backlog-prompt.md).
> These notes record independent repository checks, arithmetic audits, and open technical caveats. They contain no new Zwift measurements and change no ADR or project priority.

## Editorial scope and formatting repairs

The source was a pasted raw text export of Gemini Neon's Deep Research response. The edited edition preserves every ranking, table, GLSL sketch, cost model, protocol, and draft GitHub comment while fixing three export artifacts:

1. **Removed stray inline export tags:** `[span_28](start_span)[span_28](end_span)` in #12, `fa[span_112](start_span)[span_112](end_span)lse` in #17, and `fa[span_4](start_span)[span_4](end_span)[span_9](start_span)[span_9](end_span)lse` in Deliverable 6.
2. **Repaired Markdown syntax:** Escaped unescaped `|` bitwise OR operators inside table cells (`GL_TEXTURE_FETCH_BARRIER_BIT \| GL_SHADER_IMAGE_ACCESS_BARRIER_BIT` in #11 and `GL_COMMAND_BARRIER_BIT \| GL_SHADER_STORAGE_BARRIER_BIT` in #14) and normalized bare LaTeX tokens (`\vec{n}`, `\rho^2`, `\le`, `\lfloor ... \rfloor`) to clean plain/Unicode notation.
3. **Flagged three stripped display equations:** Clipboard export omitted the standalone display formulas in #11 (Mikkelsen tangent-plane gradient projection), #12 (Hi-Z break-even inequality), and Deliverable 5 (storage/traffic definitions). The algebraic forms matching the surrounding prose and calculations are reproduced below rather than fabricated inside the edited report.

## Repository evidence verification

Unlike Gemini Helium (no repo access) and Claude Opus 5.6 (mostly indexed snippets), Gemini Neon inspected the live GitHub repository state accurately on 2026-12-29:

| Neon claim | Direct GitHub verification | Status |
| --- | --- | --- |
| `main` at `74cb36f8e45c` (2026-12-28) | Exact head of `main` (`74cb36f8e45c9b904a8e08efce2d398e6f461412`). | Verified |
| `dev` at `42726bfd862d` (2026-12-28), merging PR #9 (`e18b9d4af45e`) and Accepted ADR 0001 in PR #10 (`0f3a1d03a6c3`) | Exact head of `dev` (`42726bfd862db1e10e9ec50d6c8c59115a2abad8`) and constituent commits. | Verified |
| PR #7 at `a0ee91407d7d` (2026-12-29): 18 files (+3,996 / −2), 364 thunks + 4 WGL hooks, CI run `52574540153` | Exact PR #7 metadata (`changed_files=18`, `additions=3996`, `deletions=2`) and passing CI run `52574540153`. | Verified |
| Backlog scope `#1`–`#6`, `#11`–`#17` | Matches the shared prompt scope (issues `#19`–`#21` were opened later on 2026-12-29). | Verified |

## Arithmetic audit

Every single-surface footprint, mip-chain count, break-even ratio, and cumulative sum in Section 6 was recalculated independently from the stated formulas:

```text
Storage (MiB)         = (W × H × B_px) / 2^20
Traffic (GB/s, 60 Hz) = (P × (B_R + B_W) × 60) / 10^9
Hi-Z break-even       : N_tot >= (rho^2 × c_build) / (DeltaS × B_d × m_eff)
```

| Checked item | Neon value | Independent recalculation | Finding |
| --- | --- | --- | --- |
| Full / Half / Quarter footprints & 1× 60 Hz GB/s | All 15 cells | All 15 cells reproduce to 2 decimal places (`GB/s -> GiB/s` factor `0.9313` verified). | Exact match |
| Mip chains (Full 5/7 levels; Half 5/6/7 levels) | 42.15 / 42.18 MiB (Full `R32F`); 10.54 / 10.55 MiB (Half `R32F`) | `11,048,400`, `11,058,420`, `2,762,040`, `2,764,020`, `2,764,500` px reproduce exactly. | Exact match |
| Hi-Z break-even rays/px (`Full -> Half`, `rho^2=4`, `m_eff=0.15`) | 3.89–7.78 rays/px | `37.3333 / (16 × 4 × 0.15) = 3.889` (`DeltaS=16`) and `7.778` (`DeltaS=8`). | Exact match |
| Hi-Z break-even rays/px (`Half -> Half`, `rho^2=1`, `DeltaS=16`, `m_eff=0.15–0.35`) | 0.42–0.97 rays/px | `9.3333 / 22.4 = 0.417` and `9.3333 / 9.6 = 0.972`. | Exact match |
| Config 1A / Config 2 / Config 3 cumulative VRAM & traffic | All cells | Every row sums cleanly from the Pass-by-Pass table (`22.39/30.36`, `42.30/53.25`, `257.54/277.95 GB/s`). | Exact match (see caveats below) |
| Config 4 cumulative transient VRAM | 262.34 / 301.89 MiB | Sum of rounded rows gives `262.34 / 301.89 MiB`; unrounded exact sum is `262.35 / 301.90 MiB`. | 0.01 MiB rounding only |

### Three modeling omissions to correct before budgeting

1. **Omitted `LinearDepth` reads in `#5+#16` Fused Composite:** The pass includes `depthEdgeSuppression` (5 depth taps per full-4K pixel), yet its modeled traffic (`4.48 / 8.46 GB/s` stream; `12.44 / 24.39 GB/s` uncached) counts only `SceneCopy` + `AO R8` + output write (`9 / 17 B/px` stream; `25 / 49 B/px` uncached). Including `LinearDepth` (`R32F`, 4 B/px) adds **+1.99 GB/s streaming** and **+9.95 GB/s uncached** to Config 2, Config 3, and Config 4.
2. **Half-res depth/normal prep missing from Config 2 (V1 Foundation):** `#5` GTAO is modeled reading half-resolution depth and normals (`1.24 GB/s` stream, `9.21 GB/s` uncached), while the `Half-Res Color/Depth/Norm Downsample` pass is only charged starting in Config 3 (`#6` SSGI). A standalone V1 build must either add a half-res depth/normal downsample pass (`+15.82 MiB` transient, `+4.98 GB/s` stream) or sample full-res depth/normals directly.
3. **Hi-Z SPD build assumption (`9.33` vs. `5.33 B/px`) & SMAA `RGBA16F` omission:** Neon's Hi-Z build (`4.64 / 1.16 GB/s`) assumes SPD copies mip 0 (`1 + 1.333 = 2.333×`, `9.33 B/px`). If mip 0 reuses the existing `LinearDepth` `R32F` texture and SPD writes only derived mips (`1 + 0.333 = 1.333×`, `5.33 B/px`), build traffic drops to **2.65 GB/s (Full) / 0.66 GB/s (Half)** — reconciling with Helium's single-pass figure (`2.65 GB/s`) and lowering the break-even threshold by ~43%. Additionally, standalone SMAA 1x lists a single streaming number (`15.93 GB/s`, `32 B/full-px`) without separating `RGBA8` vs. `RGBA16F` scene color.

## Technical and licensing caveats

- **HUD proof on translucent overlays:** Neon recommends 0-LSB pixel diffing on cropped static HUD widgets. As noted in Astra's review, apply strict 0-LSB checks only to **opaque** HUD regions; under standard alpha blending, modifying the 3D background by `ΔB` legitimately shifts translucent HUD pixels by `(1 − α)ΔB`.
- **TPDF blue-noise independence & temporal fizz:** `applyBoundarySafeTPDFDither` samples two offset coordinates from a single 64×64 blue-noise tile and animates the tile offset by `frameIdx`. As flagged in Helium's notes, two offset reads from one tile are not guaranteed independent, and animating 2-LSB dither on static skies should be inspected in motion against static blue-noise TPDF to ensure it does not introduce visible grain fizz.
- **SSILVB sketch (`sliceAngle` & quantization):** `accumulateBitmaskSample` guards `bMax >= 31` cleanly against shift-by-32 UB, but `sliceAngle` is an unimplemented placeholder and `round(... * 31.0)` should be checked against exact `[0, 32]` sector-edge binning before shader implementation.
- **License inventory pending verification:** Neon classifies XeGTAO, FidelityFX CAS/SPD/SSSR, `iryoku/smaa`, Wrensch AgX, Hill ACES, Peters blue noise, Bend SSS, qUINT, and `sobotka/AgX`. Treat every license label as an unverified lead until checked directly against pinned upstream revisions and asset notices before any reuse in `AGPL-3.0-only` code.

## Four-report cross-comparison summary (Helium, Opus 5.6, Astra, Neon)

All four reports converged on the same core constraints while surfacing complementary technical leads:

| Dimension | Consensus across all 4 reports | Key divergence / unique contribution |
| --- | --- | --- |
| **Hardest prerequisite** | Prove a deterministic pre-HUD boundary (#3) and fail closed to stock on ambiguous frames; verify clean-stock 4K GPU headroom and HDR vs. LDR color domain before tuning effects. | **Astra** adds an explicit **identity-composite control** before the first effect and distinguishes opaque vs. translucent HUD diffing. |
| **Top low-cost / immediate wins** | Discontinuity-aware depth normals (move into #4), half-resolution GTAO (#5), output dithering at final quantization (#16), and domain-matched grading (avoid double tone mapping on LDR). | **Helium** & **Opus 5.6** rank finishing (#16) #1; **Astra** ranks geometric normals #1; **Neon** splits bundled tracks and proposes **depth-gated CAS + boundary-safe TPDF dither** fused into #5 composite (zero extra passes). |
| **Beyond-V1 lighting (#12)** | Defer dedicated Hi-Z depth pyramids until measured ray counts prove net savings including build, odd-mip handling, and barriers. | **Neon** (and Helium) highlight **SSILVB** (32-bit visibility bitmask, Therrien et al.) as a unified single-pass AO + 1-bounce diffuse GI candidate well-suited to thin bicycle geometry — worth testing against GTAO + DDA once #4 profiling exists. |
| **High-risk / likely No-Go tracks** | Defer or exclude **#11 A luminance microrelief**, **#11 B material POM** (out of scope without ADR), **#13 custom optical flow / NVOFA**, **#14 unmasked SSR**, and **#15 localized relighting** unless #3 reveals unexpected engine G-buffer/motion/sun signals. | **Opus 5.6** and **Neon** keep **#13 static camera reprojection** strictly conditional on verified `ViewProj` matrices and measured spatial À-Trous flicker, with mandatory spatial fallback on riders and pedaling limbs. |
| **Tight GPU headroom (15 ms base)** | Leave the stock image untouched (`enabled = false`) as primary choice; at most test a single fused color-only pass if p99 stays < 16.67 ms. | Complete agreement across all four reports. |
