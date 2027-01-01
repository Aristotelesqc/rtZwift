//! `rtzwift-ctl`, the command-line companion of rtZwift (ADR 0004 §3).
//!
//! It stays outside the Zwift directory. It never places, replaces or removes
//! the proxy, never starts or stops Zwift, and never prompts.

mod commands;
mod dll;
mod output;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

use output::{Exit, Output};

/// Check an rtZwift installation and its settings. Zwift does not need to be running.
#[derive(Parser)]
#[command(name = "rtzwift-ctl", after_help = EXIT_CODES, disable_help_subcommand = true)]
struct Cli {
    /// Print one JSON object on standard output.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

const EXIT_CODES: &str = "\
Exit codes:
  0  success
  1  the operation failed
  2  invalid usage, or a problem was found in the files
  4  not available in this version
  6  something could not be checked";

#[derive(Subcommand)]
enum Command {
    /// List every setting, its accepted values and its default.
    Schema,
    /// Check or create a config.toml file.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Report what is in a Zwift directory, and what the next launch would do.
    Doctor {
        /// The directory that holds ZwiftApp.exe. It is only read.
        directory: PathBuf,
    },

    // Planned in ADR 0004. They answer with code 4 and stay out of the help.
    #[command(hide = true)]
    Status(Planned),
    #[command(hide = true)]
    Get(Planned),
    #[command(hide = true)]
    Set(Planned),
    #[command(hide = true)]
    PanicOff(Planned),
    #[command(hide = true)]
    Trace(Planned),
    #[command(hide = true)]
    Log(Planned),
    #[command(hide = true)]
    Bench(Planned),
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Report every mistake in a file, and what rtZwift would do with it.
    Validate {
        /// The config.toml file to check. It is only read.
        file: PathBuf,
    },
    /// Write the commented default file. Never overwrites.
    Init {
        /// Where to create the file.
        file: PathBuf,
    },
    #[command(hide = true)]
    Save(Planned),
}

/// Accepts anything, so that every form of a planned command gets code 4.
#[derive(Args)]
#[command(disable_help_flag = true)]
struct Planned {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<OsString>,
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    // Known before parsing, because invalid usage must be reported as JSON too.
    let output = Output {
        json: args.iter().skip(1).any(|arg| arg == "--json"),
    };
    let version = format!(
        "{} ({})",
        env!("CARGO_PKG_VERSION"),
        option_env!("RTZ_GIT_SHA").unwrap_or("local build")
    );
    let parsed = Cli::command()
        .version(version)
        .try_get_matches_from(args)
        .and_then(|matches| Cli::from_arg_matches(&matches));
    let exit = match parsed {
        Ok(cli) => run(&output, cli.command),
        Err(err) => output.usage(&err),
    };
    exit.into()
}

fn run(output: &Output, command: Command) -> Exit {
    match command {
        Command::Schema => commands::schema::run(output),
        Command::Config(ConfigCommand::Validate { file }) => commands::validate::run(output, &file),
        Command::Config(ConfigCommand::Init { file }) => commands::init::run(output, &file),
        Command::Doctor { directory } => commands::doctor::run(output, &directory),
        Command::Config(ConfigCommand::Save(_))
        | Command::Status(_)
        | Command::Get(_)
        | Command::Set(_)
        | Command::PanicOff(_)
        | Command::Trace(_)
        | Command::Log(_)
        | Command::Bench(_) => output.unavailable(),
    }
}
