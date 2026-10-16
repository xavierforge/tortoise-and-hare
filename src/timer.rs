//! Timer state machine driven purely by Keynote's `playing` flag.
//!
//! No wall-clock reads happen inside; the caller passes `Instant`s so the
//! transitions can be unit tested deterministically.

use std::time::{Duration, Instant};

use crate::config::ResumePolicy;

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
            banked: Duration::ZERO,
            running_since: None,
            started: false,
            last_playing: false,
        }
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
                self.banked = Duration::ZERO;
            }
            self.started = true;
            self.running_since = Some(now);
        } else if let Some(since) = self.running_since.take() {
            self.banked += now.saturating_duration_since(since);
        }
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        match self.running_since {
            Some(since) => self.banked + now.saturating_duration_since(since),
            None => self.banked,
        }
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
}
