//! Lightweight WGL passthrough hooks and OpenGL context diagnostics.
//!
//! Milestone 1 hooks only `wglMakeCurrent`, `wglGetProcAddress`, and
//! `wglSwapBuffers` as transparent passthroughs. When `enabled = false` in
//! `config.toml`, all diagnostic/hook logic is completely bypassed.

use core::ffi::c_void;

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

/// Testable kill-switch dispatch helper for `wglMakeCurrent`.
pub fn dispatch_wgl_make_current<F, C>(
    enabled: bool,
    hglrc_id: usize,
    real_call: F,
    on_new_context: C,
) -> i32
where
    F: FnOnce() -> i32,
    C: FnOnce(usize),
{
    let result = real_call();
    if enabled && result != 0 && hglrc_id != 0 {
        on_new_context(hglrc_id);
    }
    result
}

/// Testable kill-switch dispatch helper for `wglGetProcAddress`.
pub fn dispatch_wgl_get_proc_address<F>(enabled: bool, real_call: F) -> usize
where
    F: FnOnce() -> usize,
{
    // Milestone 1 forwards transparently regardless of `enabled`.
    // Milestone 2 will intercept modern GL function names here when `enabled`.
    let _ = enabled;
    real_call()
}

/// Testable kill-switch dispatch helper for `wglSwapBuffers`.
pub fn dispatch_wgl_swap_buffers<F, L>(enabled: bool, real_call: F, on_swap: L) -> i32
where
    F: FnOnce() -> i32,
    L: FnOnce(i32),
{
    let result = real_call();
    if enabled {
        on_swap(result);
    }
    result
}

#[cfg(windows)]
mod platform {
    use super::*;
    use core::ffi::CStr;
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::collections::HashSet;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::Graphics::Gdi::HDC;
    use windows_sys::Win32::Graphics::OpenGL::HGLRC;

    use crate::config::{global_config, is_enabled, LogLevel};
    use crate::exports::{
        IDX_GL_GET_INTEGERV, IDX_GL_GET_STRING, IDX_WGL_GET_PROC_ADDRESS, IDX_WGL_MAKE_CURRENT,
        IDX_WGL_SWAP_BUFFERS,
    };
    use crate::logging;
    use crate::system_gl::resolve_export_ptr;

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
    type GlGetStringFn = unsafe extern "system" fn(u32) -> *const u8;
    type GlGetIntegervFn = unsafe extern "system" fn(u32, *mut i32);

    static SEEN_CONTEXTS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    static FRAME_COUNTER: AtomicU64 = AtomicU64::new(0);

    unsafe fn gl_string(gl_get_string: GlGetStringFn, name: u32) -> String {
        let ptr = gl_get_string(name);
        if ptr.is_null() {
            return "<null>".to_owned();
        }
        CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned()
    }

    unsafe fn probe_and_log_context(hglrc_id: usize) {
        let seen = SEEN_CONTEXTS.get_or_init(|| Mutex::new(HashSet::new()));
        let is_new = match seen.lock() {
            Ok(mut guard) => {
                if guard.len() >= MAX_TRACKED_CONTEXTS {
                    false
                } else {
                    guard.insert(hglrc_id)
                }
            }
            Err(_) => false,
        };
        if !is_new {
            return;
        }

        let gl_get_string: GlGetStringFn =
            core::mem::transmute(resolve_export_ptr(IDX_GL_GET_STRING));
        let gl_get_integerv: GlGetIntegervFn =
            core::mem::transmute(resolve_export_ptr(IDX_GL_GET_INTEGERV));

        let vendor = gl_string(gl_get_string, GL_VENDOR);
        let renderer = gl_string(gl_get_string, GL_RENDERER);
        let version = gl_string(gl_get_string, GL_VERSION);

        let (mut major, mut minor) = parse_gl_version(&version).unwrap_or((0, 0));
        let mut flags = 0i32;
        let mut profile_mask = 0i32;

        if major >= 3 {
            gl_get_integerv(GL_MAJOR_VERSION, &mut major);
            gl_get_integerv(GL_MINOR_VERSION, &mut minor);
            gl_get_integerv(GL_CONTEXT_FLAGS, &mut flags);
        }
        if (major, minor) >= (3, 2) {
            gl_get_integerv(GL_CONTEXT_PROFILE_MASK, &mut profile_mask);
        }

        let profile_label = format_profile_mask(major, minor, profile_mask);
        let flags_label = format_context_flags(major, flags);

        logging::log(
            LogLevel::Info,
            &format!(
                "GL context {hglrc_id:#x}: version={major}.{minor} ({version}) profile={profile_label} flags={flags_label} vendor={vendor} renderer={renderer}"
            ),
        );
    }

    /// Hooked `wglMakeCurrent`: forwards to system OpenGL and logs context metadata once per context.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglMakeCurrent(hdc: HDC, hglrc: HGLRC) -> BOOL {
        let real_fn: WglMakeCurrentFn =
            core::mem::transmute(resolve_export_ptr(IDX_WGL_MAKE_CURRENT));
        let result = real_fn(hdc, hglrc);

        let _ = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            if is_enabled(&loaded.config) && result != 0 && !hglrc.is_null() {
                probe_and_log_context(hglrc as usize);
            }
        }));

        result
    }

    /// Hooked `wglGetProcAddress`: transparent passthrough ready for Milestone 2 dispatch.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglGetProcAddress(
        lpsz_proc: *const u8,
    ) -> *const c_void {
        let real_fn: WglGetProcAddressFn =
            core::mem::transmute(resolve_export_ptr(IDX_WGL_GET_PROC_ADDRESS));
        real_fn(lpsz_proc)
    }

    /// Hooked `wglSwapBuffers`: forwards to system OpenGL and records non-blocking frame ticks.
    #[allow(non_snake_case)]
    pub(crate) unsafe extern "system" fn rtz_hook_wglSwapBuffers(hdc: HDC) -> BOOL {
        let real_fn: WglSwapBuffersFn =
            core::mem::transmute(resolve_export_ptr(IDX_WGL_SWAP_BUFFERS));
        let result = real_fn(hdc);

        let _ = catch_unwind(AssertUnwindSafe(|| {
            let loaded = global_config();
            if !is_enabled(&loaded.config) {
                return;
            }
            let frame = FRAME_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
            if should_log_swap_tick(frame, loaded.config.swap_log_interval) {
                logging::log(
                    LogLevel::Info,
                    &format!("wglSwapBuffers frame={frame} result={result}"),
                );
            }
        }));

        result
    }
}

#[cfg(windows)]
pub(crate) use platform::{
    rtz_hook_wglGetProcAddress, rtz_hook_wglMakeCurrent, rtz_hook_wglSwapBuffers,
};

#[cfg(not(windows))]
mod platform {}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn kill_switch_bypasses_all_hook_callbacks() {
        let mut ctx_called = false;
        let res = dispatch_wgl_make_current(false, 0x1234, || 1, |_| ctx_called = true);
        assert_eq!(res, 1);
        assert!(!ctx_called);

        let proc_res = dispatch_wgl_get_proc_address(false, || 0xDEAD_BEEF);
        assert_eq!(proc_res, 0xDEAD_BEEF);

        let mut swap_called = false;
        let swap_res = dispatch_wgl_swap_buffers(false, || 1, |_| swap_called = true);
        assert_eq!(swap_res, 1);
        assert!(!swap_called);
    }

    #[test]
    fn enabled_hooks_invoke_callbacks_only_on_valid_context() {
        let mut seen = None;
        assert_eq!(
            dispatch_wgl_make_current(true, 0xCAFE, || 1, |id| seen = Some(id)),
            1
        );
        assert_eq!(seen, Some(0xCAFE));

        let mut null_called = false;
        assert_eq!(
            dispatch_wgl_make_current(true, 0, || 1, |_| null_called = true),
            1
        );
        assert!(!null_called);

        let mut fail_called = false;
        assert_eq!(
            dispatch_wgl_make_current(true, 0xCAFE, || 0, |_| fail_called = true),
            0
        );
        assert!(!fail_called);

        let mut swap_result = None;
        assert_eq!(
            dispatch_wgl_swap_buffers(true, || 1, |r| swap_result = Some(r)),
            1
        );
        assert_eq!(swap_result, Some(1));
    }
}
