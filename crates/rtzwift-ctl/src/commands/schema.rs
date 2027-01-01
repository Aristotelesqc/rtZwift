//! `rtzwift-ctl schema`: what can be set, and how.

use std::fmt::Write as _;

use rtzwift_schema::{ApplyMode, Kind, Setting, SETTINGS};
use serde_json::{json, Value};

use crate::output::{json_value, toml_value, Exit, Output};

pub fn run(output: &Output) -> Exit {
    let report = json!({
        "command": "schema",
        "status": "ok",
        // `apply` is the contract. Until #41 exists, every change needs a restart.
        "live_control_available": false,
        "settings": SETTINGS.iter().map(describe).collect::<Vec<_>>(),
    });

    let mut text = String::from(
        "Settings of config.toml and their defaults. Every change needs a restart of Zwift.\n",
    );
    for setting in SETTINGS {
        let _ = write!(
            text,
            "\n{} = {}\n  {}\n  Accepts {}.\n",
            setting.key,
            toml_value(setting.default),
            setting.description,
            accepted(setting.kind),
        );
    }
    output.result(Exit::Success, report, &text)
}

fn describe(setting: &Setting) -> Value {
    let mut entry = json!({
        "key": setting.key,
        "default": json_value(setting.default),
        "description": setting.description,
        "apply": match setting.apply {
            ApplyMode::Startup => "startup",
            ApplyMode::Live => "live",
            ApplyMode::LiveOffOnly => "live-off-only",
        },
    });
    match setting.kind {
        Kind::Bool => entry["type"] = json!("boolean"),
        Kind::Integer { min, max } => {
            entry["type"] = json!("integer");
            entry["min"] = json!(min);
            entry["max"] = json!(max);
        }
        Kind::Choice(names) => {
            entry["type"] = json!("choice");
            entry["choices"] = json!(names);
        }
        Kind::Hotkey => entry["type"] = json!("key-name"),
    }
    entry
}

/// What a setting accepts, to follow "Accepts" or "must be".
pub fn accepted(kind: Kind) -> String {
    match kind {
        Kind::Bool => "true or false".to_owned(),
        Kind::Integer { min, max } => format!("a whole number from {min} to {max}"),
        Kind::Choice(names) => format!("one of: {}", names.join(", ")),
        Kind::Hotkey => "a key name, or \"\" for none".to_owned(),
    }
}
