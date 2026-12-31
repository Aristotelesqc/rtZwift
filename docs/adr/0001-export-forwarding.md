# ADR 0001: Runtime x86_64 Export Forwarding, FFI Safety, and Module Lifetime

- **Status:** Accepted
- **Date:** 2026-12-28
- **Related issues:** #1, #2
- **Amended by:** [ADR 0004](0004-config-control-logging-and-measurement-contracts.md#amendments-to-accepted-adrs) (§7, settings that can change while running)

## Context

`rtZwift` operates as a drop-in `opengl32.dll` proxy (`cdylib`, `x86_64-pc-windows-msvc`) placed beside `ZwiftApp.exe` without modifying Zwift binaries or assets. Initial planning in `README.md` and #2 described using build-time `.def` linker forwarding pointing directly to `C:\Windows\System32\opengl32.dll` for all unhooked exports.

Implementing and auditing Milestone 1 (#7) surfaced requirements that conflict with static linker forwarding and demand explicit low-level invariants:

1. **Windows directory independence:** Windows is not guaranteed to be installed under `C:\Windows`. Hardcoding `C:\Windows\System32\opengl32.dll` in a `.def` forwarder breaks on non-default installations.
2. **Exact export-table parity with zero leaked internals:** Windows x64 `opengl32.dll` exports 368 symbols at contiguous ordinals `1..=368`. Rust `#[no_mangle]` symbols in a `cdylib` can leak internal helper names into the public PE export table unless explicitly controlled.
3. **Low-friction Milestone 2 GL 1.1 hooking:** Milestone 2 (#3) needs to intercept OpenGL 1.1 exports (`glViewport`, `glClear`, `glEnable`, `glDisable`, etc.) cleanly without re-architecting the proxy.
4. **Win64 ABI, SEH, and last-error fidelity:** Non-leaf x64 assembly requires `.pdata`/`.xdata` unwind metadata; lazy resolution and hook diagnostics must never clobber the calling thread's Win32 `GetLastError()` state or unwind Rust panics across FFI; and Rust typed callers must not transmute an untyped fallback function across incompatible signatures.
5. **Module lifetime and standalone deployment:** Spawning a background logger thread inside a DLL creates an unload-time access violation if a host calls `FreeLibrary`, and dynamic CRT linking (`VCRUNTIME140.dll`) breaks single-DLL startup on machines lacking the Visual C++ redistributable.

## Decision

### 1. Canonical export manifest and `.def` export control

- Maintain all 368 standard Windows x64 `opengl32.dll` exports (`1..=368`) in `exports/opengl32_exports.txt` with kind `forward` or `hook`.
- `build.rs` generates the MSVC `/DEF:` module-definition file (applied via `cargo:rustc-cdylib-link-arg=/DEF:...`) aliasing every `forward` export to `rtz_thunk_<name>` and every `hook` export to `rtz_hook_<name>` at its exact ordinal.
- Bind `DllMain`, `RTZ_DISPATCH_TABLE`, `rtz_resolve_export`, and `rtz_hook_*` through `core::arch::global_asm!` `sym` operands rather than `#[no_mangle]`, keeping all internal symbols out of the DLL's public export table.

### 2. Runtime `x86_64` jump thunks and loader-lock-safe lazy loading

- `DllMain` does only minimal loader-lock-safe work: on `DLL_PROCESS_ATTACH`, it stores the proxy's `HINSTANCE` in an `AtomicUsize`. It must never call `LoadLibrary`, allocate heap memory, spawn threads, perform file I/O, or join worker threads.
- The real system `opengl32.dll` is loaded lazily outside `DllMain` via `GetSystemDirectoryW` + `LoadLibraryW` + `OnceLock`, guarding against null handles and recursive self-load.
- Each `forward` export executes a generated `x86_64` jump thunk reading `RTZ_DISPATCH_TABLE[ordinal - 1]` (`[AtomicPtr<c_void>; 368]`). On the warm path, it executes a single table load and tail `jmp rax`, preserving all integer, XMM, and stack arguments verbatim.
- On the cold path (slot is null), the thunk passes the table index in `r10d` to `rtz_resolve_trampoline`, which saves volatile argument registers (`rcx`, `rdx`, `r8`, `r9`, `xmm0`–`xmm3`) with 16-byte stack alignment and 32 bytes of shadow space, calls `rtz_resolve_export`, restores all saved registers, and tail-jumps to the resolved target.

### 3. Win64 SEH unwind coverage

- `rtz_resolve_trampoline` is a non-leaf x64 assembly routine allocating `0x88` bytes of stack and calling into Rust. It must declare valid Win64 SEH directives (`.seh_proc`, `.seh_stackalloc 0x88`, `.seh_endprologue`, and `.seh_endproc`) and terminate its epilogue with `rex64 jmp rax` so the Windows x64 unwinder recognizes the register tail-jump epilogue.
- CI must verify on the linked release PE32+ binary that:
  - the image targets AMD64 and exports all 368 exact `(ordinal, name)` pairs with valid non-zero Export Address Table entries matching the system `opengl32.dll`; and
  - the PE exception directory (`.pdata`) contains a `RUNTIME_FUNCTION` entry covering the trampoline's resolver call with the expected stack allocation.

### 4. Resolution failure and typed FFI boundaries

- **Typed Rust hooks (WGL and internal GL probes):** Call a fallible resolver returning `Option<NonNull<c_void>>` (or equivalent typed wrapper). Hooks must never transmute an untyped fallback stub into a multi-argument or differently typed Rust `fn` pointer. On resolution failure, WGL hooks return their standard failure value (`0` / `NULL`) and optional GL diagnostic probes are skipped safely.
- **Assembly jump thunks:** Maintain a separate assembly-level contract. `rtz_resolve_export` wraps resolution in `std::panic::catch_unwind`. If the system DLL or an export cannot be resolved (or if resolution panics), it logs the first resolution failure once (`report_unresolved`) and returns `rtz_missing_export_stub` (`extern "system" fn() -> usize` returning `0`). Under the Windows x64 calling convention, jumping directly to this stub returns `0` in `rax` without modifying caller-owned stack arguments.

### 5. Thread `GetLastError()` preservation

- Use an RAII `LastErrorGuard` (capturing `GetLastError()` and restoring it via `SetLastError()` on drop) in three places:
  1. around lazy resolution in `rtz_resolve_export` (protecting incoming error state for assembly thunks);
  2. around lazy resolution in typed WGL hooks (protecting incoming error state before calling the real WGL function); and
  3. immediately after the real WGL function returns, before any configuration loading, context probing, or logging runs — including when the proxy is disabled.

### 6. Module lifetime and static C runtime

- **Pinning before spawning threads:** Before starting any background thread (such as the non-blocking logger worker), the proxy must pin itself in the host process via `GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN, ...)`. If pinning fails, the background thread must not be spawned. This prevents a host's `FreeLibrary` call from unmapping DLL code while the worker thread is still alive, without risking loader-lock deadlocks in `DllMain`.
- **Static CRT:** Configure `x86_64-pc-windows-msvc` builds with `-C target-feature=+crt-static` (via `.cargo/config.toml`) so the release DLL does not depend on `VCRUNTIME140.dll`. Because Microsoft disallows `DisableThreadLibraryCalls` in DLLs linked to the static CRT (and it already fails when static TLS is present, as in Rust `std`), `DllMain` must not call `DisableThreadLibraryCalls`.

### 7. Deployment and Milestone 1 configuration lifecycle

- Building `cargo build --release` produces `rtzwift.dll`, which is deployed by copying and renaming it to `opengl32.dll` beside `ZwiftApp.exe` together with `config.toml`.
- In Milestone 1, `config.toml` is read once lazily and cached for the lifetime of the host process; changing `config.toml` requires restarting the host until live hot-reload lands in Milestone 3 (#4).
- Configuration loading must **fail closed**: missing, unreadable, non-UTF-8 (including PowerShell UTF-16), or malformed files disable custom hooks (`enabled = false`) and emit only fixed-text diagnostics (never echoing raw TOML source lines, comments, or arbitrary key names into logs).

## Consequences

### Positive

- Independent of the Windows installation directory (`GetSystemDirectoryW`).
- Zero leaked internal symbols and exact ordinal parity (`1..=368`) verified mechanically in CI.
- Promoting any GL 1.1 export from `forward` to `hook` in Milestone 2 is a one-line manifest change plus one typed Rust hook.
- Safe exception unwinding across lazy resolution, exact `GetLastError()` parity with system `opengl32.dll`, no undefined behavior in typed Rust FFI calls, no `FreeLibrary` crash with background logging, and no external `VCRUNTIME140.dll` dependency.

### Negative / Trade-offs

- Slightly larger release DLL size due to `+crt-static` and generated thunk code.
- Contains a small, architecture-specific (`x86_64` Windows) `global_asm!` trampoline that requires explicit SEH directives and CI PE verification.
- Once pinned (when logging starts), the DLL remains mapped until process exit — acceptable for an `opengl32.dll` proxy imported by a game, and explicitly documented for any test harness loading the DLL dynamically.

## Alternatives considered

1. **Hardcoded `.def` linker forwarding (`C:\Windows\System32\opengl32.dll`):**
   - *Pros:* Zero assembly code; handled directly by the Windows PE loader.
   - *Cons:* Hardcodes `C:\Windows\System32`, provides no hook point to log unresolved symbols, and still requires rewriting `.def` + Rust wrappers whenever GL 1.1 functions are hooked in Milestone 2.
2. **Handwritten Rust `extern "system"` wrappers for all 368 exports:**
   - *Pros:* No assembly.
   - *Cons:* High maintenance and ABI risk across 368 legacy/undocumented signatures (such as `glDebugEntry` and `Glmf*`), with higher call-site boilerplate than a single shared jump-thunk pattern.
3. **Dynamic CRT (`msvcrt`) + shutting down the logger thread in `DllMain(DLL_PROCESS_DETACH)`:**
   - *Pros:* Smaller binary; attempts clean unload.
   - *Cons:* Requires `VCRUNTIME140.dll` to be installed on the target system (breaking single-DLL deployment), and joining a thread inside `DllMain` can deadlock under the Windows loader lock.
