//! Lazy resolution of the real system `opengl32.dll` and dispatch table.
//!
//! Nothing in this module calls `LoadLibraryW`, allocates, or spawns threads
//! from `DllMain`. Typed Rust callers use [`try_resolve_export_ptr`] which
//! returns `Option<NonNull<c_void>>`; only the generated `x86_64` assembly
//! trampoline uses [`rtz_resolve_export`] and [`rtz_missing_export_stub`].

use core::ffi::c_void;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use crate::exports::{EXPORT_COUNT, EXPORT_NAMES, IS_HOOKED};

/// Stores the `HINSTANCE` of this proxy DLL, set once in `DllMain`.
static SELF_MODULE: AtomicUsize = AtomicUsize::new(0);

/// Runtime dispatch table indexed by `(ordinal - 1)` for all 368 exports.
///
/// Accessed directly from the generated `x86_64` jump thunks in `exports.rs`.
pub(crate) static RTZ_DISPATCH_TABLE: [AtomicPtr<c_void>; EXPORT_COUNT] =
    [const { AtomicPtr::new(ptr::null_mut()) }; EXPORT_COUNT];

/// Tracks `forward` export slots resolved by the proxy's own internal probes.
static PROXY_PROBED_SLOTS: [AtomicBool; EXPORT_COUNT] =
    [const { AtomicBool::new(false) }; EXPORT_COUNT];

/// Tracks `forward` export slots invoked by the host through assembly thunks.
static HOST_FORWARD_CALLED: [AtomicBool; EXPORT_COUNT] =
    [const { AtomicBool::new(false) }; EXPORT_COUNT];

/// Fast lock-free lookup of an already-cached export pointer.
///
/// Used on warm GL 1.1 fast paths where `LastErrorGuard` must not run.
#[inline]
pub fn try_get_cached_export_ptr(index: usize) -> Option<NonNull<c_void>> {
    let slot = RTZ_DISPATCH_TABLE.get(index)?;
    NonNull::new(slot.load(Ordering::Acquire))
}

/// Resolves an export strictly for the proxy's own internal probing, marking
/// the slot so measured-coverage reports do not falsely blame the host.
#[inline]
pub fn try_resolve_probe_export_ptr(index: usize) -> Option<NonNull<c_void>> {
    if let Some(flag) = PROXY_PROBED_SLOTS.get(index) {
        flag.store(true, Ordering::Relaxed);
    }
    try_resolve_export_ptr(index)
}

/// Pure helper computing unhooked (`forward`) GL 1.1 exports called by the host.
pub fn compute_unhooked_calls<'a>(
    names: &[&'a str],
    is_hooked: &[bool],
    filled: &[bool],
    proxy_probed: &[bool],
    host_forwarded: &[bool],
) -> Vec<&'a str> {
    let mut out = Vec::new();
    for (i, &name) in names.iter().enumerate() {
        if is_hooked.get(i).copied().unwrap_or(false) {
            continue;
        }
        let by_host_thunk = host_forwarded.get(i).copied().unwrap_or(false);
        let filled_not_proxy = filled.get(i).copied().unwrap_or(false)
            && !proxy_probed.get(i).copied().unwrap_or(false);
        if by_host_thunk || filled_not_proxy {
            out.push(name);
        }
    }
    out
}

/// Collects every unhooked (`forward`) export observed as called by the host.
pub fn collect_unhooked_gl11_calls() -> Vec<&'static str> {
    let mut filled = [false; EXPORT_COUNT];
    let mut probed = [false; EXPORT_COUNT];
    let mut forwarded = [false; EXPORT_COUNT];
    for i in 0..EXPORT_COUNT {
        filled[i] = !RTZ_DISPATCH_TABLE[i].load(Ordering::Relaxed).is_null();
        probed[i] = PROXY_PROBED_SLOTS[i].load(Ordering::Relaxed);
        forwarded[i] = HOST_FORWARD_CALLED[i].load(Ordering::Relaxed);
    }
    compute_unhooked_calls(&EXPORT_NAMES, &IS_HOOKED, &filled, &probed, &forwarded)
}

/// Records our own module handle during `DLL_PROCESS_ATTACH`.
pub fn set_self_module(hinst: usize) {
    SELF_MODULE.store(hinst, Ordering::Release);
}

/// Returns our own recorded module handle, or `0` if not yet set.
pub fn self_module() -> usize {
    SELF_MODULE.load(Ordering::Acquire)
}

/// Safe fallback target returned exclusively to the `x86_64` assembly jump
/// thunk if a system export cannot be resolved or resolution panics.
///
/// Typed Rust hooks must NEVER transmute this stub into multi-argument fn types.
pub extern "system" fn rtz_missing_export_stub() -> usize {
    0
}

/// Logs the first resolution failure so a dead GL call never fails silently.
fn report_unresolved(what: &str) {
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if !REPORTED.swap(true, Ordering::Relaxed) {
        crate::logging::log(
            crate::config::LogLevel::Error,
            &format!("unresolved system export: {what}; calls to it return 0"),
        );
    }
}

/// Fallible, injectable core resolver shared by production and unit tests.
pub(crate) fn resolve_with<L, P, U>(
    index: usize,
    table: &[AtomicPtr<c_void>],
    names: &[&str],
    load_module: L,
    get_proc: P,
    on_unresolved: U,
) -> Option<NonNull<c_void>>
where
    L: FnOnce() -> Option<NonNull<c_void>>,
    P: FnOnce(NonNull<c_void>, &str) -> Option<NonNull<c_void>>,
    U: FnOnce(&str),
{
    let slot = table.get(index)?;
    let cached = slot.load(Ordering::Acquire);
    if let Some(ptr) = NonNull::new(cached) {
        return Some(ptr);
    }

    let Some(module) = load_module() else {
        on_unresolved("the system opengl32.dll could not be loaded");
        return None;
    };

    let name = *names.get(index)?;
    match get_proc(module, name) {
        Some(ptr) => {
            slot.store(ptr.as_ptr(), Ordering::Release);
            Some(ptr)
        }
        None => {
            on_unresolved(name);
            None
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GetProcAddress, LoadLibraryW,
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    use crate::exports::EXPORT_NAMES;

    static SYSTEM_OPENGL: OnceLock<usize> = OnceLock::new();

    /// Restores the calling thread's Win32 `GetLastError()` value on drop.
    pub struct LastErrorGuard(u32);

    impl LastErrorGuard {
        #[inline]
        pub fn capture() -> Self {
            Self(unsafe { GetLastError() })
        }
    }

    impl Drop for LastErrorGuard {
        #[inline]
        fn drop(&mut self) {
            unsafe { SetLastError(self.0) }
        }
    }

    /// Pins this DLL in the host process until exit so background worker
    /// threads cannot execute unmapped code after a dynamic `FreeLibrary`.
    pub fn pin_self_module() -> bool {
        let mut module: HMODULE = ptr::null_mut();
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                RTZ_DISPATCH_TABLE.as_ptr().cast(),
                &mut module,
            ) != 0
        }
    }

    /// Returns the directory containing this proxy DLL, or `None` if unavailable.
    ///
    /// Must only be called lazily outside `DllMain`.
    pub fn dll_directory() -> Option<PathBuf> {
        let module = self_module();
        if module == 0 {
            return None;
        }
        let mut buf = vec![0u16; 260];
        loop {
            let len = unsafe {
                GetModuleFileNameW(module as HMODULE, buf.as_mut_ptr(), buf.len() as u32)
            } as usize;
            if len == 0 {
                return None;
            }
            if len < buf.len() {
                let path = PathBuf::from(OsString::from_wide(&buf[..len]));
                return path.parent().map(PathBuf::from);
            }
            if buf.len() >= 32_768 {
                return None;
            }
            buf.resize(buf.len() * 2, 0);
        }
    }

    fn load_system_opengl_inner() -> usize {
        let mut dir_buf = vec![0u16; 260];
        let dir_len =
            unsafe { GetSystemDirectoryW(dir_buf.as_mut_ptr(), dir_buf.len() as u32) } as usize;
        if dir_len == 0 {
            return 0;
        }
        if dir_len >= dir_buf.len() {
            dir_buf.resize(dir_len + 1, 0);
            let retry_len =
                unsafe { GetSystemDirectoryW(dir_buf.as_mut_ptr(), dir_buf.len() as u32) } as usize;
            if retry_len == 0 || retry_len >= dir_buf.len() {
                return 0;
            }
            dir_buf.truncate(retry_len);
        } else {
            dir_buf.truncate(dir_len);
        }

        if let Some(&last) = dir_buf.last() {
            if last != b'\\' as u16 && last != b'/' as u16 {
                dir_buf.push(b'\\' as u16);
            }
        }
        for unit in "opengl32.dll".encode_utf16() {
            dir_buf.push(unit);
        }
        dir_buf.push(0);

        let hmod = unsafe { LoadLibraryW(dir_buf.as_ptr()) } as usize;
        // Guard against recursive self-load if misconfigured.
        if hmod == 0 || hmod == self_module() {
            return 0;
        }
        hmod
    }

    fn system_opengl_module() -> Option<NonNull<c_void>> {
        let raw = *SYSTEM_OPENGL.get_or_init(load_system_opengl_inner);
        NonNull::new(raw as *mut c_void)
    }

    fn lookup_proc(module: NonNull<c_void>, name: &str) -> Option<NonNull<c_void>> {
        let mut name_buf = [0u8; 128];
        if name.len() >= name_buf.len() {
            return None;
        }
        name_buf[..name.len()].copy_from_slice(name.as_bytes());
        name_buf[name.len()] = 0;

        let proc_addr = unsafe { GetProcAddress(module.as_ptr() as HMODULE, name_buf.as_ptr()) }?;
        NonNull::new(proc_addr as *mut c_void)
    }

    /// Address of a function that the system `opengl32.dll` exports. Unlike the
    /// other ways to resolve one, it leaves the dispatch table as it is, so that
    /// coverage reports do not change.
    pub fn find_system_export(name: &core::ffi::CStr) -> Option<usize> {
        let module = system_opengl_module()?;
        unsafe { GetProcAddress(module.as_ptr() as HMODULE, name.as_ptr().cast()) }
            .map(|address| address as usize)
    }

    /// Resolves and caches the real system `opengl32.dll` function pointer for
    /// typed Rust callers. Returns `None` on failure without exposing the
    /// untyped assembly stub.
    pub fn try_resolve_export_ptr(index: usize) -> Option<NonNull<c_void>> {
        resolve_with(
            index,
            &RTZ_DISPATCH_TABLE,
            &EXPORT_NAMES,
            system_opengl_module,
            lookup_proc,
            report_unresolved,
        )
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub struct LastErrorGuard;

    impl LastErrorGuard {
        #[inline]
        pub fn capture() -> Self {
            Self
        }
    }

    pub fn pin_self_module() -> bool {
        true
    }

    pub fn dll_directory() -> Option<PathBuf> {
        None
    }

    pub fn try_resolve_export_ptr(_index: usize) -> Option<NonNull<c_void>> {
        report_unresolved("non-windows platform");
        None
    }
}

#[cfg(windows)]
pub use platform::find_system_export;
pub use platform::{dll_directory, pin_self_module, try_resolve_export_ptr, LastErrorGuard};

/// Called by the generated `x86_64` jump-thunk trampoline on first call.
///
/// Preserves the caller's Win32 `GetLastError()` across lazy resolution and
/// contains any Rust panic so it never unwinds across FFI.
pub(crate) extern "C" fn rtz_resolve_export(index: usize) -> *const c_void {
    let _incoming_error = LastErrorGuard::capture();
    if let Some(flag) = HOST_FORWARD_CALLED.get(index) {
        flag.store(true, Ordering::Relaxed);
    }
    match catch_unwind(AssertUnwindSafe(|| try_resolve_export_ptr(index))) {
        Ok(Some(ptr)) => ptr.as_ptr().cast_const(),
        Ok(None) | Err(_) => rtz_missing_export_stub as *const c_void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_with_reports_missing_module_and_returns_none() {
        let table = [const { AtomicPtr::new(ptr::null_mut()) }; 2];
        let names = ["glClear", "glViewport"];
        let mut reported = None;

        let res = resolve_with(
            0,
            &table,
            &names,
            || None,
            |_, _| panic!("get_proc must not be called when module load fails"),
            |what| reported = Some(what.to_owned()),
        );

        assert!(res.is_none());
        assert_eq!(
            reported.as_deref(),
            Some("the system opengl32.dll could not be loaded")
        );
    }

    #[test]
    fn resolve_with_reports_missing_symbol_and_returns_none() {
        let table = [const { AtomicPtr::new(ptr::null_mut()) }; 2];
        let names = ["glClear", "glViewport"];
        let mut reported = None;
        let fake_module = NonNull::new(0x1000 as *mut c_void).expect("non-null");

        let res = resolve_with(
            1,
            &table,
            &names,
            || Some(fake_module),
            |_, _| None,
            |what| reported = Some(what.to_owned()),
        );

        assert!(res.is_none());
        assert_eq!(reported.as_deref(), Some("glViewport"));
    }

    #[test]
    fn compute_unhooked_calls_excludes_hooks_and_proxy_only_probes() {
        let names = ["glClear", "glGetString", "glBegin", "glFogf"];
        let is_hooked = [true, false, true, false];
        let filled = [true, true, true, true];
        let proxy_probed = [false, true, false, false];
        let host_forwarded = [false, false, false, true];

        let unhooked =
            compute_unhooked_calls(&names, &is_hooked, &filled, &proxy_probed, &host_forwarded);
        assert_eq!(unhooked, vec!["glFogf"]);

        // If host also calls a proxy-probed export via assembly thunk, report it.
        let host_forwarded_both = [false, true, false, true];
        let unhooked_both = compute_unhooked_calls(
            &names,
            &is_hooked,
            &filled,
            &proxy_probed,
            &host_forwarded_both,
        );
        assert_eq!(unhooked_both, vec!["glGetString", "glFogf"]);
    }

    #[test]
    fn resolve_with_caches_resolved_pointer_and_rejects_out_of_bounds() {
        let table = [const { AtomicPtr::new(ptr::null_mut()) }; 1];
        let names = ["glClear"];
        let fake_module = NonNull::new(0x1000 as *mut c_void).expect("non-null");
        let fake_proc = NonNull::new(0x2000 as *mut c_void).expect("non-null");

        let first = resolve_with(
            0,
            &table,
            &names,
            || Some(fake_module),
            |_, name| {
                assert_eq!(name, "glClear");
                Some(fake_proc)
            },
            |_| panic!("should not report unresolved"),
        );
        assert_eq!(first, Some(fake_proc));

        // Second lookup must hit the cache without loading or calling get_proc.
        let second = resolve_with(
            0,
            &table,
            &names,
            || panic!("cache hit must not call load_module"),
            |_, _| panic!("cache hit must not call get_proc"),
            |_| panic!("cache hit must not report unresolved"),
        );
        assert_eq!(second, Some(fake_proc));

        // Out-of-bounds index safely returns None.
        let oob = resolve_with(
            5,
            &table,
            &names,
            || panic!("oob must not call load_module"),
            |_, _| panic!("oob must not call get_proc"),
            |_| panic!("oob must not report unresolved"),
        );
        assert!(oob.is_none());
    }
}
