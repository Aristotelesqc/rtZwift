//! Lightweight, non-blocking file logging with PII and user-path scrubbing.

use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::config::{global_config, LogLevel};

const LOG_CHANNEL_CAPACITY: usize = 256;
const USER_PATH_PLACEHOLDER: &str = "<USER_PATH>";
const REDACTED_PLACEHOLDER: &str = "<REDACTED>";

/// Environment-derived identifiers scrubbed from every log line.
#[derive(Debug, Clone, Default)]
pub struct ScrubContext {
    pub username: Option<String>,
    pub computer_name: Option<String>,
    pub user_domain: Option<String>,
    pub user_profile: Option<String>,
}

impl ScrubContext {
    /// Captures Windows identity environment variables for runtime scrubbing.
    pub fn from_env() -> Self {
        let get = |key: &str| {
            env::var(key)
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| s.len() >= 2)
        };
        let user_domain = get("USERDOMAIN").filter(|d| !d.eq_ignore_ascii_case("WORKGROUP"));
        Self {
            username: get("USERNAME"),
            computer_name: get("COMPUTERNAME"),
            user_domain,
            user_profile: get("USERPROFILE"),
        }
    }
}

fn is_path_delimiter(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}'
    )
}

/// Replaces Windows `<drive>:\Users\...` (including `/` and `\\` forms) with `<USER_PATH>`.
fn scrub_windows_user_paths(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if i + 9 <= bytes.len() && bytes[i].is_ascii_alphabetic() && bytes[i + 1] == b':' {
            let after_drive = &bytes[i + 2..];
            let sep_len = if after_drive.starts_with(b"\\\\") {
                Some((2, b'\\'))
            } else if after_drive.starts_with(b"\\") {
                Some((1, b'\\'))
            } else if after_drive.starts_with(b"/") {
                Some((1, b'/'))
            } else {
                None
            };

            if let Some((first_sep, sep_char)) = sep_len {
                let users_start = i + 2 + first_sep;
                if users_start + 5 < bytes.len()
                    && bytes[users_start..users_start + 5].eq_ignore_ascii_case(b"users")
                {
                    let next_pos = users_start + 5;
                    let second_sep_len = if sep_char == b'\\' {
                        if bytes[next_pos..].starts_with(b"\\\\") {
                            Some(2)
                        } else if bytes[next_pos..].starts_with(b"\\") {
                            Some(1)
                        } else {
                            None
                        }
                    } else if bytes[next_pos..].starts_with(b"/") {
                        Some(1)
                    } else {
                        None
                    };

                    if let Some(second_sep) = second_sep_len {
                        let mut end = next_pos + second_sep;
                        while end < bytes.len() && !is_path_delimiter(bytes[end]) {
                            end += 1;
                        }
                        out.push_str(USER_PATH_PLACEHOLDER);
                        i = end;
                        continue;
                    }
                }
            }
        }

        let ch = input[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Performs case-insensitive literal replacement for ASCII/Unicode substrings.
fn replace_case_insensitive(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return input.to_owned();
    }
    let lower_input = input.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_input.len() != input.len() {
        // Rare Unicode case-folding length mismatch: fall back to exact match.
        return input.replace(needle, replacement);
    }

    let mut out = String::with_capacity(input.len());
    let mut start = 0;
    while let Some(rel) = lower_input[start..].find(&lower_needle) {
        let abs = start + rel;
        out.push_str(&input[start..abs]);
        out.push_str(replacement);
        start = abs + lower_needle.len();
    }
    out.push_str(&input[start..]);
    out
}

/// Scrubs user paths, usernames, computer names, and domain names from `input`.
pub fn scrub_pii(input: &str, ctx: &ScrubContext) -> String {
    let mut out = scrub_windows_user_paths(input);

    let mut profile_variants: Vec<String> = Vec::new();
    if let Some(profile) = ctx.user_profile.as_deref().filter(|s| s.len() >= 2) {
        profile_variants.push(profile.to_owned());
        profile_variants.push(profile.replace('\\', "/"));
        profile_variants.push(profile.replace('\\', "\\\\"));
    }
    profile_variants.sort_by_key(|s| std::cmp::Reverse(s.len()));
    profile_variants.dedup();
    for variant in &profile_variants {
        out = replace_case_insensitive(&out, variant, USER_PATH_PLACEHOLDER);
    }

    let mut tokens: Vec<&str> = Vec::new();
    for candidate in [
        ctx.username.as_deref(),
        ctx.computer_name.as_deref(),
        ctx.user_domain.as_deref(),
    ] {
        if let Some(val) = candidate.filter(|s| s.len() >= 2) {
            tokens.push(val);
        }
    }
    tokens.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for token in tokens {
        out = replace_case_insensitive(&out, token, REDACTED_PLACEHOLDER);
    }

    out
}

/// Non-blocking bounded-channel logger backed by a dedicated writer thread.
pub struct Logger {
    tx: Option<SyncSender<String>>,
    level: LogLevel,
    start: Instant,
    dropped: AtomicU64,
    scrub: ScrubContext,
    worker: Option<JoinHandle<()>>,
}

impl Logger {
    /// Creates a new non-blocking logger writing to `log_path`.
    ///
    /// If the file cannot be opened or the thread cannot spawn, logging
    /// degrades silently without panicking or stalling the caller.
    pub fn new_for_path(log_path: PathBuf, level: LogLevel, scrub: ScrubContext) -> Self {
        let (tx, rx) = mpsc::sync_channel::<String>(LOG_CHANNEL_CAPACITY);
        let worker = thread::Builder::new()
            .name("rtzwift-log".to_owned())
            .spawn(move || {
                let Ok(file) = File::create(&log_path) else {
                    // Drain silently so senders never see a broken pipe error.
                    while rx.recv().is_ok() {}
                    return;
                };
                let mut writer = BufWriter::new(file);
                while let Ok(first) = rx.recv() {
                    let _ = writer.write_all(first.as_bytes());
                    while let Ok(next) = rx.try_recv() {
                        let _ = writer.write_all(next.as_bytes());
                    }
                    let _ = writer.flush();
                }
                let _ = writer.flush();
            })
            .ok();

        Self {
            tx: worker.as_ref().map(|_| tx),
            level,
            start: Instant::now(),
            dropped: AtomicU64::new(0),
            scrub,
            worker,
        }
    }

    /// Formats, scrubs, and enqueues a log line without blocking.
    pub fn log(&self, level: LogLevel, message: &str) {
        if self.level == LogLevel::Off || level == LogLevel::Off || level > self.level {
            return;
        }
        let Some(tx) = &self.tx else {
            return;
        };

        let elapsed_ms = self.start.elapsed().as_millis();
        let scrubbed = scrub_pii(message, &self.scrub);
        let level_tag = match level {
            LogLevel::Off => return,
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
        };
        let line = format!("[{elapsed_ms}ms] [{level_tag}] {scrubbed}\n");

        if let Err(TrySendError::Full(_)) = tx.try_send(line) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Number of messages dropped because the bounded queue was full.
    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Flushes remaining queued lines and waits for the writer thread (for tests).
    pub fn shutdown(mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

static GLOBAL_LOGGER: OnceLock<Option<Logger>> = OnceLock::new();

fn init_global_logger() -> Option<Logger> {
    let loaded = global_config();
    if !loaded.config.enabled || loaded.config.log_level == LogLevel::Off {
        return None;
    }
    let dir = crate::system_gl::dll_directory()?;
    let logger = Logger::new_for_path(
        dir.join("rtzwift.log"),
        loaded.config.log_level,
        ScrubContext::from_env(),
    );
    logger.log(
        LogLevel::Info,
        &format!(
            "rtZwift v{} initialized (enabled={}, log_level={}, swap_log_interval={})",
            env!("CARGO_PKG_VERSION"),
            loaded.config.enabled,
            loaded.config.log_level,
            loaded.config.swap_log_interval
        ),
    );
    if let Some(warning) = &loaded.warning {
        logger.log(LogLevel::Warn, warning);
    }
    Some(logger)
}

/// Emits a scrubbed, non-blocking log line if logging is active and enabled.
#[inline]
pub fn log(level: LogLevel, message: &str) {
    if let Some(logger) = GLOBAL_LOGGER.get_or_init(init_global_logger) {
        logger.log(level, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn synthetic_ctx() -> ScrubContext {
        ScrubContext {
            username: Some("AliceRider".to_owned()),
            computer_name: Some("DESKTOP-TESTBOX".to_owned()),
            user_domain: Some("HOME-DOMAIN".to_owned()),
            user_profile: Some(r"C:\Users\AliceRider".to_owned()),
        }
    }

    #[test]
    fn scrubs_windows_user_paths_and_variants() {
        let ctx = synthetic_ctx();
        let input = concat!(
            r"loaded C:\Users\AliceRider\AppData\Local\Zwift\prefs.xml, ",
            r"alt D:/users/Bob/Documents/file.txt, ",
            r"escaped C:\\Users\\AliceRider\\trace.log"
        );
        let scrubbed = scrub_pii(input, &ctx);
        assert!(!scrubbed.contains("AliceRider"));
        assert!(!scrubbed.contains("Bob"));
        assert!(!scrubbed.contains(r"C:\Users"));
        assert!(!scrubbed.contains("D:/users"));
        assert!(!scrubbed.contains(r"C:\\Users"));
        assert_eq!(scrubbed.matches(USER_PATH_PLACEHOLDER).count(), 3);
    }

    #[test]
    fn scrubs_username_computer_and_domain_case_insensitively() {
        let ctx = synthetic_ctx();
        let input = "user=alicerider host=desktop-testbox domain=HOME-DOMAIN";
        let scrubbed = scrub_pii(input, &ctx);
        assert_eq!(
            scrubbed,
            "user=<REDACTED> host=<REDACTED> domain=<REDACTED>"
        );
    }

    #[test]
    fn preserves_clean_opengl_diagnostic_strings() {
        let ctx = synthetic_ctx();
        let input = "GL context: version=4.6.0 NVIDIA 560.94 profile=Core flags=None vendor=NVIDIA Corporation renderer=NVIDIA GeForce RTX 4090/PCIe/SSE2";
        assert_eq!(scrub_pii(input, &ctx), input);
    }

    #[test]
    fn logger_writes_scrubbed_lines_and_respects_level() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("rtzwift-log-test-{nonce}.log"));
        let logger = Logger::new_for_path(path.clone(), LogLevel::Info, synthetic_ctx());

        logger.log(LogLevel::Debug, "debug should be filtered out");
        logger.log(
            LogLevel::Info,
            r"hello from C:\Users\AliceRider on DESKTOP-TESTBOX",
        );
        logger.shutdown();

        let contents = fs::read_to_string(&path).expect("log file should exist");
        let _ = fs::remove_file(&path);

        assert!(!contents.contains("debug should be filtered out"));
        assert!(!contents.contains("AliceRider"));
        assert!(!contents.contains("DESKTOP-TESTBOX"));
        assert!(contents.contains(USER_PATH_PLACEHOLDER));
        assert!(contents.contains(REDACTED_PLACEHOLDER));
    }

    #[test]
    fn logger_drops_when_channel_is_full_without_blocking() {
        let (tx, _rx) = mpsc::sync_channel::<String>(2);
        let logger = Logger {
            tx: Some(tx),
            level: LogLevel::Info,
            start: Instant::now(),
            dropped: AtomicU64::new(0),
            scrub: ScrubContext::default(),
            worker: None,
        };

        for i in 0..10 {
            logger.log(LogLevel::Info, &format!("msg {i}"));
        }
        assert_eq!(logger.dropped_count(), 8);
    }
}
