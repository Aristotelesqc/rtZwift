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
                "proof_pass": "off",
                "boundary": "none",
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
    for planned in ["status", "panic-off", "trace", "bench", "set"] {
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
        &["doctor"],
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

/// The smallest 64-bit DLL that says what `name` it was built as, followed by
/// `data`. Not loadable, but it has every part `doctor` looks at.
fn dll(name: &str, data: &str) -> Vec<u8> {
    const SECTION_START: u32 = 0x200;
    const SECTION_RVA: u32 = 0x1000;
    let mut section = vec![0u8; 40];
    // Export directory: the RVA of the name is its fourth field.
    section[12..16].copy_from_slice(&(SECTION_RVA + 40).to_le_bytes());
    section.extend(name.as_bytes());
    section.push(0);
    section.extend(data.as_bytes());
    let size = section.len() as u32;

    let mut file = vec![0u8; SECTION_START as usize];
    let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"MZ");
    put(0x3C, &0x40u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x44, &0x8664u16.to_le_bytes());
    put(0x46, &1u16.to_le_bytes()); // sections
    put(0x54, &240u16.to_le_bytes()); // size of the optional header
    put(0x58, &0x20Bu16.to_le_bytes());
    put(0x58 + 108, &16u32.to_le_bytes()); // data directories
    put(0x58 + 112, &SECTION_RVA.to_le_bytes());
    put(0x58 + 116, &40u32.to_le_bytes());
    let header = 0x58 + 240;
    put(header + 8, &size.to_le_bytes());
    put(header + 12, &SECTION_RVA.to_le_bytes());
    put(header + 16, &size.to_le_bytes());
    put(header + 20, &SECTION_START.to_le_bytes());
    file.extend(section);
    file
}

fn rtzwift_dll() -> Vec<u8> {
    dll(
        "rtzwift.dll",
        "rtZwift v then rtZwift v0.1.0 (0123456789ab-dirty) ok",
    )
}

/// A Zwift directory with these files beside an empty `ZwiftApp.exe`.
fn zwift(test: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let dir = directory(test);
    for (name, content) in [("ZwiftApp.exe", &b""[..])].iter().chain(files) {
        fs::write(dir.join(name), content).expect("write");
    }
    dir
}

fn doctor(dir: &Path) -> Run {
    run(&["doctor".as_ref(), dir.as_os_str()])
}

fn doctor_json(dir: &Path) -> (i32, Value) {
    let report = run(&["doctor".as_ref(), dir.as_os_str(), "--json".as_ref()]);
    (report.code, report.json())
}

fn kinds(report: &Value) -> Vec<&str> {
    let problems = report["problems"].as_array().expect("problems");
    problems
        .iter()
        .map(|p| p["kind"].as_str().unwrap())
        .collect()
}

#[test]
fn doctor_describes_a_working_installation() {
    let dir = zwift(
        "doctor-on",
        &[
            ("opengl32.dll", &rtzwift_dll()),
            ("config.toml", SHIPPED_CONFIG.as_bytes()),
        ],
    );
    let text = doctor(&dir);
    assert_eq!((text.code, text.stderr.as_str()), (0, ""));
    for expected in ["0123456789ab-dirty", "no problem found", "hooks on"] {
        assert!(text.stdout.contains(expected), "{}", text.stdout);
    }
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 0);
    assert_eq!(
        report,
        json!({
            "format_version": 1,
            "command": "doctor",
            "status": "ok",
            "next_launch": "rtzwift-on",
            "host": { "status": "present" },
            "proxy": { "status": "rtzwift", "revision": "0123456789ab-dirty" },
            "unrenamed_dll": { "status": "absent" },
            "config": {
                "status": "valid",
                "problems": [],
                "effective": {
                    "enabled": true,
                    "log_level": "info",
                    "swap_log_interval": 600,
                    "trace_hotkey": "",
                    "trace_on_frame": 0,
                    "proof_pass": "off",
                    "boundary": "none",
                },
            },
            "problems": [],
        })
    );
}

#[test]
fn doctor_accepts_stock_and_deliberately_disabled() {
    let dll = rtzwift_dll();
    for (name, files, next) in [
        ("doctor-stock", &[][..], "stock"),
        (
            "doctor-off",
            &[
                ("opengl32.dll", &dll[..]),
                ("config.toml", b"enabled = false\n"),
            ],
            "rtzwift-off",
        ),
    ] {
        let dir = zwift(name, files);
        assert_eq!(doctor(&dir).code, 0, "{name}");
        let (code, report) = doctor_json(&dir);
        assert_eq!(code, 0, "{name}");
        assert_eq!(report["status"], "ok", "{name}");
        assert_eq!(report["next_launch"], next, "{name}");
    }
}

#[test]
fn doctor_reports_each_problem() {
    let ours = rtzwift_dll();
    let foreign = dll("ReShade64.dll", "rtZwift v0.1.0 (0123456789ab)");
    let cut = &ours[..ours.len() - 1];
    let on = SHIPPED_CONFIG.as_bytes();
    for (name, files, kind, next) in [
        (
            "foreign",
            &[("opengl32.dll", &foreign[..]), ("config.toml", on)][..],
            "other-dll",
            json!("other-dll"),
        ),
        (
            "cut",
            &[("opengl32.dll", cut), ("config.toml", on)],
            "damaged-dll",
            Value::Null,
        ),
        (
            "empty-dll",
            &[("opengl32.dll", b""), ("config.toml", on)],
            "damaged-dll",
            Value::Null,
        ),
        (
            "not-renamed",
            &[("rtzwift.dll", &ours), ("config.toml", on)],
            "dll-not-renamed",
            json!("stock"),
        ),
        (
            "no-config",
            &[("opengl32.dll", &ours)],
            "config-missing",
            json!("rtzwift-off"),
        ),
        (
            "bad-config",
            &[
                ("opengl32.dll", &ours),
                ("config.toml", b"enabled = true\nlog_level = 3\n"),
            ],
            "config-rejected",
            json!("rtzwift-on"),
        ),
        (
            "off-by-mistake",
            &[("opengl32.dll", &ours), ("config.toml", b"enabled = 1\n")],
            "config-rejected",
            json!("rtzwift-off"),
        ),
    ] {
        let dir = zwift(&format!("doctor-{name}"), files);
        let text = doctor(&dir);
        assert_eq!((text.code, text.stderr.as_str()), (2, ""), "{name}");
        let (code, report) = doctor_json(&dir);
        assert_eq!(code, 2, "{name}");
        assert_eq!(report["status"], "problems", "{name}");
        assert_eq!(kinds(&report), [kind], "{name}");
        assert_eq!(report["next_launch"], next, "{name}");
        assert_eq!(
            report["next_launch_unknown_because"].is_string(),
            next.is_null()
        );
        let message = report["problems"][0]["message"].as_str().unwrap();
        assert!(text.stdout.contains(message), "{}", text.stdout);
    }
}

#[test]
fn doctor_shows_the_line_of_a_configuration_mistake() {
    let dir = zwift(
        "doctor-line",
        &[("config.toml", b"enabled = true\nlog_level = 3\n")],
    );
    let text = doctor(&dir);
    assert!(
        text.stdout.contains("line 2: log_level must be one of"),
        "{}",
        text.stdout
    );
    let (_, report) = doctor_json(&dir);
    assert_eq!(report["config"]["problems"][0]["line"], 2);
}

#[test]
fn doctor_says_when_the_directory_is_not_the_one_of_zwift() {
    let (code, report) = doctor_json(&directory("doctor-elsewhere"));
    assert_eq!(code, 2);
    assert_eq!(kinds(&report), ["host-missing"]);
    assert_eq!(report["host"]["status"], "absent");
    assert_eq!(report["next_launch"], Value::Null);
}

#[test]
fn doctor_returns_6_when_something_could_not_be_checked() {
    for (name, unreadable) in [("dll", "opengl32.dll"), ("config", "config.toml")] {
        let dir = zwift(
            &format!("doctor-unreadable-{name}"),
            &[
                ("opengl32.dll", &rtzwift_dll()),
                ("config.toml", SHIPPED_CONFIG.as_bytes()),
            ],
        );
        fs::remove_file(dir.join(unreadable)).expect("remove");
        fs::create_dir(dir.join(unreadable)).expect("create");
        assert_eq!(doctor(&dir).code, 6, "{name}");
        let (code, report) = doctor_json(&dir);
        assert_eq!(code, 6, "{name}");
        assert_eq!(report["status"], "inconclusive");
        assert_eq!(kinds(&report), [""; 0]);
        assert_eq!(report["next_launch"], Value::Null);
        let part = if name == "dll" { "proxy" } else { "config" };
        assert_eq!(report[part]["status"], "unknown");
        assert_eq!(report[part]["unknown_because"], "unreadable");
    }
}

#[test]
fn doctor_says_when_the_dll_gives_no_revision() {
    for data in ["", "rtZwift v0.1.0 (unknown)", "rtZwift v0.1.0 (MARKER)"] {
        let dir = zwift(
            "doctor-revision",
            &[("opengl32.dll", &dll("rtzwift.dll", data))],
        );
        let (_, report) = doctor_json(&dir);
        assert_eq!(report["proxy"]["status"], "rtzwift");
        assert_eq!(report["proxy"]["revision"], Value::Null);
        assert!(report["proxy"]["revision_unknown_because"].is_string());
    }
}

#[test]
fn doctor_needs_an_existing_directory() {
    let dir = zwift("doctor-nowhere", &[]);
    for (path, reason) in [
        (dir.join("absent"), "directory-not-found"),
        (dir.join("ZwiftApp.exe"), "not-a-directory"),
    ] {
        let text = doctor(&path);
        assert_eq!((text.code, text.stdout.as_str()), (1, ""));
        assert!(!text.stderr.is_empty());
        let (code, report) = doctor_json(&path);
        assert_eq!((code, &report["reason"]), (1, &json!(reason)));
    }
}

#[test]
fn doctor_writes_nothing_and_keeps_private_text_out_of_the_json() {
    let content = "enabled = \"MARKER\" # MARKER\nMARKER = \"MARKER\"\n";
    let dir = zwift(
        "doctor-MARKER",
        &[
            ("opengl32.dll", &dll("MARKER.dll", "MARKER")),
            ("config.toml", content.as_bytes()),
        ],
    );
    let state = || {
        let mut files: Vec<_> = fs::read_dir(&dir)
            .expect("read")
            .map(|entry| {
                let path = entry.expect("entry").path();
                let modified = path.metadata().and_then(|m| m.modified()).expect("date");
                (fs::read(&path).expect("read"), path, modified)
            })
            .collect();
        files.sort();
        files
    };
    let before = state();
    assert_eq!(doctor(&dir).code, 2);
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 2);
    assert!(!report.to_string().contains("MARKER"), "{report}");
    assert_eq!(state(), before);
}

/// A damaged file can hold any number where a position is expected.
#[test]
fn doctor_survives_a_dll_with_wrong_positions() {
    let good = rtzwift_dll();
    for at in (0x3C..0x40)
        .chain(0x46..0x48)
        .chain(0x54..0x5A)
        .chain(0xC4..0xD0)
        .chain(0x148..0x160)
    {
        let mut bad = good.clone();
        bad[at] = 0xFF;
        let dir = zwift("doctor-positions", &[("opengl32.dll", &bad)]);
        assert_eq!(doctor(&dir).code, 2, "byte {at:#x}");
    }
}

/// Windows refuses to load such a DLL in Zwift, whoever made it.
#[test]
fn doctor_reports_a_dll_that_is_not_64_bit() {
    let mut x86 = rtzwift_dll();
    x86[0x44..0x46].copy_from_slice(&0x14Cu16.to_le_bytes());
    let dir = zwift("doctor-x86", &[("opengl32.dll", &x86)]);
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 2);
    assert_eq!(kinds(&report), ["wrong-architecture"]);
    assert_eq!(report["next_launch"], Value::Null);
}

#[test]
fn doctor_returns_6_when_the_dll_under_its_build_name_is_unreadable() {
    let dir = zwift("doctor-unreadable-built", &[]);
    fs::create_dir(dir.join("rtzwift.dll")).expect("create");
    let text = doctor(&dir);
    assert_eq!(text.code, 6);
    assert!(text.stdout.contains("rtzwift.dll"), "{}", text.stdout);
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 6);
    assert_eq!(report["next_launch"], "stock");
    assert_eq!(report["unrenamed_dll"]["status"], "unknown");
}

#[test]
fn doctor_does_not_take_a_directory_for_zwift() {
    let dir = directory("doctor-host-directory");
    fs::create_dir(dir.join("ZwiftApp.exe")).expect("create");
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 2);
    assert_eq!(kinds(&report), ["host-missing"]);
}

/// Each false start must cost a fixed time, or a small file could take hours.
#[test]
fn doctor_is_quick_on_a_dll_full_of_false_build_marks() {
    let data = "rtZwift v (".repeat(400_000);
    let dir = zwift(
        "doctor-marks",
        &[("opengl32.dll", &dll("rtzwift.dll", &data))],
    );
    let start = std::time::Instant::now();
    assert_eq!(doctor(&dir).code, 2);
    assert!(start.elapsed().as_secs() < 20);
}

#[cfg(windows)]
#[test]
fn doctor_does_not_take_the_windows_dll_for_rtzwift() {
    let system = Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot"))
        .join("System32")
        .join("opengl32.dll");
    let dir = zwift(
        "doctor-system",
        &[("opengl32.dll", &fs::read(system).expect("read"))],
    );
    let (code, report) = doctor_json(&dir);
    assert_eq!(code, 2);
    assert_eq!(kinds(&report), ["other-dll"]);
}
