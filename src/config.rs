//! Fail-safe `config.toml` loader with a non-optional `enabled` kill-switch.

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

/// Runtime proxy configuration loaded from `config.toml` beside the DLL.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Non-optional kill-switch. When `false`, all custom hook logic is bypassed.
    pub enabled: bool,
    /// Verbosity threshold for non-blocking file logging.
    pub log_level: LogLevel,
    /// Interval (in frames) between `wglSwapBuffers` diagnostic ticks.
    /// Frame 1 is always logged when logging is active; `0` logs only frame 1.
    pub swap_log_interval: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            log_level: LogLevel::Info,
            swap_log_interval: 600,
        }
    }
}

/// Result of attempting to load `config.toml`, retaining any non-fatal warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    pub config: Config,
    pub warning: Option<String>,
}

/// Parses TOML text, falling back safely to defaults on any parse error.
pub fn parse_config_str(toml_str: &str) -> LoadedConfig {
    match toml::from_str::<Config>(toml_str) {
        Ok(config) => LoadedConfig {
            config,
            warning: None,
        },
        Err(err) => LoadedConfig {
            config: Config::default(),
            warning: Some(format!(
                "Invalid config.toml ({err}); falling back to conservative defaults"
            )),
        },
    }
}

/// Loads `config.toml` from `path`. Never panics and never includes full paths in warnings.
pub fn load_config_from_path(path: &Path) -> LoadedConfig {
    match fs::read_to_string(path) {
        Ok(contents) => parse_config_str(&contents),
        Err(err) if err.kind() == io::ErrorKind::NotFound => LoadedConfig {
            config: Config::default(),
            warning: None,
        },
        Err(err) => LoadedConfig {
            config: Config::default(),
            warning: Some(format!(
                "Failed to read config.toml ({}); falling back to defaults",
                err.kind()
            )),
        },
    }
}

/// Returns `true` when custom hook logic is active.
#[inline]
pub fn is_enabled(config: &Config) -> bool {
    config.enabled
}

static GLOBAL_CONFIG: OnceLock<LoadedConfig> = OnceLock::new();

/// Lazily loads `<dll_dir>/config.toml` outside `DllMain` and caches it globally.
pub fn global_config() -> &'static LoadedConfig {
    GLOBAL_CONFIG.get_or_init(|| match crate::system_gl::dll_directory() {
        Some(dir) => load_config_from_path(&dir.join("config.toml")),
        None => LoadedConfig {
            config: Config::default(),
            warning: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    const SHIPPED_CONFIG: &str = include_str!("../config.toml");

    #[test]
    fn shipped_config_parses_cleanly() {
        let loaded = parse_config_str(SHIPPED_CONFIG);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.config, Config::default());
        assert!(is_enabled(&loaded.config));
    }

    #[test]
    fn kill_switch_false_parses_and_disables_hooks() {
        let loaded = parse_config_str("enabled = false\nlog_level = \"debug\"\n");
        assert!(loaded.warning.is_none());
        assert!(!is_enabled(&loaded.config));
        assert_eq!(loaded.config.log_level, LogLevel::Debug);
        assert_eq!(loaded.config.swap_log_interval, 600);
    }

    #[test]
    fn partial_config_uses_defaults_for_omitted_fields() {
        let loaded = parse_config_str("swap_log_interval = 120\n");
        assert!(loaded.warning.is_none());
        assert!(loaded.config.enabled);
        assert_eq!(loaded.config.log_level, LogLevel::Info);
        assert_eq!(loaded.config.swap_log_interval, 120);
    }

    #[test]
    fn invalid_toml_falls_back_to_defaults_with_warning() {
        let loaded = parse_config_str("enabled = [not valid toml");
        assert!(loaded.warning.is_some());
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn invalid_field_type_falls_back_to_defaults_with_warning() {
        let loaded = parse_config_str("enabled = \"yes\"\n");
        assert!(loaded.warning.is_some());
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn missing_file_returns_defaults_without_warning() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let missing = std::env::temp_dir().join(format!("rtzwift-missing-{nonce}.toml"));
        let loaded = load_config_from_path(&missing);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn warning_does_not_leak_full_user_path() {
        let dir_path = Path::new(r"C:\Users\SyntheticUser\does-not-exist-dir\config.toml");
        let loaded = load_config_from_path(dir_path);
        if let Some(warning) = loaded.warning {
            assert!(!warning.contains("SyntheticUser"));
            assert!(!warning.contains(r"C:\Users"));
        }
    }
}
