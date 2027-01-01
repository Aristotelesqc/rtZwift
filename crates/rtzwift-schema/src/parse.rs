//! Fail-closed parsing of `config.toml` text.

use std::ops::Range;

use toml::Value;
use toml_edit::ImDocument;

use crate::{parse_trace_hotkey, Config, Kind, Setting, SETTINGS};

/// What is wrong with one part of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// The text is not valid TOML. Nothing was read from it.
    Syntax,
    /// A setting that must be explicit is absent.
    Missing,
    /// The value has the wrong type or is out of bounds. The default is used.
    Invalid,
    /// The key is not a known setting. It is ignored.
    Unknown,
}

/// One problem found in the text. It never holds text taken from the input, so
/// callers can log it. `span` says where to look for those who may show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// The known setting concerned, if any.
    pub key: Option<&'static str>,
    /// Byte range in the input text, if the problem has a position. A
    /// [`Missing`](ProblemKind::Missing) setting has none, so callers must
    /// handle `None`.
    pub span: Option<Range<usize>>,
}

/// Settings read from a text, with everything that was wrong in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub config: Config,
    /// Problems of known settings in [`SETTINGS`](crate::SETTINGS) order, then
    /// unknown keys in file order.
    pub problems: Vec<Problem>,
}

/// Parses TOML text with fail-closed semantics.
///
/// `enabled` is `true` only when the text says so explicitly with a boolean.
/// An invalid setting falls back to its own default and never affects the
/// others. Text that is not valid TOML gives the default configuration.
pub fn parse(text: &str) -> Parsed {
    let clean = text.trim_start_matches('\u{feff}');
    let mut config = Config::default();
    let table: toml::Table = match clean.parse() {
        Ok(table) => table,
        Err(err) => {
            return Parsed {
                config,
                problems: vec![Problem {
                    kind: ProblemKind::Syntax,
                    key: None,
                    span: err.span().map(|span| shift(span, text.len() - clean.len())),
                }],
            };
        }
    };

    let mut found: Vec<(ProblemKind, &str)> = Vec::new();
    for setting in SETTINGS {
        match table.get(setting.key) {
            Some(value) if apply(&mut config, setting, value) => {}
            Some(_) => found.push((ProblemKind::Invalid, setting.key)),
            None if setting.key == "enabled" => found.push((ProblemKind::Missing, setting.key)),
            None => {}
        }
    }
    let is_known = |key: &str| SETTINGS.iter().any(|s| s.key == key);
    found.extend(
        table
            .keys()
            .filter(|key| !is_known(key))
            .map(|key| (ProblemKind::Unknown, key.as_str())),
    );
    Parsed {
        config,
        problems: with_positions(found, text, clean),
    }
}

/// Turns `(kind, key name)` pairs into problems without the name, and with a
/// position where the parser gives one.
///
/// `toml::Table` has no positions, and asking it for them makes it refuse
/// dotted keys. So they come from a second look, only when something is wrong.
fn with_positions(found: Vec<(ProblemKind, &str)>, text: &str, clean: &str) -> Vec<Problem> {
    if found.is_empty() {
        return Vec::new();
    }
    let offset = text.len() - clean.len();
    let document = ImDocument::parse(clean).ok();
    let locate = |kind: ProblemKind, name: &str| {
        let (key, item) = document.as_ref()?.get_key_value(name)?;
        let span = match kind {
            ProblemKind::Unknown => key.span(),
            // A table that exists only through dotted names has no position of
            // its own, so point at the setting's name.
            _ => item.span().or_else(|| key.span()),
        };
        span.map(|span| shift(span, offset))
    };
    let mut problems: Vec<Problem> = found
        .into_iter()
        .map(|(kind, name)| Problem {
            kind,
            key: SETTINGS.iter().map(|s| s.key).find(|key| *key == name),
            span: locate(kind, name),
        })
        .collect();
    // Stable: known settings stay first and in order, unknown keys follow in
    // file order, and those without a position come last.
    problems.sort_by_key(|p| match p.kind {
        ProblemKind::Unknown => (1, p.span.as_ref().map_or(usize::MAX, |s| s.start)),
        _ => (0, 0),
    });
    problems
}

fn shift(span: Range<usize>, offset: usize) -> Range<usize> {
    span.start + offset..span.end + offset
}

/// Stores a valid value and returns `true`. Leaves the default and returns
/// `false` for an invalid one.
fn apply(config: &mut Config, setting: &Setting, value: &Value) -> bool {
    match setting.key {
        "enabled" => store(&mut config.enabled, value.as_bool()),
        "log_level" => store(&mut config.log_level, value.clone().try_into().ok()),
        "swap_log_interval" => store(&mut config.swap_log_interval, count(setting.kind, value)),
        "trace_hotkey" => {
            let Some((raw, Ok(vk))) = value.as_str().map(|raw| (raw, parse_trace_hotkey(raw)))
            else {
                return false;
            };
            config.trace_hotkey = vk.map(|_| raw.trim().to_owned()).unwrap_or_default();
            config.trace_hotkey_vk_cached = vk;
            true
        }
        "trace_on_frame" => store(&mut config.trace_on_frame, count(setting.kind, value)),
        _ => false,
    }
}

fn store<T>(slot: &mut T, value: Option<T>) -> bool {
    let valid = value.is_some();
    if let Some(value) = value {
        *slot = value;
    }
    valid
}

/// Reads a whole number within the bounds declared by `kind`.
fn count(kind: Kind, value: &Value) -> Option<u64> {
    let Kind::Integer { min, max } = kind else {
        return None;
    };
    let n = u64::try_from(value.as_integer()?).ok()?;
    (min..=max).contains(&n).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LogLevel, SettingValue};

    const SHIPPED_CONFIG: &str = include_str!("../../../config.toml");

    fn to_toml(value: SettingValue) -> String {
        match value {
            SettingValue::Bool(b) => b.to_string(),
            SettingValue::Integer(n) => n.to_string(),
            SettingValue::Text(s) => format!("\"{s}\""),
        }
    }

    /// A file where every setting has its default value, except `changed`.
    fn file_with(changed: &Setting, value: &str) -> String {
        SETTINGS
            .iter()
            .map(|s| {
                let default = to_toml(s.default);
                let value = if s.key == changed.key {
                    value
                } else {
                    &default
                };
                format!("{} = {value}\n", s.key)
            })
            .collect()
    }

    fn slice<'a>(text: &'a str, problem: &Problem) -> &'a str {
        &text[problem.span.clone().expect("problem has a position")]
    }

    #[test]
    fn declared_defaults_are_accepted_and_match_the_code_defaults() {
        for setting in SETTINGS {
            let parsed = parse(&file_with(setting, &to_toml(setting.default)));
            assert_eq!(parsed.problems, [], "{}", setting.key);
            assert_eq!(parsed.config, Config::default(), "{}", setting.key);
        }
    }

    #[test]
    fn every_setting_changes_its_own_field_and_no_other() {
        for setting in SETTINGS {
            let other = match setting.kind {
                Kind::Bool => SettingValue::Bool(true),
                Kind::Integer { max, .. } => SettingValue::Integer(max),
                Kind::Choice(names) => SettingValue::Text(names[0]),
                Kind::Hotkey => SettingValue::Text("F8"),
            };
            assert_ne!(other, setting.default, "{}", setting.key);
            let parsed = parse(&file_with(setting, &to_toml(other)));
            assert_eq!(parsed.problems, [], "{}", setting.key);
            for s in SETTINGS {
                let expected = if s.key == setting.key {
                    other
                } else {
                    s.default
                };
                assert_eq!(
                    parsed.config.get(s.key),
                    Some(expected),
                    "{} after changing {}",
                    s.key,
                    setting.key
                );
            }
        }
    }

    /// The TOML library reads an enum from a one-entry table too. The proxy has
    /// always accepted that, so the startup file still does. Commands that take
    /// a value must accept the declared names only.
    #[test]
    fn a_log_level_written_as_a_table_is_accepted_for_compatibility() {
        let parsed = parse("enabled = true\nlog_level = { debug = {} }\n");
        assert_eq!(parsed.problems, []);
        assert_eq!(parsed.config.log_level, LogLevel::Debug);
    }

    #[test]
    fn every_setting_reports_an_invalid_value_at_its_position_and_keeps_its_default() {
        for setting in SETTINGS {
            let invalid = match setting.kind {
                Kind::Bool => "0",
                Kind::Integer { .. } => "-1",
                Kind::Choice(_) | Kind::Hotkey => "\"no such name\"",
            };
            let text = file_with(setting, invalid);
            let parsed = parse(&text);
            let [problem] = &parsed.problems[..] else {
                panic!("{}: {:?}", setting.key, parsed.problems);
            };
            assert_eq!(problem.kind, ProblemKind::Invalid);
            assert_eq!(problem.key, Some(setting.key));
            assert_eq!(slice(&text, problem), invalid);
            assert_eq!(parsed.config, Config::default(), "{}", setting.key);
        }
    }

    #[test]
    fn declared_integer_bounds_are_enforced() {
        let kind = Kind::Integer { min: 2, max: 4 };
        let read = [1, 2, 4, 5].map(|n| count(kind, &Value::Integer(n)));
        assert_eq!(read, [None, Some(2), Some(4), None]);
    }

    #[test]
    fn declared_choices_are_exactly_the_log_levels() {
        let setting = SETTINGS.iter().find(|s| s.key == "log_level").unwrap();
        let Kind::Choice(names) = setting.kind else {
            panic!("log_level must be a choice");
        };
        let levels = [
            LogLevel::Off,
            LogLevel::Error,
            LogLevel::Warn,
            LogLevel::Info,
            LogLevel::Debug,
        ];
        assert_eq!(names, levels.map(|l| l.to_string()));
        for (name, level) in names.iter().zip(levels) {
            let parsed = parse(&file_with(setting, &format!("\"{name}\"")));
            assert_eq!(parsed.config.log_level, level);
        }
    }

    #[test]
    fn missing_enabled_is_the_only_missing_setting_reported() {
        let parsed = parse("");
        assert_eq!(
            parsed.problems,
            [Problem {
                kind: ProblemKind::Missing,
                key: Some("enabled"),
                span: None,
            }]
        );
        assert!(!parsed.config.enabled);
    }

    #[test]
    fn each_unknown_key_is_reported_in_file_order_without_its_name() {
        let text = "zeta = 1\nenabled = true\nalpha = 2\n[table]\nx = 3\n";
        let parsed = parse(text);
        assert!(parsed.config.enabled);
        let found: Vec<_> = parsed
            .problems
            .iter()
            .map(|p| (p.kind, p.key, slice(text, p)))
            .collect();
        let unknown = ProblemKind::Unknown;
        assert_eq!(
            found,
            [
                (unknown, None, "zeta"),
                (unknown, None, "alpha"),
                (unknown, None, "table"),
            ]
        );
    }

    #[test]
    fn dotted_keys_do_not_invalidate_the_rest_of_the_file() {
        let parsed = parse("enabled = true\na.b = 1\nlog_level.c = 2\n");
        assert!(parsed.config.enabled);
        let found: Vec<_> = parsed.problems.iter().map(|p| (p.kind, p.key)).collect();
        assert_eq!(
            found,
            [
                (ProblemKind::Invalid, Some("log_level")),
                (ProblemKind::Unknown, None),
            ]
        );
    }

    #[test]
    fn a_setting_written_as_a_dotted_key_is_located_by_its_name() {
        for text in [
            "enabled = true\nlog_level.c = 2\n",
            "enabled = true\n[log_level.c]\nx = 1\n",
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.problems.len(), 1, "{text:?}");
            assert_eq!(slice(text, &parsed.problems[0]), "log_level", "{text:?}");
        }
    }

    #[test]
    fn positions_count_a_leading_byte_order_mark() {
        let text = "\u{feff}enabled = 7\n";
        let parsed = parse(text);
        assert_eq!(slice(text, &parsed.problems[0]), "7");
    }

    #[test]
    fn invalid_toml_is_one_syntax_problem_and_reads_nothing() {
        for text in [
            "enabled = true\nlog_level = ",
            "\u{feff}enabled = true\nenabled = true\n",
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.config, Config::default());
            let [problem] = &parsed.problems[..] else {
                panic!("{:?}", parsed.problems);
            };
            assert_eq!(problem.kind, ProblemKind::Syntax);
            assert_eq!(problem.key, None);
            let span = problem.span.clone().expect("syntax errors have a position");
            assert!(text.get(span.clone()).is_some(), "{span:?}");
            assert!(span.start > text.find('\n').unwrap(), "{span:?}");
        }
    }

    #[test]
    fn problems_never_carry_input_text() {
        let text = "\
enabled = \"MARKER_VALUE\" # MARKER_COMMENT
log_level = \"MARKER_LEVEL\"
MARKER_KEY = \"MARKER_VALUE\"
";
        for text in [text, "enabled = MARKER_SYNTAX # MARKER_COMMENT"] {
            let parsed = parse(text);
            assert!(!parsed.problems.is_empty());
            let debug = format!("{parsed:?}");
            assert!(!debug.contains("MARKER"), "{debug}");
        }
    }

    #[test]
    fn shipped_config_documents_every_setting() {
        assert_eq!(parse(SHIPPED_CONFIG).problems, []);
        let lines: Vec<&str> = SHIPPED_CONFIG.lines().collect();
        for setting in SETTINGS {
            let at = lines
                .iter()
                .position(|l| l.starts_with(&format!("{} = ", setting.key)))
                .unwrap_or_else(|| panic!("{} is not in config.toml", setting.key));
            assert!(
                at > 0 && lines[at - 1].starts_with('#'),
                "{} has no comment above it in config.toml",
                setting.key
            );
        }
    }
}
