//! rtZwift — standalone Rust `opengl32.dll` proxy and rendering pipeline.
//!
//! Milestone 1 & 2a implement directory-independent export forwarding (ADR 0001),
//! a fail-closed `config.toml` loader with an `enabled` kill-switch, non-blocking
//! PII-scrubbed diagnostics, per-context modern GL dispatch, measured coverage,
//! and a one-shot binary frame tracer (ADR 0002). The proof passes of ADR 0003
//! (`proof`) are off by default and draw only in the OpenGL test host.

pub mod config;
pub mod exports;
pub mod gl_dispatch;
pub mod hooks;
pub mod logging;
pub mod proof;
pub mod system_gl;
pub mod trace_writer;
pub mod tracer;

#[cfg(windows)]
mod dll_entry {
    use core::ffi::c_void;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HINSTANCE, TRUE};
    use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

    /// Minimal, loader-lock-safe DLL entrypoint.
    ///
    /// Never calls `LoadLibrary`, `DisableThreadLibraryCalls` (disallowed with
    /// `+crt-static` and ineffective with static TLS), allocates heap memory,
    /// spawns threads, or performs file I/O here. All initialization happens
    /// lazily on first use.
    unsafe extern "system" fn dll_main_impl(
        hinst: HINSTANCE,
        reason: u32,
        _reserved: *mut c_void,
    ) -> BOOL {
        if reason == DLL_PROCESS_ATTACH {
            crate::system_gl::set_self_module(hinst as usize);
        }
        TRUE
    }

    // Exported to the MSVC CRT via `.globl` (not `#[no_mangle]`) so rustc does
    // not leak `DllMain` into the proxy DLL's public export table.
    core::arch::global_asm!(
        ".text",
        ".globl DllMain",
        ".p2align 4",
        "DllMain:",
        "    jmp {entry}",
        entry = sym dll_main_impl,
    );
}
