//! Compares today's `config.toml` parser with the one it replaced, on many
//! generated files. Nothing here needs Windows, OpenGL or Zwift.
//!
//! ```text
//! cargo test --test parser_sweep
//! cargo test --release --test parser_sweep -- --ignored --nocapture
//! ```
//!
//! The first command is the quick sweep, and CI runs it with the other tests.
//! The second adds the random files. Run it after a change to the parser. Both
//! print one JSON line, shown with `--nocapture` or when the test fails.
//!
//! Every file is synthetic, and the seed is fixed, so an input number always
//! means the same file.

use rtzwift::config::Config;
use rtzwift_schema::{Kind, Setting, SettingValue, SETTINGS};
use serde_json::{json, Value};

#[path = "support/parser_851abeb.rs"]
mod reference;

/// The shipped file as the reference parser knew it. The current one will gain
/// settings that the reference calls unknown.
const REFERENCE_CONFIG: &str = include_str!("support/config_851abeb.toml");

const SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const RANDOM_FILES: u32 = 400_000;
const EDITED_FILES: u32 = 60_000;
/// Differences shown in the report. The count covers all of them.
const SHOWN: usize = 5;

/// The five settings of the reference, first, then invented names and the ways
/// a known name can be misused. A later setting must not be added here: the
/// reference would call it unknown.
const KEYS: &[&str] = &[
    "enabled",
    "log_level",
    "swap_log_interval",
    "trace_hotkey",
    "trace_on_frame",
    "\"enabled\"",
    "'log_level'",
    "Enabled",
    "x",
    "é",
    "log_level.info",
    "log_level.debug",
    "enabled.a",
    "trace_hotkey.b",
    "[t]\ny",
    "[enabled]\nz",
    "[[log_level]]\ninfo",
    "\"a b\"",
    "",
];
const REFERENCE_SETTINGS: usize = 5;

const VALUES: &[&str] = &[
    "true",
    "false",
    "0",
    "1",
    "-1",
    "600",
    "9223372036854775807",
    "9223372036854775808",
    "1_000",
    "0x10",
    "+5",
    "1.5",
    "inf",
    "nan",
    "\"info\"",
    "'debug'",
    "\"off\"",
    "\"INFO\"",
    "\" info\"",
    "\"error\"",
    "\"warn\"",
    "\"F8\"",
    "\" f12 \"",
    "\"none\"",
    "\"NONE\"",
    "\"\"",
    "\"NUMPAD5\"",
    "\"Insert\"",
    "\"F25\"",
    "\"F\"",
    "\"\"\"info\"\"\"",
    "\"\"\"\nF8\"\"\"",
    "\"\\u0046\\u0038\"",
    "{ info = {} }",
    "{ info = 1 }",
    "{ debug = true, off = 1 }",
    "{}",
    "[]",
    "[1, 2]",
    "[\"info\"]",
    "1979-05-27",
    "1979-05-27T07:32:00Z",
    "07:32:00",
    "True",
    "",
    "\"unterminated",
    "{ a = 1",
];

const STARTS: &[&str] = &[
    "",
    "enabled = true\n",
    "\u{feff}",
    "zz = 1\n",
    "\u{feff}\u{feff}enabled = false\n",
];
const LINE_ENDS: &[&str] = &["\n", "\r\n", " # c\n", "", "\n\n", "\r", "\t\n"];
const EDITS: &str = "\"'=[]{}#\n\r\t ,.0-9azé\u{feff}\0";

/// Everything a parser returns, in a form both versions share.
#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    enabled: bool,
    log_level: String,
    swap_log_interval: u64,
    trace_hotkey: String,
    trace_hotkey_vk: Option<u16>,
    trace_on_frame: u64,
    warning: Option<String>,
}

macro_rules! outcome {
    ($loaded:expr) => {{
        let loaded = $loaded;
        Outcome {
            enabled: loaded.config.enabled,
            log_level: loaded.config.log_level.to_string(),
            swap_log_interval: loaded.config.swap_log_interval,
            trace_hotkey_vk: loaded.config.trace_hotkey_vk(),
            trace_hotkey: loaded.config.trace_hotkey,
            trace_on_frame: loaded.config.trace_on_frame,
            warning: loaded.warning,
        }
    }};
}

fn current(text: &str) -> Outcome {
    outcome!(rtzwift::config::parse_config_str(text))
}

fn before(text: &str) -> Outcome {
    outcome!(reference::parse_config_str(text))
}

/// The defect that this comparison found while the parser was being moved: one
/// dotted key made the whole file invalid.
fn refuses_dotted_keys(text: &str) -> Outcome {
    let dotted = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .any(|(key, _)| key.contains('.'));
    if dotted {
        current("not valid TOML")
    } else {
        current(text)
    }
}

struct Random(u64);

impl Random {
    /// xorshift64. Fast and repeatable, which is all this needs.
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % bound
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

/// Every key with every value, after each start.
fn every_combination(visit: &mut dyn FnMut(&str)) {
    for key in KEYS {
        for value in VALUES {
            for start in STARTS {
                visit(&format!("{start}{key} = {value}\n"));
            }
        }
    }
}

/// Files of one to six random lines, mostly about the known settings.
fn random_files(random: &mut Random, visit: &mut dyn FnMut(&str)) {
    for _ in 0..RANDOM_FILES {
        let mut text = String::new();
        if random.below(8) == 0 {
            text.push('\u{feff}');
        }
        for _ in 0..=random.below(6) {
            let key = if random.below(3) > 0 {
                random.pick(&KEYS[..REFERENCE_SETTINGS])
            } else {
                random.pick(KEYS)
            };
            text += key;
            text += " = ";
            text += random.pick(VALUES);
            text += random.pick(LINE_ENDS);
        }
        visit(&text);
    }
}

/// The shipped file with one to four characters removed, added or replaced.
fn edited_files(random: &mut Random, visit: &mut dyn FnMut(&str)) {
    // Git may check this file out with CRLF on Windows.
    let shipped: Vec<char> = REFERENCE_CONFIG.replace("\r\n", "\n").chars().collect();
    let edits: Vec<char> = EDITS.chars().collect();
    for _ in 0..EDITED_FILES {
        let mut text = shipped.clone();
        for _ in 0..=random.below(4) {
            let at = random.below(text.len());
            match random.below(3) {
                0 => {
                    text.remove(at);
                }
                1 => text.insert(at, random.pick(&edits)),
                _ => text[at] = random.pick(&edits),
            }
        }
        visit(&text.into_iter().collect::<String>());
    }
}

#[derive(Debug, Default)]
struct Comparison {
    inputs: usize,
    without_warning: usize,
    invalid_toml: usize,
    other_warnings: usize,
    differences: usize,
    first_differences: Vec<Value>,
}

fn compare(full: bool, parser: fn(&str) -> Outcome) -> Comparison {
    let mut result = Comparison::default();
    let mut visit = |text: &str| {
        result.inputs += 1;
        let expected = before(text);
        match expected.warning.as_deref() {
            None => result.without_warning += 1,
            Some(warning) if warning.contains("not valid TOML") => result.invalid_toml += 1,
            Some(_) => result.other_warnings += 1,
        }
        let found = parser(text);
        if found != expected {
            result.differences += 1;
            if result.first_differences.len() < SHOWN {
                result.first_differences.push(json!({
                    "input_number": result.inputs,
                    "text": text,
                    "reference": format!("{expected:?}"),
                    "current": format!("{found:?}"),
                }));
            }
        }
    };
    every_combination(&mut visit);
    if full {
        let mut random = Random(SEED);
        random_files(&mut random, &mut visit);
        edited_files(&mut random, &mut visit);
    }
    result
}

fn check_comparison(mode: &str, full: bool) {
    let result = compare(full, current);
    println!(
        "{}",
        json!({
            "format_version": 1,
            "check": "same_result_as_reference",
            "mode": mode,
            "reference": "851abeb",
            "seed": format!("{SEED:#x}"),
            "inputs": result.inputs,
            "without_warning": result.without_warning,
            "invalid_toml": result.invalid_toml,
            "other_warnings": result.other_warnings,
            "differences": result.differences,
            "first_differences": result.first_differences,
        })
    );
    // A generator that stopped producing one kind of file would prove less.
    assert!(result.without_warning > 0 && result.invalid_toml > 0 && result.other_warnings > 0);
    assert_eq!(result.differences, 0, "see first_differences above");
}

#[test]
fn quick_sweep_reads_files_like_the_reference() {
    check_comparison("quick", false);
}

#[test]
#[ignore = "about 460,000 files; run it with --release after a parser change"]
fn full_sweep_reads_files_like_the_reference() {
    check_comparison("full", true);
}

#[test]
fn the_comparison_detects_a_parser_that_refuses_dotted_keys() {
    let result = compare(false, refuses_dotted_keys);
    assert!(result.differences > 0);
    assert_eq!(result.first_differences.len(), SHOWN);
}

/// The value of one setting. A new setting must be added here, which is what
/// brings it under the rule below.
fn value_of(config: &Config, key: &str) -> String {
    match key {
        "enabled" => config.enabled.to_string(),
        "log_level" => config.log_level.to_string(),
        "swap_log_interval" => config.swap_log_interval.to_string(),
        "trace_hotkey" => format!("{:?} {:?}", config.trace_hotkey, config.trace_hotkey_vk()),
        "trace_on_frame" => config.trace_on_frame.to_string(),
        "proof_pass" => config.proof_pass.name().to_owned(),
        "boundary" => config.boundary.name().to_owned(),
        _ => panic!("{key} is a new setting: add it to value_of"),
    }
}

/// A valid line that gives `setting` a value other than its default.
fn good_line(setting: &Setting) -> String {
    let value = match setting.kind {
        Kind::Bool => "true".to_owned(),
        Kind::Integer { max, .. } => max.to_string(),
        Kind::Choice(names) => {
            let other = names
                .iter()
                .find(|name| SettingValue::Text(name) != setting.default);
            format!("\"{}\"", other.expect("two choices"))
        }
        Kind::Hotkey => "\"F8\"".to_owned(),
    };
    format!("{} = {value}\n", setting.key)
}

#[derive(Debug, Default)]
struct RuleCheck {
    files: usize,
    failures: usize,
    first_failures: Vec<Value>,
}

/// Adds one line, right or wrong, to a good file. As long as the file is still
/// TOML, every setting that the line does not define must keep its value.
///
/// This needs no reference parser and follows `SETTINGS`, so it also covers the
/// settings added later. It says nothing about how the added line itself is read.
fn check_rule(parser: fn(&str) -> Config) -> RuleCheck {
    let mut added: Vec<String> = ["x", "a.b", "[t]\ny", "\"a b\""].map(String::from).into();
    for key in SETTINGS.iter().map(|s| s.key) {
        added.extend([
            key.to_owned(),
            format!("{key}.x"),
            format!("\"{key}\""),
            format!("[{key}]\nx"),
            format!("[[{key}]]\nx"),
        ]);
    }

    let mut result = RuleCheck::default();
    for left_out in std::iter::once(None).chain(SETTINGS.iter().map(|s| Some(s.key))) {
        let good: String = SETTINGS
            .iter()
            .filter(|s| Some(s.key) != left_out)
            .map(good_line)
            .collect();
        let expected = parser(&good);
        for key in &added {
            for value in VALUES {
                let text = format!("{good}{key} = {value}\n");
                let Ok(table) = text.parse::<toml::Table>() else {
                    continue;
                };
                result.files += 1;
                let found = parser(&text);
                let changed: Vec<&str> = SETTINGS
                    .iter()
                    .map(|s| s.key)
                    .filter(|key| Some(*key) != left_out || !table.contains_key(*key))
                    .filter(|key| value_of(&found, key) != value_of(&expected, key))
                    .collect();
                if !changed.is_empty() {
                    result.failures += 1;
                    if result.first_failures.len() < SHOWN {
                        result
                            .first_failures
                            .push(json!({ "text": text, "changed": changed }));
                    }
                }
            }
        }
    }
    result
}

#[test]
fn one_more_line_never_changes_the_other_settings() {
    let defaults = Config::default();
    for setting in SETTINGS {
        let config = rtzwift_schema::parse(&good_line(setting)).config;
        assert_ne!(
            value_of(&config, setting.key),
            value_of(&defaults, setting.key),
            "{}: a value equal to the default would prove nothing",
            setting.key
        );
    }

    let result = check_rule(|text| rtzwift_schema::parse(text).config);
    println!(
        "{}",
        json!({
            "format_version": 1,
            "check": "one_more_line_changes_nothing_else",
            "files": result.files,
            "failures": result.failures,
            "first_failures": result.first_failures,
        })
    );
    assert!(result.files > 0);
    assert_eq!(result.failures, 0, "see first_failures above");
}

#[test]
fn the_rule_detects_a_parser_that_refuses_dotted_keys() {
    let result = check_rule(|text| {
        let invalid = refuses_dotted_keys(text)
            .warning
            .is_some_and(|w| w.contains("not valid TOML"));
        if invalid {
            Config::default()
        } else {
            rtzwift_schema::parse(text).config
        }
    });
    assert!(result.failures > 0);
}
