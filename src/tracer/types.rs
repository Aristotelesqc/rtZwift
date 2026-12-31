//! Plain data recorded in a trace: state snapshots, target samples, and the completed bundle.

use super::*;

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageReport {
    pub unhooked_gl11: Vec<String>,
    pub unwrapped_wgl_procs: Vec<String>,
}

/// Identifies one capture of this process. `frame` alone is ambiguous: it starts
/// again at 1 when the host recreates its context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureId {
    /// Increases by one for each capture and is never reused.
    pub number: u64,
    pub frame: u64,
}

#[derive(Debug, Clone)]
pub struct CompletedTrace {
    pub capture: CaptureId,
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
