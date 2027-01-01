//! `rtzwift-ctl doctor`: what is in a Zwift directory, and what the next launch
//! would do with it. It only reads.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use serde_json::{json, Value};

use super::validate::Checked;
use crate::dll::{identify, Dll};
use crate::output::{Exit, Output};

const COMMAND: &str = "doctor";
const HOST: &str = "ZwiftApp.exe";
const PROXY: &str = "opengl32.dll";
/// What CI and Cargo call the proxy before it is renamed.
const PROXY_AS_BUILT: &str = "rtzwift.dll";
const CONFIG: &str = "config.toml";

/// What was learned about one file.
enum Found<T> {
    Absent,
    Present(T),
    /// It is there, or may be, but could not be read.
    Unknown,
}

impl<T> Found<T> {
    fn new(result: io::Result<T>) -> Self {
        match result {
            Ok(value) => Self::Present(value),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Self::Absent,
            Err(_) => Self::Unknown,
        }
    }

    fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }
}

pub fn run(output: &Output, dir: &Path) -> Exit {
    let shown = dir.display();
    match fs::metadata(dir) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            let message = format!("{shown}: this is not a directory");
            return output.failure(COMMAND, "not-a-directory", &message);
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let message = format!("{shown}: directory not found");
            return output.failure(COMMAND, "directory-not-found", &message);
        }
        Err(err) => {
            let message = format!("{shown}: cannot be read ({})", err.kind());
            return output.failure(COMMAND, "unreadable", &message);
        }
    }

    let installation = Installation::read(dir);
    let problems = installation.problems();
    let (exit, status) = if !problems.is_empty() {
        (Exit::Rejected, "problems")
    } else if installation.is_partly_unknown() {
        (Exit::Partial, "inconclusive")
    } else {
        (Exit::Success, "ok")
    };

    let mut report = json!({
        "command": COMMAND,
        "status": status,
        "host": installation.host_json(),
        "proxy": installation.proxy_json(),
        "config": installation.config_json(),
        "problems": problems
            .iter()
            .map(|p| json!({ "kind": p.kind, "message": p.message }))
            .collect::<Vec<_>>(),
    });
    let next = installation.next_launch();
    match &next {
        Ok(next) => report["next_launch"] = json!(next.word()),
        Err(reason) => {
            report["next_launch"] = Value::Null;
            report["next_launch_unknown_because"] = json!(reason);
        }
    }
    let text = format!("{shown}\n\n{}", installation.describe(&next, &problems));
    output.result(exit, report, &text)
}

struct Installation {
    host: Found<()>,
    proxy: Found<Dll>,
    config: Found<Checked>,
    /// rtZwift's DLL is there under the name it was built as.
    not_renamed: bool,
}

struct Problem {
    kind: &'static str,
    /// Fixed text, so that it can go into the JSON.
    message: &'static str,
}

#[derive(Clone, Copy)]
enum NextLaunch {
    Stock,
    OtherDll,
    RtZwiftOn,
    RtZwiftOff,
}

impl NextLaunch {
    fn word(self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::OtherDll => "other-dll",
            Self::RtZwiftOn => "rtzwift-on",
            Self::RtZwiftOff => "rtzwift-off",
        }
    }

    fn sentence(self) -> &'static str {
        match self {
            Self::Stock => "Zwift would start without rtZwift.",
            Self::OtherDll => "Zwift would start with the other program's opengl32.dll.",
            Self::RtZwiftOn => "Zwift would start with rtZwift and its hooks on.",
            Self::RtZwiftOff => "Zwift would start with rtZwift and its hooks off.",
        }
    }
}

impl Installation {
    fn read(dir: &Path) -> Self {
        let identified = |name| Found::new(fs::read(dir.join(name)).map(|file| identify(&file)));
        let proxy = identified(PROXY);
        let not_renamed = matches!(proxy, Found::Absent)
            && matches!(
                identified(PROXY_AS_BUILT),
                Found::Present(Dll::RtZwift { .. })
            );
        Self {
            host: Found::new(fs::metadata(dir.join(HOST)).map(|_| ())),
            proxy,
            config: Found::new(fs::read(dir.join(CONFIG)).map(|file| Checked::new(&file))),
            not_renamed,
        }
    }

    fn is_partly_unknown(&self) -> bool {
        self.host.is_unknown() || self.proxy.is_unknown() || self.config.is_unknown()
    }

    fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut add = |kind, message| problems.push(Problem { kind, message });
        if matches!(self.host, Found::Absent) {
            add(
                "host-missing",
                "ZwiftApp.exe is not here, so this is not the directory Zwift runs from.",
            );
        }
        match self.proxy {
            Found::Present(Dll::Other) => add(
                "other-dll",
                "opengl32.dll belongs to another program. rtZwift is not installed.",
            ),
            Found::Present(Dll::Damaged) => add(
                "damaged-dll",
                "opengl32.dll is damaged or incomplete. Zwift may not start with it.",
            ),
            Found::Absent if self.not_renamed => add(
                "dll-not-renamed",
                "rtzwift.dll is here under its build name. Zwift loads it only as opengl32.dll.",
            ),
            _ => {}
        }
        let installed = matches!(self.proxy, Found::Present(Dll::RtZwift { .. }));
        match &self.config {
            Found::Absent if installed => add(
                "config-missing",
                "config.toml is not here. rtZwift stays off without it.",
            ),
            Found::Present(checked) if !checked.is_valid() => {
                add("config-rejected", "config.toml has mistakes.");
            }
            _ => {}
        }
        problems
    }

    /// `Err` holds the reason why it cannot be told, as fixed text.
    fn next_launch(&self) -> Result<NextLaunch, &'static str> {
        match self.host {
            Found::Present(()) => {}
            Found::Absent => return Err("ZwiftApp.exe is not in this directory"),
            Found::Unknown => return Err("ZwiftApp.exe could not be checked"),
        }
        match self.proxy {
            Found::Absent => return Ok(NextLaunch::Stock),
            Found::Present(Dll::Other) => return Ok(NextLaunch::OtherDll),
            Found::Present(Dll::Damaged) => return Err("opengl32.dll is damaged"),
            Found::Unknown => return Err("opengl32.dll could not be read"),
            Found::Present(Dll::RtZwift { .. }) => {}
        }
        match &self.config {
            Found::Present(checked) if checked.config.enabled => Ok(NextLaunch::RtZwiftOn),
            Found::Present(_) | Found::Absent => Ok(NextLaunch::RtZwiftOff),
            Found::Unknown => Err("config.toml could not be read"),
        }
    }

    fn host_json(&self) -> Value {
        match self.host {
            Found::Absent => json!({ "status": "absent" }),
            Found::Present(()) => json!({ "status": "present" }),
            Found::Unknown => unknown(),
        }
    }

    fn proxy_json(&self) -> Value {
        match &self.proxy {
            Found::Absent => json!({ "status": "absent" }),
            Found::Present(Dll::Other) => json!({ "status": "other" }),
            Found::Present(Dll::Damaged) => json!({ "status": "damaged" }),
            Found::Present(Dll::RtZwift { revision }) => {
                let mut entry = json!({ "status": "rtzwift", "revision": revision });
                if revision.is_none() {
                    entry["revision_unknown_because"] = json!("the DLL does not say it");
                }
                entry
            }
            Found::Unknown => unknown(),
        }
    }

    fn config_json(&self) -> Value {
        match &self.config {
            Found::Absent => json!({ "status": "absent" }),
            Found::Present(checked) => checked.to_json(),
            Found::Unknown => unknown(),
        }
    }

    fn describe(&self, next: &Result<NextLaunch, &str>, problems: &[Problem]) -> String {
        const UNREADABLE: &str = "could not be read";
        let host = match self.host {
            Found::Absent => "not here",
            Found::Present(()) => "found",
            Found::Unknown => UNREADABLE,
        };
        let proxy = match &self.proxy {
            Found::Absent => "not here".to_owned(),
            Found::Present(Dll::Other) => "another program's".to_owned(),
            Found::Present(Dll::Damaged) => "damaged".to_owned(),
            Found::Present(Dll::RtZwift { revision }) => format!(
                "rtZwift, revision {}",
                revision.as_deref().unwrap_or("unknown")
            ),
            Found::Unknown => UNREADABLE.to_owned(),
        };
        let config = match &self.config {
            Found::Absent => "not here".to_owned(),
            Found::Present(checked) => checked.count(),
            Found::Unknown => UNREADABLE.to_owned(),
        };
        let mut text = format!("{HOST}: {host}\n{PROXY}: {proxy}\n{CONFIG}: {config}\n");

        if !problems.is_empty() {
            text.push_str("\nProblems:\n");
            for problem in problems {
                let _ = writeln!(text, "- {}", problem.message);
            }
        }
        if let Found::Present(checked) = &self.config {
            if !checked.is_valid() {
                let _ = write!(text, "\nIn {CONFIG}:\n{}", checked.describe_problems());
            }
        }
        let next = match next {
            Ok(next) => next.sentence().to_owned(),
            Err(reason) => format!("cannot be told, because {reason}."),
        };
        let _ = write!(
            text,
            "\nNext launch: {next}\nThis was read from the files. Nothing was started or changed."
        );
        text
    }
}

fn unknown() -> Value {
    json!({ "status": "unknown", "unknown_because": "unreadable" })
}
