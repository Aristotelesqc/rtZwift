//! Lazy resolution of the real system `opengl32.dll` and dispatch table.
//!
//! Nothing in this module calls `LoadLibraryW` or allocates from `DllMain`.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::path::PathBuf;

use crate::exports::EXPORT_COUNT;

/// Stores the `HINSTANCE` of this proxy DLL, set once in `DllMain`.
static SELF_MODULE: AtomicUsize = AtomicUsize::new(0);

/// Runtime dispatch table indexed by `(ordinal - 1)` for all 368 exports.
///
/// Accessed directly from the generated `x86_64` jump thunks in `exports.rs`.
pub(crate) static RTZ_DISPATCH_TABLE: [AtomicPtr<c_void>; EXPORT_COUNT] =
    [const { AtomicPtr::new(ptr::null_mut()) }; EXPORT_COUNT];

/// Records our own module handle during `DLL_PROCESS_ATTACH`.
pub fn set_self_module(hinst: usize) {
    SELF_MODULE.store(hinst, Ordering::Release);
}

/// Returns our own recorded module handle, or `0` if not yet set.
pub fn self_module() -> usize {
    SELF_MODULE.load(Ordering::Acquire)
}

/// Safe fallback target returned if a system export cannot be resolved.
/// Prevents the assembly jump thunk from ever branching to a null address.
pub extern "system" fn rtz_missing_export_stub() -> usize {
    0
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetProcAddress, LoadLibraryW,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    use crate::exports::EXPORT_NAMES;

    static SYSTEM_OPENGL: OnceLock<usize> = OnceLock::new();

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

    fn system_opengl_module() -> HMODULE {
        (*SYSTEM_OPENGL.get_or_init(load_system_opengl_inner)) as HMODULE
    }

    /// Resolves and caches the real system `opengl32.dll` function pointer for `index`.
    pub fn resolve_export_ptr(index: usize) -> *const c_void {
        if index >= EXPORT_COUNT {
            return rtz_missing_export_stub as *const c_void;
        }
        let cached = RTZ_DISPATCH_TABLE[index].load(Ordering::Acquire);
        if !cached.is_null() {
            return cached.cast_const();
        }

        let hmod = system_opengl_module();
        if hmod.is_null() {
            return rtz_missing_export_stub as *const c_void;
        }

        let name = EXPORT_NAMES[index];
        let mut name_buf = [0u8; 128];
        if name.len() >= name_buf.len() {
            return rtz_missing_export_stub as *const c_void;
        }
        name_buf[..name.len()].copy_from_slice(name.as_bytes());
        name_buf[name.len()] = 0;

        let proc_addr = unsafe { GetProcAddress(hmod, name_buf.as_ptr()) };
        match proc_addr {
            Some(func) => {
                let ptr = func as *mut c_void;
                RTZ_DISPATCH_TABLE[index].store(ptr, Ordering::Release);
                ptr.cast_const()
            }
            None => rtz_missing_export_stub as *const c_void,
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn dll_directory() -> Option<PathBuf> {
        None
    }

    pub fn resolve_export_ptr(_index: usize) -> *const c_void {
        rtz_missing_export_stub as *const c_void
    }
}

pub use platform::{dll_directory, resolve_export_ptr};

/// Called by the generated `x86_64` jump-thunk trampoline on first call.
pub(crate) extern "C" fn rtz_resolve_export(index: usize) -> *const c_void {
    resolve_export_ptr(index)
}
