# Review notes for the Gemini Helium report in Google AI Studio

> Companion to the [edited AI Studio report](2026-12-29-rendering-research-backlog-ai-studio.md).
> These notes distinguish editorial checks from Gemini’s proposed experiments.
> They record no new Zwift measurements or project decisions.

## Editorial scope

The source was a pasted AI Studio response. The edited edition retains its ten numbered sections plus the opening questions, seven research tracks, eight draft comments, technical sketches and experimental sequence. Wording, tables, diagrams, pseudocode formatting and draft comments were edited for readability. The edition is unsuitable for verbatim quotation of Gemini. Keep an independent Deep Research response separate so the two can be compared.

The model reported no repository access and no in-game run. It claimed an external evidence cutoff of 23 December 2026 without identifying a specific supporting publication. Treat the date as self-reported. Links supplied with the response have not undergone a source-by-source verification.

## Arithmetic

The following checks use only dimensions and formats in the supplied text. They do not estimate real hardware performance.

| Item | AI Studio value | Recalculation |
| --- | --- | --- |
| SVGF working set, half resolution | 87.01 MiB | The written inventory totals 37 bytes/pixel. At 1920 × 1080 this gives 73.17 MiB. |
| SVGF working set, full resolution | 348.05 MiB | At 3840 × 2160 the same 37 bytes/pixel gives 292.68 MiB. |
| Half-resolution AO, 16 taps, 32 bytes per tap at 60 Hz | 42–48 GB/s | 1920 × 1080 × 16 × 32 × 60 / 10⁹ = 63.700992 GB/s if each tap incurs the full charge. |
| V1 working set | 109.42–130.52 MiB | The low end includes bloom and the high end excludes it. Use the same inclusion rule at both ends. |
| V1 modeled traffic | 363.86 MiB/frame | Includes 63.28 MiB/frame for optional bloom. The displayed rows give 300.58 MiB/frame without it. |
| 4K hierarchy | 42.187 MiB | Confirmed for all 11,059,055 texels including the source. Derived levels alone occupy 10.546 MiB. |
| Six-level bloom | 10.544 MiB | Confirmed for 2,764,020 packed four-byte texels. |

### Reproducing the storage totals

```text
SVGF bytes per pixel = 2 × RGBA16F + 4 × RG16F + R32F + R8
                     = 2 × 8 + 4 × 4 + 4 + 1 = 37

Base allocation = full RGBA16F + full RG16F + two half-resolution R8
                = 98.876953125 MiB

Extra output    = 31.640625 MiB
Bloom           = 10.543899536132812 MiB
```

| Simultaneously allocated | Reuse an existing safe output | Allocate an extra output |
| --- | ---: | ---: |
| Without bloom | 98.88 MiB | 130.52 MiB |
| With bloom | 109.42 MiB | 141.06 MiB |

The original SVGF figures correspond approximately to 44 bytes per pixel. Identify any missing seven bytes per pixel before adopting those figures. The original combined estimate of roughly 389 MiB has no complete resource-lifetime schedule. Recompute it only after specifying overlap, history, aliasing, source copies and optional passes. A 32³ RGBA16F LUT plus a single 64 × 64 R8 tile uses 0.25390625 MiB. The source gave 0.27 MiB without specifying the tile format or layer count.

## Source issues to resolve

- The source used the placeholder `https://mint-guide-ref` twice. It has been removed from the active links.
- The depth-direction citation ending in “cited in” and the octahedral precision comparison (0.011° versus 0.17°) lack a complete source.
- Find direct links for the Zwift forum posts, configuration guides, NoesisGUI attribution and the 2026 contact-shadow port. Generic homepages do not establish the reported settings, timings or current engine behavior.
- Verify the exact paper, table, preset, hardware and timing boundaries for each benchmark in section 6.5. Check whether reconstruction, filtering, motion and prior engine resources are included.
- Retrieve the original Dammertz, Tatarchuk, Uludağ and Vlachos references and the exact optical-flow SDK version. Compare each algorithm against the inputs an external proxy can observe.
- Recheck every license at a pinned revision. The original categorical reuse and incompatibility claims have been replaced with an inventory pending verification.

## Technical questions for the second review

1. Can an instrumented session distinguish scene-linear data from a display transform stored in a floating-point target? The original conclusion used a percentage above 1 as a decision rule despite earlier warnings about ambiguity. Seek independent confirmation of transfer functions and pass order.
2. Which timing method is comparable with the proxy removed? Separate presentation intervals, GPU timestamps and CPU durations. Verify the measurement overhead and behavior when queries are late.
3. Can diagnostics avoid changing the host’s observable GL error state? The source suggested draining errors in a debug build. Keep that proposal outside the production protocol.
4. For the normal sketch, specify edge handling, sky rejection, degenerate vectors, asymmetric projections and clip origin. For the bitmask sketch, test `lo == hi == 32`, empty intervals and cosine inputs outside the valid range. Distinguish visibility from occlusion.
5. For half-resolution denoising, specify the depth and normal sampling grid. For reflections, verify that a low roughness value alone cannot admit an unintended surface. Verify all input bindings when bloom is disabled.
6. Does the proposed dither generate the claimed distribution? Two offset reads from the same noise tile do not demonstrate independence. Compare grain, flicker and banding in moving clips. Verify sample offsets on non-square targets.
7. Reconcile additive bloom in the text with `mix` in the sketch. Verify output encoding for each exact tone-mapper implementation. Check the stated PBR Neutral identity interval against its source.
8. Revisit the assumption that two consumers are necessary for Hi-Z. Use matched rays and include construction, synchronization, misses and traversal overhead. Keep cache traffic distinct from nominal sample bytes.
9. Treat the proposed session counts, effect strengths, p95 thresholds and ordering as experiment choices. Flag any conclusion unsupported by stock-versus-proxy testing.

## Comparison with the next report

For each of #11–#17, record the AI Studio recommendation, the independent Deep Research recommendation, the evidence each could access, the strongest disagreement and the smallest native test that would resolve it. Give repository access and source quality explicit weight. Avoid treating model agreement as hardware validation.
