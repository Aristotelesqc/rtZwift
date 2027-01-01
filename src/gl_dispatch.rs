//! Per-context (`HGLRC`) modern OpenGL 1.2–4.6 & WGL ARB dispatch registry.
//!
//! Strictly implements ADR 0002 §2–§3:
//! - Stores `Arc<ModernGlTable>` per `HGLRC` with a global generation counter.
//! - Lock-free thread-local dispatch cache holding `Arc<ModernGlTable>` (never a
//!   raw pointer into the global `HashMap`). Warm wrapper calls borrow it; only
//!   a context/epoch change or active tracing clones the `Arc`.
//! - Always refreshes `CURRENT_HGLRC` from the real `wglGetCurrentContext()`.
//! - Pre-forward `wglDeleteContext(hglrc)` teardown: deletes proxy GL objects
//!   before forwarding only when `hglrc` is current; evicts CPU-side map entries
//!   after forwarding only when `wglDeleteContext` succeeds (`TRUE`).
//! - Filters Windows `wglGetProcAddress` sentinel values (`0..=3`, `-1`).
//! - Records distinct unwrapped `wglGetProcAddress` names for measured coverage.

use core::ffi::c_void;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_UNWRAPPED_NAMES: usize = 512;

/// Returns `true` for Windows `wglGetProcAddress` failure sentinel values.
#[inline]
pub fn is_wgl_sentinel(addr: usize) -> bool {
    addr <= 3 || addr == usize::MAX
}

/// Records whether the call supplied text using only argument metadata.
/// The original pointer is forwarded to the driver without being dereferenced here.
#[cfg(any(windows, test))]
pub(crate) fn debug_label_supplied(len: i32, ptr: *const u8) -> bool {
    len != 0 && !ptr.is_null()
}

/// All modern OpenGL and WGL ARB entrypoints wrapped by ADR 0002 §3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum ModernProcId {
    BindFramebuffer = 0,
    BindFramebufferExt,
    BlitFramebuffer,
    BlitFramebufferExt,
    BlitNamedFramebuffer,
    DrawBuffers,
    ClearBufferfv,
    ClearBufferiv,
    ClearBufferuiv,
    ClearBufferfi,
    FramebufferTexture,
    FramebufferTexture2D,
    FramebufferTextureLayer,
    FramebufferRenderbuffer,
    CopyImageSubData,
    DispatchCompute,
    ClipControl,
    DepthRangef,
    Enablei,
    Disablei,
    BlendFuncSeparate,
    BlendFunci,
    BlendFuncSeparatei,
    StencilFuncSeparate,
    StencilOpSeparate,
    StencilMaskSeparate,
    BeginConditionalRender,
    EndConditionalRender,
    BeginConditionalRenderNv,
    EndConditionalRenderNv,
    UseProgram,
    BindBufferBase,
    BindBufferRange,
    DrawRangeElements,
    DrawRangeElementsBaseVertex,
    DrawElementsBaseVertex,
    DrawElementsInstanced,
    DrawElementsInstancedBaseVertex,
    DrawArraysInstanced,
    MultiDrawArrays,
    MultiDrawElements,
    MultiDrawElementsBaseVertex,
    DrawArraysIndirect,
    DrawElementsIndirect,
    PushDebugGroup,
    PopDebugGroup,
    ObjectLabel,
    WglCreateContextAttribsArb,
    WglMakeContextCurrentArb,
}

pub const MODERN_PROC_COUNT: usize = 49;

pub const MODERN_PROC_NAMES: [&str; MODERN_PROC_COUNT] = [
    "glBindFramebuffer",
    "glBindFramebufferEXT",
    "glBlitFramebuffer",
    "glBlitFramebufferEXT",
    "glBlitNamedFramebuffer",
    "glDrawBuffers",
    "glClearBufferfv",
    "glClearBufferiv",
    "glClearBufferuiv",
    "glClearBufferfi",
    "glFramebufferTexture",
    "glFramebufferTexture2D",
    "glFramebufferTextureLayer",
    "glFramebufferRenderbuffer",
    "glCopyImageSubData",
    "glDispatchCompute",
    "glClipControl",
    "glDepthRangef",
    "glEnablei",
    "glDisablei",
    "glBlendFuncSeparate",
    "glBlendFunci",
    "glBlendFuncSeparatei",
    "glStencilFuncSeparate",
    "glStencilOpSeparate",
    "glStencilMaskSeparate",
    "glBeginConditionalRender",
    "glEndConditionalRender",
    "glBeginConditionalRenderNV",
    "glEndConditionalRenderNV",
    "glUseProgram",
    "glBindBufferBase",
    "glBindBufferRange",
    "glDrawRangeElements",
    "glDrawRangeElementsBaseVertex",
    "glDrawElementsBaseVertex",
    "glDrawElementsInstanced",
    "glDrawElementsInstancedBaseVertex",
    "glDrawArraysInstanced",
    "glMultiDrawArrays",
    "glMultiDrawElements",
    "glMultiDrawElementsBaseVertex",
    "glDrawArraysIndirect",
    "glDrawElementsIndirect",
    "glPushDebugGroup",
    "glPopDebugGroup",
    "glObjectLabel",
    "wglCreateContextAttribsARB",
    "wglMakeContextCurrentARB",
];

impl ModernProcId {
    pub fn from_name(name: &str) -> Option<Self> {
        let idx = MODERN_PROC_NAMES.iter().position(|&n| n == name)?;
        Self::from_index(idx)
    }

    pub fn from_index(idx: usize) -> Option<Self> {
        if idx >= MODERN_PROC_COUNT {
            return None;
        }
        // Safety: ModernProcId is `#[repr(usize)]` with contiguous discriminants 0..MODERN_PROC_COUNT.
        Some(unsafe { core::mem::transmute::<usize, Self>(idx) })
    }

    #[inline]
    pub fn name(self) -> &'static str {
        MODERN_PROC_NAMES[self as usize]
    }
}

/// Internal modern GL probes resolved lazily per context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum InternalProcId {
    BindBuffer = 0,
    BindFramebuffer,
    BindRenderbuffer,
    BlitFramebuffer,
    CheckFramebufferStatus,
    ClampColor,
    DeleteFramebuffers,
    DeleteQueries,
    Disablei,
    Enablei,
    FramebufferTexture2D,
    GenFramebuffers,
    GenQueries,
    GetActiveUniform,
    GetActiveUniformBlockName,
    GetFramebufferAttachmentParamiv,
    GetProgramiv,
    GetQueryObjectui64v,
    GetQueryObjectuiv,
    GetRenderbufferParamiv,
    GetStringi,
    GetTextureLevelParameteriv,
    IsEnabledi,
    QueryCounter,
}

pub const INTERNAL_PROC_COUNT: usize = 24;

const INTERNAL_PROC_NAMES: [&str; INTERNAL_PROC_COUNT] = [
    "glBindBuffer",
    "glBindFramebuffer",
    "glBindRenderbuffer",
    "glBlitFramebuffer",
    "glCheckFramebufferStatus",
    "glClampColor",
    "glDeleteFramebuffers",
    "glDeleteQueries",
    "glDisablei",
    "glEnablei",
    "glFramebufferTexture2D",
    "glGenFramebuffers",
    "glGenQueries",
    "glGetActiveUniform",
    "glGetActiveUniformBlockName",
    "glGetFramebufferAttachmentParameteriv",
    "glGetProgramiv",
    "glGetQueryObjectui64v",
    "glGetQueryObjectuiv",
    "glGetRenderbufferParameteriv",
    "glGetStringi",
    "glGetTextureLevelParameteriv",
    "glIsEnabledi",
    "glQueryCounter",
];

/// Per-`HGLRC` dispatch slots owned via `Arc`.
pub struct ModernGlTable {
    pub slots: [AtomicUsize; MODERN_PROC_COUNT],
    pub internal: [AtomicUsize; INTERNAL_PROC_COUNT],
    /// Lock-free per-context conditional-render state (updated without locking `FRAME_TRACER`).
    pub conditional_render_active: AtomicBool,
    sentinel_logged: [AtomicBool; MODERN_PROC_COUNT],
    #[cfg(windows)]
    pub proxy_objects: Mutex<crate::tracer::real_gl::ProxyGlObjects>,
    /// The proof pass of this context (ADR 0003).
    #[cfg(windows)]
    pub pass: Mutex<crate::proof::pass::PassContext>,
}

impl Default for ModernGlTable {
    fn default() -> Self {
        Self {
            slots: [const { AtomicUsize::new(0) }; MODERN_PROC_COUNT],
            internal: [const { AtomicUsize::new(0) }; INTERNAL_PROC_COUNT],
            conditional_render_active: AtomicBool::new(false),
            sentinel_logged: [const { AtomicBool::new(false) }; MODERN_PROC_COUNT],
            #[cfg(windows)]
            proxy_objects: Mutex::new(crate::tracer::real_gl::ProxyGlObjects::default()),
            #[cfg(windows)]
            pass: Mutex::default(),
        }
    }
}

impl ModernGlTable {
    pub fn store_modern(&self, id: ModernProcId, addr: usize) {
        if !is_wgl_sentinel(addr) {
            self.slots[id as usize].store(addr, Ordering::Release);
        }
    }

    pub fn load_modern(&self, id: ModernProcId) -> Option<NonNull<c_void>> {
        let addr = self.slots[id as usize].load(Ordering::Acquire);
        if is_wgl_sentinel(addr) {
            None
        } else {
            NonNull::new(addr as *mut c_void)
        }
    }

    pub fn log_sentinel_miss_once(&self, id: ModernProcId) -> bool {
        !self.sentinel_logged[id as usize].swap(true, Ordering::Relaxed)
    }
}

/// Thread-local dispatch cache holding an `Arc<ModernGlTable>` (never a raw pointer).
#[derive(Default)]
struct TlsDispatchCache {
    hglrc: usize,
    generation: u64,
    table: Option<Arc<ModernGlTable>>,
}

impl TlsDispatchCache {
    /// Borrows the cached table if it is still valid for `generation`.
    #[inline]
    fn hit(&self, generation: u64) -> Option<(usize, &Arc<ModernGlTable>)> {
        if self.hglrc == 0 || self.generation != generation {
            return None;
        }
        self.table.as_ref().map(|table| (self.hglrc, table))
    }
}

/// Injectable registry holding per-context `Arc<ModernGlTable>` instances.
pub struct DispatchRegistry {
    tables: Mutex<HashMap<usize, Arc<ModernGlTable>>>,
    generation: AtomicU64,
    unwrapped_names: Mutex<HashSet<String>>,
}

impl Default for DispatchRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DispatchRegistry {
    pub fn new() -> Self {
        Self {
            tables: Mutex::new(HashMap::new()),
            generation: AtomicU64::new(1),
            unwrapped_names: Mutex::new(HashSet::new()),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn get_or_create_with_gen(&self, hglrc: usize) -> Option<(Arc<ModernGlTable>, u64)> {
        if hglrc == 0 {
            return None;
        }
        let mut guard = self.tables.lock().ok()?;
        if let Some(existing) = guard.get(&hglrc) {
            let gen = self.generation.load(Ordering::Acquire);
            return Some((Arc::clone(existing), gen));
        }
        let table = Arc::new(ModernGlTable::default());
        guard.insert(hglrc, Arc::clone(&table));
        let gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        Some((table, gen))
    }

    pub fn get_or_create(&self, hglrc: usize) -> Option<Arc<ModernGlTable>> {
        self.get_or_create_with_gen(hglrc).map(|(t, _)| t)
    }

    pub fn get(&self, hglrc: usize) -> Option<Arc<ModernGlTable>> {
        if hglrc == 0 {
            return None;
        }
        self.tables.lock().ok()?.get(&hglrc).map(Arc::clone)
    }

    /// Evicts CPU-side map entry only when `wglDeleteContext` succeeded (`deleted == true`).
    pub fn on_delete_result(&self, hglrc: usize, deleted: bool) -> bool {
        if !deleted || hglrc == 0 {
            return false;
        }
        let removed = self
            .tables
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&hglrc))
            .is_some();
        if removed {
            self.generation.fetch_add(1, Ordering::Release);
        }
        removed
    }

    pub fn record_unwrapped_name(&self, name: &str) {
        if name.is_empty() {
            return;
        }
        if let Ok(mut set) = self.unwrapped_names.lock() {
            if set.len() < MAX_UNWRAPPED_NAMES && !set.contains(name) {
                set.insert(name.to_owned());
            }
        }
    }

    pub fn collect_unwrapped_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .unwrapped_names
            .lock()
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default();
        names.sort();
        names
    }
}

/// Core testable `wglDeleteContext` ordering logic (pre-forward GL teardown vs. post-forward eviction).
pub fn execute_delete_context<G, D, F>(
    target_hglrc: usize,
    current_hglrc: usize,
    registry: &DispatchRegistry,
    delete_owned_gl_objects: G,
    real_delete: F,
    refresh_tls: D,
) -> i32
where
    G: FnOnce(&Arc<ModernGlTable>),
    F: FnOnce() -> i32,
    D: FnOnce(),
{
    if target_hglrc != 0 && target_hglrc == current_hglrc {
        if let Some(table) = registry.get(target_hglrc) {
            delete_owned_gl_objects(&table);
        }
    }
    let result = real_delete();
    registry.on_delete_result(target_hglrc, result != 0);
    refresh_tls();
    result
}

static GLOBAL_REGISTRY: OnceLock<DispatchRegistry> = OnceLock::new();

pub fn registry() -> &'static DispatchRegistry {
    GLOBAL_REGISTRY.get_or_init(DispatchRegistry::new)
}

thread_local! {
    static TLS_CACHE: RefCell<TlsDispatchCache> = RefCell::new(TlsDispatchCache::default());
}

/// Updates the lock-free TLS cache to point to `hglrc` (read from real `wglGetCurrentContext()`).
pub fn set_tls_current_hglrc(hglrc: usize) {
    let (table, gen) = if hglrc == 0 {
        (None, registry().generation())
    } else {
        match registry().get_or_create_with_gen(hglrc) {
            Some((t, g)) => (Some(t), g),
            None => (None, registry().generation()),
        }
    };
    let _ = TLS_CACHE.try_with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            cache.hglrc = hglrc;
            cache.generation = gen;
            cache.table = table;
        }
    });
}

/// Runs `f` on the cached table if the lock-free TLS dispatch cache matches the
/// global generation. Never clones the `Arc`, calls `wglGetCurrentContext()`,
/// or acquires a mutex.
///
/// The cache stays borrowed while `f` runs, so `f` must not refresh it.
#[inline]
fn with_tls_hit<R>(f: impl FnOnce(usize, &Arc<ModernGlTable>) -> R) -> Option<R> {
    let gen = registry().generation();
    TLS_CACHE
        .try_with(|cell| {
            let cache = cell.try_borrow().ok()?;
            cache.hit(gen).map(|(hglrc, table)| f(hglrc, table))
        })
        .ok()
        .flatten()
}

/// Returns an owned `Arc<ModernGlTable>` for the current thread's `HGLRC`, for
/// callers that keep the table while running GL or proxy work. Per-call warm
/// paths use [`with_tls_hit`] instead.
///
/// `hglrc_fallback` is evaluated lazily only on a TLS cache miss, so warm hits
/// never call `wglGetCurrentContext()`.
pub fn current_table<F: FnOnce() -> usize>(
    hglrc_fallback: F,
) -> Option<(usize, Arc<ModernGlTable>)> {
    if let Some(hit) = with_tls_hit(|hglrc, table| (hglrc, Arc::clone(table))) {
        return Some(hit);
    }
    let hglrc = hglrc_fallback();
    if hglrc == 0 {
        return None;
    }
    set_tls_current_hglrc(hglrc);
    TLS_CACHE
        .try_with(|cell| {
            let cache = cell.try_borrow().ok()?;
            cache.table.as_ref().map(|t| (cache.hglrc, Arc::clone(t)))
        })
        .ok()
        .flatten()
}

pub fn collect_unwrapped_wgl_procs() -> Vec<String> {
    registry().collect_unwrapped_names()
}

#[cfg(windows)]
mod platform {
    use super::*;
    use core::ffi::c_char;
    use std::ffi::CStr;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::Graphics::Gdi::HDC;
    use windows_sys::Win32::Graphics::OpenGL::HGLRC;

    use crate::config::LogLevel;
    use crate::exports::{
        IDX_WGL_GET_CURRENT_CONTEXT, IDX_WGL_GET_CURRENT_DC, IDX_WGL_GET_PROC_ADDRESS,
    };
    use crate::hooks;
    use crate::logging;
    use crate::system_gl::{try_resolve_probe_export_ptr, LastErrorGuard};
    use crate::tracer::EventKind;

    type WglGetCurrentContextFn = unsafe extern "system" fn() -> HGLRC;
    type WglGetCurrentDcFn = unsafe extern "system" fn() -> HDC;
    type WglGetProcAddressFn = unsafe extern "system" fn(*const u8) -> *const c_void;

    static WGL_CREATE_CONTEXT_ATTRIBS_ARB_FALLBACK: AtomicUsize = AtomicUsize::new(0);
    static WGL_MAKE_CONTEXT_CURRENT_ARB_FALLBACK: AtomicUsize = AtomicUsize::new(0);

    pub fn real_current_hglrc() -> usize {
        unsafe {
            let Some(p) = try_resolve_probe_export_ptr(IDX_WGL_GET_CURRENT_CONTEXT) else {
                return 0;
            };
            let f: WglGetCurrentContextFn = core::mem::transmute(p.as_ptr());
            f() as usize
        }
    }

    pub fn real_current_dc() -> HDC {
        unsafe {
            let Some(p) = try_resolve_probe_export_ptr(IDX_WGL_GET_CURRENT_DC) else {
                return core::ptr::null_mut();
            };
            let f: WglGetCurrentDcFn = core::mem::transmute(p.as_ptr());
            f()
        }
    }

    /// Always refreshes TLS `CURRENT_HGLRC` from the real `wglGetCurrentContext()`.
    pub fn refresh_current_context() {
        set_tls_current_hglrc(real_current_hglrc());
    }

    /// The driver's own address, or a failure value (see [`is_wgl_sentinel`]).
    pub fn real_proc_address(name: &CStr) -> usize {
        real_get_proc_address(name.as_ptr().cast())
    }

    fn real_get_proc_address(name_cstr: *const u8) -> usize {
        unsafe {
            let Some(p) = try_resolve_probe_export_ptr(IDX_WGL_GET_PROC_ADDRESS) else {
                return 0;
            };
            let f: WglGetProcAddressFn = core::mem::transmute(p.as_ptr());
            f(name_cstr) as usize
        }
    }

    fn resolve_modern_slot_cold(id: ModernProcId) -> Option<NonNull<c_void>> {
        let (_, table) = current_table(real_current_hglrc)?;
        if let Some(ptr) = table.load_modern(id) {
            return Some(ptr);
        }
        let name = id.name();
        let mut buf = [0u8; 64];
        if name.len() >= buf.len() {
            return None;
        }
        buf[..name.len()].copy_from_slice(name.as_bytes());
        buf[name.len()] = 0;

        let raw = real_get_proc_address(buf.as_ptr());
        if is_wgl_sentinel(raw) {
            if table.log_sentinel_miss_once(id) {
                logging::log(
                    LogLevel::Warn,
                    &format!("wglGetProcAddress returned sentinel for {name} on active context"),
                );
            }
            return None;
        }
        table.store_modern(id, raw);
        NonNull::new(raw as *mut c_void)
    }

    #[inline]
    fn resolve_modern_slot(id: ModernProcId) -> Option<NonNull<c_void>> {
        // Warm TLS hit: lock-free and guard-free (no LastErrorGuard, no wglGetCurrentContext).
        if let Some(ptr) = with_tls_hit(|_, table| table.load_modern(id)).flatten() {
            return Some(ptr);
        }
        // Cold TLS or slot miss: preserve GetLastError and contain panics.
        let _err = LastErrorGuard::capture();
        match catch_unwind(AssertUnwindSafe(|| resolve_modern_slot_cold(id))) {
            Ok(opt) => opt,
            Err(_) => {
                hooks::disable_after_panic("resolve_modern_slot");
                None
            }
        }
    }

    #[inline]
    fn set_current_conditional_render(active: bool) {
        let warm = with_tls_hit(|_, table| {
            table
                .conditional_render_active
                .store(active, Ordering::Release);
        });
        if warm.is_some() {
            return;
        }
        let _err = LastErrorGuard::capture();
        let res = catch_unwind(AssertUnwindSafe(|| {
            if let Some((_, table)) = current_table(real_current_hglrc) {
                table
                    .conditional_render_active
                    .store(active, Ordering::Release);
            }
        }));
        if res.is_err() {
            hooks::disable_after_panic("set_current_conditional_render");
        }
    }

    /// Lazily resolves an internal modern GL probe for the active context.
    pub fn resolve_internal(id: InternalProcId) -> Option<NonNull<c_void>> {
        let (_, table) = current_table(real_current_hglrc)?;
        let cached = table.internal[id as usize].load(Ordering::Acquire);
        if !is_wgl_sentinel(cached) {
            return NonNull::new(cached as *mut c_void);
        }
        let name = INTERNAL_PROC_NAMES[id as usize];
        let mut buf = [0u8; 64];
        if name.len() >= buf.len() {
            return None;
        }
        buf[..name.len()].copy_from_slice(name.as_bytes());
        buf[name.len()] = 0;
        let raw = real_get_proc_address(buf.as_ptr());
        if is_wgl_sentinel(raw) {
            return None;
        }
        table.internal[id as usize].store(raw, Ordering::Release);
        NonNull::new(raw as *mut c_void)
    }

    /// Records unwrapped names and returns a wrapper pointer for supported modern procs.
    ///
    /// # Safety
    /// If non-null, `name_ptr` must point to a valid NUL-terminated C string.
    pub unsafe fn maybe_wrap_proc(name_ptr: *const u8, real_addr: usize) -> *const c_void {
        if is_wgl_sentinel(real_addr) || name_ptr.is_null() {
            return real_addr as *const c_void;
        }
        let Ok(name) = CStr::from_ptr(name_ptr.cast::<c_char>()).to_str() else {
            return real_addr as *const c_void;
        };
        let Some(id) = ModernProcId::from_name(name) else {
            registry().record_unwrapped_name(name);
            return real_addr as *const c_void;
        };
        match id {
            ModernProcId::WglCreateContextAttribsArb => {
                WGL_CREATE_CONTEXT_ATTRIBS_ARB_FALLBACK.store(real_addr, Ordering::Release);
            }
            ModernProcId::WglMakeContextCurrentArb => {
                WGL_MAKE_CONTEXT_CURRENT_ARB_FALLBACK.store(real_addr, Ordering::Release);
            }
            _ => {}
        }
        if let Some((_, table)) = current_table(real_current_hglrc) {
            table.store_modern(id, real_addr);
        }
        wrapper_for(id)
    }

    #[inline]
    fn with_active_tracer<F: FnOnce()>(f: F) {
        with_active_work(hooks::MASK_TRACING, f);
    }

    /// Runs `f` only if `work` is active. Each kind of work tests its own bit.
    #[inline]
    fn with_active_work<F: FnOnce()>(work: u8, f: F) {
        if hooks::hot_hook_mask() & work == 0 {
            return;
        }
        let _err = LastErrorGuard::capture();
        if catch_unwind(AssertUnwindSafe(f)).is_err() {
            hooks::disable_after_panic(hooks::hook_name_of::<F>());
        }
    }

    unsafe extern "system" fn wrap_bind_framebuffer(target: u32, fbo: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BindFramebuffer) else {
            return;
        };
        with_active_tracer(|| hooks::trace_bind_framebuffer(target, fbo));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(target, fbo);
    }

    unsafe extern "system" fn wrap_bind_framebuffer_ext(target: u32, fbo: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BindFramebufferExt) else {
            return;
        };
        with_active_tracer(|| hooks::trace_bind_framebuffer(target, fbo));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(target, fbo);
    }

    unsafe extern "system" fn wrap_blit_framebuffer(
        sx0: i32,
        sy0: i32,
        sx1: i32,
        sy1: i32,
        dx0: i32,
        dy0: i32,
        dx1: i32,
        dy1: i32,
        mask: u32,
        filter: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlitFramebuffer) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_blit(
                None,
                [sx0, sy0, sx1, sy1],
                [dx0, dy0, dx1, dy1],
                mask,
                filter,
            )
        });
        let f: unsafe extern "system" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32) =
            core::mem::transmute(p.as_ptr());
        f(sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter);
    }

    unsafe extern "system" fn wrap_blit_framebuffer_ext(
        sx0: i32,
        sy0: i32,
        sx1: i32,
        sy1: i32,
        dx0: i32,
        dy0: i32,
        dx1: i32,
        dy1: i32,
        mask: u32,
        filter: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlitFramebufferExt) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_blit(
                None,
                [sx0, sy0, sx1, sy1],
                [dx0, dy0, dx1, dy1],
                mask,
                filter,
            )
        });
        let f: unsafe extern "system" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32) =
            core::mem::transmute(p.as_ptr());
        f(sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter);
    }

    unsafe extern "system" fn wrap_blit_named_framebuffer(
        read_fbo: u32,
        draw_fbo: u32,
        sx0: i32,
        sy0: i32,
        sx1: i32,
        sy1: i32,
        dx0: i32,
        dy0: i32,
        dx1: i32,
        dy1: i32,
        mask: u32,
        filter: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlitNamedFramebuffer) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_blit(
                Some((read_fbo, draw_fbo)),
                [sx0, sy0, sx1, sy1],
                [dx0, dy0, dx1, dy1],
                mask,
                filter,
            )
        });
        let f: unsafe extern "system" fn(
            u32,
            u32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
            u32,
            u32,
        ) = core::mem::transmute(p.as_ptr());
        f(
            read_fbo, draw_fbo, sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter,
        );
    }

    unsafe extern "system" fn wrap_draw_buffers(n: i32, bufs: *const u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawBuffers) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::DrawBuffers { count: n }));
        let f: unsafe extern "system" fn(i32, *const u32) = core::mem::transmute(p.as_ptr());
        f(n, bufs);
    }

    unsafe extern "system" fn wrap_clear_bufferfv(buffer: u32, drawbuffer: i32, value: *const f32) {
        let Some(p) = resolve_modern_slot(ModernProcId::ClearBufferfv) else {
            return;
        };
        with_active_tracer(|| hooks::trace_clear_buffer(buffer, drawbuffer));
        let f: unsafe extern "system" fn(u32, i32, *const f32) = core::mem::transmute(p.as_ptr());
        f(buffer, drawbuffer, value);
    }

    unsafe extern "system" fn wrap_clear_bufferiv(buffer: u32, drawbuffer: i32, value: *const i32) {
        let Some(p) = resolve_modern_slot(ModernProcId::ClearBufferiv) else {
            return;
        };
        with_active_tracer(|| hooks::trace_clear_buffer(buffer, drawbuffer));
        let f: unsafe extern "system" fn(u32, i32, *const i32) = core::mem::transmute(p.as_ptr());
        f(buffer, drawbuffer, value);
    }

    unsafe extern "system" fn wrap_clear_bufferuiv(
        buffer: u32,
        drawbuffer: i32,
        value: *const u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::ClearBufferuiv) else {
            return;
        };
        with_active_tracer(|| hooks::trace_clear_buffer(buffer, drawbuffer));
        let f: unsafe extern "system" fn(u32, i32, *const u32) = core::mem::transmute(p.as_ptr());
        f(buffer, drawbuffer, value);
    }

    unsafe extern "system" fn wrap_clear_bufferfi(
        buffer: u32,
        drawbuffer: i32,
        depth: f32,
        stencil: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::ClearBufferfi) else {
            return;
        };
        with_active_tracer(|| hooks::trace_clear_buffer(buffer, drawbuffer));
        let f: unsafe extern "system" fn(u32, i32, f32, i32) = core::mem::transmute(p.as_ptr());
        f(buffer, drawbuffer, depth, stencil);
    }

    unsafe extern "system" fn wrap_fb_texture(target: u32, att: u32, tex: u32, level: i32) {
        let Some(p) = resolve_modern_slot(ModernProcId::FramebufferTexture) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::FramebufferAttachment {
                target,
                attachment: att,
                object_type: 0x1702,
                name: tex,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, i32) = core::mem::transmute(p.as_ptr());
        f(target, att, tex, level);
    }

    unsafe extern "system" fn wrap_fb_texture_2d(
        target: u32,
        att: u32,
        tex_target: u32,
        tex: u32,
        level: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::FramebufferTexture2D) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::FramebufferAttachment {
                target,
                attachment: att,
                object_type: 0x1702,
                name: tex,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, u32, i32) =
            core::mem::transmute(p.as_ptr());
        f(target, att, tex_target, tex, level);
    }

    unsafe extern "system" fn wrap_fb_texture_layer(
        target: u32,
        att: u32,
        tex: u32,
        level: i32,
        layer: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::FramebufferTextureLayer) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::FramebufferAttachment {
                target,
                attachment: att,
                object_type: 0x1702,
                name: tex,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, i32, i32) =
            core::mem::transmute(p.as_ptr());
        f(target, att, tex, level, layer);
    }

    unsafe extern "system" fn wrap_fb_renderbuffer(target: u32, att: u32, rb_target: u32, rb: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::FramebufferRenderbuffer) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::FramebufferAttachment {
                target,
                attachment: att,
                object_type: 0x8D41,
                name: rb,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(target, att, rb_target, rb);
    }

    unsafe extern "system" fn wrap_copy_image_sub_data(
        src_name: u32,
        src_target: u32,
        src_lvl: i32,
        sx: i32,
        sy: i32,
        sz: i32,
        dst_name: u32,
        dst_target: u32,
        dst_lvl: i32,
        dx: i32,
        dy: i32,
        dz: i32,
        w: i32,
        h: i32,
        d: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::CopyImageSubData) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::CopyImage { target: dst_target }));
        let f: unsafe extern "system" fn(
            u32,
            u32,
            i32,
            i32,
            i32,
            i32,
            u32,
            u32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
        ) = core::mem::transmute(p.as_ptr());
        f(
            src_name, src_target, src_lvl, sx, sy, sz, dst_name, dst_target, dst_lvl, dx, dy, dz,
            w, h, d,
        );
    }

    unsafe extern "system" fn wrap_dispatch_compute(x: u32, y: u32, z: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::DispatchCompute) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::DispatchCompute { x, y, z }));
        let f: unsafe extern "system" fn(u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(x, y, z);
    }

    unsafe extern "system" fn wrap_clip_control(origin: u32, depth: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::ClipControl) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::ClipControl {
                origin,
                depth_mode: depth,
            })
        });
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(origin, depth);
    }

    unsafe extern "system" fn wrap_depth_rangef(n: f32, far: f32) {
        let Some(p) = resolve_modern_slot(ModernProcId::DepthRangef) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::DepthRange {
                near: n as f64,
                far: far as f64,
            })
        });
        let f: unsafe extern "system" fn(f32, f32) = core::mem::transmute(p.as_ptr());
        f(n, far);
    }

    unsafe extern "system" fn wrap_enablei(cap: u32, index: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::Enablei) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::Enablei { cap, index }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(cap, index);
    }

    unsafe extern "system" fn wrap_disablei(cap: u32, index: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::Disablei) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::Disablei { cap, index }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(cap, index);
    }

    unsafe extern "system" fn wrap_blend_func_separate(sr: u32, dr: u32, sa: u32, da: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlendFuncSeparate) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::BlendFuncSeparate {
                src_rgb: sr,
                dst_rgb: dr,
                src_alpha: sa,
                dst_alpha: da,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(sr, dr, sa, da);
    }

    unsafe extern "system" fn wrap_blend_funci(buf: u32, src: u32, dst: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlendFunci) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::BlendFunc {
                sfactor: src,
                dfactor: dst,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(buf, src, dst);
    }

    unsafe extern "system" fn wrap_blend_func_separatei(
        buf: u32,
        sr: u32,
        dr: u32,
        sa: u32,
        da: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::BlendFuncSeparatei) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::BlendFuncSeparate {
                src_rgb: sr,
                dst_rgb: dr,
                src_alpha: sa,
                dst_alpha: da,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, u32, u32) =
            core::mem::transmute(p.as_ptr());
        f(buf, sr, dr, sa, da);
    }

    unsafe extern "system" fn wrap_stencil_func_separate(
        face: u32,
        func: u32,
        ref_v: i32,
        mask: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::StencilFuncSeparate) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::StencilFunc {
                func,
                ref_val: ref_v,
                mask,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, i32, u32) = core::mem::transmute(p.as_ptr());
        f(face, func, ref_v, mask);
    }

    unsafe extern "system" fn wrap_stencil_op_separate(
        face: u32,
        sfail: u32,
        dpfail: u32,
        dppass: u32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::StencilOpSeparate) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::StencilOp {
                sfail,
                dpfail,
                dppass,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(face, sfail, dpfail, dppass);
    }

    unsafe extern "system" fn wrap_stencil_mask_separate(face: u32, mask: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::StencilMaskSeparate) else {
            return;
        };
        with_active_tracer(|| hooks::trace_event(EventKind::StencilMask { mask }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(face, mask);
    }

    unsafe extern "system" fn wrap_begin_cond_render(id: u32, mode: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BeginConditionalRender) else {
            return;
        };
        set_current_conditional_render(true);
        with_active_work(hooks::MASK_PROOF_ACTIVE, hooks::note_conditional_render);
        with_active_tracer(|| hooks::trace_event(EventKind::ConditionalRender { active: true }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(id, mode);
    }

    unsafe extern "system" fn wrap_end_cond_render() {
        let Some(p) = resolve_modern_slot(ModernProcId::EndConditionalRender) else {
            return;
        };
        set_current_conditional_render(false);
        with_active_work(hooks::MASK_PROOF_ACTIVE, hooks::note_conditional_render);
        with_active_tracer(|| hooks::trace_event(EventKind::ConditionalRender { active: false }));
        let f: unsafe extern "system" fn() = core::mem::transmute(p.as_ptr());
        f();
    }

    unsafe extern "system" fn wrap_begin_cond_render_nv(id: u32, mode: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BeginConditionalRenderNv) else {
            return;
        };
        set_current_conditional_render(true);
        with_active_work(hooks::MASK_PROOF_ACTIVE, hooks::note_conditional_render);
        with_active_tracer(|| hooks::trace_event(EventKind::ConditionalRender { active: true }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(id, mode);
    }

    unsafe extern "system" fn wrap_end_cond_render_nv() {
        let Some(p) = resolve_modern_slot(ModernProcId::EndConditionalRenderNv) else {
            return;
        };
        set_current_conditional_render(false);
        with_active_work(hooks::MASK_PROOF_ACTIVE, hooks::note_conditional_render);
        with_active_tracer(|| hooks::trace_event(EventKind::ConditionalRender { active: false }));
        let f: unsafe extern "system" fn() = core::mem::transmute(p.as_ptr());
        f();
    }

    unsafe extern "system" fn wrap_use_program(program: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::UseProgram) else {
            return;
        };
        with_active_tracer(|| hooks::trace_use_program(program));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(program);
    }

    unsafe extern "system" fn wrap_bind_buffer_base(target: u32, index: u32, buffer: u32) {
        let Some(p) = resolve_modern_slot(ModernProcId::BindBufferBase) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::BindBufferRange {
                target,
                index,
                buffer,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(target, index, buffer);
    }

    unsafe extern "system" fn wrap_bind_buffer_range(
        target: u32,
        index: u32,
        buffer: u32,
        off: isize,
        size: isize,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::BindBufferRange) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_event(EventKind::BindBufferRange {
                target,
                index,
                buffer,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, isize, isize) =
            core::mem::transmute(p.as_ptr());
        f(target, index, buffer, off, size);
    }

    unsafe extern "system" fn wrap_draw_range_elements(
        mode: u32,
        start: u32,
        end: u32,
        count: i32,
        ty: u32,
        indices: *const c_void,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawRangeElements) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 1,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, i32, u32, *const c_void) =
            core::mem::transmute(p.as_ptr());
        f(mode, start, end, count, ty, indices);
    }

    unsafe extern "system" fn wrap_draw_range_elements_bv(
        mode: u32,
        start: u32,
        end: u32,
        count: i32,
        ty: u32,
        indices: *const c_void,
        bv: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawRangeElementsBaseVertex) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 2,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32, i32, u32, *const c_void, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, start, end, count, ty, indices, bv);
    }

    unsafe extern "system" fn wrap_draw_elements_bv(
        mode: u32,
        count: i32,
        ty: u32,
        indices: *const c_void,
        bv: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawElementsBaseVertex) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 3,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, i32, u32, *const c_void, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, count, ty, indices, bv);
    }

    unsafe extern "system" fn wrap_draw_elements_inst(
        mode: u32,
        count: i32,
        ty: u32,
        indices: *const c_void,
        ic: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawElementsInstanced) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 4,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, i32, u32, *const c_void, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, count, ty, indices, ic);
    }

    unsafe extern "system" fn wrap_draw_elements_inst_bv(
        mode: u32,
        count: i32,
        ty: u32,
        indices: *const c_void,
        ic: i32,
        bv: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawElementsInstancedBaseVertex) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 5,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, i32, u32, *const c_void, i32, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, count, ty, indices, ic, bv);
    }

    unsafe extern "system" fn wrap_draw_arrays_inst(mode: u32, first: i32, count: i32, ic: i32) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawArraysInstanced) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 6,
                mode,
                count,
            })
        });
        let f: unsafe extern "system" fn(u32, i32, i32, i32) = core::mem::transmute(p.as_ptr());
        f(mode, first, count, ic);
    }

    unsafe extern "system" fn wrap_multi_draw_arrays(
        mode: u32,
        first: *const i32,
        count: *const i32,
        drawcount: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::MultiDrawArrays) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 7,
                mode,
                count: drawcount,
            })
        });
        let f: unsafe extern "system" fn(u32, *const i32, *const i32, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, first, count, drawcount);
    }

    unsafe extern "system" fn wrap_multi_draw_elements(
        mode: u32,
        count: *const i32,
        ty: u32,
        indices: *const *const c_void,
        drawcount: i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::MultiDrawElements) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 8,
                mode,
                count: drawcount,
            })
        });
        let f: unsafe extern "system" fn(u32, *const i32, u32, *const *const c_void, i32) =
            core::mem::transmute(p.as_ptr());
        f(mode, count, ty, indices, drawcount);
    }

    unsafe extern "system" fn wrap_multi_draw_elements_bv(
        mode: u32,
        count: *const i32,
        ty: u32,
        indices: *const *const c_void,
        drawcount: i32,
        bv: *const i32,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::MultiDrawElementsBaseVertex) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 9,
                mode,
                count: drawcount,
            })
        });
        let f: unsafe extern "system" fn(
            u32,
            *const i32,
            u32,
            *const *const c_void,
            i32,
            *const i32,
        ) = core::mem::transmute(p.as_ptr());
        f(mode, count, ty, indices, drawcount, bv);
    }

    unsafe extern "system" fn wrap_draw_arrays_indirect(mode: u32, indirect: *const c_void) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawArraysIndirect) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 10,
                mode,
                count: 0,
            })
        });
        let f: unsafe extern "system" fn(u32, *const c_void) = core::mem::transmute(p.as_ptr());
        f(mode, indirect);
    }

    unsafe extern "system" fn wrap_draw_elements_indirect(
        mode: u32,
        ty: u32,
        indirect: *const c_void,
    ) {
        let Some(p) = resolve_modern_slot(ModernProcId::DrawElementsIndirect) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_draw(EventKind::ModernDraw {
                tag: 11,
                mode,
                count: 0,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, *const c_void) =
            core::mem::transmute(p.as_ptr());
        f(mode, ty, indirect);
    }

    unsafe extern "system" fn wrap_push_debug_group(src: u32, id: u32, len: i32, msg: *const u8) {
        let Some(p) = resolve_modern_slot(ModernProcId::PushDebugGroup) else {
            return;
        };
        with_active_tracer(|| hooks::trace_debug_group(true, debug_label_supplied(len, msg)));
        with_active_work(hooks::MASK_PROOF_ACTIVE, || unsafe {
            crate::proof::on_debug_group(len, msg);
        });
        let f: unsafe extern "system" fn(u32, u32, i32, *const u8) =
            core::mem::transmute(p.as_ptr());
        f(src, id, len, msg);
    }

    unsafe extern "system" fn wrap_pop_debug_group() {
        let Some(p) = resolve_modern_slot(ModernProcId::PopDebugGroup) else {
            return;
        };
        with_active_tracer(|| hooks::trace_debug_group(false, false));
        let f: unsafe extern "system" fn() = core::mem::transmute(p.as_ptr());
        f();
    }

    unsafe extern "system" fn wrap_object_label(ident: u32, name: u32, len: i32, label: *const u8) {
        let Some(p) = resolve_modern_slot(ModernProcId::ObjectLabel) else {
            return;
        };
        with_active_tracer(|| {
            hooks::trace_object_label(ident, name, debug_label_supplied(len, label));
        });
        let f: unsafe extern "system" fn(u32, u32, i32, *const u8) =
            core::mem::transmute(p.as_ptr());
        f(ident, name, len, label);
    }

    unsafe extern "system" fn wrap_wgl_create_context_attribs_arb(
        hdc: HDC,
        share: HGLRC,
        attribs: *const i32,
    ) -> HGLRC {
        let ptr = {
            let _incoming_err = LastErrorGuard::capture();
            resolve_modern_slot(ModernProcId::WglCreateContextAttribsArb).or_else(|| {
                let fb = WGL_CREATE_CONTEXT_ATTRIBS_ARB_FALLBACK.load(Ordering::Acquire);
                (!is_wgl_sentinel(fb))
                    .then(|| NonNull::new(fb as *mut c_void))
                    .flatten()
            })
        };
        let Some(p) = ptr else {
            return core::ptr::null_mut();
        };
        let f: unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC =
            core::mem::transmute(p.as_ptr());
        let res = f(hdc, share, attribs);
        let _real_err = LastErrorGuard::capture();
        res
    }

    unsafe extern "system" fn wrap_wgl_make_context_current_arb(
        draw: HDC,
        read: HDC,
        hglrc: HGLRC,
    ) -> BOOL {
        let ptr = {
            let _incoming_err = LastErrorGuard::capture();
            resolve_modern_slot(ModernProcId::WglMakeContextCurrentArb).or_else(|| {
                let fb = WGL_MAKE_CONTEXT_CURRENT_ARB_FALLBACK.load(Ordering::Acquire);
                (!is_wgl_sentinel(fb))
                    .then(|| NonNull::new(fb as *mut c_void))
                    .flatten()
            })
        };
        let Some(p) = ptr else {
            return 0;
        };
        let f: unsafe extern "system" fn(HDC, HDC, HGLRC) -> BOOL =
            core::mem::transmute(p.as_ptr());
        let res = f(draw, read, hglrc);
        let _real_err = LastErrorGuard::capture();
        if catch_unwind(AssertUnwindSafe(refresh_current_context)).is_err() {
            hooks::disable_after_panic("wglMakeContextCurrentARB");
        }
        res
    }

    fn wrapper_for(id: ModernProcId) -> *const c_void {
        match id {
            ModernProcId::BindFramebuffer => wrap_bind_framebuffer as *const c_void,
            ModernProcId::BindFramebufferExt => wrap_bind_framebuffer_ext as *const c_void,
            ModernProcId::BlitFramebuffer => wrap_blit_framebuffer as *const c_void,
            ModernProcId::BlitFramebufferExt => wrap_blit_framebuffer_ext as *const c_void,
            ModernProcId::BlitNamedFramebuffer => wrap_blit_named_framebuffer as *const c_void,
            ModernProcId::DrawBuffers => wrap_draw_buffers as *const c_void,
            ModernProcId::ClearBufferfv => wrap_clear_bufferfv as *const c_void,
            ModernProcId::ClearBufferiv => wrap_clear_bufferiv as *const c_void,
            ModernProcId::ClearBufferuiv => wrap_clear_bufferuiv as *const c_void,
            ModernProcId::ClearBufferfi => wrap_clear_bufferfi as *const c_void,
            ModernProcId::FramebufferTexture => wrap_fb_texture as *const c_void,
            ModernProcId::FramebufferTexture2D => wrap_fb_texture_2d as *const c_void,
            ModernProcId::FramebufferTextureLayer => wrap_fb_texture_layer as *const c_void,
            ModernProcId::FramebufferRenderbuffer => wrap_fb_renderbuffer as *const c_void,
            ModernProcId::CopyImageSubData => wrap_copy_image_sub_data as *const c_void,
            ModernProcId::DispatchCompute => wrap_dispatch_compute as *const c_void,
            ModernProcId::ClipControl => wrap_clip_control as *const c_void,
            ModernProcId::DepthRangef => wrap_depth_rangef as *const c_void,
            ModernProcId::Enablei => wrap_enablei as *const c_void,
            ModernProcId::Disablei => wrap_disablei as *const c_void,
            ModernProcId::BlendFuncSeparate => wrap_blend_func_separate as *const c_void,
            ModernProcId::BlendFunci => wrap_blend_funci as *const c_void,
            ModernProcId::BlendFuncSeparatei => wrap_blend_func_separatei as *const c_void,
            ModernProcId::StencilFuncSeparate => wrap_stencil_func_separate as *const c_void,
            ModernProcId::StencilOpSeparate => wrap_stencil_op_separate as *const c_void,
            ModernProcId::StencilMaskSeparate => wrap_stencil_mask_separate as *const c_void,
            ModernProcId::BeginConditionalRender => wrap_begin_cond_render as *const c_void,
            ModernProcId::EndConditionalRender => wrap_end_cond_render as *const c_void,
            ModernProcId::BeginConditionalRenderNv => wrap_begin_cond_render_nv as *const c_void,
            ModernProcId::EndConditionalRenderNv => wrap_end_cond_render_nv as *const c_void,
            ModernProcId::UseProgram => wrap_use_program as *const c_void,
            ModernProcId::BindBufferBase => wrap_bind_buffer_base as *const c_void,
            ModernProcId::BindBufferRange => wrap_bind_buffer_range as *const c_void,
            ModernProcId::DrawRangeElements => wrap_draw_range_elements as *const c_void,
            ModernProcId::DrawRangeElementsBaseVertex => {
                wrap_draw_range_elements_bv as *const c_void
            }
            ModernProcId::DrawElementsBaseVertex => wrap_draw_elements_bv as *const c_void,
            ModernProcId::DrawElementsInstanced => wrap_draw_elements_inst as *const c_void,
            ModernProcId::DrawElementsInstancedBaseVertex => {
                wrap_draw_elements_inst_bv as *const c_void
            }
            ModernProcId::DrawArraysInstanced => wrap_draw_arrays_inst as *const c_void,
            ModernProcId::MultiDrawArrays => wrap_multi_draw_arrays as *const c_void,
            ModernProcId::MultiDrawElements => wrap_multi_draw_elements as *const c_void,
            ModernProcId::MultiDrawElementsBaseVertex => {
                wrap_multi_draw_elements_bv as *const c_void
            }
            ModernProcId::DrawArraysIndirect => wrap_draw_arrays_indirect as *const c_void,
            ModernProcId::DrawElementsIndirect => wrap_draw_elements_indirect as *const c_void,
            ModernProcId::PushDebugGroup => wrap_push_debug_group as *const c_void,
            ModernProcId::PopDebugGroup => wrap_pop_debug_group as *const c_void,
            ModernProcId::ObjectLabel => wrap_object_label as *const c_void,
            ModernProcId::WglCreateContextAttribsArb => {
                wrap_wgl_create_context_attribs_arb as *const c_void
            }
            ModernProcId::WglMakeContextCurrentArb => {
                wrap_wgl_make_context_current_arb as *const c_void
            }
        }
    }
}

#[cfg(windows)]
pub use platform::{
    maybe_wrap_proc, real_current_dc, real_current_hglrc, real_proc_address,
    refresh_current_context, resolve_internal,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by each test that changes the global registry. Its generation is
    /// shared, so another test would turn a warm hit into a miss.
    static GLOBAL_REGISTRY: Mutex<()> = Mutex::new(());

    fn lock_global_registry() -> std::sync::MutexGuard<'static, ()> {
        GLOBAL_REGISTRY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn sentinel_filter_rejects_windows_error_values() {
        for sentinel in [0usize, 1, 2, 3, usize::MAX] {
            assert!(is_wgl_sentinel(sentinel));
        }
        assert!(!is_wgl_sentinel(0x1000));
    }

    #[test]
    fn modern_proc_ids_round_trip_names() {
        for (idx, &name) in MODERN_PROC_NAMES.iter().enumerate() {
            let id = ModernProcId::from_name(name).expect("must map name");
            assert_eq!(id as usize, idx);
            assert_eq!(id.name(), name);
        }
        assert!(ModernProcId::from_name("glUnknownCustom").is_none());
    }

    #[test]
    fn delete_context_orders_gl_cleanup_and_retains_entry_on_failure() {
        let reg = DispatchRegistry::new();
        let t_a = reg.get_or_create(0xA).expect("create A");
        let t_b = reg.get_or_create(0xB).expect("create B");
        t_a.store_modern(ModernProcId::UseProgram, 0x1111);
        t_b.store_modern(ModernProcId::UseProgram, 0x2222);

        // Failed delete on current context: GL delete runs pre-forward, CPU entry stays!
        let order = core::cell::RefCell::new(Vec::new());
        let res_fail = execute_delete_context(
            0xA,
            0xA,
            &reg,
            |_| order.borrow_mut().push("gl_delete"),
            || {
                order.borrow_mut().push("real_delete");
                0
            },
            || order.borrow_mut().push("refresh_tls"),
        );
        assert_eq!(res_fail, 0);
        assert_eq!(
            *order.borrow(),
            vec!["gl_delete", "real_delete", "refresh_tls"]
        );
        assert!(reg.get(0xA).is_some(), "failed delete must keep CPU entry");

        // Successful delete on non-current context: ZERO GL delete calls, CPU entry evicted!
        let order_non_cur = core::cell::RefCell::new(Vec::new());
        let res_ok = execute_delete_context(
            0xB,
            0xA,
            &reg,
            |_| order_non_cur.borrow_mut().push("gl_delete"),
            || {
                order_non_cur.borrow_mut().push("real_delete");
                1
            },
            || order_non_cur.borrow_mut().push("refresh_tls"),
        );
        assert_eq!(res_ok, 1);
        assert_eq!(*order_non_cur.borrow(), vec!["real_delete", "refresh_tls"]);
        assert!(
            reg.get(0xB).is_none(),
            "successful delete must evict CPU entry"
        );
    }

    #[test]
    fn sentinel_miss_logs_once_and_unwrapped_names_are_sorted_and_unique() {
        let table = ModernGlTable::default();
        assert!(table.log_sentinel_miss_once(ModernProcId::ClipControl));
        assert!(!table.log_sentinel_miss_once(ModernProcId::ClipControl));

        let reg = DispatchRegistry::new();
        reg.record_unwrapped_name("glZExt");
        reg.record_unwrapped_name("glAExt");
        reg.record_unwrapped_name("glAExt");
        assert_eq!(reg.collect_unwrapped_names(), vec!["glAExt", "glZExt"]);
    }

    #[test]
    fn tls_cache_reuses_arc_and_refreshes_on_generation_change() {
        let _registry = lock_global_registry();
        let hglrc_a = 0x51_0001;
        let hglrc_b = 0x51_0002;
        set_tls_current_hglrc(hglrc_a);

        // Warm hit must NOT invoke the fallback closure.
        let mut fallback_calls = 0usize;
        let (id1, t1) = current_table(|| {
            fallback_calls += 1;
            hglrc_b
        })
        .expect("cached A");
        assert_eq!(id1, hglrc_a);
        assert_eq!(fallback_calls, 0);

        // Second warm hit yields the exact same Arc without touching fallback.
        let (id2, t2) = current_table(|| {
            fallback_calls += 1;
            hglrc_b
        })
        .expect("cached A again");
        assert_eq!(id2, hglrc_a);
        assert_eq!(fallback_calls, 0);
        assert!(Arc::ptr_eq(&t1, &t2));

        // Context switch updates TLS cache and generation coherently.
        set_tls_current_hglrc(hglrc_b);
        let (id3, t3) = current_table(|| {
            fallback_calls += 1;
            0
        })
        .expect("cached B");
        assert_eq!(id3, hglrc_b);
        assert_eq!(fallback_calls, 0);
        assert!(!Arc::ptr_eq(&t1, &t3));

        // Clean up global registry entries used by this test.
        registry().on_delete_result(hglrc_a, true);
        registry().on_delete_result(hglrc_b, true);
        set_tls_current_hglrc(0);
    }

    #[test]
    fn warm_tls_hit_borrows_the_table_without_cloning_its_arc() {
        let table = Arc::new(ModernGlTable::default());
        let cache = TlsDispatchCache {
            hglrc: 0x51_0003,
            generation: 7,
            table: Some(Arc::clone(&table)),
        };
        let (hglrc, hit) = cache.hit(7).expect("warm hit");
        assert_eq!(hglrc, 0x51_0003);
        assert!(Arc::ptr_eq(hit, &table));
        assert_eq!(Arc::strong_count(&table), 2, "only this test and the cache");
        assert!(cache.hit(8).is_none(), "stale generation");
    }

    #[test]
    fn tls_helpers_do_not_panic_during_thread_teardown() {
        let _registry = lock_global_registry();
        const TEARDOWN_HGLRC: usize = 0x51_00FF;
        let ran = Arc::new(AtomicBool::new(false));
        let ran_thread = Arc::clone(&ran);

        struct TeardownProbe(Option<Arc<AtomicBool>>);

        impl Drop for TeardownProbe {
            fn drop(&mut self) {
                if let Some(flag) = self.0.take() {
                    let _ = with_tls_hit(|_, _| ());
                    set_tls_current_hglrc(TEARDOWN_HGLRC);
                    set_tls_current_hglrc(0);
                    flag.store(true, Ordering::Release);
                }
            }
        }

        thread_local! {
            static TEARDOWN_PROBE: RefCell<TeardownProbe> = const { RefCell::new(TeardownProbe(None)) };
        }

        let handle = std::thread::spawn(move || {
            // Register TEARDOWN_PROBE before TLS_CACHE so LIFO TLS teardown
            // destroys TLS_CACHE first.
            let _ = TEARDOWN_PROBE.try_with(|cell| {
                cell.borrow_mut().0 = Some(ran_thread);
            });
            set_tls_current_hglrc(TEARDOWN_HGLRC);
            assert!(with_tls_hit(|_, _| ()).is_some());
        });

        handle
            .join()
            .expect("thread teardown must not panic when calling TLS cache helpers");
        registry().on_delete_result(TEARDOWN_HGLRC, true);
        assert!(ran.load(Ordering::Acquire));
    }

    #[test]
    fn internal_proc_ids_match_names_array() {
        assert_eq!(INTERNAL_PROC_NAMES.len(), INTERNAL_PROC_COUNT);
        assert_eq!(
            INTERNAL_PROC_NAMES[InternalProcId::GetActiveUniformBlockName as usize],
            "glGetActiveUniformBlockName"
        );
        assert!(!INTERNAL_PROC_NAMES.contains(&"glGetTextureParameteriv"));
    }
}
