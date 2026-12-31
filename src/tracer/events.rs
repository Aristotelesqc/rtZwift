//! Binary event buffer: recording, draw collapsing, and drop accounting.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawStateKey {
    pub draw_fbo: u32,
    pub program: u32,
    pub depth_test: bool,
    pub stencil_test: bool,
    pub blend: bool,
    pub viewport: [i32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind {
    StateInvalidated {
        source: &'static str,
    },
    StateRequeried,
    WindowResize {
        width: i32,
        height: i32,
    },
    Enable {
        cap: u32,
    },
    Disable {
        cap: u32,
    },
    Enablei {
        cap: u32,
        index: u32,
    },
    Disablei {
        cap: u32,
        index: u32,
    },
    Viewport {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    Scissor {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    Clear {
        mask: u32,
    },
    DepthFunc {
        func: u32,
    },
    DepthMask {
        flag: u8,
    },
    DepthRange {
        near: f64,
        far: f64,
    },
    ClearDepth {
        depth: f64,
    },
    ClipControl {
        origin: u32,
        depth_mode: u32,
    },
    ReadBuffer {
        mode: u32,
    },
    DrawBuffer {
        mode: u32,
    },
    DrawBuffers {
        count: i32,
    },
    StencilFunc {
        func: u32,
        ref_val: i32,
        mask: u32,
    },
    StencilOp {
        sfail: u32,
        dpfail: u32,
        dppass: u32,
    },
    StencilMask {
        mask: u32,
    },
    BlendFunc {
        sfactor: u32,
        dfactor: u32,
    },
    BlendFuncSeparate {
        src_rgb: u32,
        dst_rgb: u32,
        src_alpha: u32,
        dst_alpha: u32,
    },
    BindFramebuffer {
        target: u32,
        fbo: u32,
    },
    BlitFramebuffer {
        read_fbo: Option<u32>,
        draw_fbo: Option<u32>,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        filter: u32,
    },
    ClearBuffer {
        buffer: u32,
        drawbuffer: i32,
    },
    FramebufferAttachment {
        target: u32,
        attachment: u32,
        object_type: u32,
        name: u32,
    },
    CopyImage {
        target: u32,
    },
    DispatchCompute {
        x: u32,
        y: u32,
        z: u32,
    },
    UseProgram {
        program: u32,
    },
    BindBufferRange {
        target: u32,
        index: u32,
        buffer: u32,
    },
    ConditionalRender {
        active: bool,
    },
    BeginPrimitive {
        mode: u32,
    },
    CallList {
        list: u32,
    },
    CallLists {
        count: i32,
    },
    PopAttrib,
    DebugGroup {
        push: bool,
        label_id: Option<u64>,
    },
    ObjectLabel {
        identifier: u32,
        name: u32,
        label_id: Option<u64>,
    },
    DrawArrays {
        mode: u32,
        first: i32,
        count: i32,
    },
    DrawElements {
        mode: u32,
        count: i32,
        index_type: u32,
    },
    ModernDraw {
        tag: u8,
        mode: u32,
        count: i32,
    },
}

impl EventKind {
    fn is_collapsible_draw(self) -> bool {
        matches!(
            self,
            Self::DrawArrays { .. } | Self::DrawElements { .. } | Self::ModernDraw { .. }
        )
    }

    fn is_critical_transition(self) -> bool {
        !self.is_collapsible_draw()
            && !matches!(self, Self::BeginPrimitive { .. } | Self::ObjectLabel { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceEvent {
    pub seq: u64,
    pub repeat_count: u32,
    pub kind: EventKind,
}

impl FrameTracer {
    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn current_draw_key(&self) -> DrawStateKey {
        DrawStateKey {
            draw_fbo: self.current_draw_fbo,
            program: self.current_program,
            depth_test: self.current_depth_test,
            stencil_test: self.current_stencil_test,
            blend: self.current_blend,
            viewport: self.current_viewport,
        }
    }

    pub(super) fn record_drop(&mut self, seq: u64, count: u64) {
        if !self.truncated {
            self.truncated = true;
            self.dropped_seq_first = seq;
            self.dropped_seq_last = seq;
        } else {
            self.dropped_seq_first = self.dropped_seq_first.min(seq);
            self.dropped_seq_last = self.dropped_seq_last.max(seq);
        }
        self.dropped_count = self.dropped_count.saturating_add(count);
    }

    /// Appends a binary event, collapsing consecutive identical-state draws when
    /// buffer occupancy reaches 75% so end-of-frame transitions remain intact.
    pub fn record_event(&mut self, kind: EventKind) {
        if self.state != TracerState::Capturing {
            return;
        }
        let seq = self.next_seq();
        let high_water = (self.event_capacity * COLLAPSE_THRESHOLD_NUM) / COLLAPSE_THRESHOLD_DEN;

        if kind.is_collapsible_draw() {
            let key = self.current_draw_key();
            if self.events.len() >= high_water && self.last_draw_key == Some(key) {
                if let Some(last) = self.events.last_mut() {
                    if last.kind.is_collapsible_draw() {
                        last.repeat_count = last.repeat_count.saturating_add(1);
                        return;
                    }
                }
            }
            self.last_draw_key = Some(key);
        } else {
            self.last_draw_key = None;
        }

        if self.has_uncollapsed_low_occupancy_draws && self.events.len() >= self.event_capacity {
            // Collapse adjacent collapsible draws accumulated below the 75%
            // high-water mark before evicting or dropping any event.
            self.events.dedup_by(|cur, prev| {
                let merge = cur.kind.is_collapsible_draw() && prev.kind.is_collapsible_draw();
                if merge {
                    prev.repeat_count = prev.repeat_count.saturating_add(cur.repeat_count);
                }
                merge
            });
            self.has_uncollapsed_low_occupancy_draws = false;
        }

        if self.events.len() >= self.event_capacity {
            // If full, try collapsing into an earlier trailing draw when possible
            // before dropping; never evict critical transition events silently.
            if kind.is_critical_transition() {
                if let Some(pos) = self
                    .events
                    .iter()
                    .rposition(|e| e.kind.is_collapsible_draw())
                {
                    let removed = self.events.remove(pos);
                    self.record_drop(removed.seq, u64::from(removed.repeat_count));
                    self.events.push(TraceEvent {
                        seq,
                        repeat_count: 1,
                        kind,
                    });
                    return;
                }
            }
            self.record_drop(seq, 1);
            return;
        }

        if kind.is_collapsible_draw()
            && self
                .events
                .last()
                .is_some_and(|e| e.kind.is_collapsible_draw())
        {
            self.has_uncollapsed_low_occupancy_draws = true;
        }
        self.events.push(TraceEvent {
            seq,
            repeat_count: 1,
            kind,
        });
    }

    pub fn record_debug_group(&mut self, push: bool, has_label: bool) {
        // The event sequence identifies a label occurrence only within this trace.
        let label_id = (push && has_label).then_some(self.seq + 1);
        self.record_event(EventKind::DebugGroup { push, label_id });
    }

    pub fn record_object_label(&mut self, identifier: u32, name: u32, has_label: bool) {
        let label_id = has_label.then_some(self.seq + 1);
        self.record_event(EventKind::ObjectLabel {
            identifier,
            name,
            label_id,
        });
    }

    /// Marks traced state unknown after `glPopAttrib`, `glCallList`, or `glCallLists`.
    /// Does NOT issue any `glGet*` query (safe inside `glBegin`/`glEnd` blocks).
    pub fn record_state_invalidated(&mut self, source: &'static str, kind: EventKind) {
        self.state_dirty = true;
        if self.state == TracerState::Capturing {
            if matches!(
                kind,
                EventKind::CallList { .. } | EventKind::CallLists { .. }
            ) {
                self.fbo_has_draws = true;
            }
            self.record_event(kind);
            self.record_event(EventKind::StateInvalidated { source });
        }
    }

    /// Called by `glBegin` — strictly forbids `glGet*` queries.
    pub fn record_gl_begin(&mut self, mode: u32) {
        if self.state == TracerState::Capturing {
            self.fbo_has_draws = true;
            self.record_event(EventKind::BeginPrimitive { mode });
        }
    }
}
