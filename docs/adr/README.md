# Architecture Decision Records

Record significant architectural choices for `rtZwift` here as numbered Markdown files (`0001-<short-topic>.md`).

## Index

| ADR | Title | Status | Date |
| :--- | :--- | :--- | :--- |
| [0001](0001-export-forwarding.md) | Runtime x86_64 Export Forwarding, FFI Safety, and Module Lifetime | Accepted | 2026-12-28 |
| [0002](0002-gl-interception-and-frame-tracer.md) | OpenGL Interception Surface, Measured Coverage, and One-Shot Binary Frame Tracer | Accepted | 2026-12-29 |
| [0003](0003-gl-state-guard-and-pre-hud-proof.md) | OpenGL State Guard, Fail-Closed Injection, and Pre-HUD Proof Passes | Accepted | 2026-12-31 |
| [0004](0004-config-control-logging-and-measurement-contracts.md) | Configuration Schema, Local Runtime Control, Structured Logging, and Headless Measurement Contracts | Accepted | 2026-12-30 |
| [0005](0005-tracer-window-replacement.md) | Release the Frame Tracer From a Window That Stopped Presenting | Accepted | 2027-01-01 |

## Conventions

- One decision per ADR: Context, Decision, Consequences, and Alternatives considered.
- Status values: `Proposed`, `Accepted`, `Amended`, `Superseded`.
- Propose ADRs in dedicated docs-only pull requests before dependent implementation merges.
