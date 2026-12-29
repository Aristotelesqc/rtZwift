# Review notes for Claude Opus 5.6

> Companion to the [edited Claude report](2026-12-29-rendering-research-backlog-claude-opus-5-6.md).
> The owner identified the model as Claude Opus 5.6. These editorial checks are separate
> from the agent’s own evidence. They include no new Zwift measurements.

## Editorial scope

The owner supplied the report as pasted text. The English edition consolidates repeated material, replaces generic link labels, groups citations and shortens the draft comments. It preserves the seven research tracks, relative ordering, proposed experiments and benchmark claims. Use the source response for verbatim quotation. The previous [Gemini Helium report](2026-12-29-rendering-research-backlog-ai-studio.md) used the same [prompt](2026-12-28-rendering-research-backlog-prompt.md).

## Repository evidence

The original research relied heavily on indexed text. These checks were performed during archival using Git objects unavailable to the research agent.

| Source claim | Revision check |
| --- | --- |
| ADR 0001 merged as Proposed. | [Commit 0f3a1d0](https://github.com/Aristotelesqc/rtZwift/commit/0f3a1d03a6c374bb8da3943fbdbcbe09ee064560) marked it **Accepted** before [the merge into dev](https://github.com/Aristotelesqc/rtZwift/blob/42726bfd862db1e10e9ec50d6c8c59115a2abad8/docs/adr/0001-export-forwarding.md). |
| PR #7 still declared MIT OR Apache-2.0. | [Commit 1c20ad9](https://github.com/Aristotelesqc/rtZwift/commit/1c20ad9befabd91ef3798d92b1b57980267c33d0) changed the manifest. [Cargo.toml at a0ee914](https://github.com/Aristotelesqc/rtZwift/blob/a0ee91407d7d7d1c7364d0ffdd7f3f502226d897/Cargo.toml) declares AGPL-3.0-only. This does not close #8. |
| The review warned about recycled context handles. | [The audited manifest](https://github.com/Aristotelesqc/rtZwift/blob/a0ee91407d7d7d1c7364d0ffdd7f3f502226d897/exports/opengl32_exports.txt) includes wglDeleteContext among four hooks. Keep lifetime tracking in the #3 proposal distinct from the existing diagnostics. |

At archival, main pointed to `74cb36f`, dev to `42726bf` and the proxy branch to `a0ee914`. These identifiers establish the editor’s comparison baseline. They do not establish which files Claude read.

## Numerical checks

| Quantity | Source | Independent arithmetic |
| --- | --- | --- |
| Half-resolution histories | About 59 MiB | 2,073,600 × (2 × 1 + 2 × 8 + 4 + 4 + 4) / 2²⁰ = 59.33 MiB. |
| V1 first-touch traffic | About 246 MiB/frame, 14.4 GiB/s | With the stated 4/3 mip approximation, 162.82 MiB read + 83.72 MiB written ≈ 246.53 MiB/frame before rounding, or 14.45 GiB/s at 60 Hz. |
| Extra grade target written and read at 4K | About 63 MiB for RGBA16F or 32 MiB for RGBA8 | Those are one-way sizes. Two transfers cost 2 × 8,294,400 × 8 / 2²⁰ = 126.56 MiB for RGBA16F and 63.28 MiB for RGBA8. Physical memory traffic may differ. |
| 8 ms base with 1 ms reserve | About 7.7 ms available | 16.67 − 8 − 1 = 7.67 ms. The proposed 8–9 ms pipeline would exceed the reserve. |
| SVGF scaled at 200 megapixels/s | About 41 ms at 4K | 8.2944 / 200 s = 41.47 ms under a constant-throughput assumption. This extrapolation cannot predict current hardware or a reduced filter. |

Claude’s 59.33 MiB temporal inventory uses 30 bytes per half-resolution pixel. [Helium’s listed inventory](2026-12-29-rendering-research-backlog-ai-studio-notes.md#arithmetic) uses 37. Compare the buffer lists and their lifetimes before comparing totals.

## Questions for the next review

1. **Stock timing.** The source alternates between a proxy-free baseline and a disabled proxy. Capture a comparable external timing baseline with no proxy, then measure forwarding and diagnostics separately. Keep presentation intervals distinct from GPU work.
2. **Color domain.** The source classified bounded floating-point samples as display-referred. A histogram describes the sampled values. Check the transfer function, upstream processing and known reference colors before asserting a domain. Preserve native mapping while uncertain.
3. **HUD proof.** Regions written after the proposed hook cannot independently validate the hook. Define static opaque HUD masks independently. Test translucent elements and changing text separately. Alternating 30-frame blocks in a live ride also change the scene behind the HUD.
4. **Temporal rejection.** A depth edge or a large residual alone cannot identify every rider pixel. Require an independent reference for measuring false acceptance. Avoid assuming that a material mask supplies motion vectors.
5. **Traversal.** The source alternates between a mean above 32 steps and p95 below 24. These statistics are distinct. For unequal passes, sum each pass’s net savings and compare once with the shared build cost. Include barriers and validate that the reduction semantics match every consumer.
6. **Test order.** Claude proposes GTAO for E2. Helium proposes a minimal finishing pass first. Select the experiment using the observed defect, native AO and AA, color domain and available frame time. No project priority follows from either ranking.
7. **Source quality.** Verify the exact revisions, licenses, lookup assets, paper tables, hardware, presets and scope of each benchmark. Secondary ports and indexed snippets are leads. No independent external literature or legal review was performed here.
