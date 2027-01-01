//! Lightweight, non-blocking file logging with PII and user-path scrubbing.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::config::{global_config, LogLevel};

const LOG_CHANNEL_CAPACITY: usize = 256;
/// Logs of earlier launches kept beside the active one, as `rtzwift.1.log`
/// (newest) to `rtzwift.4.log`. With the active log, this is the default of
/// five files set by ADR 0004 §7.
const KEPT_PREVIOUS_LOGS: u32 = 4;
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

/// Length of the user-folder name at the start of `rest`, the text that follows
/// `<drive>:\Users\`. Also used after the current profile path, where a longer
/// name is another account (`Jane` and `Jane Doe`).
///
/// Folder names may hold spaces, so a space does not end one. When no separator
/// follows, nothing tells the name from the text after it, and the name is
/// taken to run up to a character that Windows forbids in account names.
fn user_folder_len(rest: &str) -> usize {
    rest.find(|c: char| c.is_control() || r#"\/"[]:;|=,+*?<>"#.contains(c))
        .unwrap_or(rest.len())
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
                        let name_start = next_pos + second_sep;
                        let mut end = name_start + user_folder_len(&input[name_start..]);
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
/// `extra_len` returns how many bytes of the text after a match go with it.
fn replace_case_insensitive(
    input: &str,
    needle: &str,
    replacement: &str,
    whole_word: bool,
    extra_len: impl Fn(&str) -> usize,
) -> String {
    if needle.is_empty() {
        return input.to_owned();
    }
    let mut lower_input = input.to_lowercase();
    let mut lower_needle = needle.to_lowercase();
    if lower_input.len() != input.len() {
        // Offsets would not match `input`. ASCII folding never changes them.
        lower_input = input.to_ascii_lowercase();
        lower_needle = needle.to_ascii_lowercase();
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
        start = if skip { end } else { end + extra_len(after) };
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
        out =
            replace_case_insensitive(&out, variant, USER_PATH_PLACEHOLDER, false, user_folder_len);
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
        out = replace_case_insensitive(&out, token, REDACTED_PLACEHOLDER, true, |_| 0);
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

/// An opened log, and whether the previous one could not be moved aside.
struct OpenedLog {
    file: File,
    rename_failed: bool,
}

/// Opens for appending, so a log that stays in place is never erased. On
/// Windows, a log that another process is writing cannot be opened.
fn append_to(path: &Path, create: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create(create);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    options.open(path)
}

/// Moves `path` to `<stem>.1.log`, after shifting the older logs by one. Only
/// drops the oldest when every slot is taken.
fn rotate_previous_logs(path: &Path) -> std::io::Result<()> {
    let slot = |n: u32| path.with_extension(format!("{n}.log"));
    let free = (1..KEPT_PREVIOUS_LOGS)
        .find(|&n| !slot(n).exists())
        .unwrap_or(KEPT_PREVIOUS_LOGS);
    for n in (1..free).rev() {
        fs::rename(slot(n), slot(n + 1))?;
    }
    fs::rename(path, slot(1))
}

/// Opens `path` without losing what an earlier launch wrote there.
fn open_log(path: &Path) -> Option<OpenedLog> {
    open_log_with(path, || {})
}

/// [`open_log`], with a step that tests run just before the rename.
///
/// On Windows, `previous` stays open until the new log exists. No other launch
/// can open the old log for writing meanwhile, so a log in use is never moved.
/// A launch that creates the new log first owns it, and this one then fails
/// here and moves on to the next location.
fn open_log_with(path: &Path, before_rename: impl FnOnce()) -> Option<OpenedLog> {
    let previous = match append_to(path, false) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return append_to(path, true).ok().map(|file| OpenedLog {
                file,
                rename_failed: false,
            });
        }
        Err(_) => return None,
    };
    before_rename();
    let is_empty = previous.metadata().is_ok_and(|m| m.len() == 0);
    let rename_failed = !is_empty && rotate_previous_logs(path).is_err();
    let file = if is_empty || rename_failed {
        previous
    } else {
        append_to(path, true).ok()?
    };
    Some(OpenedLog {
        file,
        rename_failed,
    })
}

fn open_first_writable(candidates: Vec<(PathBuf, bool)>) -> Option<OpenedLog> {
    for (path, create_parent) in candidates {
        if create_parent {
            if let Some(parent) = path.parent() {
                if fs::create_dir_all(parent).is_err() {
                    continue;
                }
            }
        }
        if let Some(log) = open_log(&path) {
            return Some(log);
        }
    }
    None
}

fn format_line(start: Instant, level_tag: &str, text: &str) -> String {
    format!("[{}ms] [{level_tag}] {text}\n", start.elapsed().as_millis())
}

/// Writes queued lines until the channel closes, flushing after each batch.
/// A batch ends when the queue is empty, which is when lost lines are reported.
fn write_lines(
    rx: &Receiver<String>,
    writer: &mut impl Write,
    dropped: &AtomicU64,
    start: Instant,
) {
    let mut reported = 0;
    while let Ok(first) = rx.recv() {
        let _ = writer.write_all(first.as_bytes());
        while let Ok(next) = rx.try_recv() {
            let _ = writer.write_all(next.as_bytes());
        }
        let total = dropped.load(Ordering::Relaxed);
        if total > reported {
            let lost = total - reported;
            let text = format!("{lost} log lines lost (queue full), {total} in total");
            let _ = writer.write_all(format_line(start, "WARN", &text).as_bytes());
            reported = total;
        }
        let _ = writer.flush();
    }
}

/// Non-blocking bounded-channel logger backed by a dedicated writer thread.
pub struct Logger {
    tx: Option<SyncSender<String>>,
    level: LogLevel,
    start: Instant,
    dropped: Arc<AtomicU64>,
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
        let dropped = Arc::new(AtomicU64::new(0));
        let worker_dropped = Arc::clone(&dropped);
        let start = Instant::now();

        let worker = thread::Builder::new()
            .name("rtzwift-log".to_owned())
            .spawn(move || {
                let Some(log) = open_first_writable(candidates) else {
                    worker_alive.store(false, Ordering::Release);
                    return;
                };
                let mut writer = BufWriter::new(log.file);
                if log.rename_failed {
                    let text = "the previous log could not be renamed; appending to it";
                    let _ = writer.write_all(format_line(start, "WARN", text).as_bytes());
                }
                write_lines(&rx, &mut writer, &worker_dropped, start);
            })
            .ok();

        if worker.is_none() {
            sink_alive.store(false, Ordering::Release);
        }

        Self {
            tx: worker.as_ref().map(|_| tx),
            level,
            start,
            dropped,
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

        let scrubbed = scrub_pii(message, &self.scrub);
        let level_tag = match level {
            LogLevel::Off => return,
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
        };
        let line = format_line(self.start, level_tag, &scrubbed);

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
            r"hello from DESKTOP-TESTBOX at C:\Users\AliceRider",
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
            dropped: Arc::new(AtomicU64::new(0)),
            sink_alive: Arc::new(AtomicBool::new(true)),
            scrub: ScrubContext::default(),
            worker: None,
        };

        for i in 0..10 {
            logger.log(LogLevel::Info, &format!("msg {i}"));
        }
        assert_eq!(logger.dropped_count(), 8);
    }

    #[test]
    fn scrubs_spaced_user_folders_of_other_accounts() {
        for (input, expected) in [
            (
                r"open C:\Users\Jane Doe\x.txt failed",
                "open <USER_PATH> failed",
            ),
            (
                "open D:/users/Jane Doe/x.txt failed",
                "open <USER_PATH> failed",
            ),
            (
                r"open C:\\Users\\Jane Doe\\x.txt failed",
                "open <USER_PATH> failed",
            ),
            (r#""C:\Users\Jane O'Neil (old)\x.txt""#, r#""<USER_PATH>""#),
            // Nothing marks the end of the name, so the rest of the line goes.
            (r"home is C:\Users\Jane Doe", "home is <USER_PATH>"),
            ("a C:\\Users\\Jane Doe\nb", "a <USER_PATH>\nb"),
            (r"C:\Users\Jane Doe, D:\x.txt", r"<USER_PATH>, D:\x.txt"),
        ] {
            assert_eq!(scrub_pii(input, &synthetic_ctx()), expected, "{input}");
        }
    }

    #[test]
    fn scrubs_other_accounts_whose_folder_starts_like_the_current_one() {
        let ctx = ScrubContext {
            user_profile: Some(r"C:\Users\Jane".to_owned()),
            ..ScrubContext::default()
        };
        for (input, expected) in [
            (r"C:\Users\Jane\x.txt", r"<USER_PATH>\x.txt"),
            (r"C:\Users\Jane Doe\x.txt", r"<USER_PATH>\x.txt"),
            (r"C:\Users\Janet\x.txt", r"<USER_PATH>\x.txt"),
            (r"C:\Users\Janet", "<USER_PATH>"),
            // End of the path, with no separator after the longer name.
            (r"C:\Users\Jane Doe", "<USER_PATH>"),
            (r"C:\Users\Jane-Old", "<USER_PATH>"),
            (r#""C:\Users\Jane Doe", next"#, r#""<USER_PATH>", next"#),
            ("c:/users/JANE Doe; next", "<USER_PATH>; next"),
            (r"C:\\Users\\jane doe", "<USER_PATH>"),
            // Lowercasing U+0130 changes the length of the line.
            ("\u{130} c:/users/jane Doe", "\u{130} <USER_PATH>"),
            // Ambiguous with a longer name, so the rest of the line goes too.
            (r"from C:\Users\Jane on host", "from <USER_PATH>"),
        ] {
            assert_eq!(scrub_pii(input, &ctx), expected, "{input}");
        }
    }

    fn launch(path: &std::path::Path, message: &str) {
        let logger = Logger::new_for_path(path.to_owned(), LogLevel::Info, ScrubContext::default());
        logger.log(LogLevel::Info, message);
        logger.shutdown();
    }

    fn read_or_empty(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn each_launch_keeps_the_logs_of_the_previous_four() {
        let dir = temp_path("retention");
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("rtzwift.log");
        for run in 1..=6 {
            launch(&path, &format!("run {run}"));
        }

        let active = read_or_empty(path);
        let kept: Vec<String> = (1..=5)
            .map(|n| read_or_empty(dir.join(format!("rtzwift.{n}.log"))))
            .collect();
        let _ = fs::remove_dir_all(&dir);

        assert!(active.contains("run 6") && !active.contains("run 5"));
        for (text, run) in kept.iter().zip(["run 5", "run 4", "run 3", "run 2"]) {
            assert!(text.contains(run), "expected {run}, got {text:?}");
        }
        assert_eq!(kept[4], "", "only four previous logs are kept");
    }

    #[test]
    fn a_log_that_cannot_be_renamed_is_appended_to() {
        let dir = temp_path("rename-blocked");
        let path = dir.join("rtzwift.log");
        // Non-empty directories in every slot make each rename fail.
        for n in 1..=4 {
            fs::create_dir_all(dir.join(format!("rtzwift.{n}.log")).join("x")).expect("block");
        }
        fs::write(&path, "crash evidence\n").expect("seed log");
        launch(&path, "next run");

        let active = read_or_empty(path);
        let _ = fs::remove_dir_all(&dir);
        assert!(active.starts_with("crash evidence\n"), "{active}");
        assert!(active.contains("could not be renamed"), "{active}");
        assert!(active.contains("next run"), "{active}");
    }

    #[cfg(windows)]
    #[test]
    fn a_log_in_use_by_another_process_is_left_alone() {
        let dir = temp_path("in-use");
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("rtzwift.log");
        let other = dir.join("other.log");

        let first = open_log(&path).expect("first writer");
        (&first.file).write_all(b"first\n").expect("write");
        let second = Logger::new_for_candidates(
            vec![(path.clone(), false), (other.clone(), false)],
            LogLevel::Info,
            ScrubContext::default(),
        );
        second.log(LogLevel::Info, "second");
        second.shutdown();
        (&first.file).write_all(b"still first\n").expect("write");
        drop(first);

        let active = read_or_empty(path);
        let fallback = read_or_empty(other);
        let rotated = dir.join("rtzwift.1.log").exists();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(active, "first\nstill first\n");
        assert!(fallback.contains("second"));
        assert!(!rotated);
    }

    #[cfg(windows)]
    #[test]
    fn a_log_being_moved_aside_cannot_be_taken_by_another_launch() {
        let dir = temp_path("rotation-race");
        fs::create_dir_all(&dir).expect("create dir");
        let path = dir.join("rtzwift.log");
        fs::write(&path, "crash evidence\n").expect("seed log");

        let mut second = None;
        let first = open_log_with(&path, || second = open_log(&path));
        let second_opened = second.is_some();
        let kept = read_or_empty(dir.join("rtzwift.1.log"));
        let first_opened = first.is_some();
        drop((first, second));
        let _ = fs::remove_dir_all(&dir);

        assert!(!second_opened, "two launches own the same log");
        assert!(first_opened);
        assert_eq!(kept, "crash evidence\n");
    }

    #[cfg(windows)]
    #[test]
    fn simultaneous_launches_leave_one_owner_and_rotate_once() {
        const LAUNCHES: usize = 8;
        for round in 0..20 {
            let dir = temp_path(&format!("simultaneous-{round}"));
            fs::create_dir_all(&dir).expect("create dir");
            let path = dir.join("rtzwift.log");
            fs::write(&path, "crash evidence\n").expect("seed log");

            let barrier = std::sync::Barrier::new(LAUNCHES);
            let owners: Vec<OpenedLog> = thread::scope(|scope| {
                let launches: Vec<_> = (0..LAUNCHES)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            open_log(&path)
                        })
                    })
                    .collect();
                launches
                    .into_iter()
                    .filter_map(|launch| launch.join().expect("launch"))
                    .collect()
            });
            let count = owners.len();
            for owner in &owners {
                (&owner.file).write_all(b"owner\n").expect("write");
            }
            drop(owners);
            let active = read_or_empty(path);
            let kept = read_or_empty(dir.join("rtzwift.1.log"));
            let rotated_twice = dir.join("rtzwift.2.log").exists();
            let _ = fs::remove_dir_all(&dir);

            assert_eq!(count, 1, "round {round}");
            assert_eq!(active, "owner\n", "round {round}");
            assert_eq!(kept, "crash evidence\n", "round {round}");
            assert!(!rotated_twice, "round {round}");
        }
    }

    #[test]
    fn lost_lines_are_reported_once_the_queue_recovers() {
        let (tx, rx) = mpsc::sync_channel::<String>(2);
        let dropped = Arc::new(AtomicU64::new(0));
        let logger = Logger {
            tx: Some(tx),
            level: LogLevel::Info,
            start: Instant::now(),
            dropped: Arc::clone(&dropped),
            sink_alive: Arc::new(AtomicBool::new(true)),
            scrub: ScrubContext::default(),
            worker: None,
        };
        for i in 0..10 {
            logger.log(LogLevel::Info, &format!("msg {i}"));
        }
        let start = logger.start;
        logger.shutdown();

        let mut out = Vec::new();
        write_lines(&rx, &mut out, &dropped, start);
        let text = String::from_utf8(out).expect("utf-8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[2].ends_with("[WARN] 8 log lines lost (queue full), 8 in total"));
    }
}
