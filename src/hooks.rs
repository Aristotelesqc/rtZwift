//! Lightweight WGL passthrough hooks and OpenGL context diagnostics.
//!
//! Milestone 1 hooks `wglDeleteContext`, `wglGetProcAddress`, `wglMakeCurrent`,
//! and `wglSwapBuffers` as transparent passthroughs. When `enabled = false` in
//! `config.toml`, all diagnostic/hook logic is bypassed (except one-time
//! startup logging of a fail-closed configuration warning).

use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashSet;

use crate::config::{is_enabled, LoadedConfig};

/// Tracks distinct `HGLRC` handles seen on `wglMakeCurrent` and on presentation
/// (`wglSwapBuffers`), with bounded capacity and eviction on `wglDeleteContext`.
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

/// Counts successful presentations separately from failed `wglSwapBuffers` calls
/// so a failing swap (e.g. `wglSwapBuffers(NULL)`) never consumes `frame = 1`.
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

/// Parses `(major, minor)` from an OpenGL `GL_VERSION` string such as
/// `"4.6.0 NVIDIA 560.94"`, `"3.2 Core"`, or `"2.1"`.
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

/// Returns `true` when a `wglSwapBuffers` diagnostic tick should be logged.
///
/// Frame 1 is always logged; subsequent ticks occur every `interval` frames
/// when `interval > 0`.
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
pub fn dispatch_wgl_make_current<F, W, C>(
    loaded: &LoadedConfig,
    hglrc_id: usize,
    real_call: F,
    on_disabled_warning: W,
    on_active_context: C,
) -> i32
where
    F: FnOnce() -> i32,
    W: FnOnce(),
    C: FnOnce(usize),
{
    let result = real_call();
    if !is_enabled(&loaded.config) {
        maybe_log_disabled_warning(loaded, on_disabled_warning);
        return result;
    }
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

/// Shared dispatch control flow for `wglSwapBuffers`.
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

    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::Graphics::Gdi::HDC;
    use windows_sys::Win32::Graphics::OpenGL::HGLRC;

    use crate::config::{global_config, LogLevel};
    use crate::exports::{
        IDX_GL_GET_INTEGERV, IDX_GL_GET_STRING, IDX_WGL_DELETE_CONTEXT,
        IDX_WGL_GET_CURRENT_CONTEXT, IDX_WGL_GET_PROC_ADDRESS, IDX_WGL_MAKE_CURRENT,
        IDX_WGL_SWAP_BUFFERS,
    };
    use crate::logging;
    use crate::system_gl::{try_resolve_export_ptr, LastErrorGuard};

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
    type WglDeleteContextFn = unsafe extern "system" fn(HGLRC) -> BOOL;
    type WglGetCurrentContextFn = unsafe extern "system" fn() -> HGLRC;
    type GlGetStringFn = unsafe extern "system" fn(u32) -> *const u8;
    type GlGetIntegervFn = unsafe extern "system" fn(u32, *mut i32);

    static CONTEXT_TRACKER: OnceLock<Mutex<ContextTracker>> = OnceLock::new();
    static SWAP_COUNTER: SwapCounter = SwapCounter::new();

    fn tracker() -> &'static Mutex<ContextTracker> {
        CONTEXT_TRACKER.get_or_init(|| Mutex::new(ContextTracker::new(MAX_TRACKED_CONTEXTS)))
    }

    fn resolve_typed_for_call(index: usize) -> Option<NonNull<c_void>> {
        let _incoming_error = LastErrorGuard::capture();
        catch_unwind(AssertUnwindSafe(|| try_resolve_export_ptr(index)))
            .ok()
            .flatten()
    }

    unsafe fn gl_string(gl_get_string: GlGetStringFn, name: u32) -> String {
        let ptr = gl_get_string(name);
        if ptr.is_null() {
            return "<null>".to_owned();
        }
        CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned()
    }

    unsafe fn probe_and_log_context(role: &str, hglrc_id: usize) {
        let Some(get_string_ptr) = try_resolve_export_ptr(IDX_GL_GET_STRING) else {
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
            if let Some(get_int_ptr) = try_resolve_export_ptr(IDX_GL_GET_INTEGERV) {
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

    /// Hooked `wglMakeCurrent`: forwards to system OpenGL and logs context metadata once per context.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglMakeCurrent(hdc: HDC, hglrc: HGLRC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_MAKE_CURRENT) else {
            return 0;
        };
        let real_fn: WglMakeCurrentFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(hdc, hglrc);
        let _real_error = LastErrorGuard::capture();

        let _ = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            dispatch_wgl_make_current(
                loaded,
                hglrc as usize,
                || result,
                logging::ensure_startup_logged,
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

        result
    }

    /// Hooked `wglGetProcAddress`: transparent passthrough ready for Milestone 2 dispatch.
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

        let _ = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            dispatch_wgl_get_proc_address(
                loaded,
                || result as usize,
                logging::ensure_startup_logged,
            );
        }));

        result
    }

    /// Hooked `wglSwapBuffers`: forwards to system OpenGL, probes presenting context,
    /// and records non-blocking successful frame ticks.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglSwapBuffers(hdc: HDC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_SWAP_BUFFERS) else {
            return 0;
        };
        let real_fn: WglSwapBuffersFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(hdc);
        let _real_error = LastErrorGuard::capture();

        let _ = catch_unwind(AssertUnwindSafe(|| {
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
                    if loaded.config.log_level >= LogLevel::Info {
                        if let Some(get_ctx_ptr) =
                            try_resolve_export_ptr(IDX_WGL_GET_CURRENT_CONTEXT)
                        {
                            let get_current: WglGetCurrentContextFn =
                                core::mem::transmute(get_ctx_ptr.as_ptr());
                            let current = get_current();
                            if !current.is_null() {
                                let should_probe = tracker()
                                    .lock()
                                    .map(|mut guard| guard.record_presented(current as usize))
                                    .unwrap_or(false);
                                if should_probe {
                                    probe_and_log_context("presenting", current as usize);
                                }
                            }
                        }
                    }
                    if should_log_swap_tick(frame, loaded.config.swap_log_interval) {
                        logging::log(
                            LogLevel::Info,
                            &format!("wglSwapBuffers frame={frame} result={res}"),
                        );
                    }
                },
            );
        }));

        result
    }

    /// Hooked `wglDeleteContext`: forwards to system OpenGL and evicts destroyed
    /// handles so recycled `HGLRC` values are re-probed cleanly.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglDeleteContext(hglrc: HGLRC) -> BOOL {
        let Some(real_ptr) = resolve_typed_for_call(IDX_WGL_DELETE_CONTEXT) else {
            return 0;
        };
        let real_fn: WglDeleteContextFn = core::mem::transmute(real_ptr.as_ptr());
        let result = real_fn(hglrc);
        let _real_error = LastErrorGuard::capture();

        let _ = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            dispatch_wgl_delete_context(
                loaded,
                hglrc as usize,
                || result,
                logging::ensure_startup_logged,
                |id| {
                    if let Ok(mut guard) = tracker().lock() {
                        guard.evict(id);
                    }
                },
            );
        }));

        result
    }
}

#[cfg(windows)]
pub(crate) use platform::{
    rtz_hook_wglDeleteContext, rtz_hook_wglGetProcAddress, rtz_hook_wglMakeCurrent,
    rtz_hook_wglSwapBuffers,
};

#[cfg(not(windows))]
mod platform {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn loaded_cfg(enabled: bool, warning: Option<&str>) -> LoadedConfig {
        LoadedConfig {
            config: Config {
                enabled,
                ..Config::default()
            },
            warning: warning.map(str::to_owned),
        }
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
        let mut active = false;
        assert_eq!(
            dispatch_wgl_make_current(
                &clean_off,
                0x1234,
                || 1,
                || warned = true,
                |_| active = true
            ),
            1
        );
        assert!(!warned);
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
    fn context_tracker_handles_delete_reuse_and_capacity() {
        let enabled = loaded_cfg(true, None);
        let mut tracker = ContextTracker::new(2);

        assert!(tracker.record_made_current(0x100));
        assert!(!tracker.record_made_current(0x100));
        assert!(tracker.record_presented(0x100));
        assert!(!tracker.record_presented(0x100));

        assert!(tracker.record_made_current(0x200));
        assert!(tracker.record_presented(0x200));

        // Capacity reached: third distinct handle is ignored.
        assert!(!tracker.record_made_current(0x300));
        assert!(!tracker.record_presented(0x300));

        // Failed wglDeleteContext must NOT evict the handle.
        dispatch_wgl_delete_context(
            &enabled,
            0x100,
            || 0,
            || panic!("enabled should not trigger disabled warning"),
            |id| tracker.evict(id),
        );
        assert!(!tracker.record_made_current(0x100));
        assert!(!tracker.record_presented(0x100));

        // Successful wglDeleteContext evicts from both sets, allowing handle reuse.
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
