# ADR 0005: Release the Frame Tracer From a Window That Stopped Presenting

- **Status:** Accepted
- **Date:** 2027-01-01
- **Related issues:** #3, #32
- **Amends:** [ADR 0002](0002-gl-interception-and-frame-tracer.md), §4, tracer scope only

## Context

ADR 0002 §4 scopes the tracer to one presenting `(context, window)` pair, "reset only by a successful present of that pair". The implementation also releases the pair when its context is deleted, and lets the trace key move an idle tracer to the focused window.

Neither covers a host that replaces its window and keeps the context. In a simulation with the mock backend:

- a capture in progress never ends, because its window never presents again, so tracing work stays active until the process exits;
- `trace_on_frame` never fires when the first window was temporary, and `trace_hotkey`, the only way out, is off by default.

Whether Zwift replaces its window is unknown. If it does, a native session could be lost without a trace.

## Decision

After **300 successful presents of other pairs, all added together**, without one from the tracked pair, the tracer:

1. abandons any capture in progress and writes no trace for it;
2. adopts the pair that is presenting, and counts its frames from 1;
3. lets an abandoned `trace_on_frame` capture fire again, but neither restarts a hotkey capture nor repeats a `trace_on_frame` capture that was already completed, even on a temporary window;
4. logs one warning, which says whether a capture was abandoned.

One successful present of the tracked pair restarts the count. Failed presents do not count. The limit is a constant, not a setting. It counts presents and is not a time limit: with no present there is no switch, however long that lasts.

Everything else in ADR 0002 §4 stays in force: presents of another pair never complete a capture or add events to it. The command deadlines of [ADR 0004](0004-config-control-logging-and-measurement-contracts.md) are separate.

Adopting a pair only decides what the tracer records. It does not qualify that pair for drawing or injection, which [ADR 0003](0003-gl-state-guard-and-pre-hud-proof.md) decides with its own predicate.

## Consequences

### Positive

- If other windows keep presenting, a capture on a window that is gone is abandoned and its tracing work stops. If nothing presents, the capture stays open, as before.
- `trace_on_frame` works after a splash or temporary window, with no key bound.

### Negative / Trade-offs

- The switch takes 300 presents: 5 seconds for one other window at 60 Hz, less at higher rates or with several other windows.
- After a switch, `trace_on_frame = N` means frame `N` since the switch, not since the window appeared.
- If the main window stalls while another one presents 300 times, the tracer leaves it. It comes back the same way, and the log shows both switches.

## Alternatives considered

1. **Adopt any other window at once:**
   - *Pros:* no delay.
   - *Cons:* two windows that both present would take the tracer from each other and break every capture.
2. **A time limit:**
   - *Pros:* the same delay at every frame rate.
   - *Cons:* a pause with no presents at all, such as a loading screen, would count against the tracked window.
3. **Ask Windows whether the tracked window still exists (`IsWindow`):**
   - *Pros:* immediate for a destroyed window.
   - *Cons:* misses a hidden window that no longer presents, and Windows can reuse handles.
