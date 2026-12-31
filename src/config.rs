//! Fail-closed `config.toml` loader with fixed-text diagnostics.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use serde::Deserialize;

/// Diagnostic log verbosity written to `rtzwift.log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        };
        f.write_str(s)
    }
}

/// Error returned when `trace_hotkey` does not match a supported key name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidHotkey;

/// Parses a `trace_hotkey` name into an optional Windows virtual-key code.
///
/// `""` and `"none"` (case-insensitive) return `Ok(None)`. Unknown names
/// return `Err(InvalidHotkey)` so callers fail closed to disabled without
/// echoing raw input.
pub fn parse_trace_hotkey(raw: &str) -> Result<Option<u16>, InvalidHotkey> {
    let key = raw.trim();
    if key.is_empty() || key.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let upper = key.to_ascii_uppercase();
    if let Some(num_str) = upper.strip_prefix('F') {
        if let Ok(n) = num_str.parse::<u16>() {
            if (1..=24).contains(&n) {
                return Ok(Some(0x70 + (n - 1)));
            }
        }
        return Err(InvalidHotkey);
    }
    if let Some(num_str) = upper.strip_prefix("NUMPAD") {
        if let Ok(n) = num_str.parse::<u16>() {
            if n <= 9 {
                return Ok(Some(0x60 + n));
            }
        }
        return Err(InvalidHotkey);
    }
    match upper.as_str() {
        "PAUSE" => Ok(Some(0x13)),
        "PRINTSCREEN" => Ok(Some(0x2C)),
        "INSERT" => Ok(Some(0x2D)),
        "END" => Ok(Some(0x23)),
        "HOME" => Ok(Some(0x24)),
        "SCROLLLOCK" => Ok(Some(0x91)),
        _ => Err(InvalidHotkey),
    }
}

/// Runtime proxy configuration loaded from `config.toml` beside the DLL.
///
/// Defaults fail closed (`enabled: false`). The file is read once at startup, so
/// changing `enabled` in either direction requires restarting the host process
/// until #4 adds hot-reload. `false` to `true` still will after that (ADR 0002 §2).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Non-optional kill-switch. Custom hooks run only when explicitly `true`.
    pub enabled: bool,
    /// Verbosity threshold for non-blocking file logging.
    pub log_level: LogLevel,
    /// Interval (in successful frames) between `wglSwapBuffers` diagnostic ticks.
    /// Frame 1 is always logged when logging is active; `0` logs only frame 1.
    pub swap_log_interval: u64,
    /// Optional hotkey name for one-shot frame tracing (default `""` = disabled;
    /// Zwift binds `F9` to video capture and `F10` to screenshot).
    pub trace_hotkey: String,
    /// Optional deterministic frame trace trigger (`0` = off; `N = 1` captures
    /// the swap-1 boundary snapshot; `N >= 2` arms at swap `N - 1` to capture
    /// frame `N` through swap `N`).
    pub trace_on_frame: u64,
    /// Pre-parsed Windows virtual-key code cached from `trace_hotkey`.
    #[serde(skip)]
    pub(crate) trace_hotkey_vk_cached: Option<u16>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            log_level: LogLevel::Info,
            swap_log_interval: 600,
            trace_hotkey: String::new(),
            trace_on_frame: 0,
            trace_hotkey_vk_cached: None,
        }
    }
}

impl Config {
    /// Returns the validated Windows virtual-key code cached from
    /// `trace_hotkey`, or `None` if disabled or invalid (O(1), no allocation).
    #[inline]
    pub fn trace_hotkey_vk(&self) -> Option<u16> {
        self.trace_hotkey_vk_cached
    }
}

/// Result of attempting to load `config.toml`, retaining any fixed-text warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    pub config: Config,
    pub warning: Option<String>,
}

fn disabled(warning: Option<String>) -> LoadedConfig {
    LoadedConfig {
        config: Config::default(),
        warning,
    }
}

/// Parses TOML text with fail-closed semantics.
///
/// The proxy is active only when `enabled` is explicitly present and boolean
/// `true`. Invalid sibling settings fall back independently and never
/// re-enable a disabled proxy. Warnings contain fixed text only: raw TOML
/// source lines, comments, values, and arbitrary key names never reach logs.
pub fn parse_config_str(toml_str: &str) -> LoadedConfig {
    let clean = toml_str.trim_start_matches('\u{feff}');
    let Ok(table) = clean.parse::<toml::Table>() else {
        return disabled(Some(
            "config.toml is not valid TOML; rtZwift is disabled".to_owned(),
        ));
    };

    let mut config = Config::default();
    let mut problems: Vec<&'static str> = Vec::new();

    match table.get("enabled").and_then(toml::Value::as_bool) {
        Some(enabled) => config.enabled = enabled,
        None => problems.push("enabled is missing or not true/false; rtZwift is disabled"),
    }
    if let Some(value) = table.get("log_level") {
        match value.clone().try_into::<LogLevel>() {
            Ok(level) => config.log_level = level,
            Err(_) => problems.push("log_level is invalid; using the default"),
        }
    }
    if let Some(value) = table.get("swap_log_interval") {
        match value.as_integer().and_then(|n| u64::try_from(n).ok()) {
            Some(interval) => config.swap_log_interval = interval,
            None => problems.push("swap_log_interval is invalid; using the default"),
        }
    }
    if let Some(value) = table.get("trace_hotkey") {
        match value.as_str() {
            Some(raw_key) => match parse_trace_hotkey(raw_key) {
                Ok(Some(vk)) => {
                    config.trace_hotkey = raw_key.trim().to_owned();
                    config.trace_hotkey_vk_cached = Some(vk);
                }
                Ok(None) => {
                    config.trace_hotkey.clear();
                    config.trace_hotkey_vk_cached = None;
                }
                Err(InvalidHotkey) => problems.push("trace_hotkey is invalid; hotkey disabled"),
            },
            None => problems.push("trace_hotkey is invalid; hotkey disabled"),
        }
    }
    if let Some(value) = table.get("trace_on_frame") {
        match value.as_integer().and_then(|n| u64::try_from(n).ok()) {
            Some(frame) => config.trace_on_frame = frame,
            None => problems.push("trace_on_frame is invalid; frame trace disabled"),
        }
    }
    if table.keys().any(|k| {
        !matches!(
            k.as_str(),
            "enabled" | "log_level" | "swap_log_interval" | "trace_hotkey" | "trace_on_frame"
        )
    }) {
        problems.push("unknown setting ignored");
    }

    LoadedConfig {
        config,
        warning: (!problems.is_empty()).then(|| format!("config.toml: {}", problems.join("; "))),
    }
}

/// Loads `config.toml` from `path`. Never panics, fails closed, and never
/// includes raw file contents or full paths in warnings.
pub fn load_config_from_path(path: &Path) -> LoadedConfig {
    match fs::read_to_string(path) {
        Ok(contents) => parse_config_str(&contents),
        Err(err) if err.kind() == io::ErrorKind::NotFound => disabled(Some(
            "config.toml not found; rtZwift is disabled".to_owned(),
        )),
        // Includes UTF-16 files, which Windows PowerShell 5.1 writes by default.
        Err(err) => disabled(Some(format!(
            "config.toml could not be read as UTF-8 ({}); rtZwift is disabled",
            err.kind()
        ))),
    }
}

/// Returns `true` when custom hook logic is active.
#[inline]
pub fn is_enabled(config: &Config) -> bool {
    config.enabled
}

static GLOBAL_CONFIG: OnceLock<LoadedConfig> = OnceLock::new();

/// Lazily loads `<dll_dir>/config.toml` outside `DllMain` and caches it for
/// the lifetime of the host process.
pub fn global_config() -> &'static LoadedConfig {
    GLOBAL_CONFIG.get_or_init(|| match crate::system_gl::dll_directory() {
        Some(dir) => load_config_from_path(&dir.join("config.toml")),
        None => disabled(None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::{Logger, ScrubContext};
    use std::time::{SystemTime, UNIX_EPOCH};

    const SHIPPED_CONFIG: &str = include_str!("../config.toml");

    fn temp_path(name: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("rtzwift-cfg-{name}-{nonce}"))
    }

    #[test]
    fn default_config_fails_closed() {
        let cfg = Config::default();
        assert!(
            !cfg.enabled,
            "code default must fail closed when config.toml is absent or invalid"
        );
        assert!(!is_enabled(&cfg));
        assert_eq!(cfg.log_level, LogLevel::Info);
        assert_eq!(cfg.swap_log_interval, 600);
        assert_eq!(cfg.trace_hotkey, "");
        assert_eq!(cfg.trace_hotkey_vk(), None);
        assert_eq!(cfg.trace_on_frame, 0);
    }

    #[test]
    fn shipped_config_is_explicit_opt_in_and_parses_cleanly() {
        let loaded = parse_config_str(SHIPPED_CONFIG);
        assert!(loaded.warning.is_none());
        assert!(
            is_enabled(&loaded.config),
            "shipped config.toml is intentionally an explicit Milestone 1 opt-in bundle"
        );
        assert_eq!(loaded.config.log_level, LogLevel::Info);
        assert_eq!(loaded.config.swap_log_interval, 600);
        assert_eq!(loaded.config.trace_hotkey, "");
        assert_eq!(loaded.config.trace_on_frame, 0);
    }

    #[test]
    fn trace_settings_parse_valid_values_and_fail_closed_on_invalid() {
        assert_eq!(parse_trace_hotkey(""), Ok(None));
        assert_eq!(parse_trace_hotkey("none"), Ok(None));
        assert_eq!(parse_trace_hotkey("F1"), Ok(Some(0x70)));
        assert_eq!(parse_trace_hotkey("f12"), Ok(Some(0x7B)));
        assert_eq!(parse_trace_hotkey("F24"), Ok(Some(0x87)));
        assert_eq!(parse_trace_hotkey("Insert"), Ok(Some(0x2D)));
        assert_eq!(parse_trace_hotkey("NUMPAD5"), Ok(Some(0x65)));
        assert!(parse_trace_hotkey("F0").is_err());
        assert!(parse_trace_hotkey("F25").is_err());
        assert!(parse_trace_hotkey("BOGUS_KEY").is_err());

        let valid = parse_config_str("enabled = true\ntrace_hotkey = \"F8\"\ntrace_on_frame = 3\n");
        assert!(valid.warning.is_none());
        assert_eq!(valid.config.trace_hotkey_vk(), Some(0x77));
        assert_eq!(valid.config.trace_on_frame, 3);

        let invalid = parse_config_str(
            "enabled = true\ntrace_hotkey = \"SECRET_BAD_KEY\"\ntrace_on_frame = -5\n",
        );
        assert!(invalid.config.enabled);
        assert_eq!(invalid.config.trace_hotkey, "");
        assert_eq!(invalid.config.trace_hotkey_vk(), None);
        assert_eq!(invalid.config.trace_on_frame, 0);
        let warning = invalid.warning.expect("expected fixed-text warning");
        assert!(warning.contains("trace_hotkey is invalid"));
        assert!(warning.contains("trace_on_frame is invalid"));
        assert!(!warning.contains("SECRET_BAD_KEY"));
        assert!(!warning.contains("-5"));

        let wrong_type = parse_config_str("enabled = false\ntrace_hotkey = 99\n");
        assert!(!wrong_type.config.enabled);
        assert_eq!(wrong_type.config.trace_hotkey, "");
        assert!(wrong_type.warning.is_some());
    }

    #[test]
    fn valid_disabled_and_utf8_bom_disabled_parse_without_warning() {
        for input in [
            "enabled = false\nlog_level = \"debug\"\n",
            "\u{feff}enabled = false\nlog_level = \"debug\"\n",
        ] {
            let loaded = parse_config_str(input);
            assert!(loaded.warning.is_none());
            assert!(!is_enabled(&loaded.config));
            assert_eq!(loaded.config.log_level, LogLevel::Debug);
            assert_eq!(loaded.config.swap_log_interval, 600);
        }
    }

    #[test]
    fn malformed_or_misspelled_enabled_always_fails_closed_without_leaking_keys() {
        for input in [
            "enabled = \"false\"\n",
            "enabled = False\n",
            "enabled = 0\n",
            "enabeld = false\n",
            "swap_log_interval = 120\n",
            "enabled = [not valid toml # RIDER_SYNTH_725\n",
        ] {
            let loaded = parse_config_str(input);
            assert!(
                !is_enabled(&loaded.config),
                "expected disabled for {input:?}"
            );
            let warning = loaded
                .warning
                .as_deref()
                .expect("expected fixed-text warning");
            assert!(!warning.contains("enabeld"));
            assert!(!warning.contains("RIDER_SYNTH_725"));
            assert!(!warning.contains("not valid toml"));
        }
    }

    #[test]
    fn invalid_siblings_never_reenable_or_leak_source_text() {
        let input = "\
enabled = false
log_level = \"bad\" # RIDER_SYNTH_725
swap_log_interval = -1
secret_key = \"top_secret_value\"
";
        let loaded = parse_config_str(input);
        assert!(!is_enabled(&loaded.config));
        assert_eq!(loaded.config.log_level, LogLevel::Info);
        assert_eq!(loaded.config.swap_log_interval, 600);
        let warning = loaded.warning.expect("expected fixed-text warning");

        for forbidden in [
            "RIDER_SYNTH_725",
            "bad",
            "-1",
            "secret_key",
            "top_secret_value",
        ] {
            assert!(
                !warning.contains(forbidden),
                "warning leaked {forbidden:?}: {warning}"
            );
        }

        // Verify the final log sink output also contains no leaked TOML text.
        let log_path = temp_path("leak-check.log");
        let logger =
            Logger::new_for_path(log_path.clone(), LogLevel::Warn, ScrubContext::default());
        logger.log(LogLevel::Warn, &warning);
        logger.shutdown();

        let contents = fs::read_to_string(&log_path).expect("log file must be written");
        let _ = fs::remove_file(&log_path);
        for forbidden in [
            "RIDER_SYNTH_725",
            "bad",
            "-1",
            "secret_key",
            "top_secret_value",
        ] {
            assert!(
                !contents.contains(forbidden),
                "log output leaked {forbidden:?}: {contents}"
            );
        }
    }

    /// Exact warning text for each kind of mistake. These lines reach the log,
    /// so a refactor of the parser must not change them.
    #[test]
    fn warning_texts_are_exact() {
        const NO_ENABLED: &str = "enabled is missing or not true/false; rtZwift is disabled";
        const BAD_LEVEL: &str = "log_level is invalid; using the default";
        const BAD_INTERVAL: &str = "swap_log_interval is invalid; using the default";
        const BAD_HOTKEY: &str = "trace_hotkey is invalid; hotkey disabled";
        const BAD_FRAME: &str = "trace_on_frame is invalid; frame trace disabled";
        const UNKNOWN: &str = "unknown setting ignored";

        for (input, expected) in [
            ("", &[NO_ENABLED][..]),
            ("enabled = 1", &[NO_ENABLED]),
            ("enabled = \"true\"", &[NO_ENABLED]),
            ("enabled = true\nlog_level = \"INFO\"", &[BAD_LEVEL]),
            ("enabled = true\nlog_level = \"trace\"", &[BAD_LEVEL]),
            ("enabled = true\nlog_level = 3", &[BAD_LEVEL]),
            ("enabled = true\nswap_log_interval = -1", &[BAD_INTERVAL]),
            ("enabled = true\nswap_log_interval = 1.0", &[BAD_INTERVAL]),
            ("enabled = true\nswap_log_interval = \"5\"", &[BAD_INTERVAL]),
            ("enabled = true\ntrace_hotkey = \"F25\"", &[BAD_HOTKEY]),
            ("enabled = true\ntrace_hotkey = 9", &[BAD_HOTKEY]),
            ("enabled = true\ntrace_on_frame = -1", &[BAD_FRAME]),
            ("enabled = true\ntrace_on_frame = 1979-05-27", &[BAD_FRAME]),
            ("enabled = true\na = 1\nb = 2\n[c]\nd = 3", &[UNKNOWN]),
            ("enabled = true\nEnabled = true", &[UNKNOWN]),
            // The order is fixed, whatever the order in the file.
            (
                "x = 1\ntrace_on_frame = -1\ntrace_hotkey = 9\nswap_log_interval = -1\nlog_level = 3",
                &[NO_ENABLED, BAD_LEVEL, BAD_INTERVAL, BAD_HOTKEY, BAD_FRAME, UNKNOWN],
            ),
        ] {
            let loaded = parse_config_str(input);
            assert_eq!(
                loaded.warning,
                Some(format!("config.toml: {}", expected.join("; "))),
                "for {input:?}"
            );
        }

        for input in ["enabled = ", "enabled = true\nenabled = true", "= 1", "[a"] {
            let loaded = parse_config_str(input);
            assert_eq!(
                loaded.warning.as_deref(),
                Some("config.toml is not valid TOML; rtZwift is disabled"),
                "for {input:?}"
            );
            assert_eq!(loaded.config, Config::default());
        }
    }

    #[test]
    fn utf16_config_file_fails_closed_without_leaking_path() {
        let cfg_path = temp_path("utf16.toml");
        let mut bytes = vec![0xFFu8, 0xFEu8];
        for unit in "enabled = false\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&cfg_path, bytes).expect("write utf16 file");

        let loaded = load_config_from_path(&cfg_path);
        let _ = fs::remove_file(&cfg_path);

        assert!(!is_enabled(&loaded.config));
        let warning = loaded.warning.expect("utf16 read must produce warning");
        assert!(warning.contains("could not be read as UTF-8"));
        assert!(!warning.contains(&cfg_path.to_string_lossy().into_owned()));
    }

    #[test]
    fn missing_and_unreadable_paths_fail_closed_with_fixed_text_warning() {
        let missing = Path::new(r"C:\Users\SyntheticUser\does-not-exist-dir\config.toml");
        let loaded_missing = load_config_from_path(missing);
        assert!(!is_enabled(&loaded_missing.config));
        let missing_warning = loaded_missing
            .warning
            .expect("missing config must produce warning");
        assert!(missing_warning.contains("config.toml not found"));
        assert!(!missing_warning.contains("SyntheticUser"));
        assert!(!missing_warning.contains(r"C:\Users"));

        // Passing an existing directory reliably triggers a non-NotFound read error.
        let dir_path = temp_path("unreadable-dir");
        fs::create_dir_all(&dir_path).expect("create temp dir");
        let loaded_dir = load_config_from_path(&dir_path);
        let _ = fs::remove_dir_all(&dir_path);

        assert!(!is_enabled(&loaded_dir.config));
        let dir_warning = loaded_dir
            .warning
            .expect("unreadable config must produce warning");
        assert!(dir_warning.contains("could not be read as UTF-8"));
        assert!(!dir_warning.contains(&dir_path.to_string_lossy().into_owned()));
    }
}
