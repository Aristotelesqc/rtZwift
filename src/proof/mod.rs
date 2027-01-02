//! Proof passes at the pre-HUD boundary (ADR 0003).
//!
//! `proof_pass` and `boundary` in `config.toml` are both off by default, and no
//! boundary exists for Zwift yet: only the OpenGL test host marks one. This
//! module joins the parts and keeps the counts; they know nothing of each other:
//!
//! - [`boundary`]: where a pass may draw, and when that place can be trusted;
//! - [`checks`]: every reason not to draw;
//! - [`guard`]: the host's OpenGL state, saved and restored;
//! - [`pass`]: the copy and the draw.

pub mod boundary;
pub mod checks;
mod faults;
pub mod gl;
pub mod guard;
#[cfg(test)]
mod mock;
pub mod pass;

use std::fmt::Write as _;
use std::time::Duration;

use crate::config::{Boundary, Config, ProofPass};
use boundary::{BoundaryPredicate, Qualifier, TestMarker, LOSS_WINDOW, MAX_LOSSES};
use checks::Reason;
use pass::{Costs, Durations};

/// The predicate that `boundary` names, if any.
pub fn predicate(boundary: Boundary) -> Option<&'static dyn BoundaryPredicate> {
    match boundary {
        Boundary::None => None,
        Boundary::TestMarker => Some(&TestMarker),
    }
}

/// Whether anything could ever be drawn with this configuration.
pub fn is_selected(config: &Config) -> bool {
    config.enabled && config.proof_pass != ProofPass::Off && config.boundary != Boundary::None
}

/// What happened since the launch.
#[derive(Debug)]
pub struct Engine {
    pub qualifier: Qualifier,
    pub drawn: u64,
    /// Candidates that were checked but not drawn, because not qualified yet.
    pub rehearsed: u64,
    pub skipped: [u64; Reason::ALL.len()],
    pub costs: Costs,
    off_logged: bool,
}

impl Engine {
    pub const fn new() -> Self {
        const NO_TIME: Durations = Durations {
            count: 0,
            total: Duration::ZERO,
            max: Duration::ZERO,
        };
        Self {
            qualifier: Qualifier::new(),
            drawn: 0,
            rehearsed: 0,
            skipped: [0; Reason::ALL.len()],
            costs: Costs {
                checks: NO_TIME,
                guard: NO_TIME,
                gpu: NO_TIME,
                gpu_missed: 0,
                inside_host_timer: 0,
            },
            off_logged: false,
        }
    }

    pub fn count_skip(&mut self, reason: Reason) {
        self.skipped[reason as usize] += 1;
    }

    /// The line that says why nothing will be drawn any more, once.
    pub fn take_off_message(&mut self) -> Option<String> {
        if !self.qualifier.is_off() || self.off_logged {
            return None;
        }
        self.off_logged = true;
        Some(format!(
            "proof pass stopped until the next launch: the boundary was lost {MAX_LOSSES} times within {} s",
            LOSS_WINDOW.as_secs()
        ))
    }

    /// One line with every count. It holds no text from the host.
    pub fn summary(&self, pass: ProofPass) -> String {
        let mut text = format!(
            "proof pass {}: drawn={} rehearsed={} losses={} duplicates={}",
            pass.name(),
            self.drawn,
            self.rehearsed,
            self.qualifier.losses,
            self.qualifier.duplicates
        );
        for &reason in Reason::ALL {
            let count = self.skipped[reason as usize];
            if count > 0 {
                let _ = write!(text, " skipped[{}]={count}", reason.text());
            }
        }
        for (name, durations) in [
            ("checks_cpu_us", self.costs.checks),
            ("guard_cpu_us", self.costs.guard),
            ("pass_gpu_us", self.costs.gpu),
        ] {
            if durations.count > 0 {
                let _ = write!(
                    text,
                    " {name}=mean:{:.1},max:{:.1},n:{}",
                    durations.total.as_secs_f64() * 1e6 / f64::from(durations.count),
                    durations.max.as_secs_f64() * 1e6,
                    durations.count
                );
            }
        }
        for (name, count) in [
            ("pass_gpu_missed", self.costs.gpu_missed),
            ("inside_host_timer", self.costs.inside_host_timer),
        ] {
            if count > 0 {
                let _ = write!(text, " {name}={count}");
            }
        }
        text
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
mod platform {
    use core::ffi::CStr;
    use core::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use super::boundary::{BoundaryEvent, Candidate, DebugLabel, Decision, Pair};
    use super::checks::{ConditionalRender, Reason, Skip};
    use super::pass::Request;
    use super::{is_selected, predicate, Engine};
    use crate::config::{global_config, LogLevel};
    use crate::exports::IDX_GL_GET_STRING;
    use crate::gl_dispatch::{self, ModernGlTable};
    use crate::{hooks, logging, system_gl};

    static ENGINE: Mutex<Engine> = Mutex::new(Engine::new());
    /// Copy of `!Qualifier::is_idle()`. While it is false, the end of a frame
    /// takes no lock.
    static FOLLOWING: AtomicBool = AtomicBool::new(false);
    /// A conditional rendering call was compiled into a display list. Contexts
    /// can share lists, so this holds for all of them, until the process ends.
    static CONDITIONAL_RENDER_UNKNOWN: AtomicBool = AtomicBool::new(false);
    static ACTIVATED: AtomicBool = AtomicBool::new(false);

    /// Turns the proof work on if the configuration asks for it. The host cannot
    /// reach a hook that matters here without `wglGetProcAddress`, which calls
    /// this.
    pub fn activate() {
        if ACTIVATED.load(Ordering::Relaxed) || ACTIVATED.swap(true, Ordering::Relaxed) {
            return;
        }
        let config = &global_config().config;
        if is_selected(config) {
            hooks::set_proof_mask();
            log(
                LogLevel::Info,
                &format!(
                    "proof pass {} selected, boundary {}",
                    config.proof_pass.name(),
                    config.boundary.name()
                ),
            );
        }
    }

    fn log(level: LogLevel, text: &str) {
        logging::log(level, text);
    }

    fn now() -> Duration {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }

    /// Runs `change` on the engine, then logs what it asks for.
    fn with_engine<T>(change: impl FnOnce(&mut Engine) -> T) -> Option<T> {
        let mut engine = ENGINE.lock().ok()?;
        let result = change(&mut engine);
        FOLLOWING.store(!engine.qualifier.is_idle(), Ordering::Relaxed);
        let message = engine.take_off_message();
        drop(engine);
        if let Some(message) = message {
            log(LogLevel::Warn, &message);
        }
        Some(result)
    }

    /// Before `glPushDebugGroup` is forwarded.
    ///
    /// # Safety
    /// The arguments are those of a valid `glPushDebugGroup` call.
    pub unsafe fn on_debug_group(length: i32, message: *const u8) {
        let Some(predicate) = predicate(global_config().config.boundary) else {
            return;
        };
        let event = BoundaryEvent::DebugGroup(DebugLabel::new(length, message));
        if let Some(candidate) = predicate.observe(event) {
            on_candidate(candidate);
        }
    }

    unsafe fn on_candidate(candidate: Candidate) {
        let Some(pair) = current_pair() else {
            return;
        };
        let Some((known, table)) = gl_dispatch::current_table(|| pair.hglrc) else {
            return;
        };
        if known != pair.hglrc {
            // The host changed context by a way that no hook sees. The objects
            // and the conditional rendering state of `table` are of another one.
            gl_dispatch::refresh_current_context();
            with_engine(|engine| {
                engine.count_skip(Reason::OtherPair);
                engine.qualifier.on_skip(now());
            });
            if let Some((_, table)) = gl_dispatch::current_table(|| pair.hglrc) {
                let reason = Reason::OtherPair;
                log_first(&table, Skip { reason, detail: 0 });
            }
            return;
        }
        let decision = with_engine(|engine| engine.qualifier.on_candidate(pair, now()));
        let draw = match decision {
            None | Some(Decision::Ignore) => return,
            Some(Decision::OtherPair) => {
                let skip = Skip {
                    reason: Reason::OtherPair,
                    detail: 0,
                };
                with_engine(|engine| engine.count_skip(skip.reason));
                log_first(&table, skip);
                return;
            }
            Some(Decision::Rehearse) => false,
            Some(Decision::Draw) => true,
        };

        let request = Request {
            pass: global_config().config.proof_pass,
            draw,
            target: candidate.target,
            conditional: ConditionalRender {
                active: table.conditional_render_active.load(Ordering::Acquire),
                unknown: CONDITIONAL_RENDER_UNKNOWN.load(Ordering::Acquire),
            },
            resolve: &resolve,
            version_text: &version_text,
            log_problem: &|problem| log(LogLevel::Error, &format!("proof pass: {problem}")),
        };
        // No engine lock while OpenGL runs: another thread may be presenting.
        let Some(mut costs) = with_engine(|engine| engine.costs) else {
            return;
        };
        let result = match table.pass.lock() {
            Ok(mut pass) => pass.run(&request, &mut costs),
            Err(_) => return,
        };
        let first_drawn = with_engine(|engine| {
            engine.costs = costs;
            match result {
                Ok(_) if draw => engine.drawn += 1,
                Ok(_) => engine.rehearsed += 1,
                Err(skip) => {
                    engine.count_skip(skip.reason);
                    engine.qualifier.on_skip(now());
                }
            }
            engine.drawn == 1
        });
        match result {
            Ok(scene) if draw && first_drawn == Some(true) => log(
                LogLevel::Info,
                &format!(
                    "proof pass {} drawn for the first time: {}x{} samples={} copy_format={:#x}",
                    request.pass.name(),
                    scene.size.width,
                    scene.size.height,
                    scene.samples,
                    scene.copy_format
                ),
            ),
            Ok(_) => {}
            Err(skip) => log_first(&table, skip),
        }
    }

    fn log_first(table: &ModernGlTable, skip: Skip) {
        let first = table
            .pass
            .lock()
            .is_ok_and(|mut pass| pass.is_first(skip.reason));
        if first {
            let Skip { reason, detail } = skip;
            log(
                LogLevel::Info,
                &format!(
                    "proof pass skipped: {} (detail {detail:#x}); only counted from now on",
                    reason.text()
                ),
            );
        }
    }

    fn current_pair() -> Option<Pair> {
        hooks::current_present_scope().map(|scope| Pair {
            hglrc: scope.hglrc,
            hwnd: scope.hwnd,
        })
    }

    /// The driver's own address of a function. It leaves no trace in the dispatch
    /// table, which reports the calls of the host.
    fn resolve(name: &CStr) -> usize {
        system_gl::find_system_export(name).unwrap_or_else(|| gl_dispatch::real_proc_address(name))
    }

    fn version_text() -> String {
        type GetString = unsafe extern "system" fn(u32) -> *const u8;
        let Some(address) = system_gl::try_resolve_probe_export_ptr(IDX_GL_GET_STRING) else {
            return String::new();
        };
        unsafe {
            let get_string: GetString = core::mem::transmute(address.as_ptr());
            let text = get_string(super::gl::VERSION);
            if text.is_null() {
                return String::new();
            }
            CStr::from_ptr(text.cast()).to_string_lossy().into_owned()
        }
    }

    /// After a successful present. `summary` asks for the counts in the log.
    pub fn on_present(pair: Pair, summary: bool) {
        if FOLLOWING.load(Ordering::Relaxed) {
            with_engine(|engine| engine.qualifier.on_present(pair, now()));
        }
        if summary {
            let pass = global_config().config.proof_pass;
            if let Some(text) = with_engine(|engine| engine.summary(pass)) {
                log(LogLevel::Info, &text);
            }
        }
    }

    pub fn on_context_deleted(hglrc: usize) {
        if FOLLOWING.load(Ordering::Relaxed) {
            with_engine(|engine| engine.qualifier.on_context_deleted(hglrc, now()));
        }
    }

    /// Nothing can be learned about conditional rendering any more.
    pub fn is_conditional_render_unknown() -> bool {
        CONDITIONAL_RENDER_UNKNOWN.load(Ordering::Relaxed)
    }

    /// A begin or end of conditional rendering arrived while a display list was
    /// being compiled: from now on, nobody can know whether it is active.
    pub fn conditional_render_was_compiled() {
        CONDITIONAL_RENDER_UNKNOWN.store(true, Ordering::Release);
    }
}

#[cfg(windows)]
pub use platform::{
    activate, conditional_render_was_compiled, is_conditional_render_unknown, on_context_deleted,
    on_debug_group, on_present,
};

#[cfg(test)]
mod tests {
    use super::*;
    use boundary::Pair;

    fn config(text: &str) -> Config {
        crate::config::parse_config_str(text).config
    }

    #[test]
    fn nothing_is_selected_unless_all_three_settings_ask_for_it() {
        let on = "enabled = true\nproof_pass = \"tint\"\nboundary = \"test_marker\"\n";
        assert!(is_selected(&config(on)));
        for (from, to) in [
            ("enabled = true", "enabled = false"),
            ("\"tint\"", "\"off\""),
            ("\"tint\"", "\"blur\""),
            ("\"test_marker\"", "\"none\""),
            ("\"test_marker\"", "\"zwift\""),
        ] {
            assert!(!is_selected(&config(&on.replace(from, to))), "{to}");
        }
        assert!(!is_selected(&config("enabled = true\n")));
        assert!(!is_selected(&Config::default()));
    }

    #[test]
    fn only_a_selected_boundary_has_a_predicate() {
        assert!(predicate(Boundary::None).is_none());
        assert!(predicate(Boundary::TestMarker).is_some());
    }

    #[test]
    fn the_summary_names_only_what_happened() {
        let mut engine = Engine::new();
        assert_eq!(
            engine.summary(ProofPass::Identity),
            "proof pass identity: drawn=0 rehearsed=0 losses=0 duplicates=0"
        );
        engine.drawn = 2;
        engine.count_skip(Reason::Format);
        engine.count_skip(Reason::Format);
        engine.costs.inside_host_timer = 1;
        engine.costs.gpu = Durations {
            count: 2,
            total: Duration::from_micros(30),
            max: Duration::from_micros(20),
        };
        assert_eq!(
            engine.summary(ProofPass::Tint),
            "proof pass tint: drawn=2 rehearsed=0 losses=0 duplicates=0 \
             skipped[unsupported-format]=2 pass_gpu_us=mean:15.0,max:20.0,n:2 inside_host_timer=1"
        );
    }

    #[test]
    fn the_stop_is_reported_once() {
        let mut engine = Engine::new();
        let pair = Pair { hglrc: 1, hwnd: 1 };
        let mut messages = 0;
        for _ in 0..200 {
            // Always one candidate, except each time it has just qualified.
            if engine.qualifier.on_candidate(pair, Duration::ZERO) == boundary::Decision::Draw {
                engine.qualifier.on_skip(Duration::ZERO);
            }
            engine.qualifier.on_present(pair, Duration::ZERO);
            messages += u32::from(engine.take_off_message().is_some());
        }
        assert!(engine.qualifier.is_off());
        assert_eq!(messages, 1);
    }
}
