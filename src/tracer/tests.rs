//! Mock-backend unit tests. They validate proxy logic only, not OpenGL behavior.

use super::*;

struct MockGlBackend {
    snapshot: GlStateSnapshot,
    snapshot_calls: usize,
    sample_buffers: i32,
    samples: i32,
    fbo_complete: bool,
    conditional_active: bool,
    compiling_display_list: bool,
    has_color_attachment: bool,
    color_component_type: ColorComponentType,
    att_width: i32,
    att_height: i32,
    last_resolve_size: Option<(i32, i32)>,
    last_read_size: Option<(i32, i32)>,
    neutralized_for_fbos: Vec<u32>,
    neutralized_force_rb: Vec<bool>,
    qbo_supported: bool,
    qbo_binding: u32,
    qbo_ops: Vec<u32>,
    readback_neutralized: usize,
    readback_restored: usize,
    msaa_neutralized: usize,
    msaa_restored: usize,
    msaa_blits: usize,
    resolve_allocs: usize,
    read_color_calls: usize,
    read_depth_calls: usize,
    color_rgba: Vec<f32>,
    depths: DepthGrid,
    next_query_id: u32,
    poll_ready: bool,
    ring: TimestampRing,
}

impl Default for MockGlBackend {
    fn default() -> Self {
        Self {
            snapshot: GlStateSnapshot {
                draw_fbo: 7,
                program: 42,
                depth_test: true,
                viewport: [0, 0, 1920, 1080],
                ..GlStateSnapshot::default()
            },
            snapshot_calls: 0,
            sample_buffers: 0,
            samples: 0,
            fbo_complete: true,
            conditional_active: false,
            compiling_display_list: false,
            has_color_attachment: true,
            color_component_type: ColorComponentType::NormalizedOrFloat,
            att_width: 1920,
            att_height: 1080,
            last_resolve_size: None,
            last_read_size: None,
            neutralized_for_fbos: Vec::new(),
            neutralized_force_rb: Vec::new(),
            qbo_supported: true,
            qbo_binding: 99,
            qbo_ops: Vec::new(),
            readback_neutralized: 0,
            readback_restored: 0,
            msaa_neutralized: 0,
            msaa_restored: 0,
            msaa_blits: 0,
            resolve_allocs: 0,
            read_color_calls: 0,
            read_depth_calls: 0,
            color_rgba: vec![0.2, 0.4, 0.6, 1.0, 4.0, 2.0, 1.5, 1.0],
            depths: DepthGrid {
                corners: [0.1, 0.2, 0.5, 0.9],
                center: 0.99,
            },
            next_query_id: 1,
            poll_ready: true,
            ring: TimestampRing::new(),
        }
    }
}

impl GlProbeBackend for MockGlBackend {
    fn supports_query_buffer_object(&mut self) -> bool {
        self.qbo_supported
    }
    fn is_conditional_render_active(&self) -> bool {
        self.conditional_active
    }
    fn is_compiling_display_list(&mut self) -> bool {
        self.compiling_display_list
    }
    fn snapshot_state(&mut self) -> GlStateSnapshot {
        self.snapshot_calls += 1;
        self.snapshot.clone()
    }
    fn query_sample_buffers(&mut self, _fbo: u32) -> (i32, i32) {
        (self.sample_buffers, self.samples)
    }
    fn save_and_bind_read_fbo(&mut self, fbo: u32) -> Option<u32> {
        Some(std::mem::replace(&mut self.snapshot.read_fbo, fbo))
    }
    fn restore_read_fbo(&mut self, prev: u32) {
        self.snapshot.read_fbo = prev;
    }
    fn is_read_framebuffer_complete(&mut self, _fbo: u32) -> bool {
        self.fbo_complete
    }
    fn query_color_encoding(&mut self, _fbo: u32) -> u32 {
        0x8C40
    }
    fn query_color_component_type(&mut self, _fbo: u32) -> ColorComponentType {
        self.color_component_type
    }
    fn query_attachment(&mut self, fbo: u32, attachment: u32) -> AttachmentInfo {
        if attachment == GL_COLOR_ATTACHMENT0 && !self.has_color_attachment {
            return AttachmentInfo {
                object_type: AttachmentObjectType::None,
                name: 0,
                width: 0,
                height: 0,
                internal_format: 0,
                samples: 0,
            };
        }
        AttachmentInfo {
            object_type: if attachment == GL_COLOR_ATTACHMENT0 {
                AttachmentObjectType::Texture2D
            } else {
                AttachmentObjectType::Renderbuffer
            },
            name: fbo * 10 + attachment,
            width: self.att_width,
            height: self.att_height,
            internal_format: GL_RGBA16F,
            samples: self.samples,
        }
    }
    fn save_readback_state(&mut self) -> ReadbackState {
        ReadbackState::default()
    }
    fn neutralize_readback_state(&mut self, target_fbo: u32, force_read_buffer: bool) {
        self.neutralized_for_fbos.push(target_fbo);
        self.neutralized_force_rb.push(force_read_buffer);
        self.readback_neutralized += 1;
    }
    fn restore_readback_state(&mut self, _state: &ReadbackState) {
        self.readback_restored += 1;
    }
    fn save_msaa_resolve_state(&mut self) -> MsaaResolveState {
        MsaaResolveState::default()
    }
    fn neutralize_msaa_resolve_state(&mut self) {
        self.msaa_neutralized += 1;
    }
    fn restore_msaa_resolve_state(&mut self, _state: &MsaaResolveState) {
        self.msaa_restored += 1;
    }
    fn ensure_msaa_resolve_target(&mut self, w: i32, h: i32, _fmt: u32) -> u32 {
        self.resolve_allocs += 1;
        self.last_resolve_size = Some((w, h));
        55
    }
    fn blit_resolve_color(&mut self, _src: u32, _dst: u32, w: i32, h: i32) -> bool {
        self.last_resolve_size = Some((w, h));
        self.msaa_blits += 1;
        true
    }
    fn read_color_grid_rgba(&mut self, w: i32, h: i32) -> Option<Vec<f32>> {
        self.last_read_size = Some((w, h));
        self.read_color_calls += 1;
        Some(self.color_rgba.clone())
    }
    fn read_depth_grid(&mut self, _w: i32, _h: i32) -> Option<DepthGrid> {
        self.read_depth_calls += 1;
        Some(self.depths)
    }
    fn introspect_program(&mut self, program: u32) -> Option<ProgramInfo> {
        Some(ProgramInfo {
            program,
            uniform_count: 1,
            candidates: vec!["uViewProj".to_owned()],
            uniform_block_count: 1,
            uniform_blocks: vec!["PerFrameUBO".to_owned()],
        })
    }
    fn save_query_buffer_binding(&mut self) -> u32 {
        self.qbo_binding
    }
    fn set_query_buffer_binding(&mut self, buffer: u32) {
        self.qbo_ops.push(buffer);
        self.qbo_binding = buffer;
    }
    fn begin_timestamp_span(&mut self, capture: CaptureId) {
        let qbo = self.qbo_supported;
        let next_id = &mut self.next_query_id;
        self.ring.begin_span(capture, qbo, |_slot| {
            let b = *next_id;
            *next_id += 2;
            Some((b, b + 1))
        });
    }
    fn end_timestamp_span(&mut self) {
        self.ring.end_span(|_end_q| {});
    }
    fn poll_pending_timestamps(&mut self, increment_age: bool) -> Vec<DeferredTimingRecord> {
        if !self.ring.has_pending() {
            return Vec::new();
        }
        let qbo = self.qbo_supported;
        let saved = if qbo {
            let p = self.qbo_binding;
            if p != 0 {
                self.qbo_ops.push(0);
                self.qbo_binding = 0;
            }
            Some(p)
        } else {
            None
        };
        let poll_ready = self.poll_ready;
        let out = self
            .ring
            .poll_pending(increment_age, |_b, _e| poll_ready.then_some(123_456));
        if let Some(p) = saved {
            if p != 0 {
                self.qbo_ops.push(p);
                self.qbo_binding = p;
            }
        }
        out
    }
    fn timestamp_summary(&self) -> TimestampSummary {
        self.ring.summary()
    }
}

fn capture(frame: u64) -> CaptureId {
    CaptureId { number: 1, frame }
}

#[test]
fn hotkey_rising_edge_and_foreground_gating_and_scope() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    let primary = PresentScope {
        hglrc: 0x10,
        hwnd: 0x20,
    };
    let other_ctx = PresentScope {
        hglrc: 0x99,
        hwnd: 0x20,
    };
    let other_wnd = PresentScope {
        hglrc: 0x10,
        hwnd: 0x88,
    };

    // Background hotkey press must not arm.
    tracer.on_present_swap(
        primary,
        true,
        1920,
        1080,
        true,
        false,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.state(), TracerState::Idle);

    // Release and press while foreground -> arms on swap 3, captures frame 4.
    tracer.on_present_swap(
        primary,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    tracer.on_present_swap(
        primary,
        true,
        1920,
        1080,
        true,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.state(), TracerState::Capturing);

    // A3: reject foreign context on same window AND same context on foreign window.
    assert!(tracer.is_capturing_for(Some(primary)));
    assert!(!tracer.is_capturing_for(Some(other_ctx)));
    assert!(!tracer.is_capturing_for(Some(other_wnd)));
    assert!(!tracer.is_capturing_for(None));

    // Foreign present must NOT finalize or reset the trace.
    let (foreign, _) = tracer.on_present_swap(
        other_ctx,
        true,
        800,
        600,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert!(foreign.is_none());
    assert_eq!(tracer.state(), TracerState::Capturing);

    let (completed, _) = tracer.on_present_swap(
        primary,
        true,
        3840,
        2160,
        true,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    let completed = completed.expect("primary swap completes capture");
    assert_eq!(completed.capture.frame, 4);
    assert_eq!(completed.window_width, 3840);
    assert_eq!(completed.window_height, 2160);
    assert!(completed.events.iter().any(|e| matches!(
        e.kind,
        EventKind::WindowResize {
            width: 3840,
            height: 2160
        }
    )));
    assert_eq!(tracer.state(), TracerState::Idle);
}

#[test]
fn draw_collapsing_and_truncation_preserve_transitions() {
    let mut tracer = FrameTracer::new(16);
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);

    for _ in 0..40 {
        tracer.on_draw(
            EventKind::DrawArrays {
                mode: 4,
                first: 0,
                count: 3,
            },
            &mut backend,
        );
    }
    // Critical end-of-frame transition must still be kept.
    tracer.on_enable(GL_STENCIL_TEST, true);
    let done = tracer.finalize(CoverageReport::default());
    assert!(done.events.iter().any(|e| e.kind
        == EventKind::Enable {
            cap: GL_STENCIL_TEST
        }));
    assert!(done.events.iter().any(|e| e.repeat_count > 1));

    // Force hard overflow to verify truncation reporting.
    let mut tiny = FrameTracer::new(16);
    tiny.begin_capture(2, &mut backend);
    for i in 0..25u32 {
        tiny.record_event(EventKind::Viewport {
            x: i as i32,
            y: 0,
            w: 100,
            h: 100,
        });
    }
    let trunc = tiny.finalize(CoverageReport::default());
    assert!(trunc.truncated);
    assert!(trunc.dropped_count > 0);
    assert!(trunc.dropped_seq_range.is_some());
}

#[test]
fn display_list_and_pop_attrib_avoid_queries_and_mark_state_dirty() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);
    let snaps_before = backend.snapshot_calls;

    tracer.record_gl_begin(4);
    tracer.record_state_invalidated("glCallList", EventKind::CallList { list: 3 });
    tracer.record_state_invalidated("glCallLists", EventKind::CallLists { count: 2 });
    tracer.record_state_invalidated("glPopAttrib", EventKind::PopAttrib);

    assert_eq!(
        backend.snapshot_calls, snaps_before,
        "never query inside glBegin/display lists"
    );
    assert!(tracer.is_state_dirty());

    // Next hooked draw re-queries state once.
    tracer.on_draw(
        EventKind::DrawElements {
            mode: 4,
            count: 6,
            index_type: 0x1403,
        },
        &mut backend,
    );
    assert_eq!(backend.snapshot_calls, snaps_before + 1);
    assert!(!tracer.is_state_dirty());
}

#[test]
fn pre_switch_sampling_and_msaa_resolve_rules() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 0, &mut backend);
    assert_eq!(backend.readback_neutralized, 1);
    assert_eq!(backend.readback_restored, 1);
    assert_eq!(backend.read_color_calls, 1);
    assert_eq!(backend.read_depth_calls, 1);
    assert_eq!(tracer.samples[0].reason, SampleReason::BeforeFboSwitch);
    assert!(
        tracer.samples[0]
            .color_stats
            .as_ref()
            .expect("color")
            .pct_above_one
            > 0.0
    );

    // MSAA target: must resolve color first and never read depth directly.
    backend.sample_buffers = 1;
    backend.samples = 4;
    backend.snapshot.draw_fbo = 9;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 9, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    assert_eq!(backend.msaa_neutralized, 1);
    assert_eq!(backend.msaa_restored, 1);
    assert_eq!(backend.msaa_blits, 1);
    assert_eq!(
        backend.read_depth_calls, 1,
        "MSAA depth must not be read directly"
    );
    assert!(tracer.samples[1].depth_stats.is_none());

    // MSAA + active conditional rendering: skip resolve cleanly.
    tracer.set_conditional_render_active(true);
    backend.snapshot.draw_fbo = 12;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 12, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_blit(
        None,
        [0, 0, 10, 10],
        [0, 0, 10, 10],
        GL_COLOR_BUFFER_BIT,
        GL_NEAREST,
        &mut backend,
    );
    assert_eq!(
        backend.msaa_blits, 1,
        "conditional render must skip MSAA resolve"
    );
    assert_eq!(
        tracer.samples[2].note,
        Some("msaa_resolve_skipped_conditional_render_active")
    );
}

#[test]
fn a1_a6_integer_and_depth_only_targets_skip_color_readback_and_resolve() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend {
        att_width: 64,
        att_height: 64,
        ..Default::default()
    };
    tracer.begin_capture(1, &mut backend);

    // Single-sample integer color attachment: skips color readback cleanly.
    backend.color_component_type = ColorComponentType::Integer;
    backend.snapshot.draw_fbo = 2;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 2, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    assert_eq!(backend.read_color_calls, 0);
    assert_eq!(backend.neutralized_force_rb, vec![false]);
    assert_eq!(
        tracer.samples[0].note,
        Some("skipped_integer_color_attachment")
    );
    assert!(tracer.samples[0].color_stats.is_none());

    // MSAA integer color attachment: skips resolve completely.
    backend.sample_buffers = 1;
    backend.samples = 4;
    backend.snapshot.draw_fbo = 3;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 3, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    assert_eq!(backend.resolve_allocs, 0);
    assert_eq!(backend.msaa_blits, 0);
    assert_eq!(
        tracer.samples[1].note,
        Some("skipped_integer_color_attachment")
    );

    // Colored MSAA target followed by depth-only MSAA target of the SAME size (64x64).
    backend.color_component_type = ColorComponentType::NormalizedOrFloat;
    backend.snapshot.draw_fbo = 4;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 4, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    assert_eq!(backend.msaa_blits, 1);
    assert!(tracer.samples[2].color_stats.is_some());

    backend.has_color_attachment = false;
    backend.snapshot.draw_fbo = 5;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 5, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_DEPTH_BUFFER_BIT, &mut backend);
    assert_eq!(backend.msaa_blits, 1, "depth-only MSAA must not blit");
    assert_eq!(backend.read_color_calls, 1, "depth-only MSAA must not read");
    assert!(tracer.samples[3].color_stats.is_none());
    assert!(tracer.samples[3].depth_stats.is_none());
    assert_eq!(
        tracer.samples[3].note,
        Some("msaa_no_color_attachment; msaa_depth_unavailable")
    );
}

#[test]
fn a2_readback_state_omits_legacy_transfer_by_default() {
    let rb = ReadbackState::default();
    assert!(rb.legacy_pixel_transfer.is_none());
    assert!(LegacyPixelTransferState::default().red_scale == 1.0);
}

#[test]
fn a4_scoped_frame_counter_ignores_foreign_presents() {
    let scope_a = PresentScope {
        hglrc: 0xA,
        hwnd: 0x1,
    };
    let scope_b = PresentScope {
        hglrc: 0xB,
        hwnd: 0x1,
    };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();

    // A -> B -> A -> A with trace_on_frame = 3 MUST capture A's 3rd frame!
    assert!(tracer
        .on_present_swap(
            scope_a,
            true,
            800,
            600,
            false,
            false,
            3,
            &mut backend,
            CoverageReport::default(),
        )
        .0
        .is_none());
    assert_eq!(tracer.scoped_frame_count(), 1);
    assert!(tracer
        .on_present_swap(
            scope_b,
            true,
            800,
            600,
            false,
            false,
            3,
            &mut backend,
            CoverageReport::default(),
        )
        .0
        .is_none());
    assert_eq!(tracer.scoped_frame_count(), 1);
    assert!(tracer
        .on_present_swap(
            scope_a,
            true,
            800,
            600,
            false,
            false,
            3,
            &mut backend,
            CoverageReport::default(),
        )
        .0
        .is_none());
    assert_eq!(tracer.scoped_frame_count(), 2);
    assert_eq!(tracer.state(), TracerState::Capturing);
    let done = tracer
        .on_present_swap(
            scope_a,
            true,
            800,
            600,
            false,
            false,
            3,
            &mut backend,
            CoverageReport::default(),
        )
        .0
        .expect("A's 3rd frame completes capture");
    assert_eq!(done.capture.frame, 3);
    assert_eq!(tracer.scoped_frame_count(), 3);
}

#[test]
fn a7_timestamp_ring_defers_pending_slots_times_out_and_drains() {
    let mut backend = MockGlBackend {
        qbo_supported: true,
        poll_ready: false,
        ..Default::default()
    };
    backend.begin_timestamp_span(capture(2));
    backend.end_timestamp_span();
    assert!(backend.ring.has_pending());
    assert_eq!(backend.poll_pending_timestamps(true).len(), 0);
    assert!(backend.qbo_ops.contains(&0));
    assert!(backend.qbo_ops.contains(&99));

    // Still pending slot must NOT be overwritten; resolves once ready.
    backend.poll_ready = true;
    let resolved = backend.poll_pending_timestamps(true);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].capture.frame, 2);
    assert_eq!(resolved[0].duration_ns, Some(123_456));
    assert_eq!(resolved[0].status, "ready");
    assert!(!backend.ring.has_pending());

    // Timeout after MAX_PENDING_TIMESTAMP_AGE presents.
    let mut ring = TimestampRing::new();
    ring.begin_span(capture(5), false, |_| Some((1, 2)));
    assert!(ring.end_span(|_| {}));
    let mut out = Vec::new();
    for _ in 0..MAX_PENDING_TIMESTAMP_AGE {
        out.extend(ring.poll_pending(true, |_, _| None));
    }
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].capture.frame, 5);
    assert_eq!(out[0].duration_ns, None);
    assert_eq!(out[0].status, "timeout_unavailable");

    // Teardown drains unresolved pending slots cleanly.
    let mut td_ring = TimestampRing::new();
    td_ring.begin_span(capture(9), false, |_| Some((3, 4)));
    assert!(td_ring.end_span(|_| {}));
    let (drained, pending_cnt) = td_ring.drain_for_teardown(None);
    assert_eq!(pending_cnt, 1);
    assert_eq!(drained[0].capture.frame, 9);
    assert_eq!(drained[0].status, "context_deleted_unavailable");
}

#[test]
fn trace_on_frame_numbers_are_strictly_distinct_and_avoid_double_sampling() {
    let scope = PresentScope {
        hglrc: 0xA,
        hwnd: 0xB,
    };

    // N = 1: finalizes immediately at swap 1 as frame 1.
    let mut t1 = FrameTracer::default();
    let mut b1 = MockGlBackend::default();
    let done1 = t1
        .on_present_swap(
            scope,
            true,
            800,
            600,
            false,
            false,
            1,
            &mut b1,
            CoverageReport::default(),
        )
        .0
        .expect("trace_on_frame=1 completes at swap 1");
    assert_eq!(done1.capture.frame, 1);
    assert!(t1.is_trace_on_frame_fired());
    assert_eq!(t1.state(), TracerState::Idle);

    // N = 2: begins at swap 1, finalizes at swap 2 as frame 2.
    let mut t2 = FrameTracer::default();
    let mut b2 = MockGlBackend::default();
    assert!(t2
        .on_present_swap(
            scope,
            true,
            800,
            600,
            false,
            false,
            2,
            &mut b2,
            CoverageReport::default(),
        )
        .0
        .is_none());
    assert_eq!(t2.state(), TracerState::Capturing);
    t2.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut b2,
    );
    t2.prepare_present_sample(scope, &mut b2);
    assert_eq!(b2.read_color_calls, 1);
    let done2 = t2
        .on_present_swap(
            scope,
            true,
            800,
            600,
            false,
            false,
            2,
            &mut b2,
            CoverageReport::default(),
        )
        .0
        .expect("trace_on_frame=2 completes at swap 2");
    assert_eq!(done2.capture.frame, 2);
    assert_eq!(done2.samples.len(), 1);
    assert_eq!(b2.read_color_calls, 1);
}

#[test]
fn incomplete_fbo_and_attachment_bounds_and_context_reset() {
    let mut backend = MockGlBackend {
        fbo_complete: false,
        att_width: 1920,
        att_height: 1080,
        sample_buffers: 1,
        samples: 4,
        ..Default::default()
    };
    backend.snapshot.viewport = [0, 0, 3840, 2160];

    let mut tracer = FrameTracer::default();
    let old_scope = PresentScope {
        hglrc: 0x11,
        hwnd: 0x22,
    };
    let new_scope = PresentScope {
        hglrc: 0x33,
        hwnd: 0x44,
    };
    tracer.on_present_swap(
        old_scope,
        true,
        3840,
        2160,
        false,
        false,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    tracer.begin_capture(2, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear_buffer(0x1800, 0, &mut backend);
    assert_eq!(
        tracer.samples[0].note,
        Some("skipped_incomplete_framebuffer")
    );
    assert_eq!(backend.read_color_calls, 0);
    assert_eq!(backend.msaa_blits, 0);

    // Complete MSAA FBO sized 1920x1080 under 3840x2160 viewport MUST use 1920x1080.
    backend.fbo_complete = true;
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    assert_eq!(backend.last_resolve_size, Some((1920, 1080)));
    assert_eq!(backend.last_read_size, Some((1920, 1080)));
    assert_eq!(backend.neutralized_for_fbos, vec![55]);

    // Destroying tracked context aborts capture, clears PresentScope, and resets frame count.
    assert!(tracer.on_context_deleted(old_scope.hglrc));
    assert_eq!(tracer.state(), TracerState::Idle);
    assert_eq!(tracer.scope(), None);
    assert_eq!(tracer.scoped_frame_count(), 0);
    assert!(!tracer.on_context_deleted(old_scope.hglrc));

    // Subsequent (new_hglrc, new_hwnd) can now capture cleanly.
    tracer.on_present_swap(
        new_scope,
        true,
        1920,
        1080,
        false,
        false,
        2,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.scope(), Some(new_scope));
    assert_eq!(tracer.state(), TracerState::Capturing);
}

#[test]
fn legacy_draws_mark_fbo_has_draws_and_record_drop_tracks_min_max_and_repeats() {
    let mut tracer = FrameTracer::new(16);
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);
    let snaps = backend.snapshot_calls;

    tracer.record_gl_begin(4);
    assert!(tracer.fbo_has_draws);
    tracer.fbo_has_draws = false;
    tracer.record_state_invalidated("glCallList", EventKind::CallList { list: 1 });
    assert!(tracer.fbo_has_draws);
    tracer.fbo_has_draws = false;
    tracer.record_state_invalidated("glCallLists", EventKind::CallLists { count: 2 });
    assert!(tracer.fbo_has_draws);
    assert_eq!(backend.snapshot_calls, snaps);

    // Out-of-order drops preserve min..=max seq range and accumulate repeat_count.
    let mut t = FrameTracer::new(16);
    t.record_drop(15, 4);
    t.record_drop(9, 2);
    t.record_drop(21, 1);
    let done = t.finalize(CoverageReport::default());
    assert!(done.truncated);
    assert_eq!(done.dropped_count, 7);
    assert_eq!(done.dropped_seq_range, Some((9, 21)));
}

#[test]
fn stale_current_draw_fbo_is_corrected_from_driver_snapshot() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);
    assert_eq!(tracer.current_draw_fbo, 7);

    // Simulate external deletion of FBO 7 resetting GL_DRAW_FRAMEBUFFER_BINDING to 0.
    backend.snapshot.draw_fbo = 0;
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.sample_target(SampleReason::BeforeClear, &mut backend);
    assert_eq!(tracer.current_draw_fbo, 0);
    assert_eq!(tracer.samples.len(), 1);
    assert_eq!(tracer.samples[0].fbo, 0);
}

#[test]
fn compiling_display_list_skips_sampling_and_records_skip_count() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend {
        compiling_display_list: true,
        ..Default::default()
    };
    tracer.begin_capture(1, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    let done = tracer.finalize(CoverageReport::default());
    assert!(done.samples.is_empty());
    assert_eq!(done.skipped_samples, 1);
    assert_eq!(backend.read_color_calls, 0);
}

#[test]
fn reserved_before_present_slot_and_skipped_samples() {
    let scope = PresentScope {
        hglrc: 0x1,
        hwnd: 0x2,
    };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.on_present_swap(
        scope,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    tracer.begin_capture(2, &mut backend);

    for fbo in 1..=20u32 {
        backend.snapshot.draw_fbo = fbo;
        tracer.on_bind_framebuffer(GL_FRAMEBUFFER, fbo, &mut backend);
        tracer.on_draw(
            EventKind::DrawArrays {
                mode: 4,
                first: 0,
                count: 3,
            },
            &mut backend,
        );
        tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    }

    // Bind default framebuffer and present: reserved final slot must capture BeforePresent.
    backend.snapshot.draw_fbo = 0;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 0, &mut backend);
    tracer.on_draw(
        EventKind::DrawArrays {
            mode: 4,
            first: 0,
            count: 3,
        },
        &mut backend,
    );
    tracer.prepare_present_sample(scope, &mut backend);

    let done = tracer.finalize(CoverageReport::default());
    assert_eq!(done.samples.len(), MAX_SAMPLES_PER_TRACE);
    let last = done.samples.last().expect("reserved BeforePresent sample");
    assert_eq!(last.reason, SampleReason::BeforePresent);
    assert_eq!(last.fbo, 0);
    assert_eq!(
        done.skipped_samples,
        (20 - (MAX_SAMPLES_PER_TRACE - 1)) as u32
    );
}

#[test]
fn named_blit_to_default_gets_reserved_slot_before_a_later_offscreen_draw() {
    let scope = PresentScope { hglrc: 1, hwnd: 2 };
    let draw = EventKind::DrawArrays {
        mode: 4,
        first: 0,
        count: 0,
    };

    for prepare_before_swap in [false, true] {
        for (clear_count, final_draw_fbo, expected_fbos, expected_skips) in [
            (MAX_SAMPLES_PER_TRACE - 1, 7, &[0][..], 2),
            (0, 7, &[0, 7][..], 0),
            (0, 0, &[0][..], 0),
        ] {
            let mut tracer = FrameTracer::default();
            let mut backend = MockGlBackend::default();
            backend.snapshot.read_fbo = 9;
            tracer.begin_capture(2, &mut backend);
            tracer.on_draw(draw, &mut backend);
            for _ in 0..clear_count {
                tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
                tracer.on_draw(draw, &mut backend);
            }
            tracer.on_blit(
                Some((7, 0)),
                [0, 0, 16, 16],
                [0, 0, 16, 16],
                GL_COLOR_BUFFER_BIT,
                GL_NEAREST,
                &mut backend,
            );
            tracer.on_draw(draw, &mut backend);
            // The last case also checks the driver reporting FBO 0 despite stale shadow state.
            backend.snapshot.draw_fbo = final_draw_fbo;

            if prepare_before_swap {
                tracer.prepare_present_sample(scope, &mut backend);
                assert_eq!(
                    tracer.samples.last().unwrap().reason,
                    SampleReason::BeforePresent
                );
            }
            let (done, _) = tracer.on_present_swap(
                scope,
                true,
                1920,
                1080,
                false,
                true,
                0,
                &mut backend,
                CoverageReport::default(),
            );
            let done = done.expect("completed trace");
            let final_fbos = done
                .samples
                .iter()
                .filter(|sample| sample.reason == SampleReason::BeforePresent)
                .map(|sample| {
                    assert!(sample.color_stats.is_some());
                    assert!(sample.depth_stats.is_some());
                    sample.fbo
                })
                .collect::<Vec<_>>();
            assert_eq!(
                final_fbos, expected_fbos,
                "pre-swap preparation: {prepare_before_swap}"
            );
            assert_eq!(done.skipped_samples, expected_skips);
            assert_eq!(backend.snapshot.draw_fbo, final_draw_fbo);
            assert_eq!(backend.snapshot.read_fbo, 9);
        }
    }
}

#[test]
fn blit_destination_tracking_for_default_and_named_fbos() {
    let scope = PresentScope {
        hglrc: 0x1,
        hwnd: 0x2,
    };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    backend.snapshot.draw_fbo = 0;
    tracer.on_present_swap(
        scope,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    tracer.begin_capture(2, &mut backend);

    // Stencil-only blit must not mark destination written.
    tracer.on_blit(
        None,
        [0, 0, 10, 10],
        [0, 0, 10, 10],
        GL_STENCIL_BUFFER_BIT,
        GL_NEAREST,
        &mut backend,
    );
    assert!(!tracer.fbo_has_draws);

    // Color blit into currently bound default FBO 0 must trigger BeforePresent.
    tracer.on_blit(
        None,
        [0, 0, 10, 10],
        [0, 0, 10, 10],
        GL_COLOR_BUFFER_BIT,
        GL_NEAREST,
        &mut backend,
    );
    assert!(tracer.fbo_has_draws);
    tracer.prepare_present_sample(scope, &mut backend);
    assert_eq!(tracer.samples.len(), 1);
    assert_eq!(tracer.samples[0].reason, SampleReason::BeforePresent);
    assert_eq!(tracer.samples[0].fbo, 0);
    assert!(tracer.events.iter().any(|e| matches!(
        e.kind,
        EventKind::BlitFramebuffer {
            read_fbo: None,
            draw_fbo: None,
            ..
        }
    )));

    // Named blit writes FBO 5 without marking unrelated current FBO 7.
    backend.snapshot.draw_fbo = 7;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 7, &mut backend);
    tracer.on_blit(
        Some((3, 5)),
        [0, 0, 10, 10],
        [0, 0, 10, 10],
        GL_COLOR_BUFFER_BIT,
        GL_NEAREST,
        &mut backend,
    );
    assert!(!tracer.fbo_has_draws);
    assert!(tracer.written_fbos.contains(&5));
    assert!(tracer.events.iter().any(|e| matches!(
        e.kind,
        EventKind::BlitFramebuffer {
            read_fbo: Some(3),
            draw_fbo: Some(5),
            ..
        }
    )));

    // Binding written FBO 5 flips fbo_has_draws; switching to 7 (before host bind
    // takes effect, so driver snapshot still reports 5) samples FBO 5.
    backend.snapshot.draw_fbo = 5;
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 5, &mut backend);
    assert!(tracer.fbo_has_draws);
    assert!(!tracer.written_fbos.contains(&5));
    tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 7, &mut backend);
    backend.snapshot.draw_fbo = 7;
    assert_eq!(tracer.samples.len(), 2);
    assert_eq!(tracer.samples[1].fbo, 5);
    assert_eq!(tracer.samples[1].reason, SampleReason::BeforeFboSwitch);

    // Named blit to 0 while current FBO is 7 (no subsequent bind) still samples FBO 0.
    tracer.on_blit(
        Some((5, 0)),
        [0, 0, 10, 10],
        [0, 0, 10, 10],
        GL_COLOR_BUFFER_BIT,
        GL_NEAREST,
        &mut backend,
    );
    assert!(!tracer.fbo_has_draws);
    assert!(tracer.written_fbos.contains(&0));
    tracer.prepare_present_sample(scope, &mut backend);
    assert_eq!(tracer.samples.len(), 3);
    assert_eq!(tracer.samples[2].fbo, 0);
    assert_eq!(tracer.samples[2].reason, SampleReason::BeforePresent);
    assert_eq!(tracer.current_draw_fbo, 7);
}

#[test]
fn foreground_hotkey_switches_scope_and_mismatch_warns_once() {
    let splash = PresentScope {
        hglrc: 0x10,
        hwnd: 0x11,
    };
    let main_scope = PresentScope {
        hglrc: 0x20,
        hwnd: 0x22,
    };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();

    tracer.on_present_swap(
        splash,
        true,
        640,
        480,
        false,
        false,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert!(!tracer.take_scope_mismatch_warning());

    // First mismatch emits warning once.
    tracer.on_present_swap(
        main_scope,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert!(tracer.take_scope_mismatch_warning());
    assert_eq!(tracer.scope(), Some(splash));

    // Second mismatch does not re-emit warning.
    tracer.on_present_swap(
        main_scope,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert!(!tracer.take_scope_mismatch_warning());

    // Background hotkey must NOT switch scope.
    tracer.on_present_swap(
        main_scope,
        true,
        1920,
        1080,
        true,
        false,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.scope(), Some(splash));

    // Foreground rising hotkey while Idle switches scope, arms, and begins capturing.
    tracer.on_present_swap(
        main_scope,
        true,
        1920,
        1080,
        true,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.scope(), Some(main_scope));
    assert_eq!(tracer.scoped_frame_count(), 1);
    assert_eq!(tracer.state(), TracerState::Capturing);

    // While Capturing, a foreign hotkey must NOT switch scope.
    tracer.on_present_swap(
        splash,
        true,
        640,
        480,
        true,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.scope(), Some(main_scope));
    assert_eq!(tracer.state(), TracerState::Capturing);
}

#[test]
fn context_deleted_during_capturing_allows_trace_on_frame_retry() {
    let old_scope = PresentScope {
        hglrc: 0x10,
        hwnd: 0x20,
    };
    let new_scope = PresentScope {
        hglrc: 0x30,
        hwnd: 0x40,
    };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();

    tracer.on_present_swap(
        old_scope,
        true,
        1920,
        1080,
        false,
        true,
        2,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.state(), TracerState::Capturing);
    assert!(tracer.is_trace_on_frame_fired());

    assert!(tracer.on_context_deleted(old_scope.hglrc));
    assert_eq!(tracer.state(), TracerState::Idle);
    assert!(!tracer.is_trace_on_frame_fired());

    tracer.on_present_swap(
        new_scope,
        true,
        1920,
        1080,
        false,
        true,
        2,
        &mut backend,
        CoverageReport::default(),
    );
    assert_eq!(tracer.state(), TracerState::Capturing);
    let (done, _) = tracer.on_present_swap(
        new_scope,
        true,
        1920,
        1080,
        false,
        true,
        2,
        &mut backend,
        CoverageReport::default(),
    );
    let done = done.expect("retry capture completes on new context");
    assert_eq!(done.hglrc, new_scope.hglrc);
    assert_eq!(done.capture.frame, 2);
    // Same frame number as the aborted capture, but not the same capture.
    assert_eq!(done.capture.number, 2);
}

#[test]
fn low_occupancy_draw_collapsing_avoids_truncation() {
    let mut tracer = FrameTracer::new(4096);
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);

    for _ in 0..3000 {
        tracer.on_draw(
            EventKind::DrawArrays {
                mode: 4,
                first: 0,
                count: 3,
            },
            &mut backend,
        );
    }
    for i in 0..1200 {
        tracer.on_enable(GL_BLEND, i % 2 == 0);
    }

    let done = tracer.finalize(CoverageReport::default());
    assert!(!done.truncated);
    assert_eq!(done.dropped_count, 0);
    assert_eq!(done.events.len(), 1201);
    assert_eq!(done.events[0].repeat_count, 3000);
}

#[test]
fn debug_labels_are_opaque_in_trace_file() {
    use crate::gl_dispatch::debug_label_supplied;
    use crate::logging::ScrubContext;
    use crate::trace_writer::TraceWriter;
    use std::time::{SystemTime, UNIX_EPOCH};

    const GROUP: &[u8] = b"RiderName=DebugGroupCanary RiderID=GroupIdentifierCanary\0";
    let object = b"RiderName=ObjectLabelCanary RiderID=ObjectIdentifierCanary".repeat(5);
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(1, &mut backend);

    tracer.record_debug_group(true, debug_label_supplied(-1, GROUP.as_ptr()));
    tracer.record_debug_group(true, debug_label_supplied(0, GROUP.as_ptr()));
    tracer.record_object_label(
        0x1702,
        42,
        debug_label_supplied(object.len() as i32, object.as_ptr()),
    );
    tracer.record_debug_group(false, false);
    tracer.record_debug_group(false, false);
    tracer.record_object_label(0x1702, 42, debug_label_supplied(0, std::ptr::null()));

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rtzwift-debug-labels-{nonce}"));
    std::fs::create_dir(&dir).expect("create temp dir");
    let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
    assert!(writer.submit(tracer.finalize(CoverageReport::default())));
    writer.shutdown();
    let trace = std::fs::read_to_string(dir.join("rtzwift-frame-trace-f1.txt"));
    std::fs::remove_dir_all(dir).expect("remove temp dir");

    let trace = trace.expect("read trace file");
    for expected in [
        "seq=1 count=1 DebugGroup { push: true, label_id: Some(1) }",
        "seq=2 count=1 DebugGroup { push: true, label_id: None }",
        "seq=3 count=1 ObjectLabel { identifier: 5890, name: 42, label_id: Some(3) }",
        "seq=4 count=1 DebugGroup { push: false, label_id: None }",
        "seq=5 count=1 DebugGroup { push: false, label_id: None }",
        "seq=6 count=1 ObjectLabel { identifier: 5890, name: 42, label_id: None }",
    ] {
        assert!(trace.contains(expected));
    }
    for canary in [
        "RiderName=",
        "RiderID=",
        "DebugGroupCanary",
        "GroupIdentifierCanary",
        "ObjectLabelCanary",
        "ObjectIdentifierCanary",
    ] {
        assert!(!trace.contains(canary));
    }
}

#[test]
fn presented_image_survives_fbo_switch_after_sample_limit() {
    const DRAW: EventKind = EventKind::DrawArrays {
        mode: 4,
        first: 0,
        count: 3,
    };
    let scope = PresentScope {
        hglrc: 0x1,
        hwnd: 0x2,
    };
    let offscreen = MAX_SAMPLES_PER_TRACE as u32 - 1;

    // `deleted_fbo`: the host deletes its bound FBO, so the driver falls back to
    // framebuffer 0 without any bind call and the tracer's own value is stale.
    // `cleared`: framebuffer 0 is cleared and redrawn after the limit is reached.
    for (deleted_fbo, cleared) in [(false, false), (true, false), (false, true)] {
        let mut tracer = FrameTracer::default();
        let mut backend = MockGlBackend::default();
        tracer.begin_capture(2, &mut backend);
        for fbo in 1..=offscreen {
            tracer.on_bind_framebuffer(GL_FRAMEBUFFER, fbo, &mut backend);
            backend.snapshot.draw_fbo = fbo;
            tracer.on_draw(DRAW, &mut backend);
        }

        let bound = if deleted_fbo { 77 } else { 0 };
        tracer.on_bind_framebuffer(GL_FRAMEBUFFER, bound, &mut backend);
        backend.snapshot.draw_fbo = 0;
        tracer.on_draw(DRAW, &mut backend);
        if cleared {
            tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
            tracer.on_draw(DRAW, &mut backend);
        }
        tracer.on_bind_framebuffer(GL_FRAMEBUFFER, 1, &mut backend);
        backend.snapshot.draw_fbo = 1;
        tracer.prepare_present_sample(scope, &mut backend);

        let done = tracer.finalize(CoverageReport::default());
        let last = done.samples.last().expect("samples");
        let case = format!("deleted_fbo={deleted_fbo} cleared={cleared}");
        assert_eq!(done.samples.len(), MAX_SAMPLES_PER_TRACE, "{case}");
        assert_eq!(
            (last.fbo, last.reason),
            (0, SampleReason::BeforePresent),
            "{case}"
        );
        // Only the image erased by the clear is really lost.
        assert_eq!(done.skipped_samples, u32::from(cleared), "{case}");
    }
}

#[test]
fn presented_image_is_sampled_after_the_last_window_write() {
    const DRAW: EventKind = EventKind::DrawArrays {
        mode: 4,
        first: 0,
        count: 3,
    };
    type Write = fn(&mut FrameTracer, &mut MockGlBackend);
    fn bind(tracer: &mut FrameTracer, backend: &mut MockGlBackend, fbo: u32) {
        tracer.on_bind_framebuffer(GL_FRAMEBUFFER, fbo, backend);
        backend.snapshot.draw_fbo = fbo;
    }
    let scope = PresentScope { hglrc: 1, hwnd: 2 };
    let draw: Write = |t, b| t.on_draw(DRAW, b);
    let clear: Write = |t, b| t.on_clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT, b);
    let clear_depth: Write = |t, b| t.on_clear(GL_DEPTH_BUFFER_BIT, b);
    let clear_buffer: Write = |t, b| t.on_clear_buffer(GL_COLOR, 0, b);
    let clear_buffer_depth: Write = |t, b| t.on_clear_buffer(GL_DEPTH, 0, b);
    // The driver falls back to the window without any bind call.
    let delete_bound_then_clear: Write = |t, b| {
        bind(t, b, 9);
        b.snapshot.draw_fbo = 0;
        t.on_clear(GL_COLOR_BUFFER_BIT, b);
    };

    // The same, but the next FBO takes the name of the deleted one (1, bound below).
    let delete_bound_then_draw: Write = |t, b| {
        bind(t, b, 1);
        b.snapshot.draw_fbo = 0;
        t.on_draw(DRAW, b);
    };

    let clear_offscreen: Write = |t, b| {
        bind(t, b, 9);
        t.on_clear(GL_COLOR_BUFFER_BIT, b);
    };

    // (name, writes after the first window sample, final window sample expected)
    let cases: [(&str, &[Write], bool); 10] = [
        ("nothing", &[], false),
        ("draw", &[draw], true),
        ("clear", &[clear], true),
        ("clear then draw", &[clear, draw], true),
        ("depth clear", &[clear_depth], false),
        ("clear buffer", &[clear_buffer], true),
        ("depth clear buffer", &[clear_buffer_depth], false),
        ("offscreen clear", &[clear_offscreen], false),
        ("delete then clear", &[delete_bound_then_clear], true),
        ("delete then draw", &[delete_bound_then_draw], true),
    ];
    // With and without the sample limit reached by offscreen targets.
    for offscreen in [0, 20] {
        for (name, writes, expected) in cases {
            let mut tracer = FrameTracer::default();
            let mut backend = MockGlBackend::default();
            tracer.begin_capture(2, &mut backend);
            bind(&mut tracer, &mut backend, 0);
            tracer.on_draw(DRAW, &mut backend);
            for fbo in 100..100 + offscreen {
                bind(&mut tracer, &mut backend, fbo);
                tracer.on_draw(DRAW, &mut backend);
            }
            bind(&mut tracer, &mut backend, 1);
            bind(&mut tracer, &mut backend, 0);
            for write in writes {
                write(&mut tracer, &mut backend);
            }
            bind(&mut tracer, &mut backend, 1);
            let before = tracer.samples.len();
            tracer.prepare_present_sample(scope, &mut backend);

            let case = format!("{name}, {offscreen} offscreen targets");
            let last = tracer.samples.last().expect("samples");
            // A window image already sampled when it was left is not sampled again.
            let window_samples = tracer.samples.iter().filter(|s| s.fbo == 0).count();
            assert_eq!(window_samples, 1 + usize::from(expected), "{case}");
            if expected {
                assert_eq!(last.fbo, 0, "{case}");
            } else {
                assert_eq!(tracer.samples.len(), before, "{case}");
            }
            assert!(tracer.samples.len() <= MAX_SAMPLES_PER_TRACE, "{case}");
        }
    }
}

#[test]
fn returning_to_the_window_costs_one_sample_at_most() {
    const DRAW: EventKind = EventKind::DrawArrays {
        mode: 4,
        first: 0,
        count: 3,
    };
    let scope = PresentScope { hglrc: 1, hwnd: 2 };
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    tracer.begin_capture(2, &mut backend);
    for _ in 0..40 {
        for fbo in [0, 1] {
            tracer.on_bind_framebuffer(GL_FRAMEBUFFER, fbo, &mut backend);
            backend.snapshot.draw_fbo = fbo;
            tracer.on_draw(DRAW, &mut backend);
        }
    }
    // Clears alone are not worth a sample, except of the presented window.
    for fbo in [2, 3, 0, 2, 3, 0, 2, 3, 0, 1] {
        tracer.on_bind_framebuffer(GL_FRAMEBUFFER, fbo, &mut backend);
        backend.snapshot.draw_fbo = fbo;
        tracer.on_clear(GL_COLOR_BUFFER_BIT, &mut backend);
    }
    tracer.prepare_present_sample(scope, &mut backend);
    let fbos: Vec<u32> = tracer.samples.iter().map(|s| s.fbo).collect();
    assert_eq!(fbos, [0, 1, 0]);
    assert_eq!(tracer.skipped_samples, 0);
}

#[test]
fn display_list_skip_count_uses_driver_framebuffer() {
    // A blit to framebuffer 0 is pending, then the host draws while compiling a
    // list. If that draw also targets 0, one image is missed, otherwise two.
    for (tracked, driver, expected) in [(7, 0, 1), (0, 7, 2), (7, 7, 2), (0, 0, 1)] {
        let mut tracer = FrameTracer::default();
        let mut backend = MockGlBackend::default();
        backend.snapshot.draw_fbo = tracked;
        tracer.begin_capture(1, &mut backend);
        tracer.written_fbos.insert(0);
        tracer.on_draw(
            EventKind::DrawArrays {
                mode: 4,
                first: 0,
                count: 3,
            },
            &mut backend,
        );
        backend.snapshot.draw_fbo = driver;
        backend.compiling_display_list = true;
        tracer.sample_before_present(&mut backend);
        assert_eq!(
            tracer.skipped_samples, expected,
            "tracked={tracked} driver={driver}"
        );
    }
}

#[cfg(windows)]
#[test]
fn window_queries_bind_the_window_and_restore_the_host_fbo() {
    use super::real_gl::query_draw_fbo;
    use std::cell::{Cell, RefCell};

    // (host binding, sampled framebuffer, expected binds)
    for (bound, sampled, expected) in [
        (5, 0, vec![0, 5]), // FBO still bound at the swap: ask about the window.
        (0, 0, vec![]),
        (5, 5, vec![]),
    ] {
        let current = Cell::new(bound);
        let binds = RefCell::new(Vec::new());
        let described = query_draw_fbo(
            sampled,
            bound,
            |fbo| {
                current.set(fbo);
                binds.borrow_mut().push(fbo);
            },
            || current.get(),
        );
        assert_eq!(described, sampled, "bound={bound} sampled={sampled}");
        assert_eq!(current.get(), bound, "bound={bound} sampled={sampled}");
        assert_eq!(*binds.borrow(), expected, "bound={bound} sampled={sampled}");
    }
}

#[test]
fn depth_stats_report_each_position_under_its_own_name() {
    // Five unequal depths, laid out as a 64x48 target would hold them.
    let depth_at = |x, y| match (x, y) {
        (0, 0) => 0.1,
        (63, 0) => 0.2,
        (0, 47) => 0.3,
        (63, 47) => 0.4,
        (32, 24) => 0.9,
        other => panic!("unexpected depth position {other:?}"),
    };
    let stats = compute_depth_stats(&DepthGrid::read(64, 48, depth_at)).expect("finite depths");
    assert_eq!(stats.corners, [0.1, 0.2, 0.3, 0.4]);
    assert_eq!(stats.center, 0.9);
    assert_eq!((stats.min, stats.max, stats.sample_count), (0.1, 0.9, 5));
}

const TEMPORARY: PresentScope = PresentScope {
    hglrc: 0x10,
    hwnd: 0x11,
};
/// Same context as [`TEMPORARY`], so no `wglDeleteContext` ever releases it.
const REPLACEMENT: PresentScope = PresentScope {
    hglrc: 0x10,
    hwnd: 0x22,
};

/// One successful foreground present with the trace key up.
fn present(
    tracer: &mut FrameTracer,
    backend: &mut MockGlBackend,
    scope: PresentScope,
    trace_on_frame: u64,
) -> Option<CompletedTrace> {
    present_with_key(tracer, backend, scope, trace_on_frame, false)
}

fn present_with_key(
    tracer: &mut FrameTracer,
    backend: &mut MockGlBackend,
    scope: PresentScope,
    trace_on_frame: u64,
    hotkey_down: bool,
) -> Option<CompletedTrace> {
    tracer
        .on_present_swap(
            scope,
            true,
            1920,
            1080,
            hotkey_down,
            true,
            trace_on_frame,
            backend,
            CoverageReport::default(),
        )
        .0
}

#[test]
fn hotkey_capture_is_abandoned_when_its_window_is_replaced() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    present_with_key(&mut tracer, &mut backend, TEMPORARY, 0, true);
    assert_eq!(tracer.capturing_scope(), Some(TEMPORARY));

    for _ in 0..400 {
        assert!(present(&mut tracer, &mut backend, REPLACEMENT, 0).is_none());
    }
    assert_eq!(tracer.state(), TracerState::Idle);
    assert_eq!(tracer.scope(), Some(REPLACEMENT));

    // The key works again on the new window, and its GPU timing is its own.
    present_with_key(&mut tracer, &mut backend, REPLACEMENT, 0, true);
    let (done, deferred) = tracer.on_present_swap(
        REPLACEMENT,
        true,
        1920,
        1080,
        false,
        true,
        0,
        &mut backend,
        CoverageReport::default(),
    );
    let done = done.expect("new window is traced");
    assert_eq!(done.hwnd, REPLACEMENT.hwnd);
    assert_eq!(done.capture.number, 2);
    assert_eq!(done.timing.completed_samples, 1);
    assert_eq!(done.timing.missed_samples, 1, "the abandoned capture's");
    assert_eq!(deferred, Vec::new(), "no timing for the abandoned capture");
}

#[test]
fn trace_on_frame_capture_is_retried_when_its_window_is_replaced() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    present(&mut tracer, &mut backend, TEMPORARY, 2);
    assert_eq!(tracer.capturing_scope(), Some(TEMPORARY));

    let done = (0..400)
        .find_map(|_| present(&mut tracer, &mut backend, REPLACEMENT, 2))
        .expect("retry completes on the new window");
    assert_eq!(done.hwnd, REPLACEMENT.hwnd);
    assert_eq!(done.capture.frame, 2);
}

#[test]
fn trace_on_frame_fires_after_a_temporary_first_window() {
    for trace_on_frame in [1, 2, 300] {
        let mut tracer = FrameTracer::default();
        let mut backend = MockGlBackend::default();
        // A failed present attaches the scope without counting a frame.
        tracer.on_present_swap(
            TEMPORARY,
            false,
            640,
            480,
            false,
            true,
            trace_on_frame,
            &mut backend,
            CoverageReport::default(),
        );

        let done = (0..1_000)
            .find_map(|_| present(&mut tracer, &mut backend, REPLACEMENT, trace_on_frame))
            .expect("trace_on_frame fires on the lasting window");
        assert_eq!(done.hwnd, REPLACEMENT.hwnd);
        assert_eq!(done.capture.frame, trace_on_frame);
        assert!(tracer.is_trace_on_frame_fired());
    }
}

#[test]
fn a_window_that_still_presents_keeps_its_capture_scope() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    // The other window presents far more often, but never long enough alone.
    for _ in 0..10 {
        present(&mut tracer, &mut backend, TEMPORARY, 0);
        for _ in 0..200 {
            present(&mut tracer, &mut backend, REPLACEMENT, 0);
        }
    }
    assert_eq!(tracer.scope(), Some(TEMPORARY));
    assert_eq!(tracer.scoped_frame_count(), 10);
}

#[test]
fn scope_adoption_counts_successful_foreign_presents_only_and_is_reported_once() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    let third = PresentScope {
        hglrc: 0x30,
        hwnd: 0x33,
    };
    present_with_key(&mut tracer, &mut backend, TEMPORARY, 0, true);
    // Two other windows add up to one present short of the limit.
    for i in 1..MAX_FOREIGN_PRESENTS {
        let scope = if i % 2 == 0 { REPLACEMENT } else { third };
        present(&mut tracer, &mut backend, scope, 0);
    }
    for _ in 0..10 {
        tracer.on_present_swap(
            REPLACEMENT,
            false,
            1920,
            1080,
            false,
            true,
            0,
            &mut backend,
            CoverageReport::default(),
        );
    }
    assert_eq!(tracer.capturing_scope(), Some(TEMPORARY));
    assert_eq!(tracer.take_scope_adoption(), None);

    present(&mut tracer, &mut backend, REPLACEMENT, 0);
    assert_eq!(tracer.scope(), Some(REPLACEMENT));
    assert_eq!(
        tracer.take_scope_adoption(),
        Some(ScopeAdoption {
            abandoned_capture: true
        })
    );
    present(&mut tracer, &mut backend, REPLACEMENT, 0);
    assert_eq!(tracer.take_scope_adoption(), None);

    // Leaving an idle window is reported without an abandoned capture.
    for _ in 0..MAX_FOREIGN_PRESENTS {
        present(&mut tracer, &mut backend, third, 0);
    }
    assert_eq!(
        tracer.take_scope_adoption(),
        Some(ScopeAdoption {
            abandoned_capture: false
        })
    );
}

#[test]
fn a_completed_trace_on_frame_is_not_repeated_on_another_window() {
    let mut tracer = FrameTracer::default();
    let mut backend = MockGlBackend::default();
    present(&mut tracer, &mut backend, TEMPORARY, 2);
    assert!(present(&mut tracer, &mut backend, TEMPORARY, 2).is_some());
    for _ in 0..MAX_FOREIGN_PRESENTS + 10 {
        assert!(present(&mut tracer, &mut backend, REPLACEMENT, 2).is_none());
    }
    assert_eq!(tracer.state(), TracerState::Idle);
    assert_eq!(tracer.scope(), Some(REPLACEMENT));
}
