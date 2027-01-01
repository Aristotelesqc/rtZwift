//! Deferred, non-stalling `GL_TIMESTAMP` query ring and its pending counter.

use core::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Global count of unresolved deferred `GL_TIMESTAMP` pairs across all contexts.
/// Keeps `Idle` swaps zero-cost when `0`.
static PENDING_TIMINGS_COUNT: AtomicUsize = AtomicUsize::new(0);

#[inline]
pub fn pending_timings_count() -> usize {
    PENDING_TIMINGS_COUNT.load(Ordering::Acquire)
}

#[inline]
pub(super) fn add_pending_timings(n: usize) {
    if n > 0 {
        PENDING_TIMINGS_COUNT.fetch_add(n, Ordering::Release);
    }
}

#[inline]
pub(super) fn sub_pending_timings(n: usize) {
    if n == 0 {
        return;
    }
    let _ = PENDING_TIMINGS_COUNT.try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
        Some(cur.saturating_sub(n))
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimestampSummary {
    pub completed_samples: u64,
    pub missed_samples: u64,
    pub last_duration_ns: Option<u64>,
    pub query_buffer_object_supported: bool,
}

/// Non-stalling `glQueryCounter(..., GL_TIMESTAMP)` ring buffer (`N = 4`).
///
/// Lives per-context inside `ProxyGlObjects` so destroyed contexts never leave
/// stale query IDs behind. Never uses `GL_TIME_ELAPSED`, avoiding `0x502`
/// collisions with host queries.
/// Lifecycle state of a single `GL_TIMESTAMP` query pair slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuerySlotState {
    Free,
    Active { capture: CaptureId },
    Pending { capture: CaptureId, age: u32 },
}

pub struct TimestampRing {
    slot_states: [QuerySlotState; TIMESTAMP_RING_DEPTH],
    slot_queries: [Option<(u32, u32)>; TIMESTAMP_RING_DEPTH],
    pub completed_samples: u64,
    pub missed_samples: u64,
    pub last_duration_ns: Option<u64>,
    pub query_buffer_object_supported: bool,
}

impl core::fmt::Debug for TimestampRing {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TimestampRing")
            .field("completed_samples", &self.completed_samples)
            .field("missed_samples", &self.missed_samples)
            .field("last_duration_ns", &self.last_duration_ns)
            .field(
                "query_buffer_object_supported",
                &self.query_buffer_object_supported,
            )
            .finish()
    }
}

impl Default for TimestampRing {
    fn default() -> Self {
        Self::new()
    }
}

impl TimestampRing {
    pub const fn new() -> Self {
        Self {
            slot_states: [QuerySlotState::Free; TIMESTAMP_RING_DEPTH],
            slot_queries: [None; TIMESTAMP_RING_DEPTH],
            completed_samples: 0,
            missed_samples: 0,
            last_duration_ns: None,
            query_buffer_object_supported: false,
        }
    }

    pub fn has_pending(&self) -> bool {
        self.slot_states
            .iter()
            .any(|s| matches!(s, QuerySlotState::Pending { .. }))
    }

    pub fn pending_count(&self) -> usize {
        self.slot_states
            .iter()
            .filter(|s| matches!(s, QuerySlotState::Pending { .. }))
            .count()
    }

    /// Opens a begin timestamp on a `Free` slot (never overwriting a `Pending` slot).
    pub fn begin_span<E>(&mut self, capture: CaptureId, qbo_supported: bool, emit_begin: E)
    where
        E: FnOnce(usize) -> Option<(u32, u32)>,
    {
        for state in &mut self.slot_states {
            match *state {
                QuerySlotState::Active { capture: open } if open == capture => return,
                // Its capture was abandoned, so nothing will ever close this span.
                QuerySlotState::Active { .. } => {
                    *state = QuerySlotState::Free;
                    self.missed_samples += 1;
                }
                QuerySlotState::Free | QuerySlotState::Pending { .. } => {}
            }
        }
        self.query_buffer_object_supported = qbo_supported;
        let Some(slot) = self
            .slot_states
            .iter()
            .position(|s| matches!(s, QuerySlotState::Free))
        else {
            self.missed_samples += 1;
            return;
        };
        if let Some((begin_q, end_q)) = emit_begin(slot) {
            self.slot_queries[slot] = Some((begin_q, end_q));
            self.slot_states[slot] = QuerySlotState::Active { capture };
        }
    }

    /// Closes the currently active timestamp span and marks it `Pending`.
    /// Returns `true` if a slot transitioned from `Active` to `Pending`.
    pub fn end_span<E>(&mut self, emit_end: E) -> bool
    where
        E: FnOnce(u32),
    {
        let Some((slot, capture)) =
            self.slot_states
                .iter()
                .enumerate()
                .find_map(|(i, s)| match s {
                    QuerySlotState::Active { capture } => Some((i, *capture)),
                    _ => None,
                })
        else {
            return false;
        };
        if let Some((_, end_q)) = self.slot_queries[slot] {
            emit_end(end_q);
            self.slot_states[slot] = QuerySlotState::Pending { capture, age: 0 };
            return true;
        }
        self.slot_states[slot] = QuerySlotState::Free;
        false
    }

    /// Polls all `Pending` slots non-blockingly and frees resolved or timed-out slots.
    pub fn poll_pending<P>(&mut self, increment_age: bool, mut poll: P) -> Vec<DeferredTimingRecord>
    where
        P: FnMut(u32, u32) -> Option<u64>,
    {
        let mut resolved = Vec::new();
        for i in 0..TIMESTAMP_RING_DEPTH {
            let QuerySlotState::Pending { capture, age } = self.slot_states[i] else {
                continue;
            };
            let Some((begin_q, end_q)) = self.slot_queries[i] else {
                self.slot_states[i] = QuerySlotState::Free;
                resolved.push(DeferredTimingRecord {
                    capture,
                    duration_ns: None,
                    status: "missing_query_handles",
                });
                continue;
            };
            if let Some(ns) = poll(begin_q, end_q) {
                self.slot_states[i] = QuerySlotState::Free;
                self.completed_samples += 1;
                self.last_duration_ns = Some(ns);
                resolved.push(DeferredTimingRecord {
                    capture,
                    duration_ns: Some(ns),
                    status: "ready",
                });
            } else if increment_age {
                let next_age = age.saturating_add(1);
                if next_age >= MAX_PENDING_TIMESTAMP_AGE {
                    self.slot_states[i] = QuerySlotState::Free;
                    self.missed_samples += 1;
                    resolved.push(DeferredTimingRecord {
                        capture,
                        duration_ns: None,
                        status: "timeout_unavailable",
                    });
                } else {
                    self.slot_states[i] = QuerySlotState::Pending {
                        capture,
                        age: next_age,
                    };
                }
            }
        }
        resolved
    }

    /// Drains all `Active` / `Pending` slots during context teardown.
    pub fn drain_for_teardown(
        &mut self,
        mut poll_opt: Option<&mut dyn FnMut(u32, u32) -> Option<u64>>,
    ) -> (Vec<DeferredTimingRecord>, usize) {
        let mut out = Vec::new();
        let mut pending_drained = 0usize;
        for i in 0..TIMESTAMP_RING_DEPTH {
            match self.slot_states[i] {
                QuerySlotState::Free => {}
                QuerySlotState::Active { capture } => {
                    self.slot_states[i] = QuerySlotState::Free;
                    self.missed_samples += 1;
                    out.push(DeferredTimingRecord {
                        capture,
                        duration_ns: None,
                        status: "context_deleted_unavailable",
                    });
                }
                QuerySlotState::Pending { capture, .. } => {
                    self.slot_states[i] = QuerySlotState::Free;
                    pending_drained += 1;
                    let maybe_ns = self.slot_queries[i]
                        .and_then(|(b, e)| poll_opt.as_deref_mut().and_then(|p| p(b, e)));
                    if let Some(ns) = maybe_ns {
                        self.completed_samples += 1;
                        self.last_duration_ns = Some(ns);
                        out.push(DeferredTimingRecord {
                            capture,
                            duration_ns: Some(ns),
                            status: "ready_at_teardown",
                        });
                    } else {
                        self.missed_samples += 1;
                        out.push(DeferredTimingRecord {
                            capture,
                            duration_ns: None,
                            status: "context_deleted_unavailable",
                        });
                    }
                }
            }
        }
        (out, pending_drained)
    }

    pub fn summary(&self) -> TimestampSummary {
        TimestampSummary {
            completed_samples: self.completed_samples,
            missed_samples: self.missed_samples,
            last_duration_ns: self.last_duration_ns,
            query_buffer_object_supported: self.query_buffer_object_supported,
        }
    }
}

impl FrameTracer {
    /// Polls any pending deferred timestamp queries on subsequent matching presents.
    pub fn poll_deferred_timings<B: GlProbeBackend>(
        &mut self,
        scope: PresentScope,
        backend: &mut B,
    ) -> Vec<DeferredTimingRecord> {
        if self.scope != Some(scope) {
            return Vec::new();
        }
        backend.poll_pending_timestamps(true)
    }
}
