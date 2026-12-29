# Editorial checks for GPT-6.3 Astra

[Edited report](2026-12-29-rendering-research-backlog-gpt-6-3-astra.md) · [Prompt and report index](2026-12-28-rendering-research-backlog-prompt.md)

## What the third report adds

Astra puts a measurable control between diagnostics and the first effect.
Compare forwarding alone, tracing, a scene copy and identity composite, then depth acquisition.
A slow identity path reduces the budget for every candidate. A visible identity change
invalidates subsequent comparisons until its cause is understood.

Two details affect the proposed proof in [#3](https://github.com/Aristotelesqc/rtZwift/issues/3).

- The proxy must recognize the boundary using information available **before** the
  protected operation. A complete trace can establish a candidate offline. Test it
  prospectively on different frames, count duplicate triggers and report skipped frames.
- Test opaque and translucent HUD regions separately. Under ordinary alpha blending,
  changing the background by ΔB changes the result by (1 − α)ΔB even when the HUD is
  intact. Use independent regions and an identity control. A blanket zero-difference
  test can reject correct composition.

The proposed timing protocol keeps pending queries intact and records missed samples.
Report timing coverage alongside injection coverage. An apparently fast run that skipped
the hardest frames is a poor basis for selecting a preset.

## Revision and source checks

The inspected Git graph matches the report's short references.
[dev](https://github.com/Aristotelesqc/rtZwift/tree/42726bfd862db1e10e9ec50d6c8c59115a2abad8)
contains six commits beyond [main](https://github.com/Aristotelesqc/rtZwift/tree/74cb36f8e45c9b904a8e08efce2d398e6f461412).
The [PR #7 snapshot](https://github.com/Aristotelesqc/rtZwift/tree/a0ee91407d7d7d1c7364d0ffdd7f3f502226d897)
contains eight further commits.
[ADR 0001](https://github.com/Aristotelesqc/rtZwift/blob/42726bfd862db1e10e9ec50d6c8c59115a2abad8/docs/adr/0001-export-forwarding.md)
is accepted at that revision. The [diagnostic configuration](https://github.com/Aristotelesqc/rtZwift/blob/a0ee91407d7d7d1c7364d0ffdd7f3f502226d897/config.toml)
explicitly enables hooks. References to an existing CAS implementation have been
clarified as the planned [#5](https://github.com/Aristotelesqc/rtZwift/issues/5) reference.

The supplied text contained bibliographic descriptions without the original hyperlinks.
Astra reports direct access to the requested GitHub discussions. The editorial checks
cover the revisions and arithmetic described here. External citations, the quoted
specification sections, timings and licensing claims still require independent review.
In particular, confirm the exact depth-resolve rules for the target profile and compare
actual multisample edge behavior before selecting a strategy. No asset reuse is approved.

## Arithmetic and comparability

| Check | Reproduction | Result |
| --- | --- | --- |
| Full mip chain | Sum floor-halved dimensions from 3840 × 2160 to 1 × 1 | 11,059,055 texels including the base |
| Separate reduction passes | 4 × (11,059,055 − 1 + 2,764,655) | 55,294,836 bytes per frame, or 52.73 MiB |
| Four rays per half-resolution pixel | 55,294,836 / (4 bytes × 4 rays × 2,073,600 pixels) | 1.67 saved scalar reads per ray for traffic parity |
| Two guided 5 × 5 passes | 2 × (25 × 16 + 8) bytes × 2,073,600 pixels | 1,613.67 MiB of logical accesses per frame |
| One history generation | 8 + 4 + 4 + 4 + 2 bytes per pixel | 43.51 MiB at 1920 × 1080 |
| Two generations | 44 bytes per pixel | 87.01 MiB at half resolution and 348.05 MiB at full resolution |

The 12 logical traffic rows in §13.6 reproduce at the displayed precision.
The reduction estimate counts intermediate levels as both writes and later reads.
The four-ray comparison assumes full participation and equal cost per scalar read.
Neither quantity predicts a GPU duration.

The history estimates use different inventories. [Helium](2026-12-29-rendering-research-backlog-ai-studio-notes.md)
listed 37 bytes per pixel and [Opus](2026-12-29-rendering-research-backlog-claude-opus-5-6-notes.md)
listed 30. Astra explicitly duplicates all 22 bytes. Its 87.01 MiB therefore follows
from its own assumptions even though the same figure did not follow from Helium's list.
Compare concurrent lifetimes and actual formats before budgeting memory.

## Qualification remains open

Astra ranks geometric normals first, while Helium and Opus rank finishing first.
All three leave room for unchanged rendering. No ranking proves native headroom.
Keep the complete #5 and #6 targets separate from reduced experiments. A display-referred
input would require an explicit decision about the planned view transform.
The eight issue comments remain drafts. No native Zwift run was performed.
