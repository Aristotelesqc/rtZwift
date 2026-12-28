//! Canonical `opengl32.dll` export manifest and forwarding metadata.
//!
//! ## Forwarding Mechanism
//!
//! Unhooked exports are aliased in a build-time `.def` file to generated
//! `x86_64` jump thunks (`rtz_thunk_<name>`) backed by `RTZ_DISPATCH_TABLE`.
//!
//! This design was chosen over hardcoded `C:\Windows\System32\opengl32.dll`
//! linker forwarders because:
//! 1. It resolves the real system `opengl32.dll` dynamically via
//!    `GetSystemDirectoryW` + `LoadLibraryW` + `OnceLock`, working regardless
//!    of Windows installation directory.
//! 2. Its hot path is a single table load and indirect tail `jmp rax`,
//!    preserving all integer, XMM, and stack arguments with minimal overhead.
//! 3. It preserves exact Windows x64 `opengl32.dll` ordinals (`1..=368`).
//! 4. Hooking GL 1.1 functions (e.g., `glViewport`, `glClear`, `glEnable`,
//!    `glDisable`) in Milestone 2 only requires changing `forward` to `hook`
//!    in `exports/opengl32_exports.txt` and providing `rtz_hook_<name>`.

include!(concat!(env!("OUT_DIR"), "/exports_generated.rs"));

/// Raw contents of the canonical export manifest used by `build.rs`.
pub const MANIFEST_RAW: &str = include_str!("../exports/opengl32_exports.txt");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Forward,
    Hook,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub ordinal: u16,
    pub name: String,
    pub kind: ExportKind,
}

/// Parses `exports/opengl32_exports.txt` strictly for validation and tests.
pub fn parse_manifest(raw: &str) -> Result<Vec<ManifestEntry>, String> {
    let mut entries = Vec::new();
    for (idx, raw_line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 3 {
            return Err(format!(
                "Line {line_no}: expected 3 fields, found {}",
                parts.len()
            ));
        }
        let ordinal: u16 = parts[0]
            .parse()
            .map_err(|e| format!("Line {line_no}: invalid ordinal '{}': {e}", parts[0]))?;
        let name = parts[1];
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!("Line {line_no}: invalid export name '{name}'"));
        }
        let kind = match parts[2] {
            "forward" => ExportKind::Forward,
            "hook" => ExportKind::Hook,
            other => return Err(format!("Line {line_no}: invalid export kind '{other}'")),
        };
        entries.push(ManifestEntry {
            ordinal,
            name: name.to_owned(),
            kind,
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn manifest_is_complete_unique_and_contiguous() {
        let entries = parse_manifest(MANIFEST_RAW).expect("manifest must parse cleanly");
        assert_eq!(entries.len(), EXPORT_COUNT);
        assert_eq!(entries.len(), 368);

        let mut seen_ordinals = HashSet::new();
        let mut seen_names = HashSet::new();

        for (i, entry) in entries.iter().enumerate() {
            let expected_ordinal = (i + 1) as u16;
            assert_eq!(entry.ordinal, expected_ordinal);
            assert!(seen_ordinals.insert(entry.ordinal));
            assert!(seen_names.insert(entry.name.as_str()));
            assert_eq!(EXPORT_NAMES[i], entry.name);
            assert_eq!(EXPORT_ORDINALS[i], entry.ordinal);
        }
    }

    #[test]
    fn hooked_symbols_are_present_and_marked_hook() {
        let entries = parse_manifest(MANIFEST_RAW).expect("manifest must parse cleanly");
        let hooked_in_manifest: Vec<&str> = entries
            .iter()
            .filter(|e| e.kind == ExportKind::Hook)
            .map(|e| e.name.as_str())
            .collect();

        for required in [
            "wglDeleteContext",
            "wglGetProcAddress",
            "wglMakeCurrent",
            "wglSwapBuffers",
        ] {
            assert!(
                hooked_in_manifest.contains(&required),
                "Expected '{required}' to be marked hook in manifest"
            );
            assert!(
                HOOKED_EXPORTS.contains(&required),
                "Expected '{required}' in HOOKED_EXPORTS"
            );
        }
        assert_eq!(hooked_in_manifest.len(), HOOKED_EXPORTS.len());
    }

    #[test]
    fn internal_index_constants_match_export_names() {
        assert_eq!(EXPORT_NAMES[IDX_GL_GET_ERROR], "glGetError");
        assert_eq!(EXPORT_NAMES[IDX_GL_GET_INTEGERV], "glGetIntegerv");
        assert_eq!(EXPORT_NAMES[IDX_GL_GET_STRING], "glGetString");
        assert_eq!(EXPORT_NAMES[IDX_WGL_DELETE_CONTEXT], "wglDeleteContext");
        assert_eq!(
            EXPORT_NAMES[IDX_WGL_GET_CURRENT_CONTEXT],
            "wglGetCurrentContext"
        );
        assert_eq!(EXPORT_NAMES[IDX_WGL_GET_PROC_ADDRESS], "wglGetProcAddress");
        assert_eq!(EXPORT_NAMES[IDX_WGL_MAKE_CURRENT], "wglMakeCurrent");
        assert_eq!(EXPORT_NAMES[IDX_WGL_SWAP_BUFFERS], "wglSwapBuffers");
    }

    #[test]
    fn parse_manifest_rejects_malformed_lines() {
        assert!(parse_manifest("1 glClear\n").is_err());
        assert!(parse_manifest("abc glClear forward\n").is_err());
        assert!(parse_manifest("1 gl-Clear forward\n").is_err());
        assert!(parse_manifest("1 glClear unknown\n").is_err());
    }
}
