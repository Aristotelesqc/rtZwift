//! Off-thread privacy-safe writer for completed binary frame traces.
//!
//! In `Finalizing`, the tracer hands a complete [`CompletedTrace`] bundle in a
//! single bounded-channel message to a dedicated writer thread. All formatting
//! and [`crate::logging::scrub_pii`] scrubbing happen off the render thread,
//! independent of the 256-line `rtzwift.log` queue.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::thread;
#[cfg(test)]
use std::thread::JoinHandle;

use crate::logging::{log_candidates, scrub_pii, ScrubContext};
use crate::tracer::{CaptureId, CompletedTrace, MAX_PENDING_TIMESTAMP_AGE};

const TRACE_CHANNEL_CAPACITY: usize = 8;
const MAX_TRACES_PER_FRAME_NUMBER: u32 = 1000;
/// Later captures after which a trace stops waiting for its timing. The tracer
/// gives up on a query after this many swaps, and a capture takes at least one.
const MAX_CAPTURES_AWAITING_TIMING: u64 = MAX_PENDING_TIMESTAMP_AGE as u64;

/// Lightweight deferred GPU timestamp record appended to an existing frame trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeferredTimingRecord {
    pub capture: CaptureId,
    pub duration_ns: Option<u64>,
    pub status: &'static str,
}

enum TraceMessage {
    Full(Box<CompletedTrace>),
    DeferredTiming(DeferredTimingRecord),
}

fn trace_dirs(dll_dir: Option<PathBuf>) -> Vec<(PathBuf, bool)> {
    log_candidates(dll_dir)
        .into_iter()
        .map(|(log, create)| (log.parent().map(PathBuf::from).unwrap_or_default(), create))
        .collect()
}

/// Creates a new trace file and never reopens an existing one, so an earlier
/// launch keeps its traces: `-f300.txt`, then `-f300-2.txt`, `-f300-3.txt`.
fn create_trace_file(dirs: &[(PathBuf, bool)], frame: u64) -> Option<(File, PathBuf)> {
    for (dir, create) in dirs {
        if *create && fs::create_dir_all(dir).is_err() {
            continue;
        }
        for n in 1..=MAX_TRACES_PER_FRAME_NUMBER {
            let name = if n == 1 {
                format!("rtzwift-frame-trace-f{frame}.txt")
            } else {
                format!("rtzwift-frame-trace-f{frame}-{n}.txt")
            };
            let path = dir.join(name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Some((file, path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                // Not writable (for example under Program Files): next directory.
                Err(_) => break,
            }
        }
    }
    None
}

fn write_trace(out: impl Write, text: &str) -> io::Result<()> {
    let mut out = BufWriter::new(out);
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Trace files that may still receive a deferred timing, by capture number.
#[derive(Default)]
struct AwaitingTiming(HashMap<u64, PathBuf>);

impl AwaitingTiming {
    /// Registers a complete trace file; a failed write gets no timing line.
    fn register(&mut self, number: u64, path: PathBuf, written: io::Result<()>) {
        if written.is_err() {
            return;
        }
        // Some traces never get a deferred timing (it was already in the trace,
        // or the queue was full), so old entries have to expire.
        self.0
            .retain(|&n, _| n.saturating_add(MAX_CAPTURES_AWAITING_TIMING) > number);
        self.0.insert(number, path);
    }

    /// Each capture has a single timing span, so its entry is done after one use.
    fn take(&mut self, number: u64) -> Option<PathBuf> {
        self.0.remove(&number)
    }
}

fn append_deferred_timing(
    awaiting: &mut AwaitingTiming,
    rec: &DeferredTimingRecord,
    scrub: &ScrubContext,
) {
    // No file: the capture was aborted, not written or expired. Never guess a
    // name from the frame number, which could belong to an earlier launch.
    let Some(path) = awaiting.take(rec.capture.number) else {
        return;
    };
    let line = scrub_pii(
        &format!(
            "\n[deferred_timing] frame={} last_duration_ns={:?} status={} scope=capture_frame_includes_readbacks\n",
            rec.capture.frame, rec.duration_ns, rec.status
        ),
        scrub,
    );
    if let Ok(mut file) = OpenOptions::new().append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Formats a completed binary frame trace into PII-scrubbed text lines.
pub fn format_trace(trace: &CompletedTrace, scrub: &ScrubContext) -> String {
    let mut out = String::with_capacity(trace.events.len() * 80 + 2048);

    let _ = writeln!(
        out,
        "# rtZwift frame trace v{} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("RTZ_GIT_SHA")
    );
    let _ = writeln!(
        out,
        "frame={} hglrc={:#x} hwnd={:#x} window={}x{} truncated={} dropped_count={} dropped_seq={:?}",
        trace.capture.frame,
        trace.hglrc,
        trace.hwnd,
        trace.window_width,
        trace.window_height,
        trace.truncated,
        trace.dropped_count,
        trace.dropped_seq_range
    );
    let _ = writeln!(
        out,
        "gpu_timestamp_timing completed_samples={} missed_samples={} last_duration_ns={:?} query_buffer_gated={} scope=capture_frame_includes_readbacks",
        trace.timing.completed_samples,
        trace.timing.missed_samples,
        trace.timing.last_duration_ns,
        trace.timing.query_buffer_object_supported
    );

    if let Some(snap) = &trace.initial_snapshot {
        let _ = writeln!(
            out,
            "\n[initial_snapshot] draw_fbo={} read_fbo={} viewport=({},{},{}x{}) scissor=({},{},{}x{}) scissor_test={} depth_test={} depth_mask={} depth_func={:#x} depth_range=({},{}) clear_depth={} stencil_test={} blend={} srgb={} polygon_mode={:#x} program={} vao={} clip_origin={:#x} clip_depth={:#x}",
            snap.draw_fbo,
            snap.read_fbo,
            snap.viewport[0],
            snap.viewport[1],
            snap.viewport[2],
            snap.viewport[3],
            snap.scissor[0],
            snap.scissor[1],
            snap.scissor[2],
            snap.scissor[3],
            snap.scissor_test,
            snap.depth_test,
            snap.depth_mask,
            snap.depth_func,
            snap.depth_range[0],
            snap.depth_range[1],
            snap.clear_depth,
            snap.stencil_test,
            snap.blend,
            snap.framebuffer_srgb,
            snap.polygon_mode,
            snap.program,
            snap.vao,
            snap.clip_origin,
            snap.clip_depth_mode
        );
    }

    let _ = writeln!(out, "\n[events] count={}", trace.events.len());
    for ev in &trace.events {
        let _ = writeln!(
            out,
            "seq={} count={} {:?}",
            ev.seq, ev.repeat_count, ev.kind
        );
    }

    let _ = writeln!(
        out,
        "\n[target_samples] count={} skipped={}",
        trace.samples.len(),
        trace.skipped_samples
    );
    for sample in &trace.samples {
        let _ = writeln!(
            out,
            "seq={} reason={:?} fbo={} size={}x{} sample_buffers={} samples={} srgb_enabled={} color_encoding={:#x} color_att={:?} depth_att={:?} color_stats={:?} depth_stats={:?} note={}",
            sample.seq,
            sample.reason,
            sample.fbo,
            sample.width,
            sample.height,
            sample.sample_buffers,
            sample.samples,
            sample.framebuffer_srgb,
            sample.color_encoding,
            sample.color_attachment,
            sample.depth_attachment,
            sample.color_stats,
            sample.depth_stats,
            sample.note.unwrap_or("none")
        );
    }

    let _ = writeln!(
        out,
        "\n[program_introspection] count={}",
        trace.programs.len()
    );
    for prog in &trace.programs {
        let _ = writeln!(
            out,
            "program={} uniform_count={} candidates={:?} uniform_block_count={} uniform_blocks={:?}",
            prog.program,
            prog.uniform_count,
            prog.candidates,
            prog.uniform_block_count,
            prog.uniform_blocks
        );
    }

    let _ = writeln!(
        out,
        "\n[coverage] unhooked_gl11_count={} unwrapped_wgl_proc_count={}",
        trace.coverage.unhooked_gl11.len(),
        trace.coverage.unwrapped_wgl_procs.len()
    );
    for name in &trace.coverage.unhooked_gl11 {
        let _ = writeln!(out, "unhooked_gl11={name}");
    }
    for name in &trace.coverage.unwrapped_wgl_procs {
        let _ = writeln!(out, "unwrapped_wgl_proc={name}");
    }

    scrub_pii(&out, scrub)
}

/// Dedicated background writer for completed binary frame traces.
pub struct TraceWriter {
    tx: Option<SyncSender<TraceMessage>>,
    alive: Arc<AtomicBool>,
    #[cfg(test)]
    worker: Option<JoinHandle<()>>,
}

impl TraceWriter {
    /// Creates a trace writer using the same directory fallbacks as the log.
    pub fn new_with_dirs(dll_dir: Option<PathBuf>, scrub: ScrubContext) -> Self {
        Self::spawn(trace_dirs(dll_dir), scrub)
    }

    /// Creates a writer writing directly to `out_dir` (for tests).
    #[cfg(test)]
    pub fn new_for_dir(out_dir: PathBuf, scrub: ScrubContext) -> Self {
        Self::spawn(vec![(out_dir, false)], scrub)
    }

    fn spawn(dirs: Vec<(PathBuf, bool)>, scrub: ScrubContext) -> Self {
        let (tx, rx) = mpsc::sync_channel::<TraceMessage>(TRACE_CHANNEL_CAPACITY);
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);

        let worker = thread::Builder::new()
            .name("rtzwift-trace".to_owned())
            .spawn(move || {
                let mut awaiting = AwaitingTiming::default();
                while let Ok(msg) = rx.recv() {
                    match msg {
                        TraceMessage::Full(trace) => {
                            let Some((file, path)) = create_trace_file(&dirs, trace.capture.frame)
                            else {
                                continue;
                            };
                            let written = write_trace(file, &format_trace(&trace, &scrub));
                            awaiting.register(trace.capture.number, path, written);
                        }
                        TraceMessage::DeferredTiming(rec) => {
                            append_deferred_timing(&mut awaiting, &rec, &scrub);
                        }
                    }
                }
                worker_alive.store(false, Ordering::Release);
            })
            .ok();

        let worker_ok = worker.is_some();
        if !worker_ok {
            alive.store(false, Ordering::Release);
        }

        Self {
            tx: worker_ok.then_some(tx),
            alive,
            #[cfg(test)]
            worker,
        }
    }

    fn send(&self, msg: TraceMessage) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let Some(tx) = &self.tx else {
            return false;
        };
        match tx.try_send(msg) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => false,
            Err(TrySendError::Disconnected(_)) => {
                self.alive.store(false, Ordering::Release);
                false
            }
        }
    }

    /// Queues a completed trace in one non-blocking message.
    pub fn submit(&self, trace: CompletedTrace) -> bool {
        self.send(TraceMessage::Full(Box::new(trace)))
    }

    /// Queues a deferred GPU timing record to append to its frame trace file.
    pub fn submit_deferred_timing(&self, rec: DeferredTimingRecord) -> bool {
        self.send(TraceMessage::DeferredTiming(rec))
    }

    /// Flushes remaining queued traces and joins the worker thread (for tests).
    #[cfg(test)]
    pub fn shutdown(mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

static GLOBAL_TRACE_WRITER: OnceLock<Option<TraceWriter>> = OnceLock::new();

fn global_writer() -> &'static Option<TraceWriter> {
    GLOBAL_TRACE_WRITER.get_or_init(|| {
        if !crate::system_gl::pin_self_module() {
            return None;
        }
        Some(TraceWriter::new_with_dirs(
            crate::system_gl::dll_directory(),
            ScrubContext::from_env(),
        ))
    })
}

/// Submits a completed binary frame trace to the dedicated background writer.
pub fn submit_trace(trace: CompletedTrace) -> bool {
    match global_writer() {
        Some(w) => w.submit(trace),
        None => false,
    }
}

/// Submits a deferred GPU timing record for appending to its frame trace file.
pub fn submit_deferred_timing(rec: DeferredTimingRecord) -> bool {
    match global_writer() {
        Some(w) => w.submit_deferred_timing(rec),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracer::{CoverageReport, EventKind, TimestampSummary, TraceEvent};
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn trace_writer_writes_scrubbed_dedicated_file() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rtzwift-trace-writer-{nonce}"));
        fs::create_dir_all(&dir).expect("create temp dir");

        let scrub = ScrubContext {
            username: Some("AliceRider".to_owned()),
            user_profile: Some(r"C:\Users\AliceRider".to_owned()),
            computer_name: Some("TESTBOX".to_owned()),
            user_domain: None,
        };

        let trace = CompletedTrace {
            capture: CaptureId {
                number: 1,
                frame: 7,
            },
            hglrc: 0x1000,
            hwnd: 0x2000,
            window_width: 1920,
            window_height: 1080,
            truncated: false,
            dropped_count: 0,
            dropped_seq_range: None,
            initial_snapshot: None,
            events: vec![
                TraceEvent {
                    seq: 1,
                    repeat_count: 3,
                    kind: EventKind::DrawArrays {
                        mode: 4,
                        first: 0,
                        count: 6,
                    },
                },
                TraceEvent {
                    seq: 2,
                    repeat_count: 1,
                    kind: EventKind::DebugGroup {
                        push: true,
                        label_id: Some(2),
                    },
                },
            ],
            samples: Vec::new(),
            skipped_samples: 2,
            programs: vec![crate::tracer::ProgramInfo {
                program: 42,
                uniform_count: 2,
                candidates: vec![r"uPath=C:\Users\AliceRider\secret".to_owned()],
                uniform_block_count: 1,
                uniform_blocks: vec!["SceneUniforms".to_owned()],
            }],
            timing: TimestampSummary {
                completed_samples: 3,
                missed_samples: 1,
                last_duration_ns: Some(250_000),
                query_buffer_object_supported: true,
            },
            coverage: CoverageReport {
                unhooked_gl11: vec!["glFogf".to_owned()],
                unwrapped_wgl_procs: vec!["glCustomExt".to_owned()],
            },
        };

        let writer = TraceWriter::new_for_dir(dir.clone(), scrub);
        assert!(writer.submit(trace));
        assert!(writer.submit_deferred_timing(DeferredTimingRecord {
            capture: CaptureId {
                number: 1,
                frame: 7,
            },
            duration_ns: Some(432_100),
            status: "ready",
        }));
        writer.shutdown();

        let path = dir.join("rtzwift-frame-trace-f7.txt");
        let text = fs::read_to_string(&path).expect("trace file must exist");
        let _ = fs::remove_dir_all(&dir);

        assert!(text.contains("frame=7"));
        assert!(text.contains("completed_samples=3 missed_samples=1"));
        assert!(text.contains("scope=capture_frame_includes_readbacks"));
        assert!(text.contains("[target_samples] count=0 skipped=2"));
        assert!(text.contains("DebugGroup { push: true, label_id: Some(2) }"));
        assert!(text.contains("uniform_block_count=1 uniform_blocks=[\"SceneUniforms\"]"));
        assert!(text.contains(
            "[deferred_timing] frame=7 last_duration_ns=Some(432100) status=ready scope=capture_frame_includes_readbacks"
        ));
        assert!(text.contains("unhooked_gl11=glFogf"));
        assert!(text.contains("unwrapped_wgl_proc=glCustomExt"));
        assert!(!text.contains("AliceRider"));
        assert!(text.contains("<USER_PATH>"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rtzwift-{tag}-{nonce}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// `window_width` marks each trace so tests can tell the files apart.
    fn blank_trace(capture: CaptureId, window_width: i32) -> CompletedTrace {
        CompletedTrace {
            capture,
            hglrc: 0x1000,
            hwnd: 0x2000,
            window_width,
            window_height: 1,
            truncated: false,
            dropped_count: 0,
            dropped_seq_range: None,
            initial_snapshot: None,
            events: Vec::new(),
            samples: Vec::new(),
            skipped_samples: 0,
            programs: Vec::new(),
            timing: TimestampSummary::default(),
            coverage: CoverageReport::default(),
        }
    }

    fn timing(capture: CaptureId, ns: u64) -> DeferredTimingRecord {
        DeferredTimingRecord {
            capture,
            duration_ns: Some(ns),
            status: "ready",
        }
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    const FIRST: CaptureId = CaptureId {
        number: 1,
        frame: 300,
    };
    const SECOND: CaptureId = CaptureId {
        number: 2,
        frame: 300,
    };

    #[test]
    fn second_launch_keeps_first_trace() {
        let dir = temp_dir("two-launches");
        for marker in [1111, 2222] {
            let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
            assert!(writer.submit(blank_trace(FIRST, marker)));
            writer.shutdown();
        }
        let first = read(&dir, "rtzwift-frame-trace-f300.txt");
        let second = read(&dir, "rtzwift-frame-trace-f300-2.txt");
        let _ = fs::remove_dir_all(&dir);
        assert!(first.contains("window=1111x1"));
        assert!(second.contains("window=2222x1"));
    }

    #[test]
    fn recreated_context_keeps_both_traces_and_routes_timings() {
        let dir = temp_dir("recreated-context");
        let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
        assert!(writer.submit(blank_trace(FIRST, 1111)));
        assert!(writer.submit(blank_trace(SECOND, 2222)));
        assert!(writer.submit_deferred_timing(timing(FIRST, 10)));
        assert!(writer.submit_deferred_timing(timing(SECOND, 20)));
        writer.shutdown();
        let first = read(&dir, "rtzwift-frame-trace-f300.txt");
        let second = read(&dir, "rtzwift-frame-trace-f300-2.txt");
        let _ = fs::remove_dir_all(&dir);
        assert!(first.contains("window=1111x1") && first.contains("last_duration_ns=Some(10)"));
        assert!(second.contains("window=2222x1") && second.contains("last_duration_ns=Some(20)"));
        assert!(!first.contains("last_duration_ns=Some(20)"));
    }

    #[test]
    fn timing_without_a_trace_leaves_older_files_alone() {
        let dir = temp_dir("orphan-timing");
        let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
        assert!(writer.submit(blank_trace(FIRST, 1111)));
        writer.shutdown();
        let before = read(&dir, "rtzwift-frame-trace-f300.txt");

        // Next launch: its capture 1 was aborted, only the timing record arrives.
        let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
        assert!(writer.submit_deferred_timing(timing(FIRST, 10)));
        writer.shutdown();
        let after = read(&dir, "rtzwift-frame-trace-f300.txt");
        let files = fs::read_dir(&dir).expect("read dir").count();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(before, after);
        assert_eq!(files, 1);
    }

    #[test]
    fn unusable_directory_falls_back_to_the_next_one() {
        let dir = temp_dir("fallback");
        let missing = dir.join("missing");
        let (_, path) = create_trace_file(&[(missing, false), (dir.clone(), false)], 300)
            .expect("second directory is usable");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(path, dir.join("rtzwift-frame-trace-f300.txt"));
    }

    #[test]
    fn a_trace_waits_for_one_timing_only() {
        let dir = temp_dir("one-timing");
        let writer = TraceWriter::new_for_dir(dir.clone(), ScrubContext::default());
        assert!(writer.submit(blank_trace(FIRST, 1111)));
        assert!(writer.submit_deferred_timing(timing(FIRST, 10)));
        assert!(writer.submit_deferred_timing(timing(FIRST, 20)));
        writer.shutdown();
        let text = read(&dir, "rtzwift-frame-trace-f300.txt");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(text.matches("[deferred_timing]").count(), 1);
        assert!(text.contains("last_duration_ns=Some(10)"));
    }

    #[test]
    fn traces_waiting_for_a_timing_stay_bounded() {
        let mut awaiting = AwaitingTiming::default();
        for number in 1..=1000 {
            awaiting.register(number, PathBuf::from(number.to_string()), Ok(()));
        }
        assert_eq!(awaiting.0.len() as u64, MAX_CAPTURES_AWAITING_TIMING);
        assert_eq!(awaiting.take(1), None, "expired");
        let oldest = 1001 - MAX_CAPTURES_AWAITING_TIMING;
        assert_eq!(
            awaiting.take(oldest),
            Some(PathBuf::from(oldest.to_string()))
        );
        assert_eq!(awaiting.take(oldest), None, "already delivered");
    }

    #[test]
    fn failed_write_never_waits_for_a_timing() {
        struct FullDisk;
        impl Write for FullDisk {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        // Small enough to sit in the buffer: only the flush reports the error.
        let written = write_trace(FullDisk, "short trace");
        assert!(written.is_err());
        let mut awaiting = AwaitingTiming::default();
        awaiting.register(1, PathBuf::from("partial"), written);
        assert_eq!(awaiting.take(1), None);
    }
}
