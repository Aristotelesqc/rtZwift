//! Driver backend: resolves real OpenGL entrypoints and issues every proxy-owned GL call.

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
type GlGetActiveUniformBlockNameFn = unsafe extern "system" fn(u32, u32, i32, *mut i32, *mut u8);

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
            let (out, pending_drained) = self.timestamp_ring.drain_for_teardown(Some(&mut poll_fn));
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

/// Runs `query` while `fbo` is the draw framebuffer, then restores `bound`.
///
/// `GL_DOUBLEBUFFER`, `GL_SAMPLE_BUFFERS` and `GL_SAMPLES` describe the bound draw
/// framebuffer, which is not always the one being sampled: the host can leave an
/// FBO bound while the window still holds the image to present.
pub(super) fn query_draw_fbo<T>(
    fbo: u32,
    bound: u32,
    bind: impl Fn(u32),
    query: impl FnOnce() -> T,
) -> T {
    if fbo == bound {
        return query();
    }
    bind(fbo);
    let value = query();
    bind(bound);
    value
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

    /// See [`query_draw_fbo`]. Before GL 3.0 there is no framebuffer binding.
    unsafe fn with_draw_fbo<T>(&mut self, fbo: u32, query: impl FnOnce(&Self) -> T) -> T {
        if self.gl_version() < (3, 0) {
            return query(self);
        }
        let bound = self.get_int(GL_DRAW_FRAMEBUFFER_BINDING) as u32;
        let this = &*self;
        query_draw_fbo(
            fbo,
            bound,
            |target| this.bind_framebuffer(GL_DRAW_FRAMEBUFFER, target),
            || query(this),
        )
    }

    unsafe fn is_window_double_buffered(&mut self) -> bool {
        self.with_draw_fbo(0, |gl| gl.get_bool(GL_DOUBLEBUFFER))
    }

    unsafe fn canonical_read_buffer(&mut self, fbo: u32) -> u32 {
        if fbo != 0 {
            GL_COLOR_ATTACHMENT0
        } else if self.is_window_double_buffered() {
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
                if self.is_window_double_buffered() {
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

    fn query_sample_buffers(&mut self, fbo: u32) -> (i32, i32) {
        unsafe {
            if self.gl_version() >= (1, 3) {
                self.with_draw_fbo(fbo, |gl| {
                    (gl.get_int(GL_SAMPLE_BUFFERS), gl.get_int(GL_SAMPLES))
                })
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
                if self.is_window_double_buffered() {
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
                            let bind_rb: GlBindRenderbufferFn = core::mem::transmute(bp.as_ptr());
                            bind_rb(GL_RENDERBUFFER, obj_name as u32);
                        }
                        let get_rb: GlGetRbParamivFn = core::mem::transmute(rp.as_ptr());
                        get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_WIDTH, &mut w);
                        get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_HEIGHT, &mut h);
                        get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_INTERNAL_FORMAT, &mut fmt);
                        get_rb(GL_RENDERBUFFER, GL_RENDERBUFFER_SAMPLES, &mut s);
                        if let Some(bp) = bind_rb_ptr {
                            let bind_rb: GlBindRenderbufferFn = core::mem::transmute(bp.as_ptr());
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
                    if let Some(p) = try_resolve_probe_export_ptr(crate::exports::IDX_GL_ENABLE) {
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

    fn ensure_msaa_resolve_target(&mut self, width: i32, height: i32, internal_format: u32) -> u32 {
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

    fn blit_resolve_color(&mut self, src_fbo: u32, dst_fbo: u32, width: i32, height: i32) -> bool {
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
                            let nul_end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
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

    fn begin_timestamp_span(&mut self, capture: CaptureId) {
        let qbo = self.supports_query_buffer_object();
        let mut ring = core::mem::take(&mut self.objects.timestamp_ring);
        ring.begin_span(capture, qbo, |slot| unsafe {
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
