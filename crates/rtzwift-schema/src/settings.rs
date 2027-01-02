//! Setting definitions and the typed configuration built from them.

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

impl LogLevel {
    /// The name used in `config.toml`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Off, Self::Error, Self::Warn, Self::Info, Self::Debug]
            .into_iter()
            .find(|level| level.name() == name)
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Proof pass drawn at the boundary (ADR 0003 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofPass {
    Off,
    /// Draws the scene back unchanged.
    Identity,
    /// Mixes a conspicuous color into the scene.
    Tint,
}

impl ProofPass {
    /// The name used in `config.toml`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Identity => "identity",
            Self::Tint => "tint",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Off, Self::Identity, Self::Tint]
            .into_iter()
            .find(|pass| pass.name() == name)
    }
}

/// What marks the end of the 3D scene, where a pass may draw (ADR 0003 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    /// Nothing is ever drawn.
    None,
    /// A debug group that only the OpenGL test host emits.
    TestMarker,
}

impl Boundary {
    /// The name used in `config.toml`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TestMarker => "test_marker",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::None, Self::TestMarker]
            .into_iter()
            .find(|boundary| boundary.name() == name)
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

/// Error returned when a setting does not accept a value. It never repeats the
/// value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidValue;

/// Runtime proxy configuration loaded from `config.toml` beside the DLL.
///
/// Defaults fail closed (`enabled: false`). The file is read once at startup, so
/// changing `enabled` in either direction requires restarting the host process
/// until #4 adds hot-reload. `false` to `true` still will after that (ADR 0002 §2).
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Proof pass to draw. It also needs a `boundary`.
    pub proof_pass: ProofPass,
    /// Where a proof pass draws.
    pub boundary: Boundary,
    /// Pre-parsed Windows virtual-key code cached from `trace_hotkey`.
    /// Only [`Config::set`] sets it; other crates read [`Config::trace_hotkey_vk`].
    pub(crate) trace_hotkey_vk_cached: Option<u16>,
}

// Each default is written here only. `Config::default()` and `SETTINGS` both use
// these constants.
const DEFAULT_ENABLED: bool = false;
const DEFAULT_LOG_LEVEL: LogLevel = LogLevel::Info;
const DEFAULT_SWAP_LOG_INTERVAL: u64 = 600;
/// Must stay empty: `Config::default()` holds no key code.
const DEFAULT_TRACE_HOTKEY: &str = "";
const DEFAULT_TRACE_ON_FRAME: u64 = 0;
const DEFAULT_PROOF_PASS: ProofPass = ProofPass::Off;
const DEFAULT_BOUNDARY: Boundary = Boundary::None;

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: DEFAULT_ENABLED,
            log_level: DEFAULT_LOG_LEVEL,
            swap_log_interval: DEFAULT_SWAP_LOG_INTERVAL,
            trace_hotkey: DEFAULT_TRACE_HOTKEY.to_owned(),
            trace_on_frame: DEFAULT_TRACE_ON_FRAME,
            proof_pass: DEFAULT_PROOF_PASS,
            boundary: DEFAULT_BOUNDARY,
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

    /// The value in use for `key`, or `None` if it is not a setting.
    pub fn get(&self, key: &str) -> Option<SettingValue<'_>> {
        Some(match key {
            "enabled" => SettingValue::Bool(self.enabled),
            "log_level" => SettingValue::Text(self.log_level.name()),
            "swap_log_interval" => SettingValue::Integer(self.swap_log_interval),
            "trace_hotkey" => SettingValue::Text(&self.trace_hotkey),
            "trace_on_frame" => SettingValue::Integer(self.trace_on_frame),
            "proof_pass" => SettingValue::Text(self.proof_pass.name()),
            "boundary" => SettingValue::Text(self.boundary.name()),
            _ => return None,
        })
    }

    /// Gives `setting` a new value. An invalid one changes nothing.
    ///
    /// This is the only place that judges a value, for the startup file and for
    /// any command that changes a setting.
    pub fn set(&mut self, setting: &Setting, value: SettingValue<'_>) -> Result<(), InvalidValue> {
        if !setting.kind.accepts(value) {
            return Err(InvalidValue);
        }
        match (setting.key, value) {
            ("enabled", SettingValue::Bool(b)) => self.enabled = b,
            ("log_level", SettingValue::Text(name)) => {
                self.log_level = LogLevel::from_name(name).ok_or(InvalidValue)?;
            }
            ("swap_log_interval", SettingValue::Integer(n)) => self.swap_log_interval = n,
            ("trace_hotkey", SettingValue::Text(name)) => {
                let vk = parse_trace_hotkey(name).map_err(|InvalidHotkey| InvalidValue)?;
                self.trace_hotkey = vk.map(|_| name.trim().to_owned()).unwrap_or_default();
                self.trace_hotkey_vk_cached = vk;
            }
            ("trace_on_frame", SettingValue::Integer(n)) => self.trace_on_frame = n,
            ("proof_pass", SettingValue::Text(name)) => {
                self.proof_pass = ProofPass::from_name(name).ok_or(InvalidValue)?;
            }
            ("boundary", SettingValue::Text(name)) => {
                self.boundary = Boundary::from_name(name).ok_or(InvalidValue)?;
            }
            _ => return Err(InvalidValue),
        }
        Ok(())
    }
}

/// When a changed setting takes effect. This is the contract of ADR 0004 §2.
/// Until live control exists (#41), every change needs a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    /// Read at launch only.
    Startup,
    /// May change while the host is running.
    Live,
    /// May be turned off while running. Turning it on needs a restart.
    LiveOffOnly,
}

/// Type and bounds of a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    /// A whole number in `min..=max`.
    Integer {
        min: u64,
        max: u64,
    },
    /// One of these exact names.
    Choice(&'static [&'static str]),
    /// A key name accepted by [`parse_trace_hotkey`].
    Hotkey,
}

impl Kind {
    /// Whether `value` has this type and is within its bounds.
    pub fn accepts(self, value: SettingValue<'_>) -> bool {
        match (self, value) {
            (Self::Bool, SettingValue::Bool(_)) => true,
            (Self::Integer { min, max }, SettingValue::Integer(n)) => (min..=max).contains(&n),
            (Self::Choice(names), SettingValue::Text(name)) => names.contains(&name),
            (Self::Hotkey, SettingValue::Text(name)) => parse_trace_hotkey(name).is_ok(),
            _ => false,
        }
    }
}

/// A value, in the form it has in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingValue<'a> {
    Bool(bool),
    Integer(u64),
    Text(&'a str),
}

/// Definition of one `config.toml` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub kind: Kind,
    /// Value used when the setting is absent or invalid.
    pub default: SettingValue<'static>,
    pub description: &'static str,
    pub apply: ApplyMode,
}

const LOG_LEVEL_NAMES: &[&str] = &[
    LogLevel::Off.name(),
    LogLevel::Error.name(),
    LogLevel::Warn.name(),
    LogLevel::Info.name(),
    LogLevel::Debug.name(),
];

const PROOF_PASS_NAMES: &[&str] = &[
    ProofPass::Off.name(),
    ProofPass::Identity.name(),
    ProofPass::Tint.name(),
];

const BOUNDARY_NAMES: &[&str] = &[Boundary::None.name(), Boundary::TestMarker.name()];

/// TOML integers are signed 64-bit, so this is the largest value a file can hold.
const MAX_INTEGER: u64 = i64::MAX as u64;

/// Every setting, in the order used by diagnostics.
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "enabled",
        kind: Kind::Bool,
        default: SettingValue::Bool(DEFAULT_ENABLED),
        description: "Kill-switch. rtZwift's hooks run only when this is exactly true.",
        apply: ApplyMode::LiveOffOnly,
    },
    Setting {
        key: "log_level",
        kind: Kind::Choice(LOG_LEVEL_NAMES),
        default: SettingValue::Text(DEFAULT_LOG_LEVEL.name()),
        description: "How much is written to rtzwift.log.",
        apply: ApplyMode::Live,
    },
    Setting {
        key: "swap_log_interval",
        kind: Kind::Integer {
            min: 0,
            max: MAX_INTEGER,
        },
        default: SettingValue::Integer(DEFAULT_SWAP_LOG_INTERVAL),
        description: "Log a frame tick every N successful frames. 0 logs frame 1 only.",
        apply: ApplyMode::Live,
    },
    Setting {
        key: "trace_hotkey",
        kind: Kind::Hotkey,
        default: SettingValue::Text(DEFAULT_TRACE_HOTKEY),
        description: "Key that captures one frame trace: F1-F24, INSERT, HOME, END, PAUSE, \
                      SCROLLLOCK, PRINTSCREEN or NUMPAD0-NUMPAD9. \"\" or \"none\" disables it.",
        apply: ApplyMode::Startup,
    },
    Setting {
        key: "trace_on_frame",
        kind: Kind::Integer {
            min: 0,
            max: MAX_INTEGER,
        },
        default: SettingValue::Integer(DEFAULT_TRACE_ON_FRAME),
        description: "Capture frame N once, for automated tests. 0 disables it.",
        apply: ApplyMode::Startup,
    },
    Setting {
        key: "proof_pass",
        kind: Kind::Choice(PROOF_PASS_NAMES),
        default: SettingValue::Text(DEFAULT_PROOF_PASS.name()),
        description: "Test shader: \"identity\" draws the scene back unchanged, \"tint\" colors \
                      it. It draws nothing while boundary is \"none\".",
        apply: ApplyMode::Startup,
    },
    Setting {
        key: "boundary",
        kind: Kind::Choice(BOUNDARY_NAMES),
        default: SettingValue::Text(DEFAULT_BOUNDARY.name()),
        description: "Where a proof pass draws. \"test_marker\" works only in the OpenGL test \
                      host. No choice draws anything in Zwift yet.",
        apply: ApplyMode::Startup,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_configuration_is_the_declared_one() {
        let config = Config::default();
        for setting in SETTINGS {
            assert_eq!(config.get(setting.key), Some(setting.default));
        }
        assert_eq!(config.get("no_such_setting"), None);
    }

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).expect("a setting")
    }

    #[test]
    fn set_enforces_the_declared_kind_and_keeps_the_old_value_on_refusal() {
        for (key, good, bad) in [
            (
                "enabled",
                SettingValue::Bool(true),
                SettingValue::Text("true"),
            ),
            (
                "log_level",
                SettingValue::Text("debug"),
                SettingValue::Text("DEBUG"),
            ),
            (
                "swap_log_interval",
                SettingValue::Integer(5),
                SettingValue::Integer(u64::MAX),
            ),
            (
                "trace_hotkey",
                SettingValue::Text("F8"),
                SettingValue::Text("F99"),
            ),
            (
                "trace_on_frame",
                SettingValue::Integer(3),
                SettingValue::Bool(true),
            ),
            (
                "proof_pass",
                SettingValue::Text("tint"),
                SettingValue::Text("Tint"),
            ),
            (
                "boundary",
                SettingValue::Text("test_marker"),
                SettingValue::Text("zwift"),
            ),
        ] {
            let mut config = Config::default();
            assert_eq!(config.set(setting(key), good), Ok(()), "{key}");
            assert_eq!(config.get(key), Some(good));
            let before = config.clone();
            assert_eq!(config.set(setting(key), bad), Err(InvalidValue), "{key}");
            assert_eq!(config, before, "{key}");
        }
    }

    #[test]
    fn set_keeps_the_key_code_in_step_with_the_key_name() {
        let mut config = Config::default();
        let hotkey = setting("trace_hotkey");
        config.set(hotkey, SettingValue::Text(" f8 ")).unwrap();
        assert_eq!(
            (config.trace_hotkey.as_str(), config.trace_hotkey_vk()),
            ("f8", Some(0x77))
        );
        config.set(hotkey, SettingValue::Text("none")).unwrap();
        assert_eq!(
            (config.trace_hotkey.as_str(), config.trace_hotkey_vk()),
            ("", None)
        );
    }

    #[test]
    fn declared_integer_bounds_are_enforced() {
        let kind = Kind::Integer { min: 2, max: 4 };
        let read = [1, 2, 4, 5].map(|n| kind.accepts(SettingValue::Integer(n)));
        assert_eq!(read, [false, true, true, false]);
    }
}
