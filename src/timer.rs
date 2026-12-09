//! Timer state machine driven purely by Keynote's `playing` flag, plus the
//! start gate that decides when that flag first counts.
//!
//! No wall-clock reads happen inside; the caller passes `Instant`s so the
//! transitions can be unit tested deterministically.

use std::time::{Duration, Instant};

use crate::config::{ResumePolicy, StartPolicy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for Keynote to start a slideshow.
    Idle,
    /// Slideshow is playing; the clock runs.
    Running,
    /// Slideshow stopped mid-way; the clock holds its value.
    Paused,
}

#[derive(Debug, Clone)]
pub struct Timer {
    policy: ResumePolicy,
    /// Planned time the clock starts from (non-zero when starting mid-talk).
    offset: Duration,
    /// Elapsed time accumulated in previous running stretches.
    banked: Duration,
    /// Start of the current running stretch, if running.
    running_since: Option<Instant>,
    /// Whether we have ever started (distinguishes Idle from Paused).
    started: bool,
    last_playing: bool,
}

impl Timer {
    pub fn new(policy: ResumePolicy) -> Self {
        Self {
            policy,
            offset: Duration::ZERO,
            banked: Duration::ZERO,
            running_since: None,
            started: false,
            last_playing: false,
        }
    }

    /// Start the clock at `offset` into the planned timeline instead of zero,
    /// e.g. the planned start of the slide you resume rehearsing from.
    /// A `Reset` resume also returns to this offset.
    pub fn with_offset(mut self, offset: Duration) -> Self {
        self.offset = offset;
        self.banked = offset;
        self
    }

    pub fn phase(&self) -> Phase {
        if self.running_since.is_some() {
            Phase::Running
        } else if self.started {
            Phase::Paused
        } else {
            Phase::Idle
        }
    }

    /// Feed the latest `playing` observation. Edges drive the transitions;
    /// repeated identical observations are no-ops.
    pub fn observe(&mut self, playing: bool, now: Instant) {
        if playing == self.last_playing {
            return;
        }
        self.last_playing = playing;
        if playing {
            if self.started && self.policy == ResumePolicy::Reset {
                self.banked = self.offset;
            }
            self.started = true;
            self.running_since = Some(now);
        } else if let Some(since) = self.running_since.take() {
            self.banked += now.saturating_duration_since(since);
        }
    }

    /// Put the clock back to its offset, as if it had never started. The next
    /// rising `playing` observation starts it again from there.
    pub fn reset(&mut self) {
        self.banked = self.offset;
        self.running_since = None;
        self.started = false;
        self.last_playing = false;
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        match self.running_since {
            Some(since) => self.banked + now.saturating_duration_since(since),
            None => self.banked,
        }
    }
}

/// Turns Keynote's (playing, slide) into the `playing` flag fed to
/// [`Timer::observe`], holding the clock on the waiting slide under
/// [`StartPolicy::Advance`].
///
/// The waiting slide is whatever slide the show is on when playback is first
/// observed. The gate opens on the first different slide number while
/// playing and then stays open, except that a new playback under
/// [`ResumePolicy::Reset`] re-arms it.
#[derive(Debug, Clone)]
pub struct StartGate {
    start: StartPolicy,
    resume: ResumePolicy,
    /// Slide the show is waiting on while armed and playing.
    waiting_on: Option<usize>,
    open: bool,
    last_playing: bool,
}

impl StartGate {
    pub fn new(start: StartPolicy, resume: ResumePolicy) -> Self {
        Self {
            start,
            resume,
            waiting_on: None,
            open: false,
            last_playing: false,
        }
    }

    /// Feed the latest observation; returns whether the clock should run.
    pub fn observe(&mut self, playing: bool, slide: usize) -> bool {
        let rising = playing && !self.last_playing;
        self.last_playing = playing;
        if self.start == StartPolicy::Play {
            return playing;
        }
        if !playing {
            self.waiting_on = None;
            return false;
        }
        if rising && self.open && self.resume == ResumePolicy::Reset {
            self.open = false;
        }
        if !self.open {
            match self.waiting_on {
                None => self.waiting_on = Some(slide),
                Some(w) if w != slide => {
                    self.open = true;
                    self.waiting_on = None;
                }
                Some(_) => {}
            }
        }
        self.open
    }

    /// Re-arm the gate after a manual reset. Under [`StartPolicy::Advance`]
    /// the next playing observation waits on whatever slide is showing then;
    /// under [`StartPolicy::Play`] the gate keeps following `playing`.
    pub fn reset(&mut self) {
        self.open = false;
        self.waiting_on = None;
    }

    /// True while playing but still held on the waiting slide.
    pub fn waiting(&self) -> bool {
        self.waiting_on.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn idle_until_first_play() {
        let mut t = Timer::new(ResumePolicy::Continue);
        let now = t0();
        assert_eq!(t.phase(), Phase::Idle);
        t.observe(false, now);
        assert_eq!(t.phase(), Phase::Idle);
        assert_eq!(t.elapsed(now + Duration::from_secs(5)), Duration::ZERO);
        t.observe(true, now);
        assert_eq!(t.phase(), Phase::Running);
        assert_eq!(
            t.elapsed(now + Duration::from_secs(5)),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn pause_holds_and_continue_resumes() {
        let mut t = Timer::new(ResumePolicy::Continue);
        let now = t0();
        t.observe(true, now);
        t.observe(false, now + Duration::from_secs(10));
        assert_eq!(t.phase(), Phase::Paused);
        assert_eq!(
            t.elapsed(now + Duration::from_secs(60)),
            Duration::from_secs(10)
        );
        t.observe(true, now + Duration::from_secs(60));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(65)),
            Duration::from_secs(15)
        );
    }

    #[test]
    fn reset_policy_starts_over() {
        let mut t = Timer::new(ResumePolicy::Reset);
        let now = t0();
        t.observe(true, now);
        t.observe(false, now + Duration::from_secs(10));
        t.observe(true, now + Duration::from_secs(60));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(63)),
            Duration::from_secs(3)
        );
    }

    #[test]
    fn offset_shifts_the_clock_and_survives_reset() {
        let now = t0();
        let mut t = Timer::new(ResumePolicy::Reset).with_offset(Duration::from_secs(600));
        assert_eq!(t.phase(), Phase::Idle);
        assert_eq!(t.elapsed(now), Duration::from_secs(600));
        t.observe(true, now);
        assert_eq!(
            t.elapsed(now + Duration::from_secs(5)),
            Duration::from_secs(605)
        );
        t.observe(false, now + Duration::from_secs(10));
        t.observe(true, now + Duration::from_secs(20));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(23)),
            Duration::from_secs(603)
        );
    }

    #[test]
    fn repeated_observations_are_noops() {
        let mut t = Timer::new(ResumePolicy::Continue);
        let now = t0();
        t.observe(true, now);
        t.observe(true, now + Duration::from_secs(5));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(5)),
            Duration::from_secs(5)
        );
    }

    fn gate(start: StartPolicy, resume: ResumePolicy) -> StartGate {
        StartGate::new(start, resume)
    }

    #[test]
    fn gate_holds_on_the_waiting_slide() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        assert!(!g.observe(false, 1));
        assert!(!g.waiting());
        assert!(!g.observe(true, 1));
        assert!(g.waiting());
        assert!(!g.observe(true, 1));
        assert!(g.waiting());
    }

    #[test]
    fn gate_opens_on_first_slide_change() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        g.observe(true, 1);
        assert!(g.observe(true, 2));
        assert!(!g.waiting());
        // Going back to the waiting slide does not close it again.
        assert!(g.observe(true, 1));
    }

    #[test]
    fn gate_waits_on_whatever_slide_playback_starts_on() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        // The editor selection before playing does not count.
        g.observe(false, 1);
        assert!(!g.observe(true, 12));
        assert!(!g.observe(true, 12));
        assert!(g.observe(true, 13));
    }

    #[test]
    fn play_policy_starts_immediately() {
        let mut g = gate(StartPolicy::Play, ResumePolicy::Continue);
        assert!(g.observe(true, 1));
        assert!(!g.waiting());
        assert!(!g.observe(false, 1));
    }

    #[test]
    fn continue_resume_does_not_wait_again() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        g.observe(true, 1);
        g.observe(true, 2);
        assert!(!g.observe(false, 2));
        assert!(g.observe(true, 5));
        assert!(!g.waiting());
    }

    #[test]
    fn reset_resume_rearms_on_the_new_slide() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Reset);
        g.observe(true, 1);
        assert!(g.observe(true, 2));
        g.observe(false, 2);
        assert!(!g.observe(true, 4));
        assert!(g.waiting());
        assert!(g.observe(true, 5));
    }

    #[test]
    fn stopping_before_the_gate_opens_rearms_it() {
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        g.observe(true, 1);
        g.observe(false, 1);
        assert!(!g.waiting());
        assert!(!g.observe(true, 3));
        assert!(g.observe(true, 4));
    }

    #[test]
    fn gate_drives_the_timer_from_the_advance() {
        let now = t0();
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue);
        t.observe(g.observe(true, 1), now);
        t.observe(g.observe(true, 1), now + Duration::from_secs(120));
        assert_eq!(t.phase(), Phase::Idle);
        t.observe(g.observe(true, 2), now + Duration::from_secs(130));
        assert_eq!(t.phase(), Phase::Running);
        assert_eq!(
            t.elapsed(now + Duration::from_secs(140)),
            Duration::from_secs(10)
        );
    }

    /// Feed one (playing, slide) observation through gate and timer.
    fn step(g: &mut StartGate, t: &mut Timer, playing: bool, slide: usize, now: Instant) {
        t.observe(g.observe(playing, slide), now);
    }

    /// The manual reset as the bar performs it: re-arm both, then re-apply
    /// the latest observation at once.
    fn manual_reset(g: &mut StartGate, t: &mut Timer, playing: bool, slide: usize, now: Instant) {
        g.reset();
        t.reset();
        step(g, t, playing, slide, now);
    }

    #[test]
    fn reset_while_running_rearms_and_holds_on_the_current_slide() {
        let now = t0();
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue);
        step(&mut g, &mut t, true, 1, now);
        step(&mut g, &mut t, true, 2, now + Duration::from_secs(10));
        step(&mut g, &mut t, true, 3, now + Duration::from_secs(40));
        assert_eq!(t.phase(), Phase::Running);

        manual_reset(&mut g, &mut t, true, 3, now + Duration::from_secs(50));
        assert_eq!(t.phase(), Phase::Idle);
        assert!(g.waiting());
        assert_eq!(t.elapsed(now + Duration::from_secs(90)), Duration::ZERO);
        // Later polls of the same slide keep holding.
        step(&mut g, &mut t, true, 3, now + Duration::from_secs(90));
        assert_eq!(t.phase(), Phase::Idle);
        // The next advance starts it again from zero.
        step(&mut g, &mut t, true, 4, now + Duration::from_secs(100));
        assert_eq!(t.phase(), Phase::Running);
        assert_eq!(
            t.elapsed(now + Duration::from_secs(107)),
            Duration::from_secs(7)
        );
    }

    #[test]
    fn reset_returns_to_the_offset() {
        let now = t0();
        let offset = Duration::from_secs(600);
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue).with_offset(offset);
        step(&mut g, &mut t, true, 5, now);
        step(&mut g, &mut t, true, 6, now + Duration::from_secs(1));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(31)),
            Duration::from_secs(630)
        );
        manual_reset(&mut g, &mut t, true, 6, now + Duration::from_secs(31));
        assert_eq!(t.elapsed(now + Duration::from_secs(60)), offset);
        step(&mut g, &mut t, true, 7, now + Duration::from_secs(60));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(65)),
            Duration::from_secs(605)
        );
    }

    #[test]
    fn reset_under_play_restarts_from_the_offset_at_once() {
        let now = t0();
        let offset = Duration::from_secs(120);
        let mut g = gate(StartPolicy::Play, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue).with_offset(offset);
        step(&mut g, &mut t, true, 1, now);
        step(&mut g, &mut t, true, 4, now + Duration::from_secs(50));
        manual_reset(&mut g, &mut t, true, 4, now + Duration::from_secs(60));
        assert_eq!(t.phase(), Phase::Running);
        assert!(!g.waiting());
        assert_eq!(
            t.elapsed(now + Duration::from_secs(63)),
            Duration::from_secs(123)
        );
    }

    #[test]
    fn reset_under_play_while_stopped_waits_for_the_next_play() {
        let now = t0();
        let mut g = gate(StartPolicy::Play, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue);
        step(&mut g, &mut t, true, 1, now);
        step(&mut g, &mut t, false, 3, now + Duration::from_secs(30));
        manual_reset(&mut g, &mut t, false, 3, now + Duration::from_secs(40));
        assert_eq!(t.phase(), Phase::Idle);
        assert_eq!(t.elapsed(now + Duration::from_secs(50)), Duration::ZERO);
        step(&mut g, &mut t, true, 3, now + Duration::from_secs(50));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(52)),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn reset_while_paused_goes_idle_and_rearms_for_the_next_play() {
        let now = t0();
        let mut g = gate(StartPolicy::Advance, ResumePolicy::Continue);
        let mut t = Timer::new(ResumePolicy::Continue);
        step(&mut g, &mut t, true, 1, now);
        step(&mut g, &mut t, true, 2, now + Duration::from_secs(5));
        step(&mut g, &mut t, false, 2, now + Duration::from_secs(65));
        assert_eq!(t.phase(), Phase::Paused);

        manual_reset(&mut g, &mut t, false, 2, now + Duration::from_secs(70));
        assert_eq!(t.phase(), Phase::Idle);
        assert!(!g.waiting());
        assert_eq!(t.elapsed(now + Duration::from_secs(80)), Duration::ZERO);
        // Even under `continue`, the next play waits on its slide again.
        step(&mut g, &mut t, true, 2, now + Duration::from_secs(80));
        assert!(g.waiting());
        assert_eq!(t.phase(), Phase::Idle);
        step(&mut g, &mut t, true, 3, now + Duration::from_secs(90));
        assert_eq!(t.phase(), Phase::Running);
    }

    #[test]
    fn reset_under_reset_resume_does_not_double_reset() {
        let now = t0();
        let mut t = Timer::new(ResumePolicy::Reset).with_offset(Duration::from_secs(60));
        t.observe(true, now);
        t.reset();
        assert_eq!(t.phase(), Phase::Idle);
        t.observe(true, now + Duration::from_secs(10));
        assert_eq!(
            t.elapsed(now + Duration::from_secs(14)),
            Duration::from_secs(64)
        );
    }
}
