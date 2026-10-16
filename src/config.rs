//! Talk schedule: how many seconds each slide is planned to take.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Policy for what happens when Keynote leaves playback and re-enters it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ResumePolicy {
    /// Keep the accumulated elapsed time and carry on.
    #[default]
    Continue,
    /// Start the clock from zero again.
    Reset,
}

#[derive(Debug, Deserialize)]
struct RawConfig {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    on_resume: Option<ResumePolicy>,
    slides: Vec<f64>,
}

/// The planned schedule, derived from the per-slide durations.
#[derive(Debug, Clone)]
pub struct Schedule {
    pub title: Option<String>,
    pub on_resume: ResumePolicy,
    /// Planned seconds for each slide (index 0 == slide 1).
    pub durations: Vec<f64>,
    /// `starts[i]` is the planned second at which slide `i + 1` begins.
    starts: Vec<f64>,
    /// Sum of all durations.
    pub total: f64,
}

impl Schedule {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading schedule {}", path.display()))?;
        let raw: RawConfig = toml::from_str(&text)
            .with_context(|| format!("parsing schedule {}", path.display()))?;
        Self::from_durations(
            raw.durations_checked()?,
            raw.title,
            raw.on_resume.unwrap_or_default(),
        )
    }

    pub fn from_durations(
        durations: Vec<f64>,
        title: Option<String>,
        on_resume: ResumePolicy,
    ) -> Result<Self> {
        if durations.is_empty() {
            bail!("schedule has no slides");
        }
        let mut starts = Vec::with_capacity(durations.len());
        let mut acc = 0.0;
        for d in &durations {
            starts.push(acc);
            acc += d;
        }
        if acc <= 0.0 {
            bail!("total planned time must be positive");
        }
        Ok(Self {
            title,
            on_resume,
            durations,
            starts,
            total: acc,
        })
    }

    pub fn slide_count(&self) -> usize {
        self.durations.len()
    }

    /// Clamp a 1-based Keynote slide number into the configured range.
    /// Returns the 0-based index and whether clamping was needed.
    pub fn clamp_slide(&self, slide_number: usize) -> (usize, bool) {
        let n = self.slide_count();
        if slide_number == 0 {
            (0, true)
        } else if slide_number > n {
            (n - 1, true)
        } else {
            (slide_number - 1, false)
        }
    }

    /// Planned start second of the slide at 0-based `idx`.
    pub fn start_of(&self, idx: usize) -> f64 {
        self.starts[idx]
    }

    /// Planned end second of the slide at 0-based `idx`.
    pub fn end_of(&self, idx: usize) -> f64 {
        self.starts[idx] + self.durations[idx]
    }

    /// Fraction (0..=1) of the total talk at which the slide begins.
    pub fn start_ratio(&self, idx: usize) -> f64 {
        self.start_of(idx) / self.total
    }

    /// Fraction (0..=1) of the total talk at which the slide ends.
    pub fn end_ratio(&self, idx: usize) -> f64 {
        self.end_of(idx) / self.total
    }
}

impl RawConfig {
    fn durations_checked(&self) -> Result<Vec<f64>> {
        for (i, d) in self.slides.iter().enumerate() {
            if !d.is_finite() || *d < 0.0 {
                bail!("slide {} has invalid duration {d}", i + 1);
            }
        }
        Ok(self.slides.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched() -> Schedule {
        Schedule::from_durations(vec![30.0, 90.0, 120.0], None, ResumePolicy::Continue).unwrap()
    }

    #[test]
    fn cumulative_starts_and_total() {
        let s = sched();
        assert_eq!(s.total, 240.0);
        assert_eq!(s.start_of(0), 0.0);
        assert_eq!(s.start_of(1), 30.0);
        assert_eq!(s.start_of(2), 120.0);
        assert_eq!(s.end_of(2), 240.0);
        assert_eq!(s.start_ratio(2), 0.5);
        assert_eq!(s.end_ratio(2), 1.0);
    }

    #[test]
    fn clamps_out_of_range_slides() {
        let s = sched();
        assert_eq!(s.clamp_slide(0), (0, true));
        assert_eq!(s.clamp_slide(1), (0, false));
        assert_eq!(s.clamp_slide(3), (2, false));
        assert_eq!(s.clamp_slide(99), (2, true));
    }

    #[test]
    fn rejects_empty_and_negative() {
        assert!(Schedule::from_durations(vec![], None, ResumePolicy::Reset).is_err());
        let raw: RawConfig = toml::from_str("slides = [10, -1]").unwrap();
        assert!(raw.durations_checked().is_err());
    }

    #[test]
    fn parses_toml_with_comments_and_policy() {
        let text = r#"
            title = "Demo talk"
            on_resume = "reset"
            slides = [
              30,   # 1 title
              90.5, # 2 agenda
            ]
        "#;
        let raw: RawConfig = toml::from_str(text).unwrap();
        let s = Schedule::from_durations(
            raw.durations_checked().unwrap(),
            raw.title,
            raw.on_resume.unwrap(),
        )
        .unwrap();
        assert_eq!(s.slide_count(), 2);
        assert_eq!(s.total, 120.5);
        assert_eq!(s.on_resume, ResumePolicy::Reset);
        assert_eq!(s.title.as_deref(), Some("Demo talk"));
    }
}
