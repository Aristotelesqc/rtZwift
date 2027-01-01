//! `rtzwift-ctl config validate`: what is wrong in a file, and what rtZwift
//! would do with it.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use rtzwift_schema::{parse, Config, Parsed, Problem, ProblemKind, SETTINGS};
use serde_json::{json, Map, Value};

use super::schema::accepted;
use crate::output::{json_value, toml_value, Exit, Output};

const COMMAND: &str = "config validate";
/// Longest part of a line shown with a problem.
const SHOWN_CHARS: usize = 100;

pub fn run(output: &Output, path: &Path) -> Exit {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let message = format!("{}: file not found", path.display());
            return output.failure(COMMAND, "not-found", &message);
        }
        Err(err) => {
            let message = format!("{}: cannot be read ({})", path.display(), err.kind());
            return output.failure(COMMAND, "unreadable", &message);
        }
    };

    let (config, findings) = match std::str::from_utf8(&bytes) {
        Ok(text) => {
            let Parsed { config, problems } = parse(text);
            let mut findings: Vec<_> = problems
                .iter()
                .map(|problem| Finding::new(problem, text, &config))
                .collect();
            findings.sort_by_key(|finding| finding.line);
            (config, findings)
        }
        // The proxy reads nothing from such a file.
        Err(_) => (Config::default(), vec![Finding::encoding(&bytes)]),
    };

    let exit = if findings.is_empty() {
        Exit::Success
    } else {
        Exit::Rejected
    };
    let effective: Map<String, Value> = SETTINGS
        .iter()
        .filter_map(|s| Some((s.key.to_owned(), json_value(config.get(s.key)?))))
        .collect();
    let report = json!({
        "command": COMMAND,
        "status": if findings.is_empty() { "valid" } else { "rejected" },
        "problems": findings.iter().map(Finding::to_json).collect::<Vec<_>>(),
        "effective": effective,
    });
    output.result(exit, report, &describe(path, &config, &findings))
}

fn describe(path: &Path, config: &Config, findings: &[Finding]) -> String {
    let count = match findings.len() {
        0 => "no problem found".to_owned(),
        1 => "1 problem".to_owned(),
        n => format!("{n} problems"),
    };
    let mut text = format!("{}: {count}\n", path.display());
    for finding in findings {
        text.push('\n');
        if let Some(line) = finding.line {
            let _ = write!(text, "line {line}: ");
        }
        let _ = writeln!(text, "{}", finding.message);
        if let Some(source) = &finding.source {
            let _ = writeln!(text, "    {source}");
        }
    }
    text.push_str("\nWith this file, rtZwift uses:\n");
    for value in SETTINGS
        .iter()
        .filter_map(|s| Some((s.key, config.get(s.key)?)))
    {
        let _ = writeln!(text, "    {} = {}", value.0, toml_value(value.1));
    }
    text
}

struct Finding {
    kind: &'static str,
    setting: Option<&'static str>,
    line: Option<usize>,
    /// Built from the schema only, so that it can go into the JSON.
    message: String,
    /// The faulty line, for the terminal only.
    source: Option<String>,
}

impl Finding {
    fn new(problem: &Problem, text: &str, config: &Config) -> Self {
        let setting = SETTINGS.iter().find(|s| Some(s.key) == problem.key);
        let effect = match setting {
            Some(s) if s.key != "enabled" => config
                .get(s.key)
                .map(|value| format!("rtZwift uses {}.", toml_value(value)))
                .unwrap_or_default(),
            _ => "rtZwift stays off.".to_owned(),
        };
        let name = setting.map_or("", |s| s.key);
        let (kind, message) = match problem.kind {
            ProblemKind::Syntax => (
                "syntax",
                format!("the file is not valid TOML from here. {effect}"),
            ),
            ProblemKind::Missing => ("missing-setting", format!("{name} is missing. {effect}")),
            ProblemKind::Invalid => (
                "invalid-value",
                format!(
                    "{name} must be {}. {effect}",
                    setting.map_or(String::new(), |s| accepted(s.kind))
                ),
            ),
            ProblemKind::Unknown => (
                "unknown-setting",
                "this is not a setting. rtZwift ignores it.".to_owned(),
            ),
        };
        let before = problem.span.as_ref().and_then(|s| text.get(..s.start));
        let line = before.map(|before| before.matches('\n').count() + 1);
        Self {
            kind,
            setting: problem.key,
            line,
            message,
            source: line.and_then(|n| text.lines().nth(n - 1)).map(printable),
        }
    }

    fn encoding(bytes: &[u8]) -> Self {
        let found = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
            "the file is saved as UTF-16"
        } else {
            "the file is not UTF-8 text"
        };
        Self {
            kind: "encoding",
            setting: None,
            line: None,
            message: format!("{found}. Save it as UTF-8. rtZwift stays off."),
            source: None,
        }
    }

    fn to_json(&self) -> Value {
        let mut entry = json!({
            "kind": self.kind,
            "setting": self.setting,
            "line": self.line,
            "message": self.message,
        });
        if self.line.is_none() {
            entry["line_unknown_because"] = json!(match self.kind {
                "missing-setting" => "the setting is absent",
                "encoding" => "the problem is the whole file",
                _ => "the parser gives no position",
            });
        }
        entry
    }
}

/// One line of the file, short and without control characters, which could
/// otherwise act on the terminal.
fn printable(line: &str) -> String {
    let mut shown: String = line
        .trim()
        .trim_start_matches('\u{feff}')
        .chars()
        .take(SHOWN_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if line.trim().chars().count() > SHOWN_CHARS {
        shown.push_str("...");
    }
    shown
}
