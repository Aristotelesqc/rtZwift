//! Frozen copy of the `config.toml` parser as it was before
//! `crates/rtzwift-schema`, for tests only. Do not fix or modernize it.
//!
//! Lines 11 to 208 of `src/config.rs` at `851abeb`, unchanged. Check with
//! `git show 851abeb:src/config.rs`.
//!
//! It is the reference for the five settings that existed then. It knows no
//! later setting. When a pull request changes how one of the five is read on
//! purpose, it lists that difference in `parser_sweep.rs`. Once such exceptions
//! cost more than this copy is worth, delete the copy and keep the rule that
//! does not need it.

use std::fmt;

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
