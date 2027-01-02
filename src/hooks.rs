//! WGL and GL 1.1 passthrough hooks implementing ADR 0001 and ADR 0002 (PR 2a).
//!
//! `HOT_HOOK_MASK` holds ONLY active work bits (`MASK_TRACING`,
//! `MASK_PROOF_ACTIVE`) — never `enabled`. When `HOT_HOOK_MASK == 0`, warm
//! GL 1.1 hooks load directly from `RTZ_DISPATCH_TABLE` and call the real
//! function with zero mutex, allocation, logging, or `LastErrorGuard`.

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::collections::HashSet;

use crate::config::{is_enabled, LoadedConfig};

/// Active frame-tracing bit in [`HOT_HOOK_MASK`].
pub const MASK_TRACING: u8 = 1 << 0;
/// Active proof-pass bit in [`HOT_HOOK_MASK`] (ADR 0003).
pub const MASK_PROOF_ACTIVE: u8 = 1 << 1;

/// Global relaxed atomic work-bit mask (`0` when idle or disabled).
static HOT_HOOK_MASK: AtomicU8 = AtomicU8::new(0);
/// Set permanently if proxy hook work panics inside `catch_unwind`.
static SESSION_PANICKED: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn hot_hook_mask() -> u8 {
    HOT_HOOK_MASK.load(Ordering::Relaxed)
}

#[inline]
pub fn set_tracing_mask(active: bool) {
    if active && !SESSION_PANICKED.load(Ordering::Acquire) {
        HOT_HOOK_MASK.fetch_or(MASK_TRACING, Ordering::Relaxed);
    } else {
        HOT_HOOK_MASK.fetch_and(!MASK_TRACING, Ordering::Relaxed);
    }
}

/// Set once at launch. It does not activate any tracer work.
pub fn set_proof_mask() {
    HOT_HOOK_MASK.fetch_or(MASK_PROOF_ACTIVE, Ordering::SeqCst);
    // A panic on another thread may have cleared the mask in between.
    if SESSION_PANICKED.load(Ordering::SeqCst) {
        HOT_HOOK_MASK.store(0, Ordering::SeqCst);
    }
}

/// Permanently clears all active hook work bits for the session after a panic.
/// The first panic leaves one error line naming `hook`.
pub fn disable_after_panic(hook: &'static str) {
    let first = !SESSION_PANICKED.swap(true, Ordering::AcqRel);
    HOT_HOOK_MASK.store(0, Ordering::Release);
    crate::tracer::disable_tracing_after_panic();
    if first {
        report_hook_panic(hook, |line| {
            crate::logging::log(crate::config::LogLevel::Error, line);
        });
    }
}

/// Name of the hook that owns the closure type `F`, without its wrapper prefix.
/// Lets shared trace helpers name their caller without a parameter at each call.
pub fn hook_name_of<F>() -> &'static str {
    let path = core::any::type_name::<F>().trim_end_matches("::{{closure}}");
    let name = path.rsplit("::").next().unwrap_or(path);
    name.strip_prefix("rtz_hook_")
        .or_else(|| name.strip_prefix("wrap_"))
        .unwrap_or(name)
}

/// Never includes the panic message, which could carry host text. Contains any
/// panic of `log`, because callers are already handling one at the FFI boundary.
fn report_hook_panic(hook: &str, log: impl FnOnce(&str)) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        log(&format!(
            "internal panic in {hook}; frame tracing and proof passes are off until restart"
        ));
    }));
}

/// Tracks distinct `HGLRC` handles seen on `wglMakeCurrent` and on presentation
/// (`wglSwapBuffers` / `wglSwapLayerBuffers`), with bounded capacity and eviction
/// on successful `wglDeleteContext`.
#[derive(Debug)]
pub struct ContextTracker {
    seen: HashSet<usize>,
    presented: HashSet<usize>,
    capacity: usize,
}

impl ContextTracker {
    pub fn new(capacity: usize) -> Self {
        Self {
            seen: HashSet::new(),
            presented: HashSet::new(),
            capacity,
        }
    }

    pub fn record_made_current(&mut self, hglrc_id: usize) -> bool {
        if hglrc_id == 0 || self.seen.len() >= self.capacity {
            return false;
        }
        self.seen.insert(hglrc_id)
    }

    pub fn record_presented(&mut self, hglrc_id: usize) -> bool {
        if hglrc_id == 0 || self.presented.len() >= self.capacity {
            return false;
        }
        self.presented.insert(hglrc_id)
    }

    pub fn evict(&mut self, hglrc_id: usize) {
        self.seen.remove(&hglrc_id);
        self.presented.remove(&hglrc_id);
    }
}

/// Counts successful presentations separately from failed presents.
#[derive(Debug, Default)]
pub struct SwapCounter {
    successful: AtomicU64,
    failed: AtomicU64,
}

impl SwapCounter {
    pub const fn new() -> Self {
        Self {
            successful: AtomicU64::new(0),
            failed: AtomicU64::new(0),
        }
    }

    pub fn record(&self, succeeded: bool) -> Option<u64> {
        if succeeded {
            Some(self.successful.fetch_add(1, Ordering::Relaxed) + 1)
        } else {
            self.failed.fetch_add(1, Ordering::Relaxed);
            None
        }
    }

    pub fn successful_count(&self) -> u64 {
        self.successful.load(Ordering::Relaxed)
    }

    pub fn failed_count(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }
}

/// Parses `(major, minor)` from an OpenGL `GL_VERSION` string.
pub fn parse_gl_version(version_str: &str) -> Option<(i32, i32)> {
    let token = version_str.split_whitespace().next()?;
    let mut parts = token.split('.');
    let major: i32 = parts.next()?.parse().ok()?;
    let minor: i32 = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// Formats `GL_CONTEXT_PROFILE_MASK` (`0x9126`) into a readable label.
pub fn format_profile_mask(major: i32, minor: i32, profile_mask: i32) -> &'static str {
    if (major, minor) < (3, 2) {
        return "Legacy (<3.2)";
    }
    const CORE_BIT: i32 = 0x0000_0001;
    const COMPAT_BIT: i32 = 0x0000_0002;
    let is_core = (profile_mask & CORE_BIT) != 0;
    let is_compat = (profile_mask & COMPAT_BIT) != 0;
    match (is_core, is_compat) {
        (true, false) => "Core",
        (false, true) => "Compatibility",
        (true, true) => "Core+Compatibility",
        (false, false) => "Unspecified",
    }
}

/// Formats `GL_CONTEXT_FLAGS` (`0x821E`) into a readable comma-separated list.
pub fn format_context_flags(major: i32, flags: i32) -> String {
    if major < 3 {
        return "None (<3.0)".to_owned();
    }
    const FORWARD_COMPAT: i32 = 0x0000_0001;
    const DEBUG: i32 = 0x0000_0002;
    const ROBUST_ACCESS: i32 = 0x0000_0004;
    const NO_ERROR: i32 = 0x0000_0008;

    let mut labels = Vec::new();
    if (flags & FORWARD_COMPAT) != 0 {
        labels.push("ForwardCompatible");
    }
    if (flags & DEBUG) != 0 {
        labels.push("Debug");
    }
    if (flags & ROBUST_ACCESS) != 0 {
        labels.push("RobustAccess");
    }
    if (flags & NO_ERROR) != 0 {
        labels.push("NoError");
    }
    if labels.is_empty() {
        "None".to_owned()
    } else {
        labels.join("|")
    }
}

/// Returns `true` if `fu_planes` includes `WGL_SWAP_MAIN_PLANE` (`0x1`).
#[inline]
pub fn is_swap_main_plane(fu_planes: u32) -> bool {
    const WGL_SWAP_MAIN_PLANE: u32 = 0x0000_0001;
    (fu_planes & WGL_SWAP_MAIN_PLANE) != 0
}

#[inline]
pub fn should_log_swap_tick(frame: u64, interval: u64) -> bool {
    frame == 1 || (interval > 0 && frame.is_multiple_of(interval))
}

#[inline]
fn maybe_log_disabled_warning<W: FnOnce()>(loaded: &LoadedConfig, on_disabled_warning: W) {
    if loaded.warning.is_some() {
        on_disabled_warning();
    }
}

/// Shared dispatch control flow for `wglMakeCurrent`.
///
/// `refresh_context` runs after every call while enabled, even a failed one
/// (ADR 0002 §2), and never while disabled.
pub fn dispatch_wgl_make_current<F, W, R, C>(
    loaded: &LoadedConfig,
    hglrc_id: usize,
    real_call: F,
    on_disabled_warning: W,
    refresh_context: R,
    on_active_context: C,
) -> i32
where
    F: FnOnce() -> i32,
    W: FnOnce(),
    R: FnOnce(),
    C: FnOnce(usize),
{
    let result = real_call();
    if !is_enabled(&loaded.config) {
        maybe_log_disabled_warning(loaded, on_disabled_warning);
        return result;
    }
    refresh_context();
    if result != 0 && hglrc_id != 0 {
        on_active_context(hglrc_id);
    }
    result
}

/// Shared dispatch control flow for `wglGetProcAddress`.
pub fn dispatch_wgl_get_proc_address<F, W>(
    loaded: &LoadedConfig,
    real_call: F,
    on_disabled_warning: W,
) -> usize
where
    F: FnOnce() -> usize,
    W: FnOnce(),
{
    let result = real_call();
    if !is_enabled(&loaded.config) {
        maybe_log_disabled_warning(loaded, on_disabled_warning);
    }
    result
}

/// Shared dispatch control flow for `wglSwapBuffers` / `wglSwapLayerBuffers`.
pub fn dispatch_wgl_swap_buffers<F, W, L>(
    loaded: &LoadedConfig,
    real_call: F,
    on_disabled_warning: W,
    on_active_swap: L,
) -> i32
where
    F: FnOnce() -> i32,
    W: FnOnce(),
    L: FnOnce(i32),
{
    let result = real_call();
    if !is_enabled(&loaded.config) {
        maybe_log_disabled_warning(loaded, on_disabled_warning);
        return result;
    }
    on_active_swap(result);
    result
}

/// Shared dispatch control flow for `wglDeleteContext`.
pub fn dispatch_wgl_delete_context<F, W, E>(
    loaded: &LoadedConfig,
    hglrc_id: usize,
    real_call: F,
    on_disabled_warning: W,
    on_deleted: E,
) -> i32
where
    F: FnOnce() -> i32,
    W: FnOnce(),
    E: FnOnce(usize),
{
    let result = real_call();
    if !is_enabled(&loaded.config) {
        maybe_log_disabled_warning(loaded, on_disabled_warning);
        return result;
    }
    if result != 0 && hglrc_id != 0 {
        on_deleted(hglrc_id);
    }
    result
}

#[cfg(windows)]
mod platform {
    use super::*;
    use core::ffi::{c_void, CStr};
    use core::ptr::{self, NonNull};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{WindowFromDC, HDC};
    use windows_sys::Win32::Graphics::OpenGL::HGLRC;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetForegroundWindow};

    use crate::config::{global_config, LogLevel};
    use crate::exports::*;
    use crate::gl_dispatch;
    use crate::logging;
    use crate::system_gl::{
        collect_unhooked_gl11_calls, try_get_cached_export_ptr, try_resolve_export_ptr,
        try_resolve_probe_export_ptr, LastErrorGuard,
    };
    use crate::trace_writer;
    use crate::tracer::real_gl::{ProxyGlObjects, RealGlBackend};
    use crate::tracer::{CoverageReport, EventKind, FrameTracer, GlProbeBackend, PresentScope};

    const GL_VENDOR: u32 = 0x1F00;
    const GL_RENDERER: u32 = 0x1F01;
    const GL_VERSION: u32 = 0x1F02;
    const GL_MAJOR_VERSION: u32 = 0x821B;
    const GL_MINOR_VERSION: u32 = 0x821C;
    const GL_CONTEXT_FLAGS: u32 = 0x821E;
    const GL_CONTEXT_PROFILE_MASK: u32 = 0x9126;
    const MAX_TRACKED_CONTEXTS: usize = 256;

    type WglMakeCurrentFn = unsafe extern "system" fn(HDC, HGLRC) -> BOOL;
    type WglGetProcAddressFn = unsafe extern "system" fn(*const u8) -> *const c_void;
    type WglSwapBuffersFn = unsafe extern "system" fn(HDC) -> BOOL;
    type WglSwapLayerBuffersFn = unsafe extern "system" fn(HDC, u32) -> BOOL;
    type WglSwapMultipleBuffersFn = unsafe extern "system" fn(u32, *const c_void) -> u32;
    type WglDeleteContextFn = unsafe extern "system" fn(HGLRC) -> BOOL;
    type GlGetStringFn = unsafe extern "system" fn(u32) -> *const u8;
    type GlGetIntegervFn = unsafe extern "system" fn(u32, *mut i32);

    static CONTEXT_TRACKER: OnceLock<Mutex<ContextTracker>> = OnceLock::new();
    static FRAME_TRACER: OnceLock<Mutex<FrameTracer>> = OnceLock::new();
    static SWAP_COUNTER: SwapCounter = SwapCounter::new();
    static SWAP_MULTIPLE_LOGGED: AtomicBool = AtomicBool::new(false);
    static TRACE_ON_FRAME_DONE: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static IN_SWAP_LAYER: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }

    struct SwapLayerGuard;

    impl SwapLayerGuard {
        fn enter() -> Self {
            let _ = IN_SWAP_LAYER.try_with(|flag| flag.set(true));
            Self
        }
    }

    impl Drop for SwapLayerGuard {
        fn drop(&mut self) {
            let _ = IN_SWAP_LAYER.try_with(|flag| flag.set(false));
        }
    }

    fn tracker() -> &'static Mutex<ContextTracker> {
        CONTEXT_TRACKER.get_or_init(|| Mutex::new(ContextTracker::new(MAX_TRACKED_CONTEXTS)))
    }

    fn tracer() -> &'static Mutex<FrameTracer> {
        FRAME_TRACER.get_or_init(|| Mutex::new(FrameTracer::default()))
    }

    fn resolve_typed_for_call(index: usize) -> Option<NonNull<c_void>> {
        let _incoming_error = LastErrorGuard::capture();
        catch_unwind(AssertUnwindSafe(|| try_resolve_export_ptr(index)))
            .ok()
            .flatten()
    }

    /// Warm GL 1.1 fast-path lookup: zero `LastErrorGuard` when already cached.
    #[inline]
    fn resolve_gl11_fast(index: usize) -> Option<NonNull<c_void>> {
        if let Some(ptr) = try_get_cached_export_ptr(index) {
            return Some(ptr);
        }
        resolve_typed_for_call(index)
    }

    /// Resolves the calling thread's active `(hglrc, hwnd)` pair.
    pub fn current_present_scope() -> Option<PresentScope> {
        let hglrc = gl_dispatch::real_current_hglrc();
        if hglrc == 0 {
            return None;
        }
        let hdc = gl_dispatch::real_current_dc();
        if hdc.is_null() {
            return None;
        }
        let hwnd = unsafe { WindowFromDC(hdc) };
        if hwnd.is_null() {
            return None;
        }
        Some(PresentScope {
            hglrc,
            hwnd: hwnd as usize,
        })
    }

    /// Runs active proxy tracing work only when `HOT_HOOK_MASK != 0` and the
    /// calling thread's active `(hglrc, hwnd)` matches the capturing scope.
    /// Never acquires `LastErrorGuard` on the warm idle fast path.
    #[inline]
    fn run_active_trace<F: FnOnce(&mut FrameTracer)>(f: F) {
        if hot_hook_mask() & MASK_TRACING == 0 {
            return;
        }
        let _err = LastErrorGuard::capture();
        let res = catch_unwind(AssertUnwindSafe(|| {
            let Some(active_scope) = current_present_scope() else {
                return;
            };
            if let Ok(mut guard) = tracer().lock() {
                if guard.is_capturing_for(Some(active_scope)) {
                    f(&mut guard);
                }
            }
        }));
        if res.is_err() {
            disable_after_panic(hook_name_of::<F>());
        }
    }

    #[inline]
    fn run_active_trace_with_gl<F: FnOnce(&mut FrameTracer, &mut RealGlBackend<'_>)>(f: F) {
        if hot_hook_mask() & MASK_TRACING == 0 {
            return;
        }
        let _err = LastErrorGuard::capture();
        let res = catch_unwind(AssertUnwindSafe(|| {
            let Some(active_scope) = current_present_scope() else {
                return;
            };
            let Some((_, table)) = gl_dispatch::current_table(|| active_scope.hglrc) else {
                return;
            };
            let Ok(mut objs) = table.proxy_objects.lock() else {
                return;
            };
            let mut backend = RealGlBackend {
                objects: &mut objs,
                conditional_render_active: &table.conditional_render_active,
            };
            if let Ok(mut guard) = tracer().lock() {
                if guard.is_capturing_for(Some(active_scope)) {
                    f(&mut guard, &mut backend);
                }
            }
        }));
        if res.is_err() {
            disable_after_panic(hook_name_of::<F>());
        }
    }

    /// A conditional rendering call reached the host's current context. Asking
    /// whether it goes into a display list is the one query of the proof work
    /// before a candidate appears (ADR 0003 §3): later, nobody could tell (§2).
    pub fn note_conditional_render() {
        if crate::proof::is_conditional_render_unknown() {
            return;
        }
        let Some((_, table)) = gl_dispatch::current_table(gl_dispatch::real_current_hglrc) else {
            return;
        };
        let Ok(mut objs) = table.proxy_objects.lock() else {
            return;
        };
        let mut backend = RealGlBackend {
            objects: &mut objs,
            conditional_render_active: &table.conditional_render_active,
        };
        if backend.is_compiling_display_list() {
            crate::proof::conditional_render_was_compiled();
        }
    }

    pub fn trace_event(kind: EventKind) {
        run_active_trace(|t| t.record_event(kind));
    }

    pub fn trace_use_program(program: u32) {
        run_active_trace(|t| t.on_use_program(program));
    }

    pub fn trace_bind_framebuffer(target: u32, fbo: u32) {
        run_active_trace_with_gl(|t, b| t.on_bind_framebuffer(target, fbo, b));
    }

    pub fn trace_clear_buffer(buffer: u32, drawbuffer: i32) {
        run_active_trace_with_gl(|t, b| t.on_clear_buffer(buffer, drawbuffer, b));
    }

    pub fn trace_blit(
        named_fbos: Option<(u32, u32)>,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        filter: u32,
    ) {
        run_active_trace_with_gl(|t, b| t.on_blit(named_fbos, src, dst, mask, filter, b));
    }

    pub fn trace_draw(kind: EventKind) {
        run_active_trace_with_gl(|t, b| t.on_draw(kind, b));
    }

    pub fn trace_debug_group(push: bool, has_label: bool) {
        run_active_trace(|t| t.record_debug_group(push, has_label));
    }

    pub fn trace_object_label(identifier: u32, name: u32, has_label: bool) {
        run_active_trace(|t| t.record_object_label(identifier, name, has_label));
    }

    unsafe fn gl_string(gl_get_string: GlGetStringFn, name: u32) -> String {
        let ptr = gl_get_string(name);
        if ptr.is_null() {
            return "<null>".to_owned();
        }
        CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned()
    }

    unsafe fn probe_and_log_context(role: &str, hglrc_id: usize) {
        let Some(get_string_ptr) = try_resolve_probe_export_ptr(IDX_GL_GET_STRING) else {
            return;
        };
        let gl_get_string: GlGetStringFn = core::mem::transmute(get_string_ptr.as_ptr());

        let vendor = gl_string(gl_get_string, GL_VENDOR);
        let renderer = gl_string(gl_get_string, GL_RENDERER);
        let version = gl_string(gl_get_string, GL_VERSION);

        let (mut major, mut minor) = parse_gl_version(&version).unwrap_or((0, 0));
        let mut flags = 0i32;
        let mut profile_mask = 0i32;

        if major >= 3 {
            if let Some(get_int_ptr) = try_resolve_probe_export_ptr(IDX_GL_GET_INTEGERV) {
                let gl_get_integerv: GlGetIntegervFn = core::mem::transmute(get_int_ptr.as_ptr());
                gl_get_integerv(GL_MAJOR_VERSION, &mut major);
                gl_get_integerv(GL_MINOR_VERSION, &mut minor);
                gl_get_integerv(GL_CONTEXT_FLAGS, &mut flags);
                if (major, minor) >= (3, 2) {
                    gl_get_integerv(GL_CONTEXT_PROFILE_MASK, &mut profile_mask);
                }
            }
        }

        let profile_label = format_profile_mask(major, minor, profile_mask);
        let flags_label = format_context_flags(major, flags);

        logging::log(
            LogLevel::Info,
            &format!(
                "GL context ({role}) {hglrc_id:#x}: version={major}.{minor} ({version}) profile={profile_label} flags={flags_label} vendor={vendor} renderer={renderer}"
            ),
        );
    }

    /// Samples `BeforePresent` before the host swaps double buffers so the
    /// backbuffer contents are still valid when read.
    unsafe fn prepare_present_sample(hdc: HDC) {
        if hot_hook_mask() & MASK_TRACING == 0 {
            return;
        }
        let _err = LastErrorGuard::capture();
        let res = catch_unwind(AssertUnwindSafe(|| {
            let current_hglrc = gl_dispatch::real_current_hglrc();
            if current_hglrc == 0 {
                return;
            }
            let hwnd = WindowFromDC(hdc) as usize;
            let Some((_, table)) = gl_dispatch::current_table(|| current_hglrc) else {
                return;
            };
            let Ok(mut objs) = table.proxy_objects.lock() else {
                return;
            };
            let mut backend = RealGlBackend {
                objects: &mut objs,
                conditional_render_active: &table.conditional_render_active,
            };
            if let Ok(mut t) = tracer().lock() {
                t.prepare_present_sample(
                    PresentScope {
                        hglrc: current_hglrc,
                        hwnd,
                    },
                    &mut backend,
                );
            }
        }));
        if res.is_err() {
            disable_after_panic("prepare_present_sample");
        }
    }

    unsafe fn handle_present_swap(hdc: HDC, result: BOOL, source: &str) {
        let loaded = global_config();
        dispatch_wgl_swap_buffers(
            loaded,
            || result,
            logging::ensure_startup_logged,
            |res| {
                if loaded.config.log_level != LogLevel::Off {
                    logging::ensure_startup_logged();
                }
                let Some(frame) = SWAP_COUNTER.record(res != 0) else {
                    return;
                };
                let current_hglrc = gl_dispatch::real_current_hglrc();
                if loaded.config.log_level >= LogLevel::Info && current_hglrc != 0 {
                    let should_probe = tracker()
                        .lock()
                        .map(|mut guard| guard.record_presented(current_hglrc))
                        .unwrap_or(false);
                    if should_probe {
                        probe_and_log_context("presenting", current_hglrc);
                    }
                }
                if should_log_swap_tick(frame, loaded.config.swap_log_interval) {
                    logging::log(
                        LogLevel::Info,
                        &format!("{source} frame={frame} result={res}"),
                    );
                }

                if hot_hook_mask() & MASK_PROOF_ACTIVE != 0 && current_hglrc != 0 {
                    let pair = crate::proof::boundary::Pair {
                        hglrc: current_hglrc,
                        hwnd: WindowFromDC(hdc) as usize,
                    };
                    let summary = should_log_swap_tick(frame, loaded.config.swap_log_interval);
                    crate::proof::on_present(pair, summary);
                }

                // One-shot frame tracer trigger, finalization, and deferred timing polling.
                // Skip ALL Win32 window, GL, and mutex work while Idle with no active work.
                let hotkey_vk = loaded.config.trace_hotkey_vk();
                let needs_frame_trigger = loaded.config.trace_on_frame >= 1
                    && !TRACE_ON_FRAME_DONE.load(Ordering::Relaxed);
                let has_pending_timings = crate::tracer::pending_timings_count() > 0;
                let tracer_needed = hot_hook_mask() & MASK_TRACING != 0
                    || hotkey_vk.is_some()
                    || needs_frame_trigger
                    || has_pending_timings;

                if tracer_needed
                    && current_hglrc != 0
                    && !crate::tracer::is_tracing_disabled_by_panic()
                {
                    let hwnd: HWND = WindowFromDC(hdc);
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    let (win_w, win_h) = if !hwnd.is_null() && GetClientRect(hwnd, &mut rect) != 0 {
                        (rect.right - rect.left, rect.bottom - rect.top)
                    } else {
                        (0, 0)
                    };
                    let is_foreground = !hwnd.is_null() && GetForegroundWindow() == hwnd;
                    let hotkey_down = hotkey_vk
                        .is_some_and(|vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0);
                    let present_scope = PresentScope {
                        hglrc: current_hglrc,
                        hwnd: hwnd as usize,
                    };

                    let maybe_out = (|| {
                        let (_, table) = gl_dispatch::current_table(|| current_hglrc)?;
                        let mut objs = table.proxy_objects.lock().ok()?;
                        let mut backend = RealGlBackend {
                            objects: &mut objs,
                            conditional_render_active: &table.conditional_render_active,
                        };
                        let mut t = tracer().lock().ok()?;
                        let coverage = if t.is_capturing() {
                            CoverageReport {
                                unhooked_gl11: collect_unhooked_gl11_calls()
                                    .into_iter()
                                    .map(str::to_owned)
                                    .collect(),
                                unwrapped_wgl_procs: gl_dispatch::collect_unwrapped_wgl_procs(),
                            }
                        } else {
                            CoverageReport::default()
                        };
                        let (done, mut deferred) = t.on_present_swap(
                            present_scope,
                            res != 0,
                            win_w,
                            win_h,
                            hotkey_down,
                            is_foreground,
                            loaded.config.trace_on_frame,
                            &mut backend,
                            coverage,
                        );
                        let scope_mismatch = t.take_scope_mismatch_warning();
                        let adoption = t.take_scope_adoption();
                        if done.is_none() && has_pending_timings {
                            deferred.extend(t.poll_deferred_timings(present_scope, &mut backend));
                        }
                        set_tracing_mask(t.is_capturing());
                        if loaded.config.trace_on_frame >= 1
                            && t.is_trace_on_frame_fired()
                            && !t.is_capturing()
                        {
                            TRACE_ON_FRAME_DONE.store(true, Ordering::Relaxed);
                        }
                        Some((done, deferred, scope_mismatch, adoption))
                    })();

                    if let Some((maybe_completed, deferred, scope_mismatch, adoption)) = maybe_out {
                        if let Some(adoption) = adoption {
                            let capture = if adoption.abandoned_capture {
                                "; the capture in progress was abandoned"
                            } else {
                                ""
                            };
                            logging::log(
                                LogLevel::Warn,
                                &format!(
                                    "frame tracer switched to scope hglrc={:#x} hwnd={:#x} because its window stopped presenting{capture}",
                                    present_scope.hglrc, present_scope.hwnd
                                ),
                            );
                        }
                        if scope_mismatch {
                            logging::log(
                                LogLevel::Warn,
                                &format!(
                                    "frame tracer ignoring presents from secondary scope hglrc={:#x} hwnd={:#x}; press trace hotkey while focused on that window to switch, or the tracer switches by itself if its window stops presenting",
                                    present_scope.hglrc, present_scope.hwnd
                                ),
                            );
                        }
                        if let Some(completed) = maybe_completed {
                            let _ = trace_writer::submit_trace(completed);
                        }
                        for rec in deferred {
                            let _ = trace_writer::submit_deferred_timing(rec);
                        }
                    }
                }
            },
        );
    }

    // -----------------------------------------------------------------------
    // WGL hooks (6)
    // -----------------------------------------------------------------------

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglMakeCurrent(hdc: HDC, hglrc: HGLRC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_MAKE_CURRENT) else {
            return 0;
        };
        let real_fn: WglMakeCurrentFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(hdc, hglrc);
        let _real_error = LastErrorGuard::capture();

        let res = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            dispatch_wgl_make_current(
                loaded,
                hglrc as usize,
                || result,
                logging::ensure_startup_logged,
                gl_dispatch::refresh_current_context,
                |id| {
                    if loaded.config.log_level < LogLevel::Info {
                        return;
                    }
                    let should_probe = tracker()
                        .lock()
                        .map(|mut guard| guard.record_made_current(id))
                        .unwrap_or(false);
                    if should_probe {
                        probe_and_log_context("made current", id);
                    }
                },
            );
        }));
        if res.is_err() {
            disable_after_panic("wglMakeCurrent");
        }

        result
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglGetProcAddress(
        lpsz_proc: *const u8,
    ) -> *const c_void {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_GET_PROC_ADDRESS) else {
            return ptr::null();
        };
        let real_fn: WglGetProcAddressFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(lpsz_proc);
        let _real_error = LastErrorGuard::capture();

        let wrapped = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            let raw = dispatch_wgl_get_proc_address(
                loaded,
                || result as usize,
                logging::ensure_startup_logged,
            );
            if !is_enabled(&loaded.config) {
                return raw as *const c_void;
            }
            crate::proof::activate();
            gl_dispatch::maybe_wrap_proc(lpsz_proc, raw)
        }));

        match wrapped {
            Ok(ptr) => ptr,
            Err(_) => {
                disable_after_panic("wglGetProcAddress");
                result
            }
        }
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglSwapBuffers(hdc: HDC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_SWAP_BUFFERS) else {
            return 0;
        };
        let real_fn: WglSwapBuffersFn = core::mem::transmute(real_ptr.as_ptr());
        // Some drivers (e.g. Microsoft GDI Generic 1.1) implement
        // wglSwapLayerBuffers by re-entering wglSwapBuffers; avoid double-counting.
        if IN_SWAP_LAYER
            .try_with(core::cell::Cell::get)
            .unwrap_or(false)
        {
            return real_fn(hdc);
        }
        prepare_present_sample(hdc);
        let result = real_fn(hdc);
        let _real_error = LastErrorGuard::capture();

        let res = catch_unwind(AssertUnwindSafe(|| {
            handle_present_swap(hdc, result, "wglSwapBuffers");
        }));
        if res.is_err() {
            disable_after_panic("wglSwapBuffers");
        }

        result
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglSwapLayerBuffers(
        hdc: HDC,
        fu_planes: u32,
    ) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_SWAP_LAYER_BUFFERS) else {
            return 0;
        };
        let main_plane = is_swap_main_plane(fu_planes);
        if main_plane {
            prepare_present_sample(hdc);
        }
        let real_fn: WglSwapLayerBuffersFn = core::mem::transmute(real_ptr.as_ptr());
        let result = {
            let _nested = main_plane.then(SwapLayerGuard::enter);
            real_fn(hdc, fu_planes)
        };
        let _real_error = LastErrorGuard::capture();

        if main_plane {
            let res = catch_unwind(AssertUnwindSafe(|| {
                handle_present_swap(hdc, result, "wglSwapLayerBuffers");
            }));
            if res.is_err() {
                disable_after_panic("wglSwapLayerBuffers");
            }
        }

        result
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglSwapMultipleBuffers(
        count: u32,
        swap_buffers: *const c_void,
    ) -> u32 {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_SWAP_MULTIPLE_BUFFERS) else {
            return 0;
        };
        let real_fn: WglSwapMultipleBuffersFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(count, swap_buffers);
        let _real_error = LastErrorGuard::capture();

        let res = catch_unwind(AssertUnwindSafe(|| {
            if is_enabled(&global_config().config)
                && !SWAP_MULTIPLE_LOGGED.swap(true, Ordering::Relaxed)
            {
                logging::log(
                    LogLevel::Warn,
                    "wglSwapMultipleBuffers called; multi-buffer presentation is unsupported",
                );
            }
        }));
        if res.is_err() {
            disable_after_panic("wglSwapMultipleBuffers");
        }

        result
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglDeleteContext(hglrc: HGLRC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_DELETE_CONTEXT) else {
            return 0;
        };
        let real_fn: WglDeleteContextFn = core::mem::transmute(real_ptr.as_ptr());
        let current = {
            let _incoming = LastErrorGuard::capture();
            gl_dispatch::real_current_hglrc()
        };
        let existing_table = gl_dispatch::registry().get(hglrc as usize);
        let mut real_error: Option<LastErrorGuard> = None;
        let result = gl_dispatch::execute_delete_context(
            hglrc as usize,
            current,
            gl_dispatch::registry(),
            |table| {
                let _incoming = LastErrorGuard::capture();
                let res = catch_unwind(AssertUnwindSafe(|| {
                    // Also after a panic: the objects can outlive the context.
                    table
                        .pass
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .delete_objects();
                    if let Ok(mut objs) = table.proxy_objects.lock() {
                        let objs_ref: &mut ProxyGlObjects = &mut objs;
                        let drained = objs_ref.delete_all_current();
                        for rec in drained {
                            let _ = trace_writer::submit_deferred_timing(rec);
                        }
                    }
                }));
                if res.is_err() {
                    disable_after_panic("wglDeleteContext");
                }
            },
            || {
                let r = real_fn(hglrc);
                real_error = Some(LastErrorGuard::capture());
                r
            },
            || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    if is_enabled(&global_config().config) {
                        gl_dispatch::refresh_current_context();
                    }
                }));
                if res.is_err() {
                    disable_after_panic("wglDeleteContext");
                }
            },
        );

        let res = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            dispatch_wgl_delete_context(
                loaded,
                hglrc as usize,
                || result,
                logging::ensure_startup_logged,
                |id| {
                    if id != current {
                        if let Some(ref table) = existing_table {
                            if let Ok(mut objs) = table.proxy_objects.lock() {
                                let drained = objs.drain_pending_cpu_only();
                                for rec in drained {
                                    let _ = trace_writer::submit_deferred_timing(rec);
                                }
                            }
                        }
                    }
                    if let Ok(mut guard) = tracker().lock() {
                        guard.evict(id);
                    }
                    crate::proof::on_context_deleted(id);
                    if let Some(m) = FRAME_TRACER.get() {
                        if let Ok(mut t) = m.lock() {
                            if t.on_context_deleted(id) {
                                set_tracing_mask(false);
                                if !t.is_trace_on_frame_fired() {
                                    TRACE_ON_FRAME_DONE.store(false, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                },
            );
        }));
        if res.is_err() {
            disable_after_panic("wglDeleteContext");
        }
        drop(real_error);

        result
    }

    // -----------------------------------------------------------------------
    // GL 1.1 hooks (23) — warm fast path has zero LastErrorGuard / mutex / alloc
    // -----------------------------------------------------------------------

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glEnable(cap: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_ENABLE) else {
            return;
        };
        run_active_trace(|t| t.on_enable(cap, true));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(cap);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDisable(cap: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DISABLE) else {
            return;
        };
        run_active_trace(|t| t.on_enable(cap, false));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(cap);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glViewport(x: i32, y: i32, w: i32, h: i32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_VIEWPORT) else {
            return;
        };
        run_active_trace(|t| t.on_viewport(x, y, w, h));
        let f: unsafe extern "system" fn(i32, i32, i32, i32) = core::mem::transmute(p.as_ptr());
        f(x, y, w, h);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glScissor(x: i32, y: i32, w: i32, h: i32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_SCISSOR) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::Scissor { x, y, w, h }));
        let f: unsafe extern "system" fn(i32, i32, i32, i32) = core::mem::transmute(p.as_ptr());
        f(x, y, w, h);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glClear(mask: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_CLEAR) else {
            return;
        };
        run_active_trace_with_gl(|t, b| t.on_clear(mask, b));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(mask);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDepthFunc(func: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DEPTH_FUNC) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::DepthFunc { func }));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(func);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDepthMask(flag: u8) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DEPTH_MASK) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::DepthMask { flag }));
        let f: unsafe extern "system" fn(u8) = core::mem::transmute(p.as_ptr());
        f(flag);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDepthRange(near: f64, far: f64) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DEPTH_RANGE) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::DepthRange { near, far }));
        let f: unsafe extern "system" fn(f64, f64) = core::mem::transmute(p.as_ptr());
        f(near, far);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glClearDepth(depth: f64) {
        let Some(p) = resolve_gl11_fast(IDX_GL_CLEAR_DEPTH) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::ClearDepth { depth }));
        let f: unsafe extern "system" fn(f64) = core::mem::transmute(p.as_ptr());
        f(depth);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glReadBuffer(mode: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_READ_BUFFER) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::ReadBuffer { mode }));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(mode);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDrawBuffer(mode: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DRAW_BUFFER) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::DrawBuffer { mode }));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(mode);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glStencilFunc(
        func: u32,
        ref_val: i32,
        mask: u32,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_STENCIL_FUNC) else {
            return;
        };
        run_active_trace(|t| {
            t.record_event(EventKind::StencilFunc {
                func,
                ref_val,
                mask,
            })
        });
        let f: unsafe extern "system" fn(u32, i32, u32) = core::mem::transmute(p.as_ptr());
        f(func, ref_val, mask);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glStencilOp(
        sfail: u32,
        dpfail: u32,
        dppass: u32,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_STENCIL_OP) else {
            return;
        };
        run_active_trace(|t| {
            t.record_event(EventKind::StencilOp {
                sfail,
                dpfail,
                dppass,
            })
        });
        let f: unsafe extern "system" fn(u32, u32, u32) = core::mem::transmute(p.as_ptr());
        f(sfail, dpfail, dppass);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glStencilMask(mask: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_STENCIL_MASK) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::StencilMask { mask }));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(mask);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glBlendFunc(sfactor: u32, dfactor: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_BLEND_FUNC) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::BlendFunc { sfactor, dfactor }));
        let f: unsafe extern "system" fn(u32, u32) = core::mem::transmute(p.as_ptr());
        f(sfactor, dfactor);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glCopyTexSubImage2D(
        target: u32,
        level: i32,
        xoffset: i32,
        yoffset: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_COPY_TEX_SUB_IMAGE_2D) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::CopyImage { target }));
        let f: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, i32, i32) =
            core::mem::transmute(p.as_ptr());
        f(target, level, xoffset, yoffset, x, y, width, height);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glCopyTexImage2D(
        target: u32,
        level: i32,
        internalformat: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        border: i32,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_COPY_TEX_IMAGE_2D) else {
            return;
        };
        run_active_trace(|t| t.record_event(EventKind::CopyImage { target }));
        let f: unsafe extern "system" fn(u32, i32, u32, i32, i32, i32, i32, i32) =
            core::mem::transmute(p.as_ptr());
        f(target, level, internalformat, x, y, width, height, border);
    }

    /// STRICT INVARIANT (ADR 0002 §1): NEVER call `glGet*` inside `glBegin`.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glBegin(mode: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_BEGIN) else {
            return;
        };
        run_active_trace(|t| t.record_gl_begin(mode));
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(mode);
    }

    /// STRICT INVARIANT (ADR 0002 §1): NEVER call `glGet*` inside `glCallList`.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glCallList(list: u32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_CALL_LIST) else {
            return;
        };
        run_active_trace(|t| {
            t.record_state_invalidated("glCallList", EventKind::CallList { list })
        });
        let f: unsafe extern "system" fn(u32) = core::mem::transmute(p.as_ptr());
        f(list);
    }

    /// STRICT INVARIANT (ADR 0002 §1): NEVER call `glGet*` inside `glCallLists`.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glCallLists(
        n: i32,
        ty: u32,
        lists: *const c_void,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_CALL_LISTS) else {
            return;
        };
        run_active_trace(|t| {
            t.record_state_invalidated("glCallLists", EventKind::CallLists { count: n })
        });
        let f: unsafe extern "system" fn(i32, u32, *const c_void) =
            core::mem::transmute(p.as_ptr());
        f(n, ty, lists);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glPopAttrib() {
        let Some(p) = resolve_gl11_fast(IDX_GL_POP_ATTRIB) else {
            return;
        };
        run_active_trace(|t| t.record_state_invalidated("glPopAttrib", EventKind::PopAttrib));
        let f: unsafe extern "system" fn() = core::mem::transmute(p.as_ptr());
        f();
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDrawArrays(mode: u32, first: i32, count: i32) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DRAW_ARRAYS) else {
            return;
        };
        run_active_trace_with_gl(|t, b| t.on_draw(EventKind::DrawArrays { mode, first, count }, b));
        let f: unsafe extern "system" fn(u32, i32, i32) = core::mem::transmute(p.as_ptr());
        f(mode, first, count);
    }

    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_glDrawElements(
        mode: u32,
        count: i32,
        index_type: u32,
        indices: *const c_void,
    ) {
        let Some(p) = resolve_gl11_fast(IDX_GL_DRAW_ELEMENTS) else {
            return;
        };
        run_active_trace_with_gl(|t, b| {
            t.on_draw(
                EventKind::DrawElements {
                    mode,
                    count,
                    index_type,
                },
                b,
            );
        });
        let f: unsafe extern "system" fn(u32, i32, u32, *const c_void) =
            core::mem::transmute(p.as_ptr());
        f(mode, count, index_type, indices);
    }
}

#[cfg(windows)]
pub(crate) use platform::*;

#[cfg(not(windows))]
mod platform {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn loaded_cfg(enabled: bool, warning: Option<&str>) -> LoadedConfig {
        let mut loaded = LoadedConfig {
            config: Config::default(),
            warning: warning.map(str::to_owned),
        };
        loaded.config.enabled = enabled;
        loaded
    }

    #[test]
    fn hot_hook_mask_holds_only_work_bits() {
        assert_eq!(MASK_TRACING & MASK_PROOF_ACTIVE, 0);
        set_tracing_mask(false);
        assert_eq!(hot_hook_mask(), 0);
        set_tracing_mask(true);
        assert_eq!(hot_hook_mask(), MASK_TRACING);
        set_tracing_mask(false);
        assert_eq!(hot_hook_mask(), 0);

        // Local latch mirrors disable_after_panic() without mutating process-wide
        // state across parallel unit tests.
        let mask = AtomicU8::new(MASK_TRACING | MASK_PROOF_ACTIVE);
        let panicked = AtomicBool::new(false);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            panic!("synthetic hook panic");
        }));
        if res.is_err() {
            panicked.store(true, Ordering::Release);
            mask.store(0, Ordering::Release);
        }
        assert!(panicked.load(Ordering::Acquire));
        assert_eq!(mask.load(Ordering::Acquire), 0);
    }

    #[test]
    fn hook_panic_report_names_the_hook_only() {
        let mut line = String::new();
        report_hook_panic("wglSwapBuffers", |text| line = text.to_owned());
        assert_eq!(
            line,
            "internal panic in wglSwapBuffers; frame tracing and proof passes are off until restart"
        );
    }

    #[test]
    fn shared_trace_helpers_name_the_hook_that_called_them() {
        fn helper<F: FnOnce()>(_f: F) -> &'static str {
            hook_name_of::<F>()
        }
        #[allow(non_snake_case)]
        fn rtz_hook_glClear() -> &'static str {
            helper(|| {})
        }
        fn wrap_bind_framebuffer() -> &'static str {
            helper(|| {})
        }
        assert_eq!(rtz_hook_glClear(), "glClear");
        assert_eq!(wrap_bind_framebuffer(), "bind_framebuffer");
    }

    #[test]
    fn a_panicking_logger_never_escapes_the_panic_report() {
        // Called from `extern "system"` hooks, where an unwind aborts Zwift.
        report_hook_panic("wglSwapBuffers", |_| panic!("synthetic logger panic"));
    }

    #[test]
    fn swap_layer_buffers_plane_mask_gates_main_plane() {
        assert!(is_swap_main_plane(0x1));
        assert!(is_swap_main_plane(0x1 | 0x2));
        assert!(!is_swap_main_plane(0x0));
        assert!(!is_swap_main_plane(0x2));
        assert!(!is_swap_main_plane(0x1_0000));
    }

    #[test]
    fn parses_standard_gl_version_strings() {
        assert_eq!(parse_gl_version("4.6.0 NVIDIA 560.94"), Some((4, 6)));
        assert_eq!(parse_gl_version("3.2 Core"), Some((3, 2)));
        assert_eq!(parse_gl_version("2.1"), Some((2, 1)));
        assert_eq!(parse_gl_version("unknown"), None);
        assert_eq!(parse_gl_version(""), None);
    }

    #[test]
    fn formats_profile_mask_and_flags() {
        assert_eq!(format_profile_mask(2, 1, 0), "Legacy (<3.2)");
        assert_eq!(format_profile_mask(3, 1, 1), "Legacy (<3.2)");
        assert_eq!(format_profile_mask(3, 2, 0x1), "Core");
        assert_eq!(format_profile_mask(4, 6, 0x2), "Compatibility");
        assert_eq!(format_profile_mask(4, 6, 0x3), "Core+Compatibility");
        assert_eq!(format_profile_mask(4, 6, 0x0), "Unspecified");

        assert_eq!(format_context_flags(2, 0), "None (<3.0)");
        assert_eq!(format_context_flags(4, 0), "None");
        assert_eq!(
            format_context_flags(4, 0x1 | 0x2),
            "ForwardCompatible|Debug"
        );
        assert_eq!(format_context_flags(4, 0x4 | 0x8), "RobustAccess|NoError");
    }

    #[test]
    fn swap_tick_predicate_logs_frame_one_and_interval() {
        assert!(should_log_swap_tick(1, 0));
        assert!(!should_log_swap_tick(2, 0));
        assert!(should_log_swap_tick(1, 600));
        assert!(!should_log_swap_tick(599, 600));
        assert!(should_log_swap_tick(600, 600));
        assert!(should_log_swap_tick(1200, 600));
    }

    #[test]
    fn kill_switch_bypasses_hooks_and_only_warns_when_warning_present() {
        let clean_off = loaded_cfg(false, None);
        let warn_off = loaded_cfg(false, Some("config.toml not found; rtZwift is disabled"));

        let mut warned = false;
        let mut refreshed = false;
        let mut active = false;
        assert_eq!(
            dispatch_wgl_make_current(
                &clean_off,
                0x1234,
                || 1,
                || warned = true,
                || refreshed = true,
                |_| active = true
            ),
            1
        );
        assert!(!warned);
        assert!(!refreshed, "no context tracking while disabled");
        assert!(!active);

        assert_eq!(
            dispatch_wgl_swap_buffers(&warn_off, || 1, || warned = true, |_| active = true),
            1
        );
        assert!(warned);
        assert!(!active);

        let mut delete_called = false;
        assert_eq!(
            dispatch_wgl_delete_context(
                &clean_off,
                0x1234,
                || 1,
                || panic!("no warning"),
                |_| delete_called = true
            ),
            1
        );
        assert!(!delete_called);

        let mut proc_warned = false;
        assert_eq!(
            dispatch_wgl_get_proc_address(&warn_off, || 0xDEAD_BEEF, || proc_warned = true),
            0xDEAD_BEEF
        );
        assert!(proc_warned);
    }

    #[test]
    fn failed_make_current_still_refreshes_the_context_when_enabled() {
        let enabled = loaded_cfg(true, None);
        let mut refreshed = false;
        let result = dispatch_wgl_make_current(
            &enabled,
            0x1234,
            || 0,
            || panic!("no warning"),
            || refreshed = true,
            |_| panic!("no active context"),
        );
        assert_eq!(result, 0);
        assert!(refreshed);
    }

    #[test]
    fn context_tracker_handles_delete_reuse_and_capacity() {
        let enabled = loaded_cfg(true, None);
        let mut tracker = ContextTracker::new(2);

        assert!(tracker.record_made_current(0x100));
        assert!(!tracker.record_made_current(0x100));
        assert!(tracker.record_presented(0x100));
        assert!(!tracker.record_presented(0x100));

        assert!(tracker.record_made_current(0x200));
        assert!(tracker.record_presented(0x200));

        assert!(!tracker.record_made_current(0x300));
        assert!(!tracker.record_presented(0x300));

        dispatch_wgl_delete_context(
            &enabled,
            0x100,
            || 0,
            || panic!("enabled should not trigger disabled warning"),
            |id| tracker.evict(id),
        );
        assert!(!tracker.record_made_current(0x100));
        assert!(!tracker.record_presented(0x100));

        dispatch_wgl_delete_context(
            &enabled,
            0x100,
            || 1,
            || panic!("enabled should not trigger disabled warning"),
            |id| tracker.evict(id),
        );
        assert!(tracker.record_made_current(0x100));
        assert!(tracker.record_presented(0x100));
    }

    #[test]
    fn swap_counter_counts_failures_separately_from_frame_one() {
        let counter = SwapCounter::new();
        assert_eq!(counter.record(false), None);
        assert_eq!(counter.record(false), None);
        assert_eq!(counter.failed_count(), 2);
        assert_eq!(counter.successful_count(), 0);

        assert_eq!(counter.record(true), Some(1));
        assert_eq!(counter.record(true), Some(2));
        assert_eq!(counter.successful_count(), 2);
        assert_eq!(counter.failed_count(), 2);
    }
}
