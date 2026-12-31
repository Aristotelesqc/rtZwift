# Architecture Decision Records

Record significant architectural choices for `rtZwift` here as numbered Markdown files (`0001-<short-topic>.md`).

## Index

| ADR | Title | Status | Date |
| :--- | :--- | :--- | :--- |
| [0001](0001-export-forwarding.md) | Runtime x86_64 Export Forwarding, FFI Safety, and Module Lifetime | Accepted | 2026-12-28 |
| [0002](0002-gl-interception-and-frame-tracer.md) | OpenGL Interception Surface, Measured Coverage, and One-Shot Binary Frame Tracer | Accepted | 2026-12-29 |
| [0004](0004-config-control-logging-and-measurement-contracts.md) | Configuration Schema, Local Runtime Control, Structured Logging, and Headless Measurement Contracts | Accepted | 2026-12-30 |

## Conventions

- One decision per ADR: Context, Decision, Consequences, and Alternatives considered.
- Status values: `Proposed`, `Accepted`, `Amended`, `Superseded`.
- Propose ADRs in dedicated docs-only pull requests before dependent implementation merges.
