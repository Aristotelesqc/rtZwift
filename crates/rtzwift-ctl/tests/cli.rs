//! Runs the compiled program, as a person or an agent would. Nothing here needs
//! Zwift or a running proxy.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rtzwift_schema::SETTINGS;
use serde_json::{json, Value};

const SHIPPED_CONFIG: &str = include_str!("../../../config.toml");

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    /// The single JSON object on standard output.
    fn json(&self) -> Value {
        let value: Value = serde_json::from_str(&self.stdout)
            .unwrap_or_else(|err| panic!("{err} in {:?}", self.stdout));
        assert_eq!(value["format_version"], 1);
        value
    }
}

fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_rtzwift-ctl"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("start rtzwift-ctl");
    let run = Run {
        code: output.status.code().expect("exit code"),
        stdout: String::from_utf8(output.stdout).expect("UTF-8 output"),
        stderr: String::from_utf8(output.stderr).expect("UTF-8 messages"),
    };
    assert!(!run.stdout.contains('\u{1b}') && !run.stderr.contains('\u{1b}'));
    run
}

/// An empty directory for one test. Its name has a space, parentheses and an
/// accent, like a real installation path can.
fn directory(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{test} (x86) é"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test directory");
    dir
}

fn file(test: &str, content: impl AsRef<[u8]>) -> PathBuf {
    let path = directory(test).join("config.toml");
    fs::write(&path, content).expect("write the test file");
    path
}

fn validate(path: &Path) -> Run {
    run(&["config".as_ref(), "validate".as_ref(), path.as_os_str()])
}

fn validate_json(path: &Path) -> Run {
    run(&[
        "config".as_ref(),
        "validate".as_ref(),
        path.as_os_str(),
        "--json".as_ref(),
    ])
}

fn init(path: &Path) -> Run {
    run(&["config".as_ref(), "init".as_ref(), path.as_os_str()])
}

#[test]
fn schema_describes_every_setting() {
    let text = run(&["schema"]);
    assert_eq!((text.code, text.stderr.as_str()), (0, ""));
    let report = run(&["schema", "--json"]);
    assert_eq!((report.code, report.stderr.as_str()), (0, ""));
    let report = report.json();
    assert_eq!(report["status"], "ok");
    // Every change needs a restart until live control exists (#41).
    assert_eq!(report["live_control_available"], false);
    assert!(text.stdout.contains("needs a restart"), "{}", text.stdout);

    let listed = report["settings"].as_array().expect("settings");
    assert_eq!(listed.len(), SETTINGS.len());
    for (entry, setting) in listed.iter().zip(SETTINGS) {
        assert_eq!(entry["key"], setting.key);
        assert_eq!(entry["description"], setting.description);
        assert!(text.stdout.contains(setting.key));
    }
    assert_eq!(listed[0]["type"], "boolean");
    assert_eq!(listed[0]["default"], false);
    assert_eq!(listed[0]["apply"], "live-off-only");
    assert_eq!(listed[1]["type"], "choice");
    assert_eq!(
        listed[1]["choices"],
        json!(["off", "error", "warn", "info", "debug"])
    );
    assert_eq!(listed[1]["apply"], "live");
    assert_eq!(listed[2]["type"], "integer");
    assert_eq!(listed[2]["min"], 0);
    assert_eq!(listed[2]["max"], i64::MAX);
    assert_eq!(listed[3]["type"], "key-name");
    assert_eq!(listed[3]["apply"], "startup");
}

#[test]
fn the_shipped_file_is_valid() {
    let path = file("shipped", SHIPPED_CONFIG);
    let text = validate(&path);
    assert_eq!((text.code, text.stderr.as_str()), (0, ""));
    assert!(text.stdout.contains("no problem found"), "{}", text.stdout);
    assert!(text.stdout.contains("enabled = true"), "{}", text.stdout);

    let report = validate_json(&path);
    assert_eq!(report.code, 0);
    assert_eq!(
        report.json(),
        json!({
            "format_version": 1,
            "command": "config validate",
            "status": "valid",
            "problems": [],
            "effective": {
                "enabled": true,
                "log_level": "info",
                "swap_log_interval": 600,
                "trace_hotkey": "",
                "trace_on_frame": 0,
            },
        })
    );
}

#[test]
fn each_mistake_is_rejected_with_its_line_and_its_effect() {
    let path = file(
        "mistakes",
        "\
# comment
enabled = true
log_level = \"verbose\"
swap_log_interval = -1
trace_hotkeys = \"F8\"
trace_hotkey = \"F99\"
",
    );
    let text = validate(&path);
    assert_eq!(text.code, 2);
    for expected in [
        "4 problems",
        "line 3: log_level must be one of: off, error, warn, info, debug. rtZwift uses \"info\".",
        "log_level = \"verbose\"",
        "line 4: swap_log_interval must be a whole number from 0 to 9223372036854775807. rtZwift uses 600.",
        "line 5: this is not a setting. rtZwift ignores it.",
        "trace_hotkeys = \"F8\"",
        "line 6: trace_hotkey must be a key name",
        "enabled = true",
    ] {
        assert!(text.stdout.contains(expected), "{expected:?} in {}", text.stdout);
    }

    let report = validate_json(&path);
    assert_eq!(report.code, 2);
    let report = report.json();
    assert_eq!(report["status"], "rejected");
    let found: Vec<_> = report["problems"]
        .as_array()
        .expect("problems")
        .iter()
        .map(|p| (p["kind"].clone(), p["setting"].clone(), p["line"].clone()))
        .collect();
    assert_eq!(
        json!(found),
        json!([
            ["invalid-value", "log_level", 3],
            ["invalid-value", "swap_log_interval", 4],
            ["unknown-setting", null, 5],
            ["invalid-value", "trace_hotkey", 6],
        ])
    );
    assert_eq!(report["effective"]["enabled"], true);
    assert_eq!(report["effective"]["log_level"], "info");
}

#[test]
fn a_file_that_leaves_rtzwift_off_says_so() {
    for (name, content, kind, line) in [
        ("quoted", "enabled = \"true\"\n", "invalid-value", json!(1)),
        ("empty", "", "missing-setting", Value::Null),
        (
            "syntax",
            "enabled = true\nlog_level =\n",
            "syntax",
            json!(2),
        ),
    ] {
        let path = file(name, content);
        let text = validate(&path);
        assert_eq!(text.code, 2, "{name}");
        assert!(text.stdout.contains("rtZwift stays off"), "{}", text.stdout);

        let report = validate_json(&path).json();
        let problem = &report["problems"][0];
        assert_eq!(problem["kind"], kind, "{name}");
        assert_eq!(problem["line"], line, "{name}");
        // An absent position comes with its reason (ADR 0004 §3).
        assert_eq!(problem["line_unknown_because"].is_string(), line.is_null());
        assert_eq!(report["effective"]["enabled"], false, "{name}");
    }
}

#[test]
fn utf8_with_a_mark_is_valid_and_utf16_is_explained() {
    let marked = file("bom", format!("\u{feff}{SHIPPED_CONFIG}"));
    assert_eq!(validate(&marked).code, 0);
    // The mark does not shift the lines.
    let marked = file("bom-line", "\u{feff}enabled = 1\n");
    assert_eq!(validate_json(&marked).json()["problems"][0]["line"], 1);

    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(
        "enabled = true\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    for (name, bytes, expected) in [
        ("utf16", utf16, "UTF-16"),
        ("latin1", b"enabled = true # \xE9\n".to_vec(), "not UTF-8"),
    ] {
        let path = file(name, bytes);
        let text = validate(&path);
        assert_eq!(text.code, 2, "{name}");
        assert!(text.stdout.contains(expected), "{}", text.stdout);
        assert!(text.stdout.contains("Save it as UTF-8"), "{}", text.stdout);
        assert!(!text.stdout.contains("TOML"), "{}", text.stdout);
        let report = validate_json(&path).json();
        assert_eq!(report["problems"][0]["kind"], "encoding");
        assert_eq!(report["effective"]["enabled"], false);
    }
}

#[test]
fn a_file_that_cannot_be_read_is_a_failure_and_not_a_verdict() {
    let dir = directory("unreadable");
    for (path, reason) in [(dir.join("absent.toml"), "not-found"), (dir, "unreadable")] {
        let text = validate(&path);
        assert_eq!((text.code, text.stdout.as_str()), (1, ""));
        assert!(!text.stderr.is_empty());
        let report = validate_json(&path);
        assert_eq!(report.code, 1);
        assert_eq!(
            report.json(),
            json!({
                "format_version": 1,
                "command": "config validate",
                "status": "failed",
                "reason": reason,
            })
        );
    }
}

#[test]
fn json_holds_no_path_and_no_text_from_the_file() {
    let dir = directory("MARKER_DIR");
    let path = dir.join("MARKER_FILE.toml");
    let absent = dir.join("MARKER_ABSENT.toml");
    for content in [
        "enabled = \"MARKER_VALUE\" # MARKER_COMMENT\nMARKER_KEY = \"MARKER_VALUE\"\n",
        "enabled = MARKER_SYNTAX # MARKER_COMMENT\n",
    ] {
        fs::write(&path, content).expect("write");
        let report = validate_json(&path);
        assert_eq!(report.code, 2);
        report.json();
        assert!(!report.stdout.contains("MARKER"), "{}", report.stdout);
    }
    let marker = |args: &[&str]| {
        let report = run(args);
        report.json();
        assert!(!report.stdout.contains("MARKER"), "{}", report.stdout);
        report.code
    };
    let (path, absent) = (path.to_str().unwrap(), absent.to_str().unwrap());
    assert_eq!(marker(&["config", "validate", absent, "--json"]), 1);
    assert_eq!(marker(&["config", "init", path, "--json"]), 1);
    assert_eq!(marker(&["config", "init", absent, "--json"]), 0);
    assert_eq!(marker(&["config", "MARKER_COMMAND", path, "--json"]), 2);
    assert_eq!(marker(&["set", "MARKER_KEY", path, "--json"]), 4);
}

#[test]
fn control_characters_in_a_file_do_not_reach_the_terminal() {
    // `run` also checks that no output holds an escape character.
    let path = file("escape", "enabled = \"\u{1b}[31mred\"\n");
    assert_eq!(validate(&path).code, 2);
}

#[test]
fn init_writes_the_shipped_file_and_never_overwrites() {
    let path = directory("init").join("config.toml");
    let created = init(&path);
    assert_eq!((created.code, created.stderr.as_str()), (0, ""));
    assert!(
        created.stdout.contains("enabled = true"),
        "{}",
        created.stdout
    );
    assert_eq!(fs::read_to_string(&path).expect("read"), SHIPPED_CONFIG);
    assert_eq!(validate(&path).code, 0);

    fs::write(&path, "mine").expect("write");
    let refused = init(&path);
    assert_eq!((refused.code, refused.stdout.as_str()), (1, ""));
    assert!(
        refused.stderr.contains("already exists"),
        "{}",
        refused.stderr
    );
    assert_eq!(fs::read_to_string(&path).expect("read"), "mine");
}

#[test]
fn init_creates_no_directory() {
    let dir = directory("init-nowhere");
    let target = dir.join("absent").join("config.toml");
    let refused = init(&target);
    assert_eq!((refused.code, refused.stdout.as_str()), (1, ""));
    let report = run(&["config", "init", target.to_str().expect("UTF-8"), "--json"]);
    assert_eq!(report.json()["reason"], "directory-not-found");
    assert_eq!(fs::read_dir(&dir).expect("read").count(), 0);
}

#[test]
fn planned_commands_return_4_and_are_not_listed() {
    for args in [
        &["status"][..],
        &["get", "log_level"],
        &["set", "log_level", "debug"],
        &["panic-off"],
        &["trace", "now"],
        &["log", "tail", "--follow"],
        &["bench", "run", "--duration", "300"],
        &["doctor", "some directory"],
        &["status", "--help"],
        &["config", "save"],
    ] {
        let text = run(args);
        assert_eq!((text.code, text.stdout.as_str()), (4, ""), "{args:?}");
        assert!(text.stderr.contains("not available yet"), "{}", text.stderr);
        let report = run(&[args, &["--json"]].concat());
        assert_eq!(report.code, 4, "{args:?}");
        assert_eq!(report.json()["status"], "unavailable");
    }
    let help = run(&["--help"]);
    assert_eq!(help.code, 0);
    for planned in ["status", "panic-off", "trace", "bench", "doctor", "set"] {
        let listed = help
            .stdout
            .lines()
            .any(|line| line.split_whitespace().next() == Some(planned));
        assert!(!listed, "{planned} in {}", help.stdout);
    }
    assert!(!run(&["config", "--help"]).stdout.contains("save"));
}

#[test]
fn invalid_usage_returns_2() {
    for args in [
        &[][..],
        &["config"],
        &["config", "validate"],
        &["nonsense"],
        &["schema", "--nonsense"],
        // It would describe a planned command as if it existed.
        &["help", "status"],
        &["config", "help", "save"],
    ] {
        let text = run(args);
        assert_eq!((text.code, text.stdout.as_str()), (2, ""), "{args:?}");
        assert!(!text.stderr.is_empty());
        let report = run(&[args, &["--json"]].concat());
        assert_eq!(report.code, 2, "{args:?}");
        assert_eq!(report.json()["status"], "invalid-usage");
    }
}

#[test]
fn version_names_the_build() {
    let version = run(&["--version"]);
    assert_eq!(version.code, 0);
    assert!(version.stdout.starts_with("rtzwift-ctl 0.1.0 ("));
}
