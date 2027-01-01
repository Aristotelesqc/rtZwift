//! What every command shares: exit codes, and where each kind of text goes.

use std::io::{self, Write};
use std::process::ExitCode;

use rtzwift_schema::SettingValue;
use serde_json::{json, Value};

/// Version of the JSON output. It changes when a field is removed, renamed or
/// given another meaning.
const FORMAT_VERSION: u32 = 1;

/// The stable codes of ADR 0004 §3 in use so far. The others (3 and 5) come
/// with the commands that need them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Success = 0,
    Failed = 1,
    /// Invalid usage or rejected value.
    Rejected = 2,
    /// Incompatible version or unsupported capability.
    Unsupported = 4,
    /// Partial or inconclusive result.
    Partial = 6,
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        ExitCode::from(exit as u8)
    }
}

/// Data goes to standard output and messages to standard error.
pub struct Output {
    pub json: bool,
}

impl Output {
    /// Prints the result of a command, in the form the caller asked for.
    ///
    /// `report` must hold no local path and no text from the user's files.
    /// `text` may, because only the person at the terminal reads it.
    pub fn result(&self, exit: Exit, mut report: Value, text: &str) -> Exit {
        let content = if self.json {
            report["format_version"] = json!(FORMAT_VERSION);
            report.to_string()
        } else {
            text.trim_end().to_owned()
        };
        match writeln!(io::stdout().lock(), "{content}") {
            // The reader had enough, as with `Select-Object -First 1`.
            Err(err) if err.kind() == io::ErrorKind::BrokenPipe => exit,
            Err(_) => Exit::Failed,
            Ok(()) => exit,
        }
    }

    /// Reports an operation that could not be done. `reason` is a fixed word.
    pub fn failure(&self, command: &str, reason: &str, message: &str) -> Exit {
        self.error(
            Exit::Failed,
            json!({ "command": command, "status": "failed", "reason": reason }),
            message,
        )
    }

    pub fn unavailable(&self) -> Exit {
        self.error(
            Exit::Unsupported,
            json!({ "status": "unavailable" }),
            "This command is planned but not available yet.",
        )
    }

    /// Help and version are results. Everything else is invalid usage.
    pub fn usage(&self, err: &clap::Error) -> Exit {
        let text = err.render().to_string();
        if err.use_stderr() {
            // The text can repeat an argument, such as a path. Keep it out of
            // the JSON.
            self.error(Exit::Rejected, json!({ "status": "invalid-usage" }), &text)
        } else {
            let report = json!({ "status": "ok", "text": text });
            self.result(Exit::Success, report, &text)
        }
    }

    fn error(&self, exit: Exit, report: Value, message: &str) -> Exit {
        let _ = writeln!(io::stderr().lock(), "{}", message.trim_end());
        if self.json {
            self.result(exit, report, "")
        } else {
            exit
        }
    }
}

/// A value as `config.toml` writes it.
pub fn toml_value(value: SettingValue<'_>) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Integer(n) => n.to_string(),
        SettingValue::Text(s) => format!("\"{s}\""),
    }
}

pub fn json_value(value: SettingValue<'_>) -> Value {
    match value {
        SettingValue::Bool(b) => json!(b),
        SettingValue::Integer(n) => json!(n),
        SettingValue::Text(s) => json!(s),
    }
}
