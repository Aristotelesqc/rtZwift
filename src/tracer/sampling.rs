//! Render-target sampling: eligibility, MSAA resolve, readback, and `BeforePresent`.

use super::*;

/// Computes empirical luminance/channel statistics from RGBA float samples.
pub fn compute_color_stats(rgba: &[f32]) -> Option<ColorStats> {
    if rgba.len() < 4 {
        return None;
    }
    let mut vals = Vec::with_capacity(rgba.len() / 4);
    let mut above_one = 0usize;
    for px in rgba.as_chunks::<4>().0 {
        let m = px[0].max(px[1]).max(px[2]);
        if !m.is_finite() {
            continue;
        }
        if m > 1.0 {
            above_one += 1;
        }
        vals.push(m);
    }
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    let pct = |num: usize, den: usize| -> usize { ((num * (n - 1)) / den).min(n - 1) };
    Some(ColorStats {
        sample_count: n,
        min: vals[0],
        p50: vals[pct(1, 2)],
        p99: vals[pct(99, 100)],
        max: vals[n - 1],
        pct_above_one: (above_one as f32 * 100.0) / (n as f32),
    })
}

/// Computes empirical depth summary from the corner and center depth samples.
pub fn compute_depth_stats(grid: &DepthGrid) -> Option<DepthStats> {
    let [a, b, c, d] = grid.corners;
    let depths = [a, b, c, d, grid.center];
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for d in depths {
        if d.is_finite() {
            min = min.min(d);
            max = max.max(d);
        }
    }
    if !min.is_finite() {
        return None;
    }
    Some(DepthStats {
        sample_count: depths.len(),
        min,
        max,
        center: grid.center,
        corners: grid.corners,
    })
}

impl FrameTracer {
    /// Samples `BeforePresent` and closes the GPU timestamp span before the host
    /// swaps double buffers so backbuffer contents are still valid when read.
    pub fn prepare_present_sample<B: GlProbeBackend>(
        &mut self,
        scope: PresentScope,
        backend: &mut B,
    ) {
        if self.state != TracerState::Capturing {
            return;
        }
        if let Some(tracked) = self.scope {
            if tracked != scope {
                return;
            }
        }
        self.sample_before_present(backend);
        backend.end_timestamp_span();
    }

    pub(super) fn sample_before_present<B: GlProbeBackend>(&mut self, backend: &mut B) {
        let default_pending =
            self.written_fbos.remove(&0) | std::mem::take(&mut self.window_cleared);
        let draw_pending = std::mem::take(&mut self.fbo_has_draws);
        if !default_pending && !draw_pending {
            return;
        }
        let snap = backend.snapshot_state();
        if draw_pending {
            self.current_draw_fbo = snap.draw_fbo;
        }
        if backend.is_compiling_display_list() {
            let skipped = u32::from(default_pending)
                + u32::from(draw_pending && (!default_pending || self.current_draw_fbo != 0));
            self.skipped_samples = self.skipped_samples.saturating_add(skipped);
            return;
        }
        // The pending named blit writes the image that will be presented.
        // Give it the reserved slot before sampling a distinct draw target.
        if default_pending {
            self.sample_target_with_snapshot(0, SampleReason::BeforePresent, &snap, backend);
        }
        if draw_pending && (!default_pending || snap.draw_fbo != 0) {
            self.sample_target_with_snapshot(
                snap.draw_fbo,
                SampleReason::BeforePresent,
                &snap,
                backend,
            );
        }
    }

    /// Samples empirical color & depth statistics on the active draw FBO before
    /// the host switches away from it, clears it, blits from it, or presents.
    pub fn sample_target<B: GlProbeBackend>(&mut self, reason: SampleReason, backend: &mut B) {
        let limit = if reason == SampleReason::BeforePresent {
            MAX_SAMPLES_PER_TRACE
        } else {
            MAX_SAMPLES_PER_TRACE - 1
        };
        // Ask the driver first: deleting the bound FBO rebinds 0 without a hooked call.
        let snap = backend.snapshot_state();
        self.current_draw_fbo = snap.draw_fbo;
        let compiling = backend.is_compiling_display_list();
        if self.samples.len() >= limit || compiling {
            if !compiling && snap.draw_fbo == 0 {
                // Framebuffer 0 may still be presented: keep it for the reserved slot.
                self.written_fbos.insert(0);
                if reason == SampleReason::BeforeFboSwitch {
                    // Its content is intact, so it is only postponed, not skipped.
                    return;
                }
            }
            self.skipped_samples = self.skipped_samples.saturating_add(1);
            return;
        }
        self.sample_target_with_snapshot(snap.draw_fbo, reason, &snap, backend);
    }

    fn sample_target_with_snapshot<B: GlProbeBackend>(
        &mut self,
        fbo: u32,
        reason: SampleReason,
        snap: &GlStateSnapshot,
        backend: &mut B,
    ) {
        if self.samples.len() >= MAX_SAMPLES_PER_TRACE {
            self.skipped_samples = self.skipped_samples.saturating_add(1);
            return;
        }
        if !self.sampled_fbos.insert(fbo) && reason != SampleReason::BeforePresent {
            if fbo == 0 {
                // The window was written again since its sample: what is presented
                // must still be sampled.
                self.written_fbos.insert(0);
            }
            return;
        }
        if fbo == 0 {
            self.written_fbos.remove(&0);
            self.window_cleared = false;
        }

        let saved_read_fbo = backend.save_and_bind_read_fbo(fbo);
        if !backend.is_read_framebuffer_complete(fbo) {
            if let Some(prev) = saved_read_fbo {
                backend.restore_read_fbo(prev);
            }
            let empty = AttachmentInfo {
                object_type: AttachmentObjectType::None,
                name: 0,
                width: 0,
                height: 0,
                internal_format: 0,
                samples: 0,
            };
            self.samples.push(TargetSample {
                seq: self.seq,
                reason,
                fbo,
                width: 0,
                height: 0,
                sample_buffers: 0,
                samples: 0,
                framebuffer_srgb: snap.framebuffer_srgb,
                color_encoding: 0,
                color_attachment: empty.clone(),
                depth_attachment: empty,
                color_stats: None,
                depth_stats: None,
                note: Some("skipped_incomplete_framebuffer"),
            });
            return;
        }

        let (sample_buffers, samples) = backend.query_sample_buffers(fbo);
        let color_att = backend.query_attachment(fbo, GL_COLOR_ATTACHMENT0);
        let depth_att = backend.query_attachment(fbo, GL_DEPTH_ATTACHMENT);
        let color_encoding = if color_att.object_type != AttachmentObjectType::None {
            backend.query_color_encoding(fbo)
        } else {
            0
        };
        // ADR 0002 §4: size non-zero FBO operations strictly from queried attachment bounds,
        // never from viewport/window size. For fbo == 0, clamp viewport to window size.
        let (w, h) = if fbo != 0 {
            if color_att.width > 0 && color_att.height > 0 {
                (color_att.width, color_att.height)
            } else if depth_att.width > 0 && depth_att.height > 0 {
                (depth_att.width, depth_att.height)
            } else {
                (0, 0)
            }
        } else {
            let vw = snap.viewport[2];
            let vh = snap.viewport[3];
            let cw = if self.window_width > 0 {
                vw.min(self.window_width)
            } else {
                vw
            };
            let ch = if self.window_height > 0 {
                vh.min(self.window_height)
            } else {
                vh
            };
            (cw, ch)
        };

        let mut color_stats = None;
        let mut depth_stats = None;
        let mut note = None;

        let has_color = color_att.object_type != AttachmentObjectType::None;
        let color_comp = if has_color {
            backend.query_color_component_type(fbo)
        } else {
            ColorComponentType::Unsupported
        };

        if w <= 0 || h <= 0 {
            note = Some("skipped_empty_dimensions");
        } else if sample_buffers > 0 {
            // ADR 0002 §4 + A1/A6: never call glReadPixels or allocate/blit resolve_fbo
            // unless there is an eligible normalized/float color attachment.
            if !has_color {
                note = Some("msaa_no_color_attachment; msaa_depth_unavailable");
            } else if color_comp == ColorComponentType::Integer {
                note = Some("skipped_integer_color_attachment");
            } else if color_comp != ColorComponentType::NormalizedOrFloat {
                note = Some("skipped_unsupported_color_component_type");
            } else if self.conditional_render_active || backend.is_conditional_render_active() {
                note = Some("msaa_resolve_skipped_conditional_render_active");
            } else {
                let resolve_state = backend.save_msaa_resolve_state();
                backend.neutralize_msaa_resolve_state();
                let fmt = if color_att.internal_format != 0 {
                    color_att.internal_format
                } else {
                    GL_RGBA16F
                };
                let dst_fbo = backend.ensure_msaa_resolve_target(w, h, fmt);
                let ok = dst_fbo != 0 && backend.blit_resolve_color(fbo, dst_fbo, w, h);
                if ok {
                    let rb_state = backend.save_readback_state();
                    backend.neutralize_readback_state(dst_fbo, true);
                    color_stats = backend
                        .read_color_grid_rgba(w, h)
                        .and_then(|v| compute_color_stats(&v));
                    backend.restore_readback_state(&rb_state);
                    note = Some("msaa_color_resolved; msaa_depth_unavailable");
                } else {
                    note = Some("msaa_resolve_failed; depth_unavailable");
                }
                backend.restore_msaa_resolve_state(&resolve_state);
            }
        } else {
            let can_read_color = has_color && color_comp == ColorComponentType::NormalizedOrFloat;
            let can_read_depth = depth_att.object_type != AttachmentObjectType::None;
            if can_read_color || can_read_depth {
                let rb_state = backend.save_readback_state();
                backend.neutralize_readback_state(fbo, can_read_color);
                if can_read_color {
                    color_stats = backend
                        .read_color_grid_rgba(w, h)
                        .and_then(|v| compute_color_stats(&v));
                }
                if can_read_depth {
                    depth_stats = backend
                        .read_depth_grid(w, h)
                        .and_then(|v| compute_depth_stats(&v));
                }
                backend.restore_readback_state(&rb_state);
            }
            if has_color && color_comp == ColorComponentType::Integer {
                note = Some("skipped_integer_color_attachment");
            } else if has_color && color_comp == ColorComponentType::Unsupported {
                note = Some("skipped_unsupported_color_component_type");
            }
        }

        if let Some(prev) = saved_read_fbo {
            backend.restore_read_fbo(prev);
        }

        self.samples.push(TargetSample {
            seq: self.seq,
            reason,
            fbo,
            width: w,
            height: h,
            sample_buffers,
            samples,
            framebuffer_srgb: snap.framebuffer_srgb,
            color_encoding,
            color_attachment: color_att,
            depth_attachment: depth_att,
            color_stats,
            depth_stats,
            note,
        });
    }
}
