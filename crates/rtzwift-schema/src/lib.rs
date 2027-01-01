//! The single definition of every rtZwift setting (ADR 0004 §2).
//!
//! The proxy DLL and its companion tools read the same names, bounds, defaults
//! and validation rules from here. This crate has no Windows dependency and
//! performs no file I/O: callers pass text in and get values and problems back.

mod parse;
mod settings;

pub use parse::{parse, Parsed, Problem, ProblemKind};
pub use settings::{
    parse_trace_hotkey, ApplyMode, Boundary, Config, InvalidHotkey, InvalidValue, Kind, LogLevel,
    ProofPass, Setting, SettingValue, SETTINGS,
};
