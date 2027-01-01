//! One-shot binary OpenGL frame tracer, readback safety, and `GL_TIMESTAMP` timing.
//!
//! Strictly implements ADR 0002 (PR 2a):
//! - Bounded state machine (`Idle -> Armed -> Capturing -> Finalizing -> Idle`)
//!   scoped to a presenting `(hglrc, hwnd)` pair.
//! - Preallocated fixed-size binary event buffer with consecutive identical-state
//!   draw collapsing that preserves end-of-frame transitions, plus explicit
//!   `truncated = true` signaling when hard capacity is exceeded.
//! - Mid-ride initial state snapshot on entering `Capturing`.
//! - Swap-time resize events (never sizing proxy resources from window size).
//! - Pre-switch candidate target sampling with full PBO/8-pack/`GL_CLAMP_READ_COLOR`/
//!   pixel-transfer readback safety and MSAA color resolve (skipping on active
//!   host conditional rendering and marking MSAA depth unavailable).
//! - Non-stalling `glQueryCounter(..., GL_TIMESTAMP)` ring buffer (`N = 4`) with
//!   version-gated `GL_QUERY_BUFFER_BINDING` (`GL >= 4.4 || GL_ARB_query_buffer_object`).
//! - Measured coverage reporting (unhooked GL 1.1 `forward` slots + distinct
//!   unwrapped `wglGetProcAddress` names).
//!
//! Note: Unit tests using [`MockGlBackend`] validate **proxy logic only**, not
//! OpenGL behavior, pixel parity, or driver compatibility.

use core::sync::atomic::{AtomicBool, Ordering};
use std::collections::HashSet;

use crate::trace_writer::DeferredTimingRecord;

mod backend;
mod events;
mod gl_consts;
#[cfg(windows)]
pub mod real_gl;
mod sampling;
#[cfg(test)]
mod tests;
mod timing;
mod types;

pub use backend::{
    ColorComponentType, GlProbeBackend, LegacyPixelTransferState, MsaaResolveState, ReadbackState,
};
pub use events::{DrawStateKey, EventKind, TraceEvent};
pub use gl_consts::*;
pub use sampling::{compute_color_stats, compute_depth_stats};
#[cfg(windows)]
use timing::{add_pending_timings, sub_pending_timings};
pub use timing::{pending_timings_count, QuerySlotState, TimestampRing, TimestampSummary};
pub use types::{
    AttachmentInfo, AttachmentObjectType, CaptureId, ColorStats, CompletedTrace, CoverageReport,
    DepthGrid, DepthStats, GlStateSnapshot, ProgramInfo, SampleReason, TargetSample,
};

pub const TRACE_EVENT_CAPACITY: usize = 32_768;
pub const COLLAPSE_THRESHOLD_NUM: usize = 3;
pub const COLLAPSE_THRESHOLD_DEN: usize = 4;
pub const TIMESTAMP_RING_DEPTH: usize = 4;
pub const MAX_PENDING_TIMESTAMP_AGE: u32 = 64;
/// Successful presents of other windows, added together, without one from the
/// tracked window, after which the tracer leaves it. This is a count, not a time
/// limit (5 seconds for a single window at 60 Hz).
pub const MAX_FOREIGN_PRESENTS: u32 = 300;
pub const MAX_SAMPLES_PER_TRACE: usize = 16;
pub const MAX_PROGRAMS_PER_TRACE: usize = 16;
const MAX_UNIFORM_BLOCK_NAME_LEN: usize = 128;
pub const MAX_UNIFORM_BLOCKS_PER_PROGRAM: i32 = 32;

/// Finite-state machine governing one-shot frame tracing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TracerState {
    Idle,
    Armed,
    Capturing,
    Finalizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentScope {
    pub hglrc: usize,
    pub hwnd: usize,
}

/// Reported once when the tracer leaves a window that stopped presenting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeAdoption {
    pub abandoned_capture: bool,
}

/// Core one-shot frame tracer state machine and binary event recorder.
pub struct FrameTracer {
    state: TracerState,
    scope: Option<PresentScope>,
    scope_mismatch_logged: bool,
    scope_mismatch_warning_pending: bool,
    foreign_presents: u32,
    scope_adoption_pending: Option<ScopeAdoption>,
    scoped_frame_count: u64,
    hotkey_was_down: bool,
    trace_on_frame_fired: bool,
    capturing_from_trace_on_frame: bool,
    capture: CaptureId,
    window_width: i32,
    window_height: i32,
    seq: u64,
    event_capacity: usize,
    events: Vec<TraceEvent>,
    truncated: bool,
    dropped_count: u64,
    dropped_seq_first: u64,
    dropped_seq_last: u64,
    initial_snapshot: Option<GlStateSnapshot>,
    samples: Vec<TargetSample>,
    skipped_samples: u32,
    sampled_fbos: HashSet<u32>,
    /// Framebuffers written since their last sample and not covered by
    /// `fbo_has_draws`. Framebuffer 0 stays here until the present at the latest.
    written_fbos: HashSet<u32>,
    /// The window's latest color write is a clear. Unlike a draw or a blit, it is
    /// worth a sample only if it is still there at the present.
    window_cleared: bool,
    programs: Vec<ProgramInfo>,
    inspected_programs: HashSet<u32>,
    current_draw_fbo: u32,
    current_program: u32,
    current_depth_test: bool,
    current_stencil_test: bool,
    current_blend: bool,
    current_viewport: [i32; 4],
    fbo_has_draws: bool,
    state_dirty: bool,
    last_draw_key: Option<DrawStateKey>,
    has_uncollapsed_low_occupancy_draws: bool,
    conditional_render_active: bool,
}

impl Default for FrameTracer {
    fn default() -> Self {
        Self::new(TRACE_EVENT_CAPACITY)
    }
}

impl FrameTracer {
    pub fn new(event_capacity: usize) -> Self {
        Self {
            state: TracerState::Idle,
            scope: None,
            scope_mismatch_logged: false,
            scope_mismatch_warning_pending: false,
            foreign_presents: 0,
            scope_adoption_pending: None,
            scoped_frame_count: 0,
            hotkey_was_down: false,
            trace_on_frame_fired: false,
            capturing_from_trace_on_frame: false,
            capture: CaptureId::default(),
            window_width: 0,
            window_height: 0,
            seq: 0,
            event_capacity: event_capacity.max(16),
            events: Vec::new(),
            truncated: false,
            dropped_count: 0,
            dropped_seq_first: 0,
            dropped_seq_last: 0,
            initial_snapshot: None,
            samples: Vec::new(),
            skipped_samples: 0,
            sampled_fbos: HashSet::new(),
            written_fbos: HashSet::new(),
            window_cleared: false,
            programs: Vec::new(),
            inspected_programs: HashSet::new(),
            current_draw_fbo: 0,
            current_program: 0,
            current_depth_test: false,
            current_stencil_test: false,
            current_blend: false,
            current_viewport: [0, 0, 0, 0],
            fbo_has_draws: false,
            state_dirty: false,
            last_draw_key: None,
            has_uncollapsed_low_occupancy_draws: false,
            conditional_render_active: false,
        }
    }

    pub fn take_scope_mismatch_warning(&mut self) -> bool {
        core::mem::take(&mut self.scope_mismatch_warning_pending)
    }

    pub fn take_scope_adoption(&mut self) -> Option<ScopeAdoption> {
        self.scope_adoption_pending.take()
    }

    pub fn state(&self) -> TracerState {
        self.state
    }

    pub fn scope(&self) -> Option<PresentScope> {
        self.scope
    }

    pub fn scoped_frame_count(&self) -> u64 {
        self.scoped_frame_count
    }

    pub fn is_capturing(&self) -> bool {
        self.state == TracerState::Capturing
    }

    pub fn capturing_scope(&self) -> Option<PresentScope> {
        (self.state == TracerState::Capturing)
            .then_some(self.scope)
            .flatten()
    }

    pub fn is_capturing_for(&self, active: Option<PresentScope>) -> bool {
        matches!((self.capturing_scope(), active), (Some(a), Some(b)) if a == b)
    }

    pub fn is_trace_on_frame_fired(&self) -> bool {
        self.trace_on_frame_fired
    }

    pub fn is_state_dirty(&self) -> bool {
        self.state_dirty
    }

    pub fn is_conditional_render_active(&self) -> bool {
        self.conditional_render_active
    }

    pub fn set_conditional_render_active(&mut self, active: bool) {
        self.conditional_render_active = active;
        if self.state == TracerState::Capturing {
            self.record_event(EventKind::ConditionalRender { active });
        }
    }

    pub fn arm(&mut self) {
        if self.state == TracerState::Idle {
            self.state = TracerState::Armed;
        }
    }

    /// Resets `PresentScope` and `scoped_frame_count`, aborting any in-flight
    /// capture when the tracked `HGLRC` is destroyed. Returns `true` if cleared.
    pub fn on_context_deleted(&mut self, hglrc: usize) -> bool {
        if hglrc == 0 || !self.scope.is_some_and(|s| s.hglrc == hglrc) {
            return false;
        }
        self.abort_capture();
        self.set_scope(None);
        true
    }

    /// Changes the tracked pair and restarts everything counted per pair.
    fn set_scope(&mut self, scope: Option<PresentScope>) {
        self.scope = scope;
        self.scoped_frame_count = 0;
        self.foreign_presents = 0;
        self.window_width = 0;
        self.window_height = 0;
        self.scope_mismatch_logged = false;
        self.scope_mismatch_warning_pending = false;
    }

    /// Drops any in-flight capture without a trace. An aborted `trace_on_frame`
    /// capture may fire again.
    fn abort_capture(&mut self) {
        if self.state == TracerState::Capturing && self.capturing_from_trace_on_frame {
            self.trace_on_frame_fired = false;
        }
        self.capturing_from_trace_on_frame = false;
        self.state = TracerState::Idle;
        self.events.clear();
        self.samples.clear();
        self.skipped_samples = 0;
        self.sampled_fbos.clear();
        self.written_fbos.clear();
        self.window_cleared = false;
        self.programs.clear();
        self.inspected_programs.clear();
        self.initial_snapshot = None;
        self.fbo_has_draws = false;
        self.state_dirty = false;
        self.last_draw_key = None;
        self.has_uncollapsed_low_occupancy_draws = false;
    }

    /// Evaluates rising-edge foreground hotkey and `trace_on_frame` trigger on
    /// a presenting `(hglrc, hwnd)` swap using the scope-local frame counter.
    ///
    /// Presents of other pairs are ignored, unless [`MAX_FOREIGN_PRESENTS`] of them
    /// succeed without one from the tracked pair. The host then replaced its
    /// window without deleting the context: any capture in progress can never
    /// complete, so it is abandoned and the presenting pair becomes the tracked one.
    ///
    /// Returns `(completed_trace, deferred_timings_resolved_immediately)`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_present_swap<B: GlProbeBackend>(
        &mut self,
        scope: PresentScope,
        successful: bool,
        win_w: i32,
        win_h: i32,
        hotkey_down: bool,
        is_foreground: bool,
        trace_on_frame: u64,
        backend: &mut B,
        coverage: CoverageReport,
    ) -> (Option<CompletedTrace>, Vec<DeferredTimingRecord>) {
        // Scope strictly to the active presenting (context, window) pair.
        let rising_hotkey = hotkey_down && !self.hotkey_was_down && is_foreground;
        let tracked = *self.scope.get_or_insert(scope);
        if tracked != scope {
            if successful {
                self.foreign_presents += 1;
            }
            if successful && rising_hotkey && self.state == TracerState::Idle {
                self.set_scope(Some(scope));
            } else if self.foreign_presents >= MAX_FOREIGN_PRESENTS {
                self.scope_adoption_pending = Some(ScopeAdoption {
                    abandoned_capture: self.state == TracerState::Capturing,
                });
                self.abort_capture();
                self.set_scope(Some(scope));
            } else {
                if successful && !self.scope_mismatch_logged {
                    self.scope_mismatch_logged = true;
                    self.scope_mismatch_warning_pending = true;
                }
                return (None, Vec::new());
            }
        }
        if !successful {
            return (None, Vec::new());
        }

        self.foreign_presents = 0;
        self.scoped_frame_count += 1;
        let frame = self.scoped_frame_count;

        let resized =
            (win_w > 0 && win_h > 0) && (self.window_width != win_w || self.window_height != win_h);
        if resized {
            self.window_width = win_w;
            self.window_height = win_h;
            if self.state == TracerState::Capturing {
                self.record_event(EventKind::WindowResize {
                    width: win_w,
                    height: win_h,
                });
            }
        }

        self.hotkey_was_down = hotkey_down;

        if rising_hotkey && self.state == TracerState::Idle {
            self.state = TracerState::Armed;
        }

        if trace_on_frame >= 1 && !self.trace_on_frame_fired && self.state == TracerState::Idle {
            if trace_on_frame == 1 && frame == 1 {
                self.trace_on_frame_fired = true;
                self.begin_capture(1, backend);
                backend.end_timestamp_span();
                let resolved = backend.poll_pending_timestamps(false);
                let timing = backend.timestamp_summary();
                let deferred = resolved
                    .into_iter()
                    .filter(|r| r.capture != self.capture)
                    .collect::<Vec<_>>();
                self.state = TracerState::Finalizing;
                let completed = self.finalize_with_timing(coverage, timing);
                self.state = TracerState::Idle;
                return (Some(completed), deferred);
            } else if trace_on_frame >= 2 && frame + 1 == trace_on_frame {
                self.state = TracerState::Armed;
            }
        }

        match self.state {
            TracerState::Capturing => {
                self.sample_before_present(backend);
                backend.end_timestamp_span();
                let resolved = backend.poll_pending_timestamps(false);
                let timing = backend.timestamp_summary();
                let deferred = resolved
                    .into_iter()
                    .filter(|r| r.capture != self.capture)
                    .collect::<Vec<_>>();
                self.state = TracerState::Finalizing;
                let completed = self.finalize_with_timing(coverage, timing);
                self.capturing_from_trace_on_frame = false;
                self.state = TracerState::Idle;
                (Some(completed), deferred)
            }
            TracerState::Armed => {
                let from_trace_on_frame = trace_on_frame >= 2 && frame + 1 == trace_on_frame;
                if from_trace_on_frame {
                    self.trace_on_frame_fired = true;
                }
                self.begin_capture(frame + 1, backend);
                self.capturing_from_trace_on_frame = from_trace_on_frame;
                (None, Vec::new())
            }
            TracerState::Idle | TracerState::Finalizing => (None, Vec::new()),
        }
    }

    pub fn begin_capture<B: GlProbeBackend>(&mut self, frame: u64, backend: &mut B) {
        self.state = TracerState::Capturing;
        self.capture = CaptureId {
            number: self.capture.number + 1,
            frame,
        };
        self.seq = 0;
        self.events.clear();
        self.events.reserve(self.event_capacity);
        self.truncated = false;
        self.dropped_count = 0;
        self.dropped_seq_first = 0;
        self.dropped_seq_last = 0;
        self.samples.clear();
        self.skipped_samples = 0;
        self.sampled_fbos.clear();
        self.written_fbos.clear();
        self.window_cleared = false;
        self.programs.clear();
        self.inspected_programs.clear();
        self.fbo_has_draws = false;
        self.state_dirty = false;
        self.last_draw_key = None;
        self.has_uncollapsed_low_occupancy_draws = false;
        self.capturing_from_trace_on_frame = false;

        backend.begin_timestamp_span(self.capture);

        // Mid-ride initial state snapshot (does not depend on Idle shadowing).
        let snap = backend.snapshot_state();
        self.current_draw_fbo = snap.draw_fbo;
        self.current_program = snap.program;
        self.current_depth_test = snap.depth_test;
        self.current_stencil_test = snap.stencil_test;
        self.current_blend = snap.blend;
        self.current_viewport = snap.viewport;
        self.initial_snapshot = Some(snap);
    }

    #[cfg(test)]
    fn finalize(&mut self, coverage: CoverageReport) -> CompletedTrace {
        self.finalize_with_timing(coverage, TimestampSummary::default())
    }

    fn finalize_with_timing(
        &mut self,
        coverage: CoverageReport,
        timing: TimestampSummary,
    ) -> CompletedTrace {
        let scope = self.scope.unwrap_or(PresentScope { hglrc: 0, hwnd: 0 });
        let dropped_seq_range = if self.truncated {
            Some((self.dropped_seq_first, self.dropped_seq_last))
        } else {
            None
        };
        CompletedTrace {
            capture: self.capture,
            hglrc: scope.hglrc,
            hwnd: scope.hwnd,
            window_width: self.window_width,
            window_height: self.window_height,
            truncated: self.truncated,
            dropped_count: self.dropped_count,
            dropped_seq_range,
            initial_snapshot: self.initial_snapshot.take(),
            events: std::mem::take(&mut self.events),
            samples: std::mem::take(&mut self.samples),
            skipped_samples: self.skipped_samples,
            programs: std::mem::take(&mut self.programs),
            timing,
            coverage,
        }
    }

    /// Called on hooked draws (`glDrawArrays`, `glDrawElements`, modern draws):
    /// re-queries state if invalidated by `glPopAttrib`/`glCallList`/`glCallLists`.
    pub fn on_draw<B: GlProbeBackend>(&mut self, kind: EventKind, backend: &mut B) {
        if self.state != TracerState::Capturing {
            return;
        }
        if self.state_dirty {
            let snap = backend.snapshot_state();
            self.current_draw_fbo = snap.draw_fbo;
            self.current_program = snap.program;
            self.current_depth_test = snap.depth_test;
            self.current_stencil_test = snap.stencil_test;
            self.current_blend = snap.blend;
            self.current_viewport = snap.viewport;
            self.state_dirty = false;
            self.record_event(EventKind::StateRequeried);
        }
        if self.current_program != 0
            && self.programs.len() < MAX_PROGRAMS_PER_TRACE
            && self.inspected_programs.insert(self.current_program)
        {
            if let Some(info) = backend.introspect_program(self.current_program) {
                self.programs.push(info);
            }
        }
        self.fbo_has_draws = true;
        self.record_event(kind);
    }

    pub fn on_bind_framebuffer<B: GlProbeBackend>(
        &mut self,
        target: u32,
        fbo: u32,
        backend: &mut B,
    ) {
        if self.state != TracerState::Capturing {
            return;
        }
        let affects_draw = target == GL_FRAMEBUFFER || target == GL_DRAW_FRAMEBUFFER;
        // A deleted FBO's name can be reused: the driver says what the draws hit.
        if affects_draw
            && self.fbo_has_draws
            && (fbo != self.current_draw_fbo || fbo != backend.snapshot_state().draw_fbo)
        {
            self.sample_target(SampleReason::BeforeFboSwitch, backend);
            self.fbo_has_draws = false;
        }
        if affects_draw {
            self.current_draw_fbo = fbo;
            if self.written_fbos.remove(&fbo) {
                self.fbo_has_draws = true;
            }
        }
        self.record_event(EventKind::BindFramebuffer { target, fbo });
    }

    pub fn on_clear<B: GlProbeBackend>(&mut self, mask: u32, backend: &mut B) {
        if self.state != TracerState::Capturing {
            return;
        }
        if self.fbo_has_draws {
            self.sample_target(SampleReason::BeforeClear, backend);
            self.fbo_has_draws = false;
        }
        self.target_cleared(mask & GL_COLOR_BUFFER_BIT != 0, backend);
        self.record_event(EventKind::Clear { mask });
    }

    pub fn on_clear_buffer<B: GlProbeBackend>(
        &mut self,
        buffer: u32,
        drawbuffer: i32,
        backend: &mut B,
    ) {
        if self.state != TracerState::Capturing {
            return;
        }
        if self.fbo_has_draws {
            self.sample_target(SampleReason::BeforeClear, backend);
            self.fbo_has_draws = false;
        }
        self.target_cleared(buffer == GL_COLOR, backend);
        self.record_event(EventKind::ClearBuffer { buffer, drawbuffer });
    }

    fn target_cleared<B: GlProbeBackend>(&mut self, color: bool, backend: &mut B) {
        // Deleting the bound FBO rebinds 0 without a hooked call.
        self.current_draw_fbo = backend.snapshot_state().draw_fbo;
        // Cleared targets may be reused (ping-pong / multi-pass), so allow resampling.
        self.sampled_fbos.remove(&self.current_draw_fbo);
        if color && self.current_draw_fbo == 0 {
            // Whatever was drawn or blitted there before is gone.
            self.written_fbos.remove(&0);
            self.window_cleared = true;
        }
    }

    pub fn on_blit<B: GlProbeBackend>(
        &mut self,
        named_fbos: Option<(u32, u32)>,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        filter: u32,
        backend: &mut B,
    ) {
        if self.state != TracerState::Capturing {
            return;
        }
        if self.fbo_has_draws {
            self.sample_target(SampleReason::BeforeBlit, backend);
            self.fbo_has_draws = false;
        }
        self.record_event(EventKind::BlitFramebuffer {
            read_fbo: named_fbos.map(|(r, _)| r),
            draw_fbo: named_fbos.map(|(_, d)| d),
            src,
            dst,
            mask,
            filter,
        });
        if mask & (GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT) != 0 {
            let dst_fbo = named_fbos.map(|(_, d)| d).unwrap_or(self.current_draw_fbo);
            self.sampled_fbos.remove(&dst_fbo);
            if dst_fbo == self.current_draw_fbo {
                self.fbo_has_draws = true;
            } else {
                self.written_fbos.insert(dst_fbo);
            }
        }
    }

    pub fn on_enable(&mut self, cap: u32, enabled: bool) {
        if self.state != TracerState::Capturing {
            return;
        }
        match cap {
            GL_DEPTH_TEST => self.current_depth_test = enabled,
            GL_STENCIL_TEST => self.current_stencil_test = enabled,
            GL_BLEND => self.current_blend = enabled,
            _ => {}
        }
        let kind = if enabled {
            EventKind::Enable { cap }
        } else {
            EventKind::Disable { cap }
        };
        self.record_event(kind);
    }

    pub fn on_viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.state != TracerState::Capturing {
            return;
        }
        self.current_viewport = [x, y, w, h];
        self.record_event(EventKind::Viewport { x, y, w, h });
    }

    pub fn on_use_program(&mut self, program: u32) {
        if self.state != TracerState::Capturing {
            return;
        }
        self.current_program = program;
        self.record_event(EventKind::UseProgram { program });
    }
}

/// Permanently disables tracing/proof work for the session after a panic.
static TRACING_DISABLED_BY_PANIC: AtomicBool = AtomicBool::new(false);

pub fn disable_tracing_after_panic() {
    TRACING_DISABLED_BY_PANIC.store(true, Ordering::Release);
}

pub fn is_tracing_disabled_by_panic() -> bool {
    TRACING_DISABLED_BY_PANIC.load(Ordering::Acquire)
}
