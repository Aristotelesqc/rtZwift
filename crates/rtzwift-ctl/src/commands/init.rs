//! `rtzwift-ctl config init`: a commented file to start from.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use serde_json::json;

use crate::output::{Exit, Output};

const COMMAND: &str = "config init";
/// The file that ships with the DLL.
const CONTENT: &str = include_str!("../../../../config.toml");

pub fn run(output: &Output, path: &Path) -> Exit {
    let shown = path.display();
    // `create_new` checks and creates in one step, so that nothing is ever
    // overwritten, even if the file appears in between.
    let mut file = match File::create_new(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let message = format!("{shown}: already exists. It was left as it is.");
            return output.failure(COMMAND, "already-exists", &message);
        }
        Err(err) => {
            let message = format!("{shown}: cannot be created ({})", err.kind());
            let reason = match err.kind() {
                io::ErrorKind::NotFound => "directory-not-found",
                _ => "not-writable",
            };
            return output.failure(COMMAND, reason, &message);
        }
    };
    if let Err(err) = file
        .write_all(CONTENT.as_bytes())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        // This run created it, and half a file would be worse than none.
        let _ = fs::remove_file(path);
        let message = format!("{shown}: cannot be written ({})", err.kind());
        return output.failure(COMMAND, "not-writable", &message);
    }

    let text = format!(
        "{shown}: created.\n\
         It says enabled = true, so rtZwift will run where this file is beside its DLL."
    );
    let report = json!({ "command": COMMAND, "status": "created", "enabled": true });
    output.result(Exit::Success, report, &text)
}
