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

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::collections::HashSet;

use crate::trace_writer::DeferredTimingRecord;

pub const TRACE_EVENT_CAPACITY: usize = 32_768;
pub const COLLAPSE_THRESHOLD_NUM: usize = 3;
pub const COLLAPSE_THRESHOLD_DEN: usize = 4;
pub const TIMESTAMP_RING_DEPTH: usize = 4;
pub const MAX_PENDING_TIMESTAMP_AGE: u32 = 64;
pub const MAX_SAMPLES_PER_TRACE: usize = 16;
pub const MAX_PROGRAMS_PER_TRACE: usize = 16;
const MAX_UNIFORM_BLOCK_NAME_LEN: usize = 128;
pub const MAX_UNIFORM_BLOCKS_PER_PROGRAM: i32 = 32;

/// Global count of unresolved deferred `GL_TIMESTAMP` pairs across all contexts.
/// Keeps `Idle` swaps zero-cost when `0`.
static PENDING_TIMINGS_COUNT: AtomicUsize = AtomicUsize::new(0);

#[inline]
pub fn pending_timings_count() -> usize {
    PENDING_TIMINGS_COUNT.load(Ordering::Acquire)
}

#[inline]
fn add_pending_timings(n: usize) {
    if n > 0 {
        PENDING_TIMINGS_COUNT.fetch_add(n, Ordering::Release);
    }
}

#[inline]
fn sub_pending_timings(n: usize) {
    if n == 0 {
        return;
    }
    let _ = PENDING_TIMINGS_COUNT.try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
        Some(cur.saturating_sub(n))
    });
}

// Common OpenGL constants used by tracer snapshots and readback hygiene.
pub const GL_FALSE: u8 = 0;
pub const GL_TRUE: u8 = 1;
pub const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;
pub const GL_DEPTH_BUFFER_BIT: u32 = 0x0000_0100;
pub const GL_STENCIL_BUFFER_BIT: u32 = 0x0000_0400;
pub const GL_NEAREST: u32 = 0x2600;
pub const GL_INT: u32 = 0x1404;
pub const GL_UNSIGNED_INT: u32 = 0x1405;
pub const GL_FLOAT: u32 = 0x1406;
pub const GL_UNSIGNED_NORMALIZED: u32 = 0x8C17;
pub const GL_SIGNED_NORMALIZED: u32 = 0x8F9C;
pub const GL_FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE: u32 = 0x8211;
pub const GL_FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL: u32 = 0x8CD2;
pub const GL_CONTEXT_PROFILE_MASK: u32 = 0x9126;
pub const GL_CONTEXT_CORE_PROFILE_BIT: i32 = 0x0000_0001;
pub const GL_CONTEXT_FLAGS: u32 = 0x821E;
pub const GL_CONTEXT_FLAG_FORWARD_COMPATIBLE_BIT: i32 = 0x0000_0001;
pub const GL_LIST_INDEX: u32 = 0x0B33;
pub const GL_RGBA: u32 = 0x1908;
pub const GL_DEPTH_COMPONENT: u32 = 0x1902;
pub const GL_RGBA16F: u32 = 0x881A;
pub const GL_TEXTURE_2D: u32 = 0x0DE1;
pub const GL_TEXTURE_2D_MULTISAMPLE: u32 = 0x9100;
pub const GL_FRAMEBUFFER: u32 = 0x8D40;
pub const GL_READ_FRAMEBUFFER: u32 = 0x8CA8;
pub const GL_DRAW_FRAMEBUFFER: u32 = 0x8CA9;
pub const GL_READ_FRAMEBUFFER_BINDING: u32 = 0x8CAA;
pub const GL_DRAW_FRAMEBUFFER_BINDING: u32 = 0x8CA6;
pub const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub const GL_DEPTH_ATTACHMENT: u32 = 0x8D00;
pub const GL_STENCIL_ATTACHMENT: u32 = 0x8D20;
pub const GL_DEPTH_STENCIL_ATTACHMENT: u32 = 0x821A;
pub const GL_FRONT_LEFT: u32 = 0x0400;
pub const GL_BACK_LEFT: u32 = 0x0402;
pub const GL_FRONT: u32 = 0x0404;
pub const GL_BACK: u32 = 0x0405;
pub const GL_DOUBLEBUFFER: u32 = 0x0C32;
pub const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub const GL_DEPTH: u32 = 0x1801;
pub const GL_DEPTH_BITS: u32 = 0x0D56;
pub const GL_VIEWPORT: u32 = 0x0BA2;
pub const GL_SCISSOR_BOX: u32 = 0x0C10;
pub const GL_SCISSOR_TEST: u32 = 0x0C11;
pub const GL_DEPTH_TEST: u32 = 0x0B71;
pub const GL_DEPTH_WRITEMASK: u32 = 0x0B72;
pub const GL_DEPTH_FUNC: u32 = 0x0B74;
pub const GL_DEPTH_RANGE: u32 = 0x0B70;
pub const GL_DEPTH_CLEAR_VALUE: u32 = 0x0B73;
pub const GL_STENCIL_TEST: u32 = 0x0B90;
pub const GL_BLEND: u32 = 0x0BE2;
pub const GL_FRAMEBUFFER_SRGB: u32 = 0x8DB9;
pub const GL_POLYGON_MODE: u32 = 0x0B40;
pub const GL_CURRENT_PROGRAM: u32 = 0x8B8D;
pub const GL_VERTEX_ARRAY_BINDING: u32 = 0x85B5;
pub const GL_CLIP_ORIGIN: u32 = 0x935C;
pub const GL_CLIP_DEPTH_MODE: u32 = 0x935D;
pub const GL_READ_BUFFER: u32 = 0x0C02;
pub const GL_SAMPLE_BUFFERS: u32 = 0x80A8;
pub const GL_SAMPLES: u32 = 0x80A9;
pub const GL_TEXTURE_BINDING_2D: u32 = 0x8069;
pub const GL_PIXEL_PACK_BUFFER_BINDING: u32 = 0x88ED;
pub const GL_PIXEL_UNPACK_BUFFER_BINDING: u32 = 0x88EF;
pub const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
pub const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;
pub const GL_PACK_SWAP_BYTES: u32 = 0x0D00;
pub const GL_PACK_LSB_FIRST: u32 = 0x0D01;
pub const GL_PACK_ROW_LENGTH: u32 = 0x0D02;
pub const GL_PACK_SKIP_ROWS: u32 = 0x0D03;
pub const GL_PACK_SKIP_PIXELS: u32 = 0x0D04;
pub const GL_PACK_ALIGNMENT: u32 = 0x0D05;
pub const GL_PACK_SKIP_IMAGES: u32 = 0x806B;
pub const GL_PACK_IMAGE_HEIGHT: u32 = 0x806C;
pub const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub const GL_UNPACK_ROW_LENGTH: u32 = 0x0CF2;
pub const GL_UNPACK_SKIP_PIXELS: u32 = 0x0CF4;
pub const GL_UNPACK_SKIP_ROWS: u32 = 0x0CF3;
pub const GL_CLAMP_READ_COLOR: u32 = 0x891C;
pub const GL_MAP_COLOR: u32 = 0x0D10;
pub const GL_MAP_STENCIL: u32 = 0x0D11;
pub const GL_RED_SCALE: u32 = 0x0D14;
pub const GL_RED_BIAS: u32 = 0x0D15;
pub const GL_GREEN_SCALE: u32 = 0x0D18;
pub const GL_GREEN_BIAS: u32 = 0x0D19;
pub const GL_BLUE_SCALE: u32 = 0x0D1A;
pub const GL_BLUE_BIAS: u32 = 0x0D1B;
pub const GL_ALPHA_SCALE: u32 = 0x0D1C;
pub const GL_ALPHA_BIAS: u32 = 0x0D1D;
pub const GL_DEPTH_SCALE: u32 = 0x0D1E;
pub const GL_DEPTH_BIAS: u32 = 0x0D1F;
pub const GL_QUERY_BUFFER: u32 = 0x9192;
pub const GL_QUERY_BUFFER_BINDING: u32 = 0x9193;
pub const GL_TIMESTAMP: u32 = 0x8E28;
pub const GL_QUERY_RESULT: u32 = 0x8866;
pub const GL_QUERY_RESULT_AVAILABLE: u32 = 0x8867;
pub const GL_FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: u32 = 0x8CD0;
pub const GL_FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: u32 = 0x8CD1;
pub const GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING: u32 = 0x8210;
pub const GL_TEXTURE: u32 = 0x1702;
pub const GL_RENDERBUFFER: u32 = 0x8D41;
pub const GL_RENDERBUFFER_BINDING: u32 = 0x8CA7;
pub const GL_TEXTURE_WIDTH: u32 = 0x1000;
pub const GL_TEXTURE_HEIGHT: u32 = 0x1001;
pub const GL_TEXTURE_INTERNAL_FORMAT: u32 = 0x1003;
pub const GL_TEXTURE_SAMPLES: u32 = 0x9106;
pub const GL_RENDERBUFFER_WIDTH: u32 = 0x8D42;
pub const GL_RENDERBUFFER_HEIGHT: u32 = 0x8D43;
pub const GL_RENDERBUFFER_INTERNAL_FORMAT: u32 = 0x8D44;
pub const GL_RENDERBUFFER_SAMPLES: u32 = 0x8CAB;
pub const GL_ACTIVE_UNIFORMS: u32 = 0x8B86;
pub const GL_ACTIVE_UNIFORM_BLOCKS: u32 = 0x8A36;
pub const GL_VERSION: u32 = 0x1F02;
pub const GL_EXTENSIONS: u32 = 0x1F03;
pub const GL_NUM_EXTENSIONS: u32 = 0x821D;
pub const GL_MAJOR_VERSION: u32 = 0x821B;
pub const GL_MINOR_VERSION: u32 = 0x821C;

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

/// Snapshot captured immediately when entering `Capturing` (mid-ride safety).
#[derive(Debug, Clone, PartialEq)]
pub struct GlStateSnapshot {
    pub draw_fbo: u32,
    pub read_fbo: u32,
    pub viewport: [i32; 4],
    pub scissor: [i32; 4],
    pub scissor_test: bool,
    pub depth_test: bool,
    pub depth_mask: bool,
    pub depth_func: u32,
    pub depth_range: [f64; 2],
    pub clear_depth: f64,
    pub stencil_test: bool,
    pub blend: bool,
    pub framebuffer_srgb: bool,
    pub polygon_mode: u32,
    pub program: u32,
    pub vao: u32,
    pub clip_origin: u32,
    pub clip_depth_mode: u32,
}

impl Default for GlStateSnapshot {
    fn default() -> Self {
        Self {
            draw_fbo: 0,
            read_fbo: 0,
            viewport: [0, 0, 0, 0],
            scissor: [0, 0, 0, 0],
            scissor_test: false,
            depth_test: false,
            depth_mask: true,
            depth_func: 0x0201,
            depth_range: [0.0, 1.0],
            clear_depth: 1.0,
            stencil_test: false,
            blend: false,
            framebuffer_srgb: false,
            polygon_mode: 0x1B02,
            program: 0,
            vao: 0,
            clip_origin: 0,
            clip_depth_mode: 0,
        }
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentObjectType {
    None,
    Texture2D,
    Texture2DMultisample,
    Renderbuffer,
    DefaultFramebuffer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub object_type: AttachmentObjectType,
    pub name: u32,
    pub width: i32,
    pub height: i32,
    pub internal_format: u32,
    pub samples: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorStats {
    pub sample_count: usize,
    pub min: f32,
    pub p50: f32,
    pub p99: f32,
    pub max: f32,
    pub pct_above_one: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DepthStats {
    pub sample_count: usize,
    pub min: f32,
    pub max: f32,
    pub center: f32,
    pub corners: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleReason {
    BeforeFboSwitch,
    BeforeClear,
    BeforeBlit,
    BeforePresent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetSample {
    pub seq: u64,
    pub reason: SampleReason,
    pub fbo: u32,
    pub width: i32,
    pub height: i32,
    pub sample_buffers: i32,
    pub samples: i32,
    pub framebuffer_srgb: bool,
    pub color_encoding: u32,
    pub color_attachment: AttachmentInfo,
    pub depth_attachment: AttachmentInfo,
    pub color_stats: Option<ColorStats>,
    pub depth_stats: Option<DepthStats>,
    pub note: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramInfo {
    pub program: u32,
    pub uniform_count: i32,
    pub candidates: Vec<String>,
    pub uniform_block_count: i32,
    pub uniform_blocks: Vec<String>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageReport {
    pub unhooked_gl11: Vec<String>,
    pub unwrapped_wgl_procs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimestampSummary {
    pub completed_samples: u64,
    pub missed_samples: u64,
    pub last_duration_ns: Option<u64>,
    pub query_buffer_object_supported: bool,
}

#[derive(Debug, Clone)]
pub struct CompletedTrace {
    pub frame: u64,
    pub hglrc: usize,
    pub hwnd: usize,
    pub window_width: i32,
    pub window_height: i32,
    pub truncated: bool,
    pub dropped_count: u64,
    pub dropped_seq_range: Option<(u64, u64)>,
    pub initial_snapshot: Option<GlStateSnapshot>,
    pub events: Vec<TraceEvent>,
    pub samples: Vec<TargetSample>,
    pub skipped_samples: u32,
    pub programs: Vec<ProgramInfo>,
    pub timing: TimestampSummary,
    pub coverage: CoverageReport,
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
    fn read_depth_grid(&mut self, width: i32, height: i32) -> Option<Vec<f32>>;
    fn introspect_program(&mut self, program: u32) -> Option<ProgramInfo>;
    fn save_query_buffer_binding(&mut self) -> u32;
    fn set_query_buffer_binding(&mut self, buffer: u32);
    fn begin_timestamp_span(&mut self, _frame: u64) {}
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

/// Computes empirical depth summary from a grid of depth samples.
pub fn compute_depth_stats(depths: &[f32]) -> Option<DepthStats> {
    if depths.is_empty() {
        return None;
    }
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for &d in depths {
        if d.is_finite() {
            min = min.min(d);
            max = max.max(d);
        }
    }
    if !min.is_finite() {
        return None;
    }
    let n = depths.len();
    let center = depths[n / 2];
    let corners = if n >= 4 {
        [depths[0], depths[1], depths[2], depths[3]]
    } else {
        [depths[0]; 4]
    };
    Some(DepthStats {
        sample_count: n,
        min,
        max,
        center,
        corners,
    })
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
    Active { frame: u64 },
    Pending { frame: u64, age: u32 },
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
    pub fn begin_span<E>(&mut self, frame: u64, qbo_supported: bool, emit_begin: E)
    where
        E: FnOnce(usize) -> Option<(u32, u32)>,
    {
        if self
            .slot_states
            .iter()
            .any(|s| matches!(s, QuerySlotState::Active { .. }))
        {
            return;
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
            self.slot_states[slot] = QuerySlotState::Active { frame };
        }
    }

    /// Closes the currently active timestamp span and marks it `Pending`.
    /// Returns `true` if a slot transitioned from `Active` to `Pending`.
    pub fn end_span<E>(&mut self, emit_end: E) -> bool
    where
        E: FnOnce(u32),
    {
        let Some((slot, frame)) = self
            .slot_states
            .iter()
            .enumerate()
            .find_map(|(i, s)| match s {
                QuerySlotState::Active { frame } => Some((i, *frame)),
                _ => None,
            })
        else {
            return false;
        };
        if let Some((_, end_q)) = self.slot_queries[slot] {
            emit_end(end_q);
            self.slot_states[slot] = QuerySlotState::Pending { frame, age: 0 };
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
            let QuerySlotState::Pending { frame, age } = self.slot_states[i] else {
                continue;
            };
            let Some((begin_q, end_q)) = self.slot_queries[i] else {
                self.slot_states[i] = QuerySlotState::Free;
                resolved.push(DeferredTimingRecord {
                    frame,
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
                    frame,
                    duration_ns: Some(ns),
                    status: "ready",
                });
            } else if increment_age {
                let next_age = age.saturating_add(1);
                if next_age >= MAX_PENDING_TIMESTAMP_AGE {
                    self.slot_states[i] = QuerySlotState::Free;
                    self.missed_samples += 1;
                    resolved.push(DeferredTimingRecord {
                        frame,
                        duration_ns: None,
                        status: "timeout_unavailable",
                    });
                } else {
                    self.slot_states[i] = QuerySlotState::Pending {
                        frame,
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
                QuerySlotState::Active { frame } => {
                    self.slot_states[i] = QuerySlotState::Free;
                    self.missed_samples += 1;
                    out.push(DeferredTimingRecord {
                        frame,
                        duration_ns: None,
                        status: "context_deleted_unavailable",
                    });
                }
                QuerySlotState::Pending { frame, .. } => {
                    self.slot_states[i] = QuerySlotState::Free;
                    pending_drained += 1;
                    let maybe_ns = self.slot_queries[i]
                        .and_then(|(b, e)| poll_opt.as_deref_mut().and_then(|p| p(b, e)));
                    if let Some(ns) = maybe_ns {
                        self.completed_samples += 1;
                        self.last_duration_ns = Some(ns);
                        out.push(DeferredTimingRecord {
                            frame,
                            duration_ns: Some(ns),
                            status: "ready_at_teardown",
                        });
                    } else {
                        self.missed_samples += 1;
                        out.push(DeferredTimingRecord {
                            frame,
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

fn sanitize_bounded_string(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    for c in raw.chars() {
        let mapped = if c == '\r' || c == '\n' || c.is_control() {
            ' '
        } else {
            c
        };
        if out.len() + mapped.len_utf8() > max_bytes {
            break;
        }
        out.push(mapped);
    }
    out
}

/// Core one-shot frame tracer state machine and binary event recorder.
pub struct FrameTracer {
    state: TracerState,
    scope: Option<PresentScope>,
    scope_mismatch_logged: bool,
    scope_mismatch_warning_pending: bool,
    scoped_frame_count: u64,
    hotkey_was_down: bool,
    trace_on_frame_fired: bool,
    capturing_from_trace_on_frame: bool,
    capturing_frame: u64,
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
    written_fbos: HashSet<u32>,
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
            scoped_frame_count: 0,
            hotkey_was_down: false,
            trace_on_frame_fired: false,
            capturing_from_trace_on_frame: false,
            capturing_frame: 0,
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
        if self.state == TracerState::Capturing && self.capturing_from_trace_on_frame {
            self.trace_on_frame_fired = false;
        }
        self.capturing_from_trace_on_frame = false;
        self.scope = None;
        self.scope_mismatch_logged = false;
        self.scope_mismatch_warning_pending = false;
        self.scoped_frame_count = 0;
        self.state = TracerState::Idle;
        self.events.clear();
        self.samples.clear();
        self.skipped_samples = 0;
        self.sampled_fbos.clear();
        self.written_fbos.clear();
        self.programs.clear();
        self.inspected_programs.clear();
        self.initial_snapshot = None;
        self.fbo_has_draws = false;
        self.state_dirty = false;
        self.last_draw_key = None;
        self.has_uncollapsed_low_occupancy_draws = false;
        true
    }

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

    fn sample_before_present<B: GlProbeBackend>(&mut self, backend: &mut B) {
        let default_pending = self.written_fbos.remove(&0);
        let draw_pending = std::mem::take(&mut self.fbo_has_draws);
        if !default_pending && !draw_pending {
            return;
        }
        if backend.is_compiling_display_list() {
            let skipped = u32::from(default_pending)
                + u32::from(draw_pending && (!default_pending || self.current_draw_fbo != 0));
            self.skipped_samples = self.skipped_samples.saturating_add(skipped);
            return;
        }
        let snap = backend.snapshot_state();
        if draw_pending {
            self.current_draw_fbo = snap.draw_fbo;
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

    /// Evaluates rising-edge foreground hotkey and `trace_on_frame` trigger on
    /// a presenting `(hglrc, hwnd)` swap using the scope-local frame counter.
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
            if successful && rising_hotkey && self.state == TracerState::Idle {
                self.scope = Some(scope);
                self.scoped_frame_count = 0;
                self.window_width = 0;
                self.window_height = 0;
                self.scope_mismatch_logged = false;
                self.scope_mismatch_warning_pending = false;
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
                    .filter(|r| r.frame != 1)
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
                let cur_frame = self.capturing_frame;
                let deferred = resolved
                    .into_iter()
                    .filter(|r| r.frame != cur_frame)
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
        self.capturing_frame = frame;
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
        self.programs.clear();
        self.inspected_programs.clear();
        self.fbo_has_draws = false;
        self.state_dirty = false;
        self.last_draw_key = None;
        self.has_uncollapsed_low_occupancy_draws = false;
        self.capturing_from_trace_on_frame = false;

        backend.begin_timestamp_span(frame);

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
            frame: self.capturing_frame,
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

    fn record_drop(&mut self, seq: u64, count: u64) {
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
        if affects_draw && fbo != self.current_draw_fbo && self.fbo_has_draws {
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
        // Cleared targets may be reused (ping-pong / multi-pass), so allow resampling.
        self.sampled_fbos.remove(&self.current_draw_fbo);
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
        self.sampled_fbos.remove(&self.current_draw_fbo);
        self.record_event(EventKind::ClearBuffer { buffer, drawbuffer });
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

    /// Samples empirical color & depth statistics on the active draw FBO before
    /// the host switches away from it, clears it, blits from it, or presents.
    pub fn sample_target<B: GlProbeBackend>(&mut self, reason: SampleReason, backend: &mut B) {
        let limit = if reason == SampleReason::BeforePresent {
            MAX_SAMPLES_PER_TRACE
        } else {
            MAX_SAMPLES_PER_TRACE - 1
        };
        if self.samples.len() >= limit || backend.is_compiling_display_list() {
            self.skipped_samples = self.skipped_samples.saturating_add(1);
            return;
        }
        let snap = backend.snapshot_state();
        self.current_draw_fbo = snap.draw_fbo;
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
            return;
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

/// Permanently disables tracing/proof work for the session after a panic.
static TRACING_DISABLED_BY_PANIC: AtomicBool = AtomicBool::new(false);

pub fn disable_tracing_after_panic() {
    TRACING_DISABLED_BY_PANIC.store(true, Ordering::Release);
}

pub fn is_tracing_disabled_by_panic() -> bool {
    TRACING_DISABLED_BY_PANIC.load(Ordering::Acquire)
}

#[cfg(windows)]
pub mod real_gl {
    use super::*;
    use core::ffi::c_void;
    use std::ffi::CStr;

    use crate::exports::{
        IDX_GL_BIND_TEXTURE, IDX_GL_DELETE_TEXTURES, IDX_GL_GEN_TEXTURES, IDX_GL_GET_BOOLEANV,
        IDX_GL_GET_FLOATV, IDX_GL_GET_INTEGERV, IDX_GL_GET_STRING, IDX_GL_IS_ENABLED,
        IDX_GL_PIXEL_STOREI, IDX_GL_PIXEL_TRANSFERF, IDX_GL_PIXEL_TRANSFERI, IDX_GL_READ_BUFFER,
        IDX_GL_READ_PIXELS, IDX_GL_TEX_IMAGE_2D,
    };
    use crate::gl_dispatch::{self, InternalProcId};
    use crate::system_gl::try_resolve_probe_export_ptr;

    type GlGetIntegervFn = unsafe extern "system" fn(u32, *mut i32);
    type GlGetFloatvFn = unsafe extern "system" fn(u32, *mut f32);
    type GlGetBooleanvFn = unsafe extern "system" fn(u32, *mut u8);
    type GlEnableFn = unsafe extern "system" fn(u32);
    type GlDisableFn = unsafe extern "system" fn(u32);
    type GlIsEnabledFn = unsafe extern "system" fn(u32) -> u8;
    type GlGetStringFn = unsafe extern "system" fn(u32) -> *const u8;
    type GlGetStringiFn = unsafe extern "system" fn(u32, u32) -> *const u8;
    type GlPixelStoreiFn = unsafe extern "system" fn(u32, i32);
    type GlPixelTransferfFn = unsafe extern "system" fn(u32, f32);
    type GlPixelTransferiFn = unsafe extern "system" fn(u32, i32);
    type GlReadPixelsFn = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
    type GlBindTextureFn = unsafe extern "system" fn(u32, u32);
    type GlGenTexturesFn = unsafe extern "system" fn(i32, *mut u32);
    type GlDeleteTexturesFn = unsafe extern "system" fn(i32, *const u32);
    type GlTexImage2DFn =
        unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    type GlGetTextureLevelParamivFn = unsafe extern "system" fn(u32, i32, u32, *mut i32);
    type GlBindFramebufferFn = unsafe extern "system" fn(u32, u32);
    type GlBindRenderbufferFn = unsafe extern "system" fn(u32, u32);
    type GlBlitFramebufferFn =
        unsafe extern "system" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
    type GlCheckFramebufferStatusFn = unsafe extern "system" fn(u32) -> u32;
    type GlReadBufferFn = unsafe extern "system" fn(u32);
    type GlGenFramebuffersFn = unsafe extern "system" fn(i32, *mut u32);
    type GlDeleteFramebuffersFn = unsafe extern "system" fn(i32, *const u32);
    type GlFramebufferTex2DFn = unsafe extern "system" fn(u32, u32, u32, u32, i32);
    type GlGetFbAttParamivFn = unsafe extern "system" fn(u32, u32, u32, *mut i32);
    type GlGetRbParamivFn = unsafe extern "system" fn(u32, u32, *mut i32);
    type GlIsEnablediFn = unsafe extern "system" fn(u32, u32) -> u8;
    type GlDisableiFn = unsafe extern "system" fn(u32, u32);
    type GlEnableiFn = unsafe extern "system" fn(u32, u32);
    type GlClampColorFn = unsafe extern "system" fn(u32, u32);
    type GlBindBufferFn = unsafe extern "system" fn(u32, u32);
    type GlGenQueriesFn = unsafe extern "system" fn(i32, *mut u32);
    type GlDeleteQueriesFn = unsafe extern "system" fn(i32, *const u32);
    type GlQueryCounterFn = unsafe extern "system" fn(u32, u32);
    type GlGetQueryObjUivFn = unsafe extern "system" fn(u32, u32, *mut u32);
    type GlGetQueryObjUi64vFn = unsafe extern "system" fn(u32, u32, *mut u64);
    type GlGetProgramivFn = unsafe extern "system" fn(u32, u32, *mut i32);
    type GlGetActiveUniformFn =
        unsafe extern "system" fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut u8);
    type GlGetActiveUniformBlockNameFn =
        unsafe extern "system" fn(u32, u32, i32, *mut i32, *mut u8);

    /// Tracks proxy-owned GL objects and cached GL capabilities per context
    /// for safe pre-forward deletion and zero redundant version queries.
    #[derive(Debug, Default)]
    pub struct ProxyGlObjects {
        pub resolve_fbo: u32,
        pub resolve_tex: u32,
        pub resolve_w: i32,
        pub resolve_h: i32,
        pub resolve_fmt: u32,
        pub queries: [u32; TIMESTAMP_RING_DEPTH * 2],
        pub cached_gl_version: Option<(i32, i32)>,
        pub cached_has_qbo: Option<bool>,
        pub cached_has_dsa: Option<bool>,
        pub cached_is_core_profile: Option<bool>,
        pub timestamp_ring: TimestampRing,
    }

    impl ProxyGlObjects {
        /// Drains pending timestamp slots without issuing any GL calls (for
        /// non-current context deletion).
        pub fn drain_pending_cpu_only(&mut self) -> Vec<DeferredTimingRecord> {
            let (out, pending_drained) = self.timestamp_ring.drain_for_teardown(None);
            sub_pending_timings(pending_drained);
            self.cached_gl_version = None;
            self.cached_has_qbo = None;
            self.cached_has_dsa = None;
            self.cached_is_core_profile = None;
            self.timestamp_ring = TimestampRing::new();
            out
        }

        /// Deletes all owned GL objects, performs a final non-blocking poll of
        /// pending timestamps, and resets per-context caches/ring state.
        ///
        /// # Safety
        /// Must only be called while the owning `HGLRC` is current on the
        /// calling thread (before forwarding `wglDeleteContext`).
        pub unsafe fn delete_all_current(&mut self) -> Vec<DeferredTimingRecord> {
            let drained = if self.timestamp_ring.has_pending() {
                let qbo = self.cached_has_qbo.unwrap_or(false);
                let saved_qbo = if qbo {
                    let mut prev = 0i32;
                    if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_INTEGERV) {
                        let f: GlGetIntegervFn = core::mem::transmute(p.as_ptr());
                        f(GL_QUERY_BUFFER_BINDING, &mut prev);
                    }
                    if prev != 0 {
                        if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::BindBuffer) {
                            let f: GlBindBufferFn = core::mem::transmute(p.as_ptr());
                            f(GL_QUERY_BUFFER, 0);
                        }
                    }
                    Some(prev as u32)
                } else {
                    None
                };
                let mut poll_fn = |begin_q: u32, end_q: u32| -> Option<u64> {
                    let av = gl_dispatch::resolve_internal(InternalProcId::GetQueryObjectuiv)?;
                    let res = gl_dispatch::resolve_internal(InternalProcId::GetQueryObjectui64v)?;
                    let get_u32: GlGetQueryObjUivFn = core::mem::transmute(av.as_ptr());
                    let get_u64: GlGetQueryObjUi64vFn = core::mem::transmute(res.as_ptr());
                    let mut avail = 0u32;
                    get_u32(end_q, GL_QUERY_RESULT_AVAILABLE, &mut avail);
                    if avail == 0 {
                        return None;
                    }
                    let mut t0 = 0u64;
                    let mut t1 = 0u64;
                    get_u64(begin_q, GL_QUERY_RESULT, &mut t0);
                    get_u64(end_q, GL_QUERY_RESULT, &mut t1);
                    Some(t1.saturating_sub(t0))
                };
                let (out, pending_drained) =
                    self.timestamp_ring.drain_for_teardown(Some(&mut poll_fn));
                if let Some(prev) = saved_qbo {
                    if prev != 0 {
                        if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::BindBuffer) {
                            let f: GlBindBufferFn = core::mem::transmute(p.as_ptr());
                            f(GL_QUERY_BUFFER, prev);
                        }
                    }
                }
                sub_pending_timings(pending_drained);
                out
            } else {
                let (out, pending_drained) = self.timestamp_ring.drain_for_teardown(None);
                sub_pending_timings(pending_drained);
                out
            };

            if self.resolve_fbo != 0 {
                if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::DeleteFramebuffers) {
                    let f: GlDeleteFramebuffersFn = core::mem::transmute(p.as_ptr());
                    f(1, &self.resolve_fbo);
                }
                self.resolve_fbo = 0;
            }
            if self.resolve_tex != 0 {
                if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_DELETE_TEXTURES) {
                    let f: GlDeleteTexturesFn = core::mem::transmute(p.as_ptr());
                    f(1, &self.resolve_tex);
                }
                self.resolve_tex = 0;
            }
            self.resolve_w = 0;
            self.resolve_h = 0;
            self.resolve_fmt = 0;
            let has_queries = self.queries.iter().any(|&q| q != 0);
            if has_queries {
                if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::DeleteQueries) {
                    let f: GlDeleteQueriesFn = core::mem::transmute(p.as_ptr());
                    f(self.queries.len() as i32, self.queries.as_ptr());
                }
                self.queries = [0; TIMESTAMP_RING_DEPTH * 2];
            }
            self.cached_gl_version = None;
            self.cached_has_qbo = None;
            self.cached_has_dsa = None;
            self.cached_is_core_profile = None;
            self.timestamp_ring = TimestampRing::new();
            drained
        }
    }

    pub struct RealGlBackend<'a> {
        pub objects: &'a mut ProxyGlObjects,
        pub conditional_render_active: &'a AtomicBool,
    }

    fn read_buffer_valid_for_fbo(fbo: u32, mode: u32, ver: (i32, i32)) -> bool {
        if fbo != 0 {
            mode == 0 || (0x8CE0..=0x8CFF).contains(&mode)
        } else {
            (0x0400..=0x0408).contains(&mode) || (mode == 0 && ver >= (2, 0))
        }
    }

    impl RealGlBackend<'_> {
        unsafe fn get_int(&self, pname: u32) -> i32 {
            let mut val = 0i32;
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_INTEGERV) {
                let f: GlGetIntegervFn = core::mem::transmute(p.as_ptr());
                f(pname, &mut val);
            }
            val
        }

        unsafe fn get_float(&self, pname: u32) -> f32 {
            let mut val = 0.0f32;
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_FLOATV) {
                let f: GlGetFloatvFn = core::mem::transmute(p.as_ptr());
                f(pname, &mut val);
            }
            val
        }

        unsafe fn get_bool(&self, pname: u32) -> bool {
            let mut val = 0u8;
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_BOOLEANV) {
                let f: GlGetBooleanvFn = core::mem::transmute(p.as_ptr());
                f(pname, &mut val);
            }
            val != 0
        }

        unsafe fn is_enabled(&self, cap: u32) -> bool {
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_IS_ENABLED) {
                let f: GlIsEnabledFn = core::mem::transmute(p.as_ptr());
                return f(cap) != 0;
            }
            false
        }

        unsafe fn pixel_storei(&self, pname: u32, val: i32) {
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_PIXEL_STOREI) {
                let f: GlPixelStoreiFn = core::mem::transmute(p.as_ptr());
                f(pname, val);
            }
        }

        unsafe fn pixel_transferf(&self, pname: u32, val: f32) {
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_PIXEL_TRANSFERF) {
                let f: GlPixelTransferfFn = core::mem::transmute(p.as_ptr());
                f(pname, val);
            }
        }

        unsafe fn pixel_transferi(&self, pname: u32, val: i32) {
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_PIXEL_TRANSFERI) {
                let f: GlPixelTransferiFn = core::mem::transmute(p.as_ptr());
                f(pname, val);
            }
        }

        unsafe fn bind_buffer(&self, target: u32, buffer: u32) {
            if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::BindBuffer) {
                let f: GlBindBufferFn = core::mem::transmute(p.as_ptr());
                f(target, buffer);
            }
        }

        unsafe fn bind_framebuffer(&self, target: u32, fbo: u32) {
            if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::BindFramebuffer) {
                let f: GlBindFramebufferFn = core::mem::transmute(p.as_ptr());
                f(target, fbo);
            }
        }

        unsafe fn read_buffer(&self, mode: u32) {
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_READ_BUFFER) {
                let f: GlReadBufferFn = core::mem::transmute(p.as_ptr());
                f(mode);
            }
        }

        unsafe fn canonical_read_buffer(&self, fbo: u32) -> u32 {
            if fbo != 0 {
                GL_COLOR_ATTACHMENT0
            } else if self.get_bool(GL_DOUBLEBUFFER) {
                GL_BACK
            } else {
                GL_FRONT
            }
        }

        unsafe fn check_framebuffer_complete(&self, target: u32) -> bool {
            if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::CheckFramebufferStatus) {
                let f: GlCheckFramebufferStatusFn = core::mem::transmute(p.as_ptr());
                return f(target) == GL_FRAMEBUFFER_COMPLETE;
            }
            false
        }

        unsafe fn gl_version(&mut self) -> (i32, i32) {
            if let Some(ver) = self.objects.cached_gl_version {
                return ver;
            }
            let mut ver = (1, 1);
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_STRING) {
                let f: GlGetStringFn = core::mem::transmute(p.as_ptr());
                let ptr = f(GL_VERSION);
                if !ptr.is_null() {
                    let s = CStr::from_ptr(ptr.cast()).to_string_lossy();
                    if let Some((maj, min)) = crate::hooks::parse_gl_version(&s) {
                        ver = if maj >= 3 {
                            (
                                self.get_int(GL_MAJOR_VERSION),
                                self.get_int(GL_MINOR_VERSION),
                            )
                        } else {
                            (maj, min)
                        };
                    }
                }
            }
            self.objects.cached_gl_version = Some(ver);
            ver
        }

        unsafe fn is_core_profile(&mut self) -> bool {
            if let Some(is_core) = self.objects.cached_is_core_profile {
                return is_core;
            }
            let ver = self.gl_version();
            let is_core = if ver >= (3, 2) {
                (self.get_int(GL_CONTEXT_PROFILE_MASK) & GL_CONTEXT_CORE_PROFILE_BIT) != 0
            } else if ver == (3, 1) {
                !self.has_extension("GL_ARB_compatibility")
            } else if ver == (3, 0) {
                (self.get_int(GL_CONTEXT_FLAGS) & GL_CONTEXT_FLAG_FORWARD_COMPATIBLE_BIT) != 0
            } else {
                false
            };
            self.objects.cached_is_core_profile = Some(is_core);
            is_core
        }

        unsafe fn has_direct_state_access(&mut self) -> bool {
            if let Some(has_dsa) = self.objects.cached_has_dsa {
                return has_dsa;
            }
            let ver = self.gl_version();
            let has_dsa = ver >= (4, 5) || self.has_extension("GL_ARB_direct_state_access");
            self.objects.cached_has_dsa = Some(has_dsa);
            has_dsa
        }

        fn query_color_component_type_inner(&mut self, fbo: u32) -> ColorComponentType {
            unsafe {
                if self.gl_version() < (3, 0) {
                    return ColorComponentType::NormalizedOrFloat;
                }
                let Some(p) =
                    gl_dispatch::resolve_internal(InternalProcId::GetFramebufferAttachmentParamiv)
                else {
                    return ColorComponentType::Unsupported;
                };
                let f: GlGetFbAttParamivFn = core::mem::transmute(p.as_ptr());
                let att = if fbo == 0 {
                    if self.get_bool(GL_DOUBLEBUFFER) {
                        GL_BACK_LEFT
                    } else {
                        GL_FRONT_LEFT
                    }
                } else {
                    GL_COLOR_ATTACHMENT0
                };
                let mut obj_type = 0i32;
                f(
                    GL_READ_FRAMEBUFFER,
                    att,
                    GL_FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                    &mut obj_type,
                );
                if obj_type == 0 {
                    return ColorComponentType::Unsupported;
                }
                let mut comp = 0i32;
                f(
                    GL_READ_FRAMEBUFFER,
                    att,
                    GL_FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE,
                    &mut comp,
                );
                match comp as u32 {
                    GL_UNSIGNED_NORMALIZED | GL_SIGNED_NORMALIZED | GL_FLOAT => {
                        ColorComponentType::NormalizedOrFloat
                    }
                    GL_INT | GL_UNSIGNED_INT => ColorComponentType::Integer,
                    _ => ColorComponentType::Unsupported,
                }
            }
        }

        unsafe fn has_extension(&mut self, name: &str) -> bool {
            let (major, _) = self.gl_version();
            if major >= 3 {
                if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::GetStringi) {
                    let f: GlGetStringiFn = core::mem::transmute(p.as_ptr());
                    let count = self.get_int(GL_NUM_EXTENSIONS).max(0) as u32;
                    for i in 0..count {
                        let ptr = f(GL_EXTENSIONS, i);
                        if !ptr.is_null() && CStr::from_ptr(ptr.cast()).to_string_lossy() == name {
                            return true;
                        }
                    }
                    return false;
                }
            }
            if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_STRING) {
                let f: GlGetStringFn = core::mem::transmute(p.as_ptr());
                let ptr = f(GL_EXTENSIONS);
                if !ptr.is_null() {
                    return CStr::from_ptr(ptr.cast())
                        .to_string_lossy()
                        .split_whitespace()
                        .any(|e| e == name);
                }
            }
            false
        }
    }

    impl GlProbeBackend for RealGlBackend<'_> {
        fn supports_query_buffer_object(&mut self) -> bool {
            if let Some(cached) = self.objects.cached_has_qbo {
                return cached;
            }
            unsafe {
                let ver = self.gl_version();
                let supported = ver >= (4, 4) || self.has_extension("GL_ARB_query_buffer_object");
                self.objects.cached_has_qbo = Some(supported);
                supported
            }
        }

        fn is_conditional_render_active(&self) -> bool {
            self.conditional_render_active.load(Ordering::Acquire)
        }

        fn is_compiling_display_list(&mut self) -> bool {
            unsafe { !self.is_core_profile() && self.get_int(GL_LIST_INDEX) != 0 }
        }

        fn snapshot_state(&mut self) -> GlStateSnapshot {
            unsafe {
                let ver = self.gl_version();
                let mut vp = [0i32; 4];
                let mut sc = [0i32; 4];
                let mut pm = [0i32; 2];
                if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_INTEGERV) {
                    let f: GlGetIntegervFn = core::mem::transmute(p.as_ptr());
                    f(GL_VIEWPORT, vp.as_mut_ptr());
                    f(GL_SCISSOR_BOX, sc.as_mut_ptr());
                    f(GL_POLYGON_MODE, pm.as_mut_ptr());
                }
                let mut dr_pair = [0.0f32; 2];
                if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_GET_FLOATV) {
                    let f: GlGetFloatvFn = core::mem::transmute(p.as_ptr());
                    f(GL_DEPTH_RANGE, dr_pair.as_mut_ptr());
                }
                let dr = [dr_pair[0] as f64, dr_pair[1] as f64];
                let cd = self.get_float(GL_DEPTH_CLEAR_VALUE) as f64;

                let (draw_fbo, read_fbo, framebuffer_srgb, vao) = if ver >= (3, 0) {
                    (
                        self.get_int(GL_DRAW_FRAMEBUFFER_BINDING) as u32,
                        self.get_int(GL_READ_FRAMEBUFFER_BINDING) as u32,
                        self.is_enabled(GL_FRAMEBUFFER_SRGB),
                        self.get_int(GL_VERTEX_ARRAY_BINDING) as u32,
                    )
                } else {
                    (0, 0, false, 0)
                };
                let program = if ver >= (2, 0) {
                    self.get_int(GL_CURRENT_PROGRAM) as u32
                } else {
                    0
                };
                let (clip_origin, clip_depth_mode) = if ver >= (4, 5) {
                    (
                        self.get_int(GL_CLIP_ORIGIN) as u32,
                        self.get_int(GL_CLIP_DEPTH_MODE) as u32,
                    )
                } else {
                    (0, 0)
                };

                GlStateSnapshot {
                    draw_fbo,
                    read_fbo,
                    viewport: vp,
                    scissor: sc,
                    scissor_test: self.is_enabled(GL_SCISSOR_TEST),
                    depth_test: self.is_enabled(GL_DEPTH_TEST),
                    depth_mask: self.get_bool(GL_DEPTH_WRITEMASK),
                    depth_func: self.get_int(GL_DEPTH_FUNC) as u32,
                    depth_range: dr,
                    clear_depth: cd,
                    stencil_test: self.is_enabled(GL_STENCIL_TEST),
                    blend: self.is_enabled(GL_BLEND),
                    framebuffer_srgb,
                    polygon_mode: pm[0] as u32,
                    program,
                    vao,
                    clip_origin,
                    clip_depth_mode,
                }
            }
        }

        fn query_sample_buffers(&mut self, _fbo: u32) -> (i32, i32) {
            unsafe {
                if self.gl_version() >= (1, 3) {
                    (self.get_int(GL_SAMPLE_BUFFERS), self.get_int(GL_SAMPLES))
                } else {
                    (0, 0)
                }
            }
        }

        fn save_and_bind_read_fbo(&mut self, fbo: u32) -> Option<u32> {
            unsafe {
                if self.gl_version() < (3, 0) {
                    return None;
                }
                let prev = self.get_int(GL_READ_FRAMEBUFFER_BINDING) as u32;
                if prev != fbo {
                    self.bind_framebuffer(GL_READ_FRAMEBUFFER, fbo);
                }
                Some(prev)
            }
        }

        fn restore_read_fbo(&mut self, prev: u32) {
            unsafe {
                if self.gl_version() >= (3, 0) {
                    self.bind_framebuffer(GL_READ_FRAMEBUFFER, prev);
                }
            }
        }

        fn is_read_framebuffer_complete(&mut self, fbo: u32) -> bool {
            if fbo == 0 {
                return true;
            }
            unsafe {
                if self.gl_version() < (3, 0) {
                    return true;
                }
                self.check_framebuffer_complete(GL_READ_FRAMEBUFFER)
            }
        }

        fn query_color_encoding(&mut self, fbo: u32) -> u32 {
            unsafe {
                if self.gl_version() < (3, 0) {
                    return 0;
                }
                let Some(p) =
                    gl_dispatch::resolve_internal(InternalProcId::GetFramebufferAttachmentParamiv)
                else {
                    return 0;
                };
                let f: GlGetFbAttParamivFn = core::mem::transmute(p.as_ptr());
                // OpenGL 3.0–4.6 (§9.2.3): default framebuffer requires GL_BACK_LEFT/GL_FRONT_LEFT.
                let att = if fbo == 0 {
                    if self.get_bool(GL_DOUBLEBUFFER) {
                        GL_BACK_LEFT
                    } else {
                        GL_FRONT_LEFT
                    }
                } else {
                    GL_COLOR_ATTACHMENT0
                };
                let mut obj_type = 0i32;
                f(
                    GL_READ_FRAMEBUFFER,
                    att,
                    GL_FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                    &mut obj_type,
                );
                if obj_type == 0 {
                    return 0;
                }
                let mut enc = 0i32;
                f(
                    GL_READ_FRAMEBUFFER,
                    att,
                    GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING,
                    &mut enc,
                );
                enc as u32
            }
        }

        fn query_color_component_type(&mut self, fbo: u32) -> ColorComponentType {
            self.query_color_component_type_inner(fbo)
        }

        fn query_attachment(&mut self, fbo: u32, attachment: u32) -> AttachmentInfo {
            if fbo == 0 {
                unsafe {
                    let object_type = if attachment == GL_DEPTH_ATTACHMENT {
                        let ver = self.gl_version();
                        if ver >= (3, 0) {
                            let mut obj_type = 0i32;
                            if let Some(p) = gl_dispatch::resolve_internal(
                                InternalProcId::GetFramebufferAttachmentParamiv,
                            ) {
                                let f: GlGetFbAttParamivFn = core::mem::transmute(p.as_ptr());
                                f(
                                    GL_READ_FRAMEBUFFER,
                                    GL_DEPTH,
                                    GL_FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                                    &mut obj_type,
                                );
                            }
                            if obj_type != 0 {
                                AttachmentObjectType::DefaultFramebuffer
                            } else {
                                AttachmentObjectType::None
                            }
                        } else if self.get_int(GL_DEPTH_BITS) > 0 {
                            AttachmentObjectType::DefaultFramebuffer
                        } else {
                            AttachmentObjectType::None
                        }
                    } else {
                        AttachmentObjectType::DefaultFramebuffer
                    };
                    return AttachmentInfo {
                        object_type,
                        name: 0,
                        width: 0,
                        height: 0,
                        internal_format: 0,
                        samples: 0,
                    };
                }
            }
            unsafe {
                let ver = self.gl_version();
                if ver < (3, 0) {
                    return AttachmentInfo {
                        object_type: AttachmentObjectType::None,
                        name: 0,
                        width: 0,
                        height: 0,
                        internal_format: 0,
                        samples: 0,
                    };
                }
                let Some(p) =
                    gl_dispatch::resolve_internal(InternalProcId::GetFramebufferAttachmentParamiv)
                else {
                    return AttachmentInfo {
                        object_type: AttachmentObjectType::None,
                        name: 0,
                        width: 0,
                        height: 0,
                        internal_format: 0,
                        samples: 0,
                    };
                };
                let f: GlGetFbAttParamivFn = core::mem::transmute(p.as_ptr());
                let mut obj_type = 0i32;
                let mut obj_name = 0i32;
                f(
                    GL_DRAW_FRAMEBUFFER,
                    attachment,
                    GL_FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                    &mut obj_type,
                );
                if obj_type == 0 {
                    return AttachmentInfo {
                        object_type: AttachmentObjectType::None,
                        name: 0,
                        width: 0,
                        height: 0,
                        internal_format: 0,
                        samples: 0,
                    };
                }
                f(
                    GL_DRAW_FRAMEBUFFER,
                    attachment,
                    GL_FRAMEBUFFER_ATTACHMENT_OBJECT_NAME,
                    &mut obj_name,
                );
                match obj_type as u32 {
                    GL_TEXTURE => {
                        let tex = obj_name as u32;
                        let mut tex_level = 0i32;
                        f(
                            GL_DRAW_FRAMEBUFFER,
                            attachment,
                            GL_FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL,
                            &mut tex_level,
                        );
                        let level = tex_level.max(0);
                        // Prefer GL 4.5 / ARB_direct_state_access queries to avoid
                        // guessing a texture bind target (which can raise GL errors
                        // on non-2D attachments).
                        if self.has_direct_state_access() {
                            if let Some(gtlp) = gl_dispatch::resolve_internal(
                                InternalProcId::GetTextureLevelParameteriv,
                            ) {
                                let get_tlp: GlGetTextureLevelParamivFn =
                                    core::mem::transmute(gtlp.as_ptr());
                                let (mut w, mut h, mut fmt, mut s) = (0, 0, 0, 0);
                                get_tlp(tex, level, GL_TEXTURE_WIDTH, &mut w);
                                get_tlp(tex, level, GL_TEXTURE_HEIGHT, &mut h);
                                get_tlp(tex, level, GL_TEXTURE_INTERNAL_FORMAT, &mut fmt);
                                get_tlp(tex, level, GL_TEXTURE_SAMPLES, &mut s);
                                let is_msaa = s > 0;
                                return AttachmentInfo {
                                    object_type: if is_msaa {
                                        AttachmentObjectType::Texture2DMultisample
                                    } else {
                                        AttachmentObjectType::Texture2D
                                    },
                                    name: tex,
                                    width: w,
                                    height: h,
                                    internal_format: fmt as u32,
                                    samples: s,
                                };
                            }
                        }

                        // Pre-4.5 without ARB_direct_state_access: avoid binding
                        // guessed targets (never trigger GL errors on non-2D textures).
                        AttachmentInfo {
                            object_type: AttachmentObjectType::Texture2D,
                            name: tex,
                            width: 0,
                            height: 0,
                            internal_format: 0,
                            samples: 0,
                        }
                    }
                    GL_RENDERBUFFER => {
                        let (mut w, mut h, mut fmt, mut s) = (0, 0, 0, 0);
                        if let Some(rp) =
                            gl_dispatch::resolve_internal(InternalProcId::GetRenderbufferParamiv)
                        {
                            let prev_rb = self.get_int(GL_RENDERBUFFER_BINDING) as u32;
                            let bind_rb_ptr =
                                gl_dispatch::resolve_internal(InternalProcId::BindRenderbuffer);
                            if let Some(bp) = bind_rb_ptr {
                                let bind_rb: GlBindRenderbufferFn =
                                    core::mem::transmute(bp.as_ptr());
                                bind_rb(GL_RENDERBUFFER, obj_name as u32);
                            }
                            let get_rb: GlGetRbParamivFn = core::mem::transmute(rp.as_ptr());
                            get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_WIDTH, &mut w);
                            get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_HEIGHT, &mut h);
                            get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_INTERNAL_FORMAT, &mut fmt);
                            get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_SAMPLES, &mut s);
                            if let Some(bp) = bind_rb_ptr {
                                let bind_rb: GlBindRenderbufferFn =
                                    core::mem::transmute(bp.as_ptr());
                                bind_rb(GL_RENDERBUFFER, prev_rb);
                            }
                        }
                        AttachmentInfo {
                            object_type: AttachmentObjectType::Renderbuffer,
                            name: obj_name as u32,
                            width: w,
                            height: h,
                            internal_format: fmt as u32,
                            samples: s,
                        }
                    }
                    _ => AttachmentInfo {
                        object_type: AttachmentObjectType::None,
                        name: obj_name as u32,
                        width: 0,
                        height: 0,
                        internal_format: 0,
                        samples: 0,
                    },
                }
            }
        }

        fn save_readback_state(&mut self) -> ReadbackState {
            unsafe {
                let ver = self.gl_version();
                let is_core = self.is_core_profile();
                let (read_fbo, clamp_read_color) = if ver >= (3, 0) {
                    (
                        self.get_int(GL_READ_FRAMEBUFFER_BINDING) as u32,
                        self.get_int(GL_CLAMP_READ_COLOR),
                    )
                } else {
                    (0, 0)
                };
                let pixel_pack_buffer = if ver >= (2, 1) {
                    self.get_int(GL_PIXEL_PACK_BUFFER_BINDING) as u32
                } else {
                    0
                };
                let (pack_image_height, pack_skip_images) = if ver >= (1, 2) {
                    (
                        self.get_int(GL_PACK_IMAGE_HEIGHT),
                        self.get_int(GL_PACK_SKIP_IMAGES),
                    )
                } else {
                    (0, 0)
                };
                let legacy_pixel_transfer = if !is_core {
                    Some(LegacyPixelTransferState {
                        map_color: self.get_int(GL_MAP_COLOR),
                        map_stencil: self.get_int(GL_MAP_STENCIL),
                        red_scale: self.get_float(GL_RED_SCALE),
                        green_scale: self.get_float(GL_GREEN_SCALE),
                        blue_scale: self.get_float(GL_BLUE_SCALE),
                        alpha_scale: self.get_float(GL_ALPHA_SCALE),
                        depth_scale: self.get_float(GL_DEPTH_SCALE),
                        red_bias: self.get_float(GL_RED_BIAS),
                        green_bias: self.get_float(GL_GREEN_BIAS),
                        blue_bias: self.get_float(GL_BLUE_BIAS),
                        alpha_bias: self.get_float(GL_ALPHA_BIAS),
                        depth_bias: self.get_float(GL_DEPTH_BIAS),
                    })
                } else {
                    None
                };
                ReadbackState {
                    read_fbo,
                    read_buffer: self.get_int(GL_READ_BUFFER) as u32,
                    pixel_pack_buffer,
                    pack_alignment: self.get_int(GL_PACK_ALIGNMENT),
                    pack_row_length: self.get_int(GL_PACK_ROW_LENGTH),
                    pack_image_height,
                    pack_skip_pixels: self.get_int(GL_PACK_SKIP_PIXELS),
                    pack_skip_rows: self.get_int(GL_PACK_SKIP_ROWS),
                    pack_skip_images,
                    pack_swap_bytes: self.get_int(GL_PACK_SWAP_BYTES),
                    pack_lsb_first: self.get_int(GL_PACK_LSB_FIRST),
                    clamp_read_color,
                    legacy_pixel_transfer,
                }
            }
        }

        fn neutralize_readback_state(&mut self, target_fbo: u32, force_read_buffer: bool) {
            unsafe {
                let ver = self.gl_version();
                let is_core = self.is_core_profile();
                if force_read_buffer {
                    let mode = self.canonical_read_buffer(target_fbo);
                    self.read_buffer(mode);
                }
                if ver >= (2, 1) {
                    self.bind_buffer(GL_PIXEL_PACK_BUFFER, 0);
                }
                self.pixel_storei(GL_PACK_ALIGNMENT, 1);
                self.pixel_storei(GL_PACK_ROW_LENGTH, 0);
                self.pixel_storei(GL_PACK_SKIP_PIXELS, 0);
                self.pixel_storei(GL_PACK_SKIP_ROWS, 0);
                if ver >= (1, 2) {
                    self.pixel_storei(GL_PACK_IMAGE_HEIGHT, 0);
                    self.pixel_storei(GL_PACK_SKIP_IMAGES, 0);
                }
                self.pixel_storei(GL_PACK_SWAP_BYTES, 0);
                self.pixel_storei(GL_PACK_LSB_FIRST, 0);
                if ver >= (3, 0) {
                    if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::ClampColor) {
                        let clamp: GlClampColorFn = core::mem::transmute(p.as_ptr());
                        clamp(GL_CLAMP_READ_COLOR, GL_FALSE as u32);
                    }
                }
                if !is_core {
                    self.pixel_transferi(GL_MAP_COLOR, 0);
                    self.pixel_transferi(GL_MAP_STENCIL, 0);
                    for s in [
                        GL_RED_SCALE,
                        GL_GREEN_SCALE,
                        GL_BLUE_SCALE,
                        GL_ALPHA_SCALE,
                        GL_DEPTH_SCALE,
                    ] {
                        self.pixel_transferf(s, 1.0);
                    }
                    for b in [
                        GL_RED_BIAS,
                        GL_GREEN_BIAS,
                        GL_BLUE_BIAS,
                        GL_ALPHA_BIAS,
                        GL_DEPTH_BIAS,
                    ] {
                        self.pixel_transferf(b, 0.0);
                    }
                }
            }
        }

        fn restore_readback_state(&mut self, state: &ReadbackState) {
            unsafe {
                let ver = self.gl_version();
                let is_core = self.is_core_profile();
                if !is_core {
                    if let Some(legacy) = &state.legacy_pixel_transfer {
                        self.pixel_transferi(GL_MAP_COLOR, legacy.map_color);
                        self.pixel_transferi(GL_MAP_STENCIL, legacy.map_stencil);
                        self.pixel_transferf(GL_RED_SCALE, legacy.red_scale);
                        self.pixel_transferf(GL_GREEN_SCALE, legacy.green_scale);
                        self.pixel_transferf(GL_BLUE_SCALE, legacy.blue_scale);
                        self.pixel_transferf(GL_ALPHA_SCALE, legacy.alpha_scale);
                        self.pixel_transferf(GL_DEPTH_SCALE, legacy.depth_scale);
                        self.pixel_transferf(GL_RED_BIAS, legacy.red_bias);
                        self.pixel_transferf(GL_GREEN_BIAS, legacy.green_bias);
                        self.pixel_transferf(GL_BLUE_BIAS, legacy.blue_bias);
                        self.pixel_transferf(GL_ALPHA_BIAS, legacy.alpha_bias);
                        self.pixel_transferf(GL_DEPTH_BIAS, legacy.depth_bias);
                    }
                }
                if ver >= (3, 0) {
                    if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::ClampColor) {
                        let clamp: GlClampColorFn = core::mem::transmute(p.as_ptr());
                        clamp(GL_CLAMP_READ_COLOR, state.clamp_read_color as u32);
                    }
                }
                self.pixel_storei(GL_PACK_ALIGNMENT, state.pack_alignment);
                self.pixel_storei(GL_PACK_ROW_LENGTH, state.pack_row_length);
                self.pixel_storei(GL_PACK_SKIP_PIXELS, state.pack_skip_pixels);
                self.pixel_storei(GL_PACK_SKIP_ROWS, state.pack_skip_rows);
                if ver >= (1, 2) {
                    self.pixel_storei(GL_PACK_IMAGE_HEIGHT, state.pack_image_height);
                    self.pixel_storei(GL_PACK_SKIP_IMAGES, state.pack_skip_images);
                }
                self.pixel_storei(GL_PACK_SWAP_BYTES, state.pack_swap_bytes);
                self.pixel_storei(GL_PACK_LSB_FIRST, state.pack_lsb_first);
                if ver >= (2, 1) {
                    self.bind_buffer(GL_PIXEL_PACK_BUFFER, state.pixel_pack_buffer);
                }
                if ver >= (3, 0) {
                    self.bind_framebuffer(GL_READ_FRAMEBUFFER, state.read_fbo);
                }
                if read_buffer_valid_for_fbo(state.read_fbo, state.read_buffer, ver) {
                    self.read_buffer(state.read_buffer);
                }
            }
        }

        fn save_msaa_resolve_state(&mut self) -> MsaaResolveState {
            unsafe {
                let ver = self.gl_version();
                let scissor_test_0 = if ver >= (3, 0) {
                    if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::IsEnabledi) {
                        let f: GlIsEnablediFn = core::mem::transmute(p.as_ptr());
                        f(GL_SCISSOR_TEST, 0) != 0
                    } else {
                        self.is_enabled(GL_SCISSOR_TEST)
                    }
                } else {
                    self.is_enabled(GL_SCISSOR_TEST)
                };
                let (draw_fbo, framebuffer_srgb) = if ver >= (3, 0) {
                    (
                        self.get_int(GL_DRAW_FRAMEBUFFER_BINDING) as u32,
                        self.is_enabled(GL_FRAMEBUFFER_SRGB),
                    )
                } else {
                    (0, false)
                };
                let pixel_unpack_buffer = if ver >= (2, 1) {
                    self.get_int(GL_PIXEL_UNPACK_BUFFER_BINDING) as u32
                } else {
                    0
                };
                MsaaResolveState {
                    draw_fbo,
                    scissor_test_0,
                    framebuffer_srgb,
                    texture_2d: self.get_int(GL_TEXTURE_BINDING_2D) as u32,
                    pixel_unpack_buffer,
                    unpack_alignment: self.get_int(GL_UNPACK_ALIGNMENT),
                    unpack_row_length: self.get_int(GL_UNPACK_ROW_LENGTH),
                    unpack_skip_pixels: self.get_int(GL_UNPACK_SKIP_PIXELS),
                    unpack_skip_rows: self.get_int(GL_UNPACK_SKIP_ROWS),
                }
            }
        }

        fn neutralize_msaa_resolve_state(&mut self) {
            unsafe {
                let ver = self.gl_version();
                // Use glDisablei(GL_SCISSOR_TEST, 0) so other scissor indices stay untouched.
                if ver >= (3, 0) {
                    if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::Disablei) {
                        let f: GlDisableiFn = core::mem::transmute(p.as_ptr());
                        f(GL_SCISSOR_TEST, 0);
                    }
                    if let Some(p) = try_resolve_probe_export_ptr(crate::exports::IDX_GL_DISABLE) {
                        let f: GlDisableFn = core::mem::transmute(p.as_ptr());
                        f(GL_FRAMEBUFFER_SRGB);
                    }
                }
                if ver >= (2, 1) {
                    self.bind_buffer(GL_PIXEL_UNPACK_BUFFER, 0);
                }
                self.pixel_storei(GL_UNPACK_ALIGNMENT, 1);
                self.pixel_storei(GL_UNPACK_ROW_LENGTH, 0);
                self.pixel_storei(GL_UNPACK_SKIP_PIXELS, 0);
                self.pixel_storei(GL_UNPACK_SKIP_ROWS, 0);
            }
        }

        fn restore_msaa_resolve_state(&mut self, state: &MsaaResolveState) {
            unsafe {
                let ver = self.gl_version();
                if ver >= (3, 0) {
                    if state.framebuffer_srgb {
                        if let Some(p) = try_resolve_probe_export_ptr(crate::exports::IDX_GL_ENABLE)
                        {
                            let f: GlEnableFn = core::mem::transmute(p.as_ptr());
                            f(GL_FRAMEBUFFER_SRGB);
                        }
                    }
                    if state.scissor_test_0 {
                        if let Some(p) = gl_dispatch::resolve_internal(InternalProcId::Enablei) {
                            let f: GlEnableiFn = core::mem::transmute(p.as_ptr());
                            f(GL_SCISSOR_TEST, 0);
                        }
                    }
                }
                if let Some(p) = try_resolve_probe_export_ptr(IDX_GL_BIND_TEXTURE) {
                    let f: GlBindTextureFn = core::mem::transmute(p.as_ptr());
                    f(GL_TEXTURE_2D, state.texture_2d);
                }
                self.pixel_storei(GL_UNPACK_ALIGNMENT, state.unpack_alignment);
                self.pixel_storei(GL_UNPACK_ROW_LENGTH, state.unpack_row_length);
                self.pixel_storei(GL_UNPACK_SKIP_PIXELS, state.unpack_skip_pixels);
                self.pixel_storei(GL_UNPACK_SKIP_ROWS, state.unpack_skip_rows);
                if ver >= (2, 1) {
                    self.bind_buffer(GL_PIXEL_UNPACK_BUFFER, state.pixel_unpack_buffer);
                }
                if ver >= (3, 0) {
                    self.bind_framebuffer(GL_DRAW_FRAMEBUFFER, state.draw_fbo);
                }
            }
        }

        fn ensure_msaa_resolve_target(
            &mut self,
            width: i32,
            height: i32,
            internal_format: u32,
        ) -> u32 {
            unsafe {
                if self.objects.resolve_fbo != 0
                    && self.objects.resolve_w == width
                    && self.objects.resolve_h == height
                    && self.objects.resolve_fmt == internal_format
                {
                    return self.objects.resolve_fbo;
                }
                let (Some(gen_tex), Some(bind_tex), Some(tex_img)) = (
                    try_resolve_probe_export_ptr(IDX_GL_GEN_TEXTURES),
                    try_resolve_probe_export_ptr(IDX_GL_BIND_TEXTURE),
                    try_resolve_probe_export_ptr(IDX_GL_TEX_IMAGE_2D),
                ) else {
                    return 0;
                };
                let (Some(gen_fbo), Some(fb_tex)) = (
                    gl_dispatch::resolve_internal(InternalProcId::GenFramebuffers),
                    gl_dispatch::resolve_internal(InternalProcId::FramebufferTexture2D),
                ) else {
                    return 0;
                };

                if self.objects.resolve_fbo == 0 {
                    let f: GlGenFramebuffersFn = core::mem::transmute(gen_fbo.as_ptr());
                    f(1, &mut self.objects.resolve_fbo);
                }
                if self.objects.resolve_tex == 0 {
                    let f: GlGenTexturesFn = core::mem::transmute(gen_tex.as_ptr());
                    f(1, &mut self.objects.resolve_tex);
                }
                let bind: GlBindTextureFn = core::mem::transmute(bind_tex.as_ptr());
                bind(GL_TEXTURE_2D, self.objects.resolve_tex);
                let img: GlTexImage2DFn = core::mem::transmute(tex_img.as_ptr());
                img(
                    GL_TEXTURE_2D,
                    0,
                    internal_format as i32,
                    width,
                    height,
                    0,
                    GL_RGBA,
                    GL_FLOAT,
                    core::ptr::null(),
                );
                self.bind_framebuffer(GL_DRAW_FRAMEBUFFER, self.objects.resolve_fbo);
                let attach: GlFramebufferTex2DFn = core::mem::transmute(fb_tex.as_ptr());
                attach(
                    GL_DRAW_FRAMEBUFFER,
                    GL_COLOR_ATTACHMENT0,
                    GL_TEXTURE_2D,
                    self.objects.resolve_tex,
                    0,
                );
                if !self.check_framebuffer_complete(GL_DRAW_FRAMEBUFFER) {
                    return 0;
                }
                self.objects.resolve_w = width;
                self.objects.resolve_h = height;
                self.objects.resolve_fmt = internal_format;
                self.objects.resolve_fbo
            }
        }

        fn blit_resolve_color(
            &mut self,
            src_fbo: u32,
            dst_fbo: u32,
            width: i32,
            height: i32,
        ) -> bool {
            unsafe {
                let Some(p) = gl_dispatch::resolve_internal(InternalProcId::BlitFramebuffer) else {
                    return false;
                };
                let ver = self.gl_version();
                self.bind_framebuffer(GL_READ_FRAMEBUFFER, src_fbo);
                if src_fbo != 0 && !self.check_framebuffer_complete(GL_READ_FRAMEBUFFER) {
                    return false;
                }
                let prev_src_rb = self.get_int(GL_READ_BUFFER) as u32;
                let src_mode = self.canonical_read_buffer(src_fbo);
                self.read_buffer(src_mode);
                self.bind_framebuffer(GL_DRAW_FRAMEBUFFER, dst_fbo);
                let blit: GlBlitFramebufferFn = core::mem::transmute(p.as_ptr());
                blit(
                    0,
                    0,
                    width,
                    height,
                    0,
                    0,
                    width,
                    height,
                    GL_COLOR_BUFFER_BIT,
                    GL_NEAREST,
                );
                if read_buffer_valid_for_fbo(src_fbo, prev_src_rb, ver) {
                    self.read_buffer(prev_src_rb);
                }
                self.bind_framebuffer(GL_READ_FRAMEBUFFER, dst_fbo);
                true
            }
        }

        fn read_color_grid_rgba(&mut self, width: i32, height: i32) -> Option<Vec<f32>> {
            unsafe {
                let p = try_resolve_probe_export_ptr(IDX_GL_READ_PIXELS)?;
                let read: GlReadPixelsFn = core::mem::transmute(p.as_ptr());
                let mut out = Vec::with_capacity(25 * 4);
                let mut px = [0.0f32; 4];
                for gy in 0..5 {
                    let y = ((gy * 2 + 1) * height) / 10;
                    for gx in 0..5 {
                        let x = ((gx * 2 + 1) * width) / 10;
                        read(x, y, 1, 1, GL_RGBA, GL_FLOAT, px.as_mut_ptr().cast());
                        out.extend_from_slice(&px);
                    }
                }
                Some(out)
            }
        }

        fn read_depth_grid(&mut self, width: i32, height: i32) -> Option<Vec<f32>> {
            unsafe {
                let p = try_resolve_probe_export_ptr(IDX_GL_READ_PIXELS)?;
                let read: GlReadPixelsFn = core::mem::transmute(p.as_ptr());
                let coords = [
                    (0, 0),
                    (width.saturating_sub(1), 0),
                    (0, height.saturating_sub(1)),
                    (width.saturating_sub(1), height.saturating_sub(1)),
                    (width / 2, height / 2),
                ];
                let mut out = Vec::with_capacity(coords.len());
                for (x, y) in coords {
                    let mut d = 0.0f32;
                    read(
                        x,
                        y,
                        1,
                        1,
                        GL_DEPTH_COMPONENT,
                        GL_FLOAT,
                        (&mut d as *mut f32).cast(),
                    );
                    out.push(d);
                }
                Some(out)
            }
        }

        fn introspect_program(&mut self, program: u32) -> Option<ProgramInfo> {
            unsafe {
                let gp = gl_dispatch::resolve_internal(InternalProcId::GetProgramiv)?;
                let gu = gl_dispatch::resolve_internal(InternalProcId::GetActiveUniform)?;
                let get_prog: GlGetProgramivFn = core::mem::transmute(gp.as_ptr());
                let get_uni: GlGetActiveUniformFn = core::mem::transmute(gu.as_ptr());

                let mut count = 0i32;
                get_prog(program, GL_ACTIVE_UNIFORMS, &mut count);
                let limit = count.clamp(0, 64) as u32;
                let mut candidates = Vec::new();
                let mut name_buf = [0u8; 128];
                for i in 0..limit {
                    let mut len = 0i32;
                    let mut size = 0i32;
                    let mut ty = 0u32;
                    get_uni(
                        program,
                        i,
                        name_buf.len() as i32,
                        &mut len,
                        &mut size,
                        &mut ty,
                        name_buf.as_mut_ptr(),
                    );
                    if len > 0 {
                        let clamped = (len as usize).min(name_buf.len());
                        let name = String::from_utf8_lossy(&name_buf[..clamped]);
                        let low = name.to_ascii_lowercase();
                        if low.contains("view")
                            || low.contains("proj")
                            || low.contains("sun")
                            || low.contains("light")
                            || low.contains("cam")
                        {
                            candidates.push(format!("{name} (type={ty:#x}, size={size})"));
                        }
                    }
                }
                let mut uniform_block_count = 0i32;
                let mut uniform_blocks = Vec::new();
                if self.gl_version() >= (3, 1) {
                    get_prog(program, GL_ACTIVE_UNIFORM_BLOCKS, &mut uniform_block_count);
                    let block_limit =
                        uniform_block_count.clamp(0, MAX_UNIFORM_BLOCKS_PER_PROGRAM) as u32;
                    if block_limit > 0 {
                        if let Some(gbn) =
                            gl_dispatch::resolve_internal(InternalProcId::GetActiveUniformBlockName)
                        {
                            let get_block_name: GlGetActiveUniformBlockNameFn =
                                core::mem::transmute(gbn.as_ptr());
                            for i in 0..block_limit {
                                let mut len = 0i32;
                                get_block_name(
                                    program,
                                    i,
                                    name_buf.len() as i32,
                                    &mut len,
                                    name_buf.as_mut_ptr(),
                                );
                                let clamped_len = len.clamp(0, name_buf.len() as i32) as usize;
                                let slice = &name_buf[..clamped_len];
                                let nul_end =
                                    slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                                if nul_end > 0 {
                                    let raw = String::from_utf8_lossy(&slice[..nul_end]);
                                    let clean =
                                        sanitize_bounded_string(&raw, MAX_UNIFORM_BLOCK_NAME_LEN);
                                    let trimmed = clean.trim_end();
                                    if !trimmed.is_empty() {
                                        uniform_blocks.push(trimmed.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                Some(ProgramInfo {
                    program,
                    uniform_count: count,
                    candidates,
                    uniform_block_count,
                    uniform_blocks,
                })
            }
        }

        fn save_query_buffer_binding(&mut self) -> u32 {
            unsafe { self.get_int(GL_QUERY_BUFFER_BINDING) as u32 }
        }

        fn set_query_buffer_binding(&mut self, buffer: u32) {
            unsafe { self.bind_buffer(GL_QUERY_BUFFER, buffer) }
        }

        fn begin_timestamp_span(&mut self, frame: u64) {
            let qbo = self.supports_query_buffer_object();
            let mut ring = core::mem::take(&mut self.objects.timestamp_ring);
            ring.begin_span(frame, qbo, |slot| unsafe {
                let gq = gl_dispatch::resolve_internal(InternalProcId::GenQueries)?;
                let qc = gl_dispatch::resolve_internal(InternalProcId::QueryCounter)?;
                if self.objects.queries[slot * 2] == 0 {
                    let gen: GlGenQueriesFn = core::mem::transmute(gq.as_ptr());
                    gen(2, &mut self.objects.queries[slot * 2]);
                }
                let begin_q = self.objects.queries[slot * 2];
                let end_q = self.objects.queries[slot * 2 + 1];
                let counter: GlQueryCounterFn = core::mem::transmute(qc.as_ptr());
                counter(begin_q, GL_TIMESTAMP);
                Some((begin_q, end_q))
            });
            self.objects.timestamp_ring = ring;
        }

        fn end_timestamp_span(&mut self) {
            let mut ring = core::mem::take(&mut self.objects.timestamp_ring);
            let became_pending = ring.end_span(|end_q| unsafe {
                if let Some(qc) = gl_dispatch::resolve_internal(InternalProcId::QueryCounter) {
                    let counter: GlQueryCounterFn = core::mem::transmute(qc.as_ptr());
                    counter(end_q, GL_TIMESTAMP);
                }
            });
            if became_pending {
                add_pending_timings(1);
            }
            self.objects.timestamp_ring = ring;
        }

        fn poll_pending_timestamps(&mut self, increment_age: bool) -> Vec<DeferredTimingRecord> {
            if !self.objects.timestamp_ring.has_pending() {
                return Vec::new();
            }
            let qbo = self.supports_query_buffer_object();
            let saved = if qbo {
                let prev = self.save_query_buffer_binding();
                if prev != 0 {
                    self.set_query_buffer_binding(0);
                }
                Some(prev)
            } else {
                None
            };
            let mut ring = core::mem::take(&mut self.objects.timestamp_ring);
            let resolved = ring.poll_pending(increment_age, |b, e| self.poll_timestamp_pair(b, e));
            self.objects.timestamp_ring = ring;
            if let Some(prev) = saved {
                if prev != 0 {
                    self.set_query_buffer_binding(prev);
                }
            }
            sub_pending_timings(resolved.len());
            resolved
        }

        fn timestamp_summary(&self) -> TimestampSummary {
            self.objects.timestamp_ring.summary()
        }

        fn poll_timestamp_pair(&mut self, begin_q: u32, end_q: u32) -> Option<u64> {
            unsafe {
                let av = gl_dispatch::resolve_internal(InternalProcId::GetQueryObjectuiv)?;
                let res = gl_dispatch::resolve_internal(InternalProcId::GetQueryObjectui64v)?;
                let get_u32: GlGetQueryObjUivFn = core::mem::transmute(av.as_ptr());
                let get_u64: GlGetQueryObjUi64vFn = core::mem::transmute(res.as_ptr());
                let mut avail = 0u32;
                get_u32(end_q, GL_QUERY_RESULT_AVAILABLE, &mut avail);
                if avail == 0 {
                    return None;
                }
                let mut t0 = 0u64;
                let mut t1 = 0u64;
                get_u64(begin_q, GL_QUERY_RESULT, &mut t0);
                get_u64(end_q, GL_QUERY_RESULT, &mut t1);
                Some(t1.saturating_sub(t0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
        depths: Vec<f32>,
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
                depths: vec![0.1, 0.2, 0.5, 0.9, 0.99],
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
        fn read_depth_grid(&mut self, _w: i32, _h: i32) -> Option<Vec<f32>> {
            self.read_depth_calls += 1;
            Some(self.depths.clone())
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
        fn begin_timestamp_span(&mut self, frame: u64) {
            let qbo = self.qbo_supported;
            let next_id = &mut self.next_query_id;
            self.ring.begin_span(frame, qbo, |_slot| {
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
        assert_eq!(completed.frame, 4);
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
        assert_eq!(done.frame, 3);
        assert_eq!(tracer.scoped_frame_count(), 3);
    }

    #[test]
    fn a7_timestamp_ring_defers_pending_slots_times_out_and_drains() {
        let mut backend = MockGlBackend {
            qbo_supported: true,
            poll_ready: false,
            ..Default::default()
        };
        backend.begin_timestamp_span(2);
        backend.end_timestamp_span();
        assert!(backend.ring.has_pending());
        assert_eq!(backend.poll_pending_timestamps(true).len(), 0);
        assert!(backend.qbo_ops.contains(&0));
        assert!(backend.qbo_ops.contains(&99));

        // Still pending slot must NOT be overwritten; resolves once ready.
        backend.poll_ready = true;
        let resolved = backend.poll_pending_timestamps(true);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].frame, 2);
        assert_eq!(resolved[0].duration_ns, Some(123_456));
        assert_eq!(resolved[0].status, "ready");
        assert!(!backend.ring.has_pending());

        // Timeout after MAX_PENDING_TIMESTAMP_AGE presents.
        let mut ring = TimestampRing::new();
        ring.begin_span(5, false, |_| Some((1, 2)));
        assert!(ring.end_span(|_| {}));
        let mut out = Vec::new();
        for _ in 0..MAX_PENDING_TIMESTAMP_AGE {
            out.extend(ring.poll_pending(true, |_, _| None));
        }
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].frame, 5);
        assert_eq!(out[0].duration_ns, None);
        assert_eq!(out[0].status, "timeout_unavailable");

        // Teardown drains unresolved pending slots cleanly.
        let mut td_ring = TimestampRing::new();
        td_ring.begin_span(9, false, |_| Some((3, 4)));
        assert!(td_ring.end_span(|_| {}));
        let (drained, pending_cnt) = td_ring.drain_for_teardown(None);
        assert_eq!(pending_cnt, 1);
        assert_eq!(drained[0].frame, 9);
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
        assert_eq!(done1.frame, 1);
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
        assert_eq!(done2.frame, 2);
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
        assert_eq!(done.frame, 2);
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
}
