//! Lightweight, non-blocking file logging with PII and user-path scrubbing.

use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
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

/// Performs case-insensitive replacement with UTF-8 boundary guards and
/// optional whole-word matching (adjacent chars must not be alphanumeric).
fn replace_case_insensitive(
    input: &str,
    needle: &str,
    replacement: &str,
    whole_word: bool,
) -> String {
    if needle.is_empty() {
        return input.to_owned();
    }
    let lower_input = input.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_input.len() != input.len() {
        return input.replace(needle, replacement);
    }

    let mut out = String::with_capacity(input.len());
    let mut start = 0;
    while let Some(rel) = lower_input[start..].find(&lower_needle) {
        let abs = start + rel;
        let end = abs + lower_needle.len();
        let (Some(before), Some(matched), Some(after)) =
            (input.get(..abs), input.get(abs..end), input.get(end..))
        else {
            return input.replace(needle, replacement);
        };
        let skip = whole_word
            && (before
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                || after.chars().next().is_some_and(char::is_alphanumeric));
        out.push_str(&input[start..abs]);
        out.push_str(if skip { matched } else { replacement });
        start = end;
    }
    out.push_str(&input[start..]);
    out
}

/// Scrubs user paths, usernames, computer names, and domain names from `input`.
pub fn scrub_pii(input: &str, ctx: &ScrubContext) -> String {
    let mut out = input.to_owned();

    // 1. Scrub known USERPROFILE variants first so spaced usernames (e.g.
    //    `C:\Users\Jane Doe\...`) are completely redacted before generic scanning.
    let mut profile_variants: Vec<String> = Vec::new();
    if let Some(profile) = ctx.user_profile.as_deref().filter(|s| s.len() >= 2) {
        profile_variants.push(profile.to_owned());
        profile_variants.push(profile.replace('\\', "/"));
        profile_variants.push(profile.replace('\\', "\\\\"));
    }
    profile_variants.sort_by_key(|s| std::cmp::Reverse(s.len()));
    profile_variants.dedup();
    for variant in &profile_variants {
        out = replace_case_insensitive(&out, variant, USER_PATH_PLACEHOLDER, false);
    }

    // 2. Scrub any remaining generic `<drive>:\Users\...` paths.
    out = scrub_windows_user_paths(&out);

    // 3. Scrub username, computer name, and domain tokens on whole-word
    //    boundaries so short names like `vm` or `PC` never corrupt GPU strings.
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
        out = replace_case_insensitive(&out, token, REDACTED_PLACEHOLDER, true);
    }

    out
}

/// Candidate log destinations in fallback priority order:
/// `<dll_dir>\rtzwift.log`, `%LOCALAPPDATA%\rtZwift\rtzwift.log`, `%TEMP%\rtzwift.log`.
pub fn log_candidates(dll_dir: Option<PathBuf>) -> Vec<(PathBuf, bool)> {
    let mut candidates = Vec::with_capacity(3);
    if let Some(dir) = dll_dir {
        candidates.push((dir.join("rtzwift.log"), false));
    }
    if let Some(local_app_data) = env::var_os("LOCALAPPDATA") {
        candidates.push((
            PathBuf::from(local_app_data)
                .join("rtZwift")
                .join("rtzwift.log"),
            true,
        ));
    }
    candidates.push((env::temp_dir().join("rtzwift.log"), false));
    candidates
}

fn open_first_writable(candidates: Vec<(PathBuf, bool)>) -> Option<File> {
    for (path, create_parent) in candidates {
        if create_parent {
            if let Some(parent) = path.parent() {
                if fs::create_dir_all(parent).is_err() {
                    continue;
                }
            }
        }
        if let Ok(file) = File::create(&path) {
            return Some(file);
        }
    }
    None
}

/// Non-blocking bounded-channel logger backed by a dedicated writer thread.
pub struct Logger {
    tx: Option<SyncSender<String>>,
    level: LogLevel,
    start: Instant,
    dropped: AtomicU64,
    sink_alive: Arc<AtomicBool>,
    scrub: ScrubContext,
    worker: Option<JoinHandle<()>>,
}

impl Logger {
    /// Creates a non-blocking logger that tries `candidates` strictly on its
    /// background worker thread. If every candidate fails to open, the worker
    /// marks `sink_alive = false` and exits immediately so callers stop
    /// formatting and allocating log lines.
    pub fn new_for_candidates(
        candidates: Vec<(PathBuf, bool)>,
        level: LogLevel,
        scrub: ScrubContext,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel::<String>(LOG_CHANNEL_CAPACITY);
        let sink_alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&sink_alive);

        let worker = thread::Builder::new()
            .name("rtzwift-log".to_owned())
            .spawn(move || {
                let Some(file) = open_first_writable(candidates) else {
                    worker_alive.store(false, Ordering::Release);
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

        if worker.is_none() {
            sink_alive.store(false, Ordering::Release);
        }

        Self {
            tx: worker.as_ref().map(|_| tx),
            level,
            start: Instant::now(),
            dropped: AtomicU64::new(0),
            sink_alive,
            scrub,
            worker,
        }
    }

    /// Creates a new non-blocking logger targeting a single `log_path`.
    pub fn new_for_path(log_path: PathBuf, level: LogLevel, scrub: ScrubContext) -> Self {
        Self::new_for_candidates(vec![(log_path, false)], level, scrub)
    }

    /// Returns `false` once the writer thread exited because no sink could be opened.
    #[inline]
    pub fn is_sink_alive(&self) -> bool {
        self.sink_alive.load(Ordering::Acquire)
    }

    /// Formats, scrubs, and enqueues a log line without blocking.
    pub fn log(&self, level: LogLevel, message: &str) {
        if self.level == LogLevel::Off
            || level == LogLevel::Off
            || level > self.level
            || !self.is_sink_alive()
        {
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

        match tx.try_send(line) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {
                self.sink_alive.store(false, Ordering::Release);
            }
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
    let active = loaded.config.enabled && loaded.config.log_level != LogLevel::Off;
    let disabled_with_warning = !loaded.config.enabled && loaded.warning.is_some();

    if !active && !disabled_with_warning {
        return None;
    }

    // Pin the DLL before spawning the writer thread so dynamic `FreeLibrary`
    // cannot unmap executable code out from under the worker.
    if !crate::system_gl::pin_self_module() {
        return None;
    }

    let effective_level = if active {
        loaded.config.log_level
    } else {
        LogLevel::Warn
    };
    let candidates = log_candidates(crate::system_gl::dll_directory());
    let logger = Logger::new_for_candidates(candidates, effective_level, ScrubContext::from_env());

    if active {
        logger.log(
            LogLevel::Info,
            &format!(
                "rtZwift v{} ({}) initialized (enabled=true, log_level={}, swap_log_interval={})",
                env!("CARGO_PKG_VERSION"),
                env!("RTZ_GIT_SHA"),
                loaded.config.log_level,
                loaded.config.swap_log_interval
            ),
        );
    } else {
        logger.log(
            LogLevel::Warn,
            &format!(
                "rtZwift v{} ({}) disabled by configuration",
                env!("CARGO_PKG_VERSION"),
                env!("RTZ_GIT_SHA"),
            ),
        );
    }

    if let Some(warning) = &loaded.warning {
        logger.log(LogLevel::Warn, warning);
    }
    Some(logger)
}

/// Ensures one-time startup logging runs (used when a fail-closed config warning
/// must be recorded even though hooks are disabled).
#[inline]
pub fn ensure_startup_logged() {
    let _ = GLOBAL_LOGGER.get_or_init(init_global_logger);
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
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("rtzwift-log-{name}-{nonce}"))
    }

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
    fn scrubs_spaced_username_profile_completely() {
        let ctx = ScrubContext {
            username: Some("Jane Doe".to_owned()),
            user_profile: Some(r"C:\Users\Jane Doe".to_owned()),
            ..ScrubContext::default()
        };
        let input = concat!(
            r"loaded C:\Users\Jane Doe\AppData\Local\Zwift\prefs.xml; ",
            r"alt C:/Users/Jane Doe/file.log; user=jane doe"
        );
        let scrubbed = scrub_pii(input, &ctx);
        assert!(!scrubbed.contains("Jane"), "leaked first name: {scrubbed}");
        assert!(!scrubbed.contains("Doe"), "leaked last name: {scrubbed}");
        assert!(
            !scrubbed.contains("jane"),
            "leaked lowercase name: {scrubbed}"
        );
        assert_eq!(scrubbed.matches(USER_PATH_PLACEHOLDER).count(), 2);
        assert!(scrubbed.contains("user=<REDACTED>"));
    }

    #[test]
    fn whole_word_matching_preserves_renderer_strings_for_short_names() {
        let vm_ctx = ScrubContext {
            computer_name: Some("vm".to_owned()),
            ..ScrubContext::default()
        };
        let vm_input = "renderer=llvmpipe (LLVM 20.1.2, 256 bits) host=vm";
        assert_eq!(
            scrub_pii(vm_input, &vm_ctx),
            "renderer=llvmpipe (LLVM 20.1.2, 256 bits) host=<REDACTED>"
        );

        let pc_ctx = ScrubContext {
            computer_name: Some("PC".to_owned()),
            ..ScrubContext::default()
        };
        let pc_input = "renderer=NVIDIA GeForce RTX 4090/PCIe/SSE2 host=PC";
        assert_eq!(
            scrub_pii(pc_input, &pc_ctx),
            "renderer=NVIDIA GeForce RTX 4090/PCIe/SSE2 host=<REDACTED>"
        );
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
        let path = temp_path("basic.log");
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
    fn logger_falls_back_when_primary_destination_cannot_be_opened() {
        let denied_dir = temp_path("denied-primary");
        fs::create_dir_all(&denied_dir).expect("create blocking dir");
        let fallback_dir = temp_path("fallback-dir");
        let fallback_log = fallback_dir.join("rtzwift.log");

        let logger = Logger::new_for_candidates(
            vec![(denied_dir.clone(), false), (fallback_log.clone(), true)],
            LogLevel::Info,
            ScrubContext::default(),
        );
        logger.log(LogLevel::Info, "fallback write succeeded");
        logger.shutdown();

        let contents = fs::read_to_string(&fallback_log).expect("fallback log must exist");
        let _ = fs::remove_dir_all(&denied_dir);
        let _ = fs::remove_dir_all(&fallback_dir);

        assert!(contents.contains("fallback write succeeded"));
    }

    #[test]
    fn logger_marks_sink_dead_when_all_candidates_fail() {
        let denied_a = temp_path("denied-a");
        let denied_b = temp_path("denied-b");
        fs::create_dir_all(&denied_a).expect("create dir a");
        fs::create_dir_all(&denied_b).expect("create dir b");

        let mut logger = Logger::new_for_candidates(
            vec![(denied_a.clone(), false), (denied_b.clone(), false)],
            LogLevel::Info,
            ScrubContext::default(),
        );
        if let Some(handle) = logger.worker.take() {
            handle.join().expect("worker exits promptly");
        }
        assert!(!logger.is_sink_alive());

        // Subsequent calls must return immediately without incrementing dropped.
        logger.log(LogLevel::Info, "should not be queued");
        assert_eq!(logger.dropped_count(), 0);
        logger.shutdown();

        let _ = fs::remove_dir_all(&denied_a);
        let _ = fs::remove_dir_all(&denied_b);
    }

    #[test]
    fn logger_drops_when_channel_is_full_without_blocking() {
        let (tx, _rx) = mpsc::sync_channel::<String>(2);
        let logger = Logger {
            tx: Some(tx),
            level: LogLevel::Info,
            start: Instant::now(),
            dropped: AtomicU64::new(0),
            sink_alive: Arc::new(AtomicBool::new(true)),
            scrub: ScrubContext::default(),
            worker: None,
        };

        for i in 0..10 {
            logger.log(LogLevel::Info, &format!("msg {i}"));
        }
        assert_eq!(logger.dropped_count(), 8);
    }
}
