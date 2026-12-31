use std::collections::HashSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use std::process::Command;

const MANIFEST_PATH: &str = "exports/opengl32_exports.txt";
const PROVENANCE_INPUTS: &[&str] = &[
    ".cargo/config.toml",
    "Cargo.lock",
    "Cargo.toml",
    "build.rs",
    "config.toml",
    "crates",
    MANIFEST_PATH,
    "rust-toolchain.toml",
    "src",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Forward,
    Hook,
}

struct ExportEntry {
    ordinal: u16,
    name: String,
    kind: ExportKind,
}

fn parse_manifest(raw: &str) -> Vec<ExportEntry> {
    let mut entries = Vec::new();
    let mut seen_ordinals = HashSet::new();
    let mut seen_names = HashSet::new();

    for (line_idx, raw_line) in raw.lines().enumerate() {
        let line_no = line_idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        assert!(
            parts.len() == 3,
            "Invalid manifest entry at line {line_no}: expected '<ordinal> <name> <forward|hook>'"
        );

        let ordinal: u16 = parts[0].parse().unwrap_or_else(|e| {
            panic!("Invalid ordinal '{}' at line {line_no}: {e}", parts[0]);
        });
        assert!(ordinal >= 1, "Ordinal must be >= 1 at line {line_no}");

        let name = parts[1];
        assert!(
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "Invalid export name '{name}' at line {line_no}"
        );

        let kind = match parts[2] {
            "forward" => ExportKind::Forward,
            "hook" => ExportKind::Hook,
            other => panic!("Invalid export kind '{other}' at line {line_no}"),
        };

        assert!(
            seen_ordinals.insert(ordinal),
            "Duplicate ordinal {ordinal} at line {line_no}"
        );
        assert!(
            seen_names.insert(name.to_owned()),
            "Duplicate export name '{name}' at line {line_no}"
        );

        entries.push(ExportEntry {
            ordinal,
            name: name.to_owned(),
            kind,
        });
    }

    entries.sort_by_key(|e| e.ordinal);
    for (idx, entry) in entries.iter().enumerate() {
        let expected = (idx + 1) as u16;
        assert_eq!(
            entry.ordinal, expected,
            "Export ordinals must be contiguous starting at 1; expected {expected}, found {}",
            entry.ordinal
        );
    }

    assert!(!entries.is_empty(), "Export manifest cannot be empty");
    entries
}

fn find_index(entries: &[ExportEntry], target: &str) -> usize {
    entries
        .iter()
        .position(|e| e.name == target)
        .unwrap_or_else(|| panic!("Required export '{target}' missing from {MANIFEST_PATH}"))
}

fn generate_def(entries: &[ExportEntry]) -> String {
    let mut def = String::with_capacity(entries.len() * 48);
    def.push_str("EXPORTS\n");
    for entry in entries {
        let symbol = match entry.kind {
            ExportKind::Forward => format!("rtz_thunk_{}", entry.name),
            ExportKind::Hook => format!("rtz_hook_{}", entry.name),
        };
        let _ = writeln!(def, "    {}={} @{}", entry.name, symbol, entry.ordinal);
    }
    def
}

fn generate_rust_and_asm(entries: &[ExportEntry]) -> String {
    let mut rs = String::with_capacity(entries.len() * 192);
    let count = entries.len();
    let _ = writeln!(rs, "pub const EXPORT_COUNT: usize = {count};");
    rs.push_str("\npub const EXPORT_NAMES: [&str; EXPORT_COUNT] = [\n");
    for entry in entries {
        let _ = writeln!(rs, "    \"{}\",", entry.name);
    }
    rs.push_str("];\n");

    rs.push_str("\npub const EXPORT_ORDINALS: [u16; EXPORT_COUNT] = [\n");
    for entry in entries {
        let _ = writeln!(rs, "    {},", entry.ordinal);
    }
    rs.push_str("];\n");

    rs.push_str("\npub const IS_HOOKED: [bool; EXPORT_COUNT] = [\n");
    for entry in entries {
        let flag = matches!(entry.kind, ExportKind::Hook);
        let _ = writeln!(rs, "    {flag},");
    }
    rs.push_str("];\n");

    rs.push_str("\npub const HOOKED_EXPORTS: &[&str] = &[\n");
    for entry in entries
        .iter()
        .filter(|e| matches!(e.kind, ExportKind::Hook))
    {
        let _ = writeln!(rs, "    \"{}\",", entry.name);
    }
    rs.push_str("];\n\n");

    for (const_name, export_name) in [
        // Hooked WGL exports (6)
        ("IDX_WGL_DELETE_CONTEXT", "wglDeleteContext"),
        ("IDX_WGL_GET_PROC_ADDRESS", "wglGetProcAddress"),
        ("IDX_WGL_MAKE_CURRENT", "wglMakeCurrent"),
        ("IDX_WGL_SWAP_BUFFERS", "wglSwapBuffers"),
        ("IDX_WGL_SWAP_LAYER_BUFFERS", "wglSwapLayerBuffers"),
        ("IDX_WGL_SWAP_MULTIPLE_BUFFERS", "wglSwapMultipleBuffers"),
        // Hooked GL 1.1 exports (23)
        ("IDX_GL_BEGIN", "glBegin"),
        ("IDX_GL_BLEND_FUNC", "glBlendFunc"),
        ("IDX_GL_CALL_LIST", "glCallList"),
        ("IDX_GL_CALL_LISTS", "glCallLists"),
        ("IDX_GL_CLEAR", "glClear"),
        ("IDX_GL_CLEAR_DEPTH", "glClearDepth"),
        ("IDX_GL_COPY_TEX_IMAGE_2D", "glCopyTexImage2D"),
        ("IDX_GL_COPY_TEX_SUB_IMAGE_2D", "glCopyTexSubImage2D"),
        ("IDX_GL_DEPTH_FUNC", "glDepthFunc"),
        ("IDX_GL_DEPTH_MASK", "glDepthMask"),
        ("IDX_GL_DEPTH_RANGE", "glDepthRange"),
        ("IDX_GL_DISABLE", "glDisable"),
        ("IDX_GL_DRAW_ARRAYS", "glDrawArrays"),
        ("IDX_GL_DRAW_BUFFER", "glDrawBuffer"),
        ("IDX_GL_DRAW_ELEMENTS", "glDrawElements"),
        ("IDX_GL_ENABLE", "glEnable"),
        ("IDX_GL_POP_ATTRIB", "glPopAttrib"),
        ("IDX_GL_READ_BUFFER", "glReadBuffer"),
        ("IDX_GL_SCISSOR", "glScissor"),
        ("IDX_GL_STENCIL_FUNC", "glStencilFunc"),
        ("IDX_GL_STENCIL_MASK", "glStencilMask"),
        ("IDX_GL_STENCIL_OP", "glStencilOp"),
        ("IDX_GL_VIEWPORT", "glViewport"),
        // Internal GL/WGL probes (unhooked forward exports)
        ("IDX_GL_BIND_TEXTURE", "glBindTexture"),
        ("IDX_GL_DELETE_TEXTURES", "glDeleteTextures"),
        ("IDX_GL_GEN_TEXTURES", "glGenTextures"),
        ("IDX_GL_GET_BOOLEANV", "glGetBooleanv"),
        ("IDX_GL_GET_ERROR", "glGetError"),
        ("IDX_GL_GET_FLOATV", "glGetFloatv"),
        ("IDX_GL_GET_INTEGERV", "glGetIntegerv"),
        ("IDX_GL_GET_STRING", "glGetString"),
        (
            "IDX_GL_GET_TEX_LEVEL_PARAMETERIV",
            "glGetTexLevelParameteriv",
        ),
        ("IDX_GL_IS_ENABLED", "glIsEnabled"),
        ("IDX_GL_PIXEL_STOREI", "glPixelStorei"),
        ("IDX_GL_PIXEL_TRANSFERF", "glPixelTransferf"),
        ("IDX_GL_PIXEL_TRANSFERI", "glPixelTransferi"),
        ("IDX_GL_READ_PIXELS", "glReadPixels"),
        ("IDX_GL_TEX_IMAGE_2D", "glTexImage2D"),
        ("IDX_WGL_GET_CURRENT_CONTEXT", "wglGetCurrentContext"),
        ("IDX_WGL_GET_CURRENT_DC", "wglGetCurrentDC"),
    ] {
        let idx = find_index(entries, export_name);
        let _ = writeln!(rs, "pub const {const_name}: usize = {idx};");
    }

    rs.push('\n');
    rs.push_str("#[cfg(all(target_os = \"windows\", target_arch = \"x86_64\"))]\n");
    rs.push_str("core::arch::global_asm!(\n");

    let mut asm = String::with_capacity(entries.len() * 160 + 1024);
    asm.push_str(
        r#".text
.p2align 4
.seh_proc rtz_resolve_trampoline
rtz_resolve_trampoline:
    sub rsp, 0x88
    .seh_stackalloc 0x88
    .seh_endprologue
    mov qword ptr [rsp + 0x20], rcx
    mov qword ptr [rsp + 0x28], rdx
    mov qword ptr [rsp + 0x30], r8
    mov qword ptr [rsp + 0x38], r9
    movdqu xmmword ptr [rsp + 0x40], xmm0
    movdqu xmmword ptr [rsp + 0x50], xmm1
    movdqu xmmword ptr [rsp + 0x60], xmm2
    movdqu xmmword ptr [rsp + 0x70], xmm3
    mov rcx, r10
    call {resolve}
    movdqu xmm3, xmmword ptr [rsp + 0x70]
    movdqu xmm2, xmmword ptr [rsp + 0x60]
    movdqu xmm1, xmmword ptr [rsp + 0x50]
    movdqu xmm0, xmmword ptr [rsp + 0x40]
    mov r9, qword ptr [rsp + 0x38]
    mov r8, qword ptr [rsp + 0x30]
    mov rdx, qword ptr [rsp + 0x28]
    mov rcx, qword ptr [rsp + 0x20]
    add rsp, 0x88
    rex64 jmp rax
.seh_endproc
"#,
    );

    let mut hook_syms = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        if entry.kind == ExportKind::Hook {
            let _ = writeln!(
                asm,
                ".globl rtz_hook_{name}\n\
                 .p2align 4\n\
                 rtz_hook_{name}:\n\
                     jmp {{hook_{idx}}}",
                name = entry.name
            );
            hook_syms.push((idx, entry.name.as_str()));
            continue;
        }
        let offset = idx * 8;
        let _ = writeln!(
            asm,
            ".globl rtz_thunk_{name}\n\
             .p2align 4\n\
             rtz_thunk_{name}:\n\
                 lea r10, [rip + {{table}}]\n\
                 mov rax, qword ptr [r10 + {offset}]\n\
                 test rax, rax\n\
                 jz 1f\n\
                 jmp rax\n\
             1:\n\
                 mov r10d, {idx}\n\
                 jmp rtz_resolve_trampoline",
            name = entry.name
        );
    }

    let _ = writeln!(rs, "    r#\"\n{asm}\"#,");
    rs.push_str("    table = sym crate::system_gl::RTZ_DISPATCH_TABLE,\n");
    rs.push_str("    resolve = sym crate::system_gl::rtz_resolve_export,\n");
    for (idx, name) in hook_syms {
        let _ = writeln!(rs, "    hook_{idx} = sym crate::hooks::rtz_hook_{name},");
    }
    rs.push_str(");\n");
    rs
}

fn git_stdout(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn git_path(name: &str) -> Option<PathBuf> {
    git_stdout(&["rev-parse", "--path-format=absolute", "--git-path", name]).map(PathBuf::from)
}

fn watch_git_metadata() {
    for name in ["HEAD", "index", "packed-refs"] {
        if let Some(path) = git_path(name).filter(|path| path.is_file()) {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let head_ref = git_stdout(&["symbolic-ref", "--quiet", "HEAD"]);
    if let Some(ref_path) = head_ref.as_deref().and_then(git_path) {
        // A packed branch ref has no loose file until its next update. Watching
        // a missing file would force Cargo to rerun the build script every time.
        if let Some(path) = ref_path.ancestors().find(|path| path.exists()) {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn local_git_sha() -> String {
    let Some(git_sha) = git_stdout(&["rev-parse", "--short=12", "HEAD"]) else {
        return "unknown".to_owned();
    };
    watch_git_metadata();

    // A read-only status check keeps the watched index from invalidating itself.
    let status = Command::new("git")
        .args([
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--",
        ])
        .args(PROVENANCE_INPUTS)
        .output();
    match status {
        Ok(output) if output.status.success() && output.stdout.is_empty() => git_sha,
        Ok(output) if output.status.success() => format!("{git_sha}-dirty"),
        _ => {
            println!("cargo:warning=Could not check Git status for proxy build inputs");
            "unknown".to_owned()
        }
    }
}

fn emit_git_sha() {
    println!("cargo:rerun-if-env-changed=RTZ_GIT_SHA");
    for path in PROVENANCE_INPUTS {
        println!("cargo:rerun-if-changed={path}");
    }

    let sha = env::var("RTZ_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(local_git_sha);
    println!("cargo:rustc-env=RTZ_GIT_SHA={sha}");
}

fn main() {
    emit_git_sha();

    let raw = fs::read_to_string(MANIFEST_PATH)
        .unwrap_or_else(|e| panic!("Failed to read {MANIFEST_PATH}: {e}"));
    let entries = parse_manifest(&raw);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set"));

    let def_path = out_dir.join("opengl32.def");
    fs::write(&def_path, generate_def(&entries))
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", def_path.display()));

    let rs_path = out_dir.join("exports_generated.rs");
    fs::write(&rs_path, generate_rust_and_asm(&entries))
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", rs_path.display()));

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def_path.display());
    }
}
