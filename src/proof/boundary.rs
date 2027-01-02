//! Where a pass may draw (ADR 0003 §3): the injectable predicate, and the rules
//! that decide whether its candidate is trusted.
//!
//! Nothing here calls OpenGL or Windows, or knows about Zwift.

use core::time::Duration;

/// A hooked host call, reported before it is forwarded.
///
/// A predicate that needs another hook of ADR 0002 adds it here. `glBegin`,
/// `glCallList` and `glCallLists` must never be added (ADR 0002 §1).
#[derive(Debug, Clone, Copy)]
pub enum BoundaryEvent {
    /// `glPushDebugGroup`.
    DebugGroup(DebugLabel),
}

/// The text of a debug call. It can only be compared, never copied or logged.
#[derive(Debug, Clone, Copy)]
pub struct DebugLabel {
    length: i32,
    text: *const u8,
}

impl DebugLabel {
    /// # Safety
    /// `text` is null, or is valid as the message of a debug call: `length`
    /// bytes, or ending with a NUL if `length` is negative.
    pub unsafe fn new(length: i32, text: *const u8) -> Self {
        Self { length, text }
    }

    /// Reads no further than the first difference.
    fn is(&self, expected: &[u8]) -> bool {
        if self.text.is_null() {
            return false;
        }
        let byte = |index| unsafe { *self.text.add(index) };
        match usize::try_from(self.length) {
            Ok(length) if length != expected.len() => return false,
            Ok(_) => {}
            // `all` stops at a shorter text, because its NUL differs.
            Err(_) => {
                return !expected.contains(&0)
                    && expected.iter().enumerate().all(|(i, &b)| byte(i) == b)
                    && byte(expected.len()) == 0;
            }
        }
        expected.iter().enumerate().all(|(i, &b)| byte(i) == b)
    }
}

/// The image that a pass would change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The only color image of the framebuffer bound for drawing.
    BoundDrawFramebuffer,
}

/// A place where the 3D scene is complete and the HUD is not drawn yet.
#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub target: Target,
    pub trigger: BoundaryEvent,
}

/// Recognizes the boundary from the calls seen so far in the frame.
pub trait BoundaryPredicate: Sync {
    /// Runs on every reported call: no lock, allocation or OpenGL query.
    fn observe(&self, event: BoundaryEvent) -> Option<Candidate>;
}

/// The debug group that the test host opens at its own boundary.
pub const TEST_MARKER: &[u8] = b"rtzwift-test-boundary";

pub struct TestMarker;

impl BoundaryPredicate for TestMarker {
    fn observe(&self, event: BoundaryEvent) -> Option<Candidate> {
        let BoundaryEvent::DebugGroup(label) = event;
        label.is(TEST_MARKER).then_some(Candidate {
            target: Target::BoundDrawFramebuffer,
            trigger: event,
        })
    }
}

/// A context and the window it presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub hglrc: usize,
    pub hwnd: usize,
}

/// Complete frames with one candidate each that are needed at first.
pub const FIRST_QUALIFYING_FRAMES: u32 = 3;
/// Each loss doubles that number, up to this one.
pub const MAX_QUALIFYING_FRAMES: u32 = 192;
/// This many losses within `LOSS_WINDOW` stop injection until the next launch.
pub const MAX_LOSSES: usize = 3;
pub const LOSS_WINDOW: Duration = Duration::from_secs(10);
/// Presents of other pairs, without one from the tracked pair, after which the
/// tracked pair is given up. Same number as the tracer's (ADR 0005).
pub const MAX_FOREIGN_PRESENTS: u32 = 300;

/// What to do with a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing at all.
    Ignore,
    /// Run every check and prepare the programs, but draw nothing.
    Rehearse,
    /// Run every check, then draw.
    Draw,
    /// Another context or window than the tracked pair.
    OtherPair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Counting complete frames with exactly one usable candidate.
    Qualifying {
        streak: u32,
    },
    Qualified,
    /// Until the next launch.
    Off,
}

/// Follows one presenting pair and decides when its candidates are trusted.
#[derive(Debug)]
pub struct Qualifier {
    pair: Option<Pair>,
    foreign_presents: u32,
    state: State,
    required: u32,
    recent_losses: [Option<Duration>; MAX_LOSSES],
    /// Candidates of the current frame.
    candidates: u32,
    /// The current frame cannot count towards qualification.
    spoiled: bool,
    pub losses: u32,
    pub duplicates: u32,
}

impl Default for Qualifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Qualifier {
    pub const fn new() -> Self {
        Self {
            pair: None,
            foreign_presents: 0,
            state: State::Qualifying { streak: 0 },
            required: FIRST_QUALIFYING_FRAMES,
            recent_losses: [None; MAX_LOSSES],
            candidates: 0,
            spoiled: false,
            losses: 0,
            duplicates: 0,
        }
    }

    /// Stopped until the next launch.
    pub fn is_off(&self) -> bool {
        self.state == State::Off
    }

    /// Following nothing, so the end of a frame cannot change anything.
    pub fn is_idle(&self) -> bool {
        self.pair.is_none()
    }

    /// The predicate found a candidate in the current frame of `pair`.
    pub fn on_candidate(&mut self, pair: Pair, now: Duration) -> Decision {
        if self.is_off() {
            return Decision::Ignore;
        }
        match self.pair {
            Some(known) if known != pair => return Decision::OtherPair,
            Some(_) => {}
            None => {
                self.pair = Some(pair);
                self.foreign_presents = 0;
                self.candidates = 0;
                // This frame may have started before it was followed.
                self.spoiled = true;
            }
        }
        self.candidates += 1;
        if self.candidates > 1 {
            self.duplicates += 1;
            self.disqualify(now);
            return Decision::Ignore;
        }
        match self.state {
            State::Qualified => Decision::Draw,
            State::Qualifying { .. } => Decision::Rehearse,
            State::Off => Decision::Ignore,
        }
    }

    /// A check refused the candidate that [`Self::on_candidate`] accepted.
    pub fn on_skip(&mut self, now: Duration) {
        self.disqualify(now);
    }

    /// `pair` presented successfully. Failed presents must not be reported.
    pub fn on_present(&mut self, pair: Pair, now: Duration) {
        let Some(known) = self.pair else {
            return;
        };
        if known != pair {
            self.foreign_presents += 1;
            if self.foreign_presents >= MAX_FOREIGN_PRESENTS {
                self.give_up_pair(now);
            }
            return;
        }
        self.foreign_presents = 0;
        let seen = self.candidates > 0;
        let good = self.candidates == 1 && !self.spoiled;
        match self.state {
            State::Qualified if !seen => self.disqualify(now),
            State::Qualifying { streak } => {
                let streak = if good { streak + 1 } else { 0 };
                self.state = if streak >= self.required {
                    State::Qualified
                } else {
                    State::Qualifying { streak }
                };
            }
            State::Qualified | State::Off => {}
        }
        self.candidates = 0;
        self.spoiled = false;
        if !seen {
            self.pair = None;
        }
    }

    pub fn on_context_deleted(&mut self, hglrc: usize, now: Duration) {
        if self.pair.is_some_and(|pair| pair.hglrc == hglrc) {
            self.give_up_pair(now);
        }
    }

    fn give_up_pair(&mut self, now: Duration) {
        self.disqualify(now);
        self.pair = None;
    }

    /// Going from qualified to not qualified is a loss. Anything else only
    /// restarts the count.
    fn disqualify(&mut self, now: Duration) {
        self.spoiled = true;
        match self.state {
            State::Off => return,
            State::Qualifying { .. } => {
                self.state = State::Qualifying { streak: 0 };
                return;
            }
            State::Qualified => {}
        }
        self.losses += 1;
        self.required = (self.required * 2).min(MAX_QUALIFYING_FRAMES);
        self.recent_losses.rotate_left(1);
        self.recent_losses[MAX_LOSSES - 1] = Some(now);
        let too_many =
            self.recent_losses[0].is_some_and(|first| now.saturating_sub(first) <= LOSS_WINDOW);
        self.state = if too_many {
            self.pair = None;
            State::Off
        } else {
            State::Qualifying { streak: 0 }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Pair = Pair { hglrc: 1, hwnd: 10 };
    const OTHER: Pair = Pair { hglrc: 2, hwnd: 20 };

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// One frame with `candidates` candidates. Returns what was decided.
    fn frame(q: &mut Qualifier, candidates: u32, now: Duration) -> Vec<Decision> {
        let decisions = (0..candidates).map(|_| q.on_candidate(MAIN, now)).collect();
        q.on_present(MAIN, now);
        decisions
    }

    fn qualified() -> Qualifier {
        let mut q = Qualifier::new();
        for _ in 0..=FIRST_QUALIFYING_FRAMES {
            assert_eq!(frame(&mut q, 1, at(0)), [Decision::Rehearse]);
        }
        q
    }

    /// Good frames until one draws.
    fn frames_until_drawn(q: &mut Qualifier, now: Duration) -> u32 {
        (0..1000)
            .find(|_| frame(q, 1, now) == [Decision::Draw])
            .expect("never drew")
    }

    #[test]
    fn draws_only_after_three_complete_frames_with_one_candidate() {
        // The first frame was already running when the pair became known.
        let mut q = qualified();
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Draw]);
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Draw]);
        assert_eq!(q.losses, 0);
    }

    #[test]
    fn a_frame_without_a_candidate_restarts_the_count_without_a_loss() {
        let mut q = Qualifier::new();
        for _ in 0..FIRST_QUALIFYING_FRAMES {
            frame(&mut q, 1, at(0));
        }
        assert_eq!(frame(&mut q, 0, at(0)), []);
        for _ in 0..=FIRST_QUALIFYING_FRAMES {
            assert_eq!(frame(&mut q, 1, at(0)), [Decision::Rehearse]);
        }
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Draw]);
        assert_eq!(q.losses, 0);
    }

    #[test]
    fn two_candidates_never_qualify() {
        let mut q = Qualifier::new();
        for _ in 0..50 {
            assert_eq!(
                frame(&mut q, 2, at(0)),
                [Decision::Rehearse, Decision::Ignore]
            );
        }
        assert_eq!((q.losses, q.duplicates), (0, 50));
    }

    #[test]
    fn a_duplicate_after_the_pass_is_not_drawn_and_disqualifies_at_once() {
        let mut q = qualified();
        assert_eq!(
            frame(&mut q, 3, at(0)),
            [Decision::Draw, Decision::Ignore, Decision::Ignore]
        );
        assert_eq!((q.losses, q.duplicates), (1, 2));
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Rehearse]);
    }

    #[test]
    fn a_missing_candidate_or_a_skip_disqualifies_once() {
        let mut q = qualified();
        frame(&mut q, 0, at(0));
        assert_eq!(q.losses, 1);
        // A loading screen is not a series of losses.
        for _ in 0..500 {
            frame(&mut q, 0, at(0));
        }
        assert_eq!(q.losses, 1);

        let mut q = qualified();
        assert_eq!(q.on_candidate(MAIN, at(0)), Decision::Draw);
        q.on_skip(at(0));
        q.on_present(MAIN, at(0));
        assert_eq!(q.losses, 1);
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Rehearse]);
    }

    #[test]
    fn a_skip_while_qualifying_restarts_the_count_without_a_loss() {
        let mut q = Qualifier::new();
        for _ in 0..50 {
            assert_eq!(q.on_candidate(MAIN, at(0)), Decision::Rehearse);
            q.on_skip(at(0));
            q.on_present(MAIN, at(0));
        }
        assert_eq!(q.losses, 0);
        assert_eq!(frames_until_drawn(&mut q, at(0)), FIRST_QUALIFYING_FRAMES);
    }

    #[test]
    fn each_loss_doubles_the_wait_up_to_the_limit() {
        let mut q = qualified();
        let mut waits = Vec::new();
        for loss in 1..=8 {
            // Far enough apart never to stop for good.
            let now = at(loss * 100);
            frame(&mut q, 0, now);
            waits.push(frames_until_drawn(&mut q, now));
        }
        // One more than required: the first frame may have started earlier.
        assert_eq!(waits, [7, 13, 25, 49, 97, 193, 193, 193]);
    }

    #[test]
    fn three_losses_within_ten_seconds_stop_it_until_the_next_launch() {
        let mut q = qualified();
        for (loss, now) in [at(100), at(105), at(109)].into_iter().enumerate() {
            assert!(!q.is_off());
            assert_eq!(q.losses, loss as u32);
            frame(&mut q, 0, now);
            if loss < 2 {
                frames_until_drawn(&mut q, now);
            }
        }
        assert!(q.is_off());
        for _ in 0..500 {
            assert_eq!(frame(&mut q, 1, at(10_000)), [Decision::Ignore]);
        }
        q.on_context_deleted(MAIN.hglrc, at(10_000));
        assert!(q.is_off());
    }

    #[test]
    fn three_losses_over_more_than_ten_seconds_do_not_stop_it() {
        let mut q = qualified();
        for now in [at(100), at(105), at(111), at(116)] {
            frame(&mut q, 0, now);
            frames_until_drawn(&mut q, now);
        }
        assert!(!q.is_off());
    }

    #[test]
    fn only_a_present_of_the_same_pair_ends_the_frame() {
        let mut q = qualified();
        assert_eq!(q.on_candidate(MAIN, at(0)), Decision::Draw);
        q.on_present(OTHER, at(0));
        assert_eq!(q.on_candidate(OTHER, at(0)), Decision::OtherPair);
        assert_eq!(q.on_candidate(MAIN, at(0)), Decision::Ignore);
        assert_eq!(q.losses, 1);
    }

    #[test]
    fn another_window_of_the_same_context_is_another_pair() {
        let mut q = qualified();
        let moved = Pair {
            hwnd: OTHER.hwnd,
            ..MAIN
        };
        assert_eq!(q.on_candidate(moved, at(0)), Decision::OtherPair);
        assert_eq!(frame(&mut q, 1, at(0)), [Decision::Draw]);
    }

    #[test]
    fn a_pair_that_stopped_presenting_is_given_up() {
        let mut q = qualified();
        for _ in 1..MAX_FOREIGN_PRESENTS {
            q.on_present(OTHER, at(0));
        }
        // One present of its own restarts the count.
        frame(&mut q, 1, at(0));
        for _ in 1..MAX_FOREIGN_PRESENTS {
            q.on_present(OTHER, at(0));
        }
        assert_eq!(q.on_candidate(OTHER, at(0)), Decision::OtherPair);
        q.on_present(OTHER, at(0));
        assert_eq!(q.losses, 1);
        assert_eq!(q.on_candidate(OTHER, at(0)), Decision::Rehearse);
        assert_eq!(q.on_candidate(MAIN, at(0)), Decision::OtherPair);
    }

    #[test]
    fn deleting_the_context_gives_the_pair_up_at_once() {
        let mut q = qualified();
        q.on_context_deleted(OTHER.hglrc, at(0));
        assert_eq!(q.losses, 0);
        q.on_context_deleted(MAIN.hglrc, at(0));
        assert_eq!(q.losses, 1);
        assert_eq!(q.on_candidate(OTHER, at(0)), Decision::Rehearse);
    }

    /// Presents can then skip the lock (ADR 0003 §3, "cheap while waiting").
    #[test]
    fn is_idle_whenever_no_candidate_is_being_followed() {
        let mut q = Qualifier::new();
        assert!(q.is_idle());
        q.on_candidate(MAIN, at(0));
        assert!(!q.is_idle());
        q.on_present(MAIN, at(0));
        // The next frame must be seen to end, to know if it had a candidate.
        assert!(!q.is_idle());
        q.on_present(MAIN, at(0));
        assert!(q.is_idle());
        // A temporary window does not keep the place.
        assert_eq!(q.on_candidate(OTHER, at(0)), Decision::Rehearse);
    }

    fn label(length: i32, text: &[u8]) -> Option<Candidate> {
        let label = unsafe { DebugLabel::new(length, text.as_ptr()) };
        TestMarker.observe(BoundaryEvent::DebugGroup(label))
    }

    #[test]
    fn the_test_marker_matches_its_exact_name_only() {
        let length = TEST_MARKER.len() as i32;
        let with_nul = [TEST_MARKER, b"\0"].concat();
        let longer = [TEST_MARKER, b"2\0"].concat();
        assert!(label(length, TEST_MARKER).is_some());
        assert!(label(-1, &with_nul).is_some());
        assert!(label(-1, &longer).is_none());
        assert!(label(length + 1, &longer).is_none());
        // Must stop at the NUL: nothing after it is readable.
        assert!(label(-1, b"rtz\0").is_none());
        assert!(label(0, b"").is_none());
        let null = unsafe { DebugLabel::new(-1, core::ptr::null()) };
        assert!(TestMarker
            .observe(BoundaryEvent::DebugGroup(null))
            .is_none());
    }
}
