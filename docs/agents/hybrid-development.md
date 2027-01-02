# Hybrid development and validation

This guide belongs to [AGENTS.md](../../AGENTS.md#hybrid-development-and-validation). It describes how contributors and agents should work on rtZwift. It is not a new rendering milestone, an implementation specification, or an accepted architecture decision. GitHub Issues remain the backlog.

## Development model

Remote and asynchronous development is a permanent project requirement, not a temporary accommodation. The project should be practical to develop and validate when the operator has intermittent access to the development PC, including from a small screen.

- Prefer repeatable, scriptable build and test workflows. Agents should be able to implement, build, exercise, inspect, diagnose and correct a change, then present the evidence for human review.
- Design operational functionality so it can be used without an interactive GUI. Reuse the same typed configuration, validation and control contracts in the planned CLI (#25) and any future launcher (#28). Show unsupported capabilities honestly; never treat a planned command as implemented.
- Make outputs useful to both humans and automation: concise summaries, machine-readable results, exact revisions, coverage, explicit failures and unknowns, sanitized visual evidence where appropriate, and the next required human action.
- Keep tests bounded, cancellable and recoverable. Use wall-clock limits independent of frame or swap progress, limit storage, and clean up only test-owned resources. The tested application must remain usable if a controller disconnects or a test fails.
- Build the smallest useful tool when a real need appears. Improve test infrastructure alongside the rendering engine rather than waiting for complete automation or making a full toolchain a prerequisite for every change.
- Keep a diagnostic or validation tool that proved useful in the repository, with the command to run it, so that another agent can reuse it after the session that wrote it ends.
- Human judgment remains essential for architecture decisions, risk acceptance, image quality and final qualification. Do not infer approval from an automated result.

## Three complementary levels of evidence

| Level | Purpose | Qualification limits |
| --- | --- | --- |
| A: isolated deterministic OpenGL host (#29) | Reproducible state and ABI tests, fault injection, known color/depth patterns, shader development, image regression, pass timings and soak tests | Can establish behavior on the specific host, driver and conditions tested; cannot establish Zwift-specific frame structure, native pacing or final visual quality. |
| B: native Zwift without riding (#27) | Pairing, menus, Garage and especially Just Watch; automated and assisted diagnostics, real scene behavior and native comparisons | The owner confirms that Just Watch provides the same visible views and interface when following other riders or Pace Partners. This makes it the preferred candidate for native rendering validation without riding. Internal pass/attachment equivalence and unattended operation still require evidence. |
| C: native ride and human review | Validate any ride-specific behavior, representative pacing, visual quality and applicable milestone acceptance criteria | Reserve actual riding or physical intervention for observations that cannot be established at levels A or B; do not waive existing milestone criteria. |

Level A should use the real compiled proxy and actual shader/pass implementations wherever feasible, with original deterministic geometry and fixtures. The initial host should evolve through small, reusable tests as new failures and native observations are discovered. Avoid building a separate rendering engine or duplicating production shader logic.

The level A host is [`scripts/test_gl_host.py`](../../scripts/test_gl_host.py). It compares the compiled DLL with stock OpenGL on whatever modern driver the machine has, and needs only Python on Windows:

```powershell
python scripts/test_gl_host.py C:\rtz-target\<topic>\release\rtzwift.dll --expected-sha <revision>
```

Exit code 6 means that nothing failed but that some checks could not run, such as cases that need Mesa's version override on a hardware driver. Report those as untested. A known defect carries a `known_failure` marker, which the fix must remove.

[`scripts/test_gl_proof.py`](../../scripts/test_gl_proof.py) uses the same host to check the proof passes of ADR 0003: the image, the host's OpenGL state, and every reason not to draw. Run it for any change in `src/proof`, the shaders or the hooks that call them. A pass that needs another OpenGL state adds it to `GlStateGuard` and to `make_hostile` in this script, in the same pull request:

```powershell
python scripts/test_gl_proof.py C:\rtz-target\<topic>\release\rtzwift.dll --expected-sha <revision>
```

Its `--negative-controls` option breaks each entry of the state guard in turn and expects the script to notice. It needs a separate DLL, which must never be deployed:

```powershell
cargo build --release -p rtzwift --features guard-faults --target-dir C:\rtz-target\<topic>-guard-faults
python scripts/test_gl_proof.py C:\rtz-target\<topic>-guard-faults\release\rtzwift.dll --negative-controls
```

[`scripts/gl_lab.py`](../../scripts/gl_lab.py) is the graphics lab (#29). It shows what the passes of the compiled DLL make of a procedural road scene with cyclists, a fence, leaves and a HUD, without Zwift. Use it while writing a shader: change the shader, build the DLL, run the lab, look at the images. It writes the frame with and without each pass, what each pass changed, the depth of the scene, and a `report.json` with the checks and the cost of each pass:

```powershell
python scripts/gl_lab.py C:\rtz-target\<topic>\release\rtzwift.dll --expected-sha <revision> --out C:\rtz-target\<topic>\lab
```

`--view` and `--pass` keep a run short. For the cost at the target resolution, add `--size 3840x2160` on a real GPU: a software driver only proves that the result is correct. A new pass adds its name to `PASSES` and its rule to `expected_value` in this script. What the lab contains, its views and its HUD are in [`scripts/lab_scene.py`](../../scripts/lab_scene.py). Extend them only when a shader needs it. CI runs the lab on every pull request and keeps the images as the `gl-lab-<revision>` artifact.

On the development PC, [`scripts/check_gpu.py`](../../scripts/check_gpu.py) runs these checks in one go on the real GPU, outside Zwift: both test scripts, the lab's self-test, and the lab at 4K. Run it on a clean checkout, with a target directory of its own per revision, before merging a change to the proxy, the shaders or these scripts:

```powershell
$env:RTZ_GIT_SHA = git rev-parse --short=12 HEAD
$env:CARGO_TARGET_DIR = "C:\rtz-target\$env:RTZ_GIT_SHA"
cargo build --release --locked -p rtzwift
python scripts/check_gpu.py "$env:CARGO_TARGET_DIR\release\rtzwift.dll" --expected-sha $env:RTZ_GIT_SHA --out "$env:CARGO_TARGET_DIR\gpu-check"
```

Post only its `summary.md`. The logs and JSON reports beside it, like any `report.json` of the lab, name the GPU and can hold local paths: keep them local. Exit code 6 means that nothing failed but that some cases could not run on this driver. The negative controls stay a separate run.

A change to the `config.toml` parser needs no OpenGL. [`tests/parser_sweep.rs`](../../tests/parser_sweep.rs) compares it with the parser it replaced and runs on any system. `cargo test` includes the quick sweep. Run the full one after such a change:

```powershell
cargo test --release --test parser_sweep '--' --ignored --nocapture
```

Two existing checks sit below level A. Rust mocks prove proxy logic only, and Windows CI runs on Microsoft GDI Generic 1.1, which proves export forwarding (ADR 0002 §5). A Wine and Mesa run is level A evidence for that software driver only, and so is the CI job that runs these scripts on Windows with Mesa. A pull request that has none of the three levels should say so.

Keep the Zwift-specific boundary predicate separate from the reusable proof mechanism so the GL state guard and identity/tint tests can advance in isolation before the native predicate is established (#3, ADR 0003). [ADR 0002 §6](../adr/0002-gl-interception-and-frame-tracer.md#6-explicit-deferrals) expects ADR 0003 to incorporate clean-stock #3 findings. ADR 0003 must therefore amend that expectation, and state which decisions stay provisional until those findings exist. No PR 2b code merges before ADR 0003 is accepted.

## Session and measurement boundaries

Remote supervision, a locked Windows session, an unlocked interactive session, physical presence, an RDP session and a sleeping display are distinct conditions. Record the actual conditions. An unlocked-session requirement does not by itself imply that the operator must be physically at the computer.

Do not treat successful process launch, an existing GL context or swap counters as proof of changing world content. Check relevant draw activity, actual content or attachment signatures, and measurement coverage independently. Compare unlocked and locked conditions when relevant, and distinguish window visibility, focus, display power and context lifetime.

The first locked-session control in #27 established changing pixels in an isolated offscreen FBO. It did not establish native Zwift behavior, default-framebuffer presentation, 4K shader budgets or end-to-end pacing. Qualify each workload on the relevant hardware and session conditions; keep synchronous readback and tracing overhead separate from performance measurements.

Never claim native verification from a synthetic test. Report which level, revisions, scenes and conditions were actually tested; mark unsupported, unavailable and untested paths explicitly. Use lossless sanitized captures when remote still-image review is useful, and reserve moving-image or presentation checks for conditions where they can be assessed reliably.

## Safety and scope

Use only existing authorized remote supervision and locally scoped tooling. Leave Windows session security, official Zwift startup and authentication intact. Do not add network listeners, store credentials, automate unlocking, bypass security, simulate riding or sensors, submit activities, alter game assets or modify game preferences.

Two actions need the owner's explicit approval for that specific run: placing or replacing the proxy beside `ZwiftApp.exe`, and starting Zwift for a level B or C session. These sessions use the owner's account, so read the [Disclaimer](../../README.md#disclaimer) first. Removing a proxy that the same run deployed needs no further approval.

Keep raw captures and logs local. Share sanitized, bounded evidence without rider identifiers, account information, personal telemetry, arbitrary application labels, local paths or machine identifiers. A partial test must never report a global pass.

For specific work, see #1, #3, #4, #23, #24, #25 and #27–#29. Existing ADRs, milestone acceptance criteria and the [native validation skill](../../.agents/skills/rtzwift-native-validation/SKILL.md) remain authoritative.
