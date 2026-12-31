//! Driver probe interface and the host GL state it saves around a readback.

use super::*;

/// Classification of a color attachment's component type for readback eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorComponentType {
    NormalizedOrFloat,
    Integer,
    Unsupported,
}

/// Legacy Compatibility pixel-transfer state (never queried on Core profiles).
#[derive(Debug, Clone, PartialEq)]
pub struct LegacyPixelTransferState {
    pub map_color: i32,
    pub map_stencil: i32,
    pub red_scale: f32,
    pub green_scale: f32,
    pub blue_scale: f32,
    pub alpha_scale: f32,
    pub depth_scale: f32,
    pub red_bias: f32,
    pub green_bias: f32,
    pub blue_bias: f32,
    pub alpha_bias: f32,
    pub depth_bias: f32,
}

impl Default for LegacyPixelTransferState {
    fn default() -> Self {
        Self {
            map_color: 0,
            map_stencil: 0,
            red_scale: 1.0,
            green_scale: 1.0,
            blue_scale: 1.0,
            alpha_scale: 1.0,
            depth_scale: 1.0,
            red_bias: 0.0,
            green_bias: 0.0,
            blue_bias: 0.0,
            alpha_bias: 0.0,
            depth_bias: 0.0,
        }
    }
}

/// Saved pixel-pack, PBO, read-clamp, and optional Compatibility pixel-transfer state.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadbackState {
    pub read_fbo: u32,
    pub read_buffer: u32,
    pub pixel_pack_buffer: u32,
    pub pack_alignment: i32,
    pub pack_row_length: i32,
    pub pack_image_height: i32,
    pub pack_skip_pixels: i32,
    pub pack_skip_rows: i32,
    pub pack_skip_images: i32,
    pub pack_swap_bytes: i32,
    pub pack_lsb_first: i32,
    pub clamp_read_color: i32,
    pub legacy_pixel_transfer: Option<LegacyPixelTransferState>,
}

impl Default for ReadbackState {
    fn default() -> Self {
        Self {
            read_fbo: 0,
            read_buffer: GL_BACK,
            pixel_pack_buffer: 0,
            pack_alignment: 4,
            pack_row_length: 0,
            pack_image_height: 0,
            pack_skip_pixels: 0,
            pack_skip_rows: 0,
            pack_skip_images: 0,
            pack_swap_bytes: 0,
            pack_lsb_first: 0,
            clamp_read_color: 0,
            legacy_pixel_transfer: None,
        }
    }
}

/// Saved state neutralized during a diagnostic MSAA color resolve.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MsaaResolveState {
    pub draw_fbo: u32,
    pub scissor_test_0: bool,
    pub framebuffer_srgb: bool,
    pub texture_2d: u32,
    pub pixel_unpack_buffer: u32,
    pub unpack_alignment: i32,
    pub unpack_row_length: i32,
    pub unpack_skip_pixels: i32,
    pub unpack_skip_rows: i32,
}

/// Abstract GL probe backend allowing deterministic proxy-logic unit tests.
pub trait GlProbeBackend {
    fn supports_query_buffer_object(&mut self) -> bool;
    fn is_conditional_render_active(&self) -> bool {
        false
    }
    fn is_compiling_display_list(&mut self) -> bool {
        false
    }
    fn snapshot_state(&mut self) -> GlStateSnapshot;
    fn query_sample_buffers(&mut self, fbo: u32) -> (i32, i32);
    fn save_and_bind_read_fbo(&mut self, _fbo: u32) -> Option<u32> {
        None
    }
    fn restore_read_fbo(&mut self, _prev: u32) {}
    fn is_read_framebuffer_complete(&mut self, _fbo: u32) -> bool {
        true
    }
    fn query_color_encoding(&mut self, fbo: u32) -> u32;
    fn query_color_component_type(&mut self, _fbo: u32) -> ColorComponentType {
        ColorComponentType::NormalizedOrFloat
    }
    fn query_attachment(&mut self, fbo: u32, attachment: u32) -> AttachmentInfo;
    fn save_readback_state(&mut self) -> ReadbackState;
    fn neutralize_readback_state(&mut self, target_fbo: u32, force_read_buffer: bool);
    fn restore_readback_state(&mut self, state: &ReadbackState);
    fn save_msaa_resolve_state(&mut self) -> MsaaResolveState;
    fn neutralize_msaa_resolve_state(&mut self);
    fn restore_msaa_resolve_state(&mut self, state: &MsaaResolveState);
    fn ensure_msaa_resolve_target(&mut self, width: i32, height: i32, internal_format: u32) -> u32;
    fn blit_resolve_color(&mut self, src_fbo: u32, dst_fbo: u32, width: i32, height: i32) -> bool;
    fn read_color_grid_rgba(&mut self, width: i32, height: i32) -> Option<Vec<f32>>;
    fn read_depth_grid(&mut self, width: i32, height: i32) -> Option<DepthGrid>;
    fn introspect_program(&mut self, program: u32) -> Option<ProgramInfo>;
    fn save_query_buffer_binding(&mut self) -> u32;
    fn set_query_buffer_binding(&mut self, buffer: u32);
    fn begin_timestamp_span(&mut self, _capture: CaptureId) {}
    fn end_timestamp_span(&mut self) {}
    fn poll_pending_timestamps(&mut self, _increment_age: bool) -> Vec<DeferredTimingRecord> {
        Vec::new()
    }
    fn timestamp_summary(&self) -> TimestampSummary {
        TimestampSummary::default()
    }
    fn emit_timestamp_pair(&mut self, _slot: usize) -> Option<(u32, u32)> {
        None
    }
    fn poll_timestamp_pair(&mut self, _begin_q: u32, _end_q: u32) -> Option<u64> {
        None
    }
}
