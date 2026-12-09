//! The egui overlay: a race track across the bottom of the screen.
//!
//! * Tortoise = wall clock. Moves left to right at `elapsed / total`.
//! * Hare     = your slides. Sits at the planned start of the current slide,
//!   with the slide's planned time window highlighted on the track.
//! * On schedule means the tortoise is inside the hare's highlighted window.

use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, FontId, Rect, Stroke, pos2};

use crate::config::Schedule;
use crate::keynote::{KeynoteStatus, Poller, Snapshot};
use crate::timer::{Phase, StartGate, Timer};

/// Everything the overlay needs to draw one frame, computed from the latest
/// poll plus the clock. Kept separate from egui so it can be unit tested.
#[derive(Debug, Clone, PartialEq)]
pub struct Pacing {
    pub phase: Phase,
    pub elapsed: f64,
    pub total: f64,
    /// 0-based index of the current slide in the schedule.
    pub slide_idx: usize,
    /// Slide number as Keynote reports it (1-based), or None when unknown.
    pub keynote_slide: Option<usize>,
    pub slide_clamped: bool,
    pub tortoise: f64,
    pub hare_start: f64,
    pub hare_end: f64,
    pub verdict: Verdict,
    /// Seconds left on the current slide when inside the final stretch
    /// (`COUNTDOWN_SECS`) while playing; drives the flashing reminder.
    pub countdown: Option<f64>,
}

/// How many seconds before a slide's planned end the reminder starts flashing.
pub const COUNTDOWN_SECS: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Elapsed is before the slide's planned start; seconds in hand.
    Ahead(f64),
    /// Elapsed is inside the slide's planned window; seconds left on it.
    OnTime(f64),
    /// Elapsed is past the slide's planned end; seconds over.
    Behind(f64),
}

impl Pacing {
    pub fn compute(
        schedule: &Schedule,
        timer: &Timer,
        keynote_slide: Option<usize>,
        now: Instant,
    ) -> Self {
        let elapsed = timer.elapsed(now).as_secs_f64();
        let (slide_idx, slide_clamped) = schedule.clamp_slide(keynote_slide.unwrap_or(1));
        let start = schedule.start_of(slide_idx);
        let end = schedule.end_of(slide_idx);
        let verdict = if elapsed < start {
            Verdict::Ahead(start - elapsed)
        } else if elapsed <= end {
            Verdict::OnTime(end - elapsed)
        } else {
            Verdict::Behind(elapsed - end)
        };
        let phase = timer.phase();
        let countdown = match verdict {
            Verdict::OnTime(left) if phase == Phase::Running && left <= COUNTDOWN_SECS => {
                Some(left)
            }
            _ => None,
        };
        Self {
            phase,
            countdown,
            elapsed,
            total: schedule.total,
            slide_idx,
            keynote_slide,
            slide_clamped,
            tortoise: (elapsed / schedule.total).clamp(0.0, 1.0),
            hare_start: schedule.start_ratio(slide_idx),
            hare_end: schedule.end_ratio(slide_idx),
            verdict,
        }
    }
}

/// Wall-clock style: `mm:ss`, switching to `h:mm:ss` once an hour is reached.
pub fn fmt_clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Duration style: plain seconds under a minute (`42s`), `m:ss` from one minute on.
pub fn fmt_span(seconds: f64) -> String {
    let s = seconds.abs().round() as u64;
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// `fmt_span` with an explicit sign, for ahead/behind deltas.
pub fn fmt_signed(seconds: f64) -> String {
    let sign = if seconds.round() >= 0.0 { "+" } else { "-" };
    format!("{sign}{}", fmt_span(seconds))
}

pub struct App {
    schedule: Schedule,
    timer: Timer,
    gate: StartGate,
    poller: Poller,
    last_snapshot: Option<Snapshot>,
    /// Last slide number Keynote reported while a document was open.
    last_slide: Option<usize>,
    /// The colour legend stays visible until this instant.
    legend_until: Instant,
    /// When the current slide's countdown began, so the flash can run its
    /// three blinks and then stop.
    flash_started: Option<Instant>,
}

/// Number of blinks when a slide enters its final seconds.
const FLASH_BLINKS: u32 = 3;
/// One blink is this long on, then this long off.
const FLASH_HALF_PERIOD: Duration = Duration::from_millis(300);

/// Whether the flash is on its bright half, `since` after the countdown began.
/// Returns false once the configured number of blinks has run.
pub fn blink_on(since: Duration) -> bool {
    let half = FLASH_HALF_PERIOD.as_secs_f64();
    let halves = (since.as_secs_f64() / half).floor() as u32;
    halves < FLASH_BLINKS * 2 && halves.is_multiple_of(2)
}

/// How long the legend shows after launch and after playback starts.
const LEGEND_SECS: u64 = 5;

impl App {
    pub fn new(schedule: Schedule, timer: Timer, gate: StartGate, poller: Poller) -> Self {
        Self {
            schedule,
            timer,
            gate,
            poller,
            last_snapshot: None,
            last_slide: None,
            legend_until: Instant::now() + Duration::from_secs(LEGEND_SECS),
            flash_started: None,
        }
    }

    fn ingest(&mut self, now: Instant) {
        if let Some(snap) = self.poller.latest() {
            if let Ok(status) = &snap.status {
                let (playing, slide) = match status {
                    KeynoteStatus::Document { playing, slide, .. } => (*playing, *slide),
                    _ => (false, 0),
                };
                let running = self.gate.observe(playing, slide);
                if let KeynoteStatus::Document { slide, .. } = status
                    && self.last_slide != Some(*slide)
                {
                    self.last_slide = Some(*slide);
                    eprintln!(
                        "[{}] slide -> {slide}",
                        fmt_clock(self.timer.elapsed(now).as_secs_f64())
                    );
                }
                let before = self.timer.phase();
                self.timer.observe(running, now);
                let after = self.timer.phase();
                if before != after {
                    eprintln!(
                        "[{}] {before:?} -> {after:?}",
                        fmt_clock(self.timer.elapsed(now).as_secs_f64())
                    );
                    if after == Phase::Running {
                        self.legend_until = now + Duration::from_secs(LEGEND_SECS);
                    }
                }
            }
            self.last_snapshot = Some(snap);
        }
    }

    fn status_line(&self) -> Option<(String, Color32)> {
        let snap = self.last_snapshot.as_ref()?;
        match &snap.status {
            Err(e) => Some((format!("Keynote 查詢失敗: {e}"), palette::BEHIND)),
            Ok(KeynoteStatus::NotRunning) => Some(("Keynote 未啟動".into(), palette::MUTED)),
            Ok(KeynoteStatus::NoDocument) => {
                Some(("Keynote 沒有開啟的文件".into(), palette::MUTED))
            }
            Ok(KeynoteStatus::Document { slide_count, .. })
                if *slide_count != self.schedule.slide_count() =>
            {
                Some((
                    format!(
                        "注意: Keynote 有 {slide_count} 頁，設定檔有 {} 頁",
                        self.schedule.slide_count()
                    ),
                    palette::WARN,
                ))
            }
            Ok(_) if self.gate.waiting() => Some(("翻頁後開始計時".into(), palette::MUTED)),
            Ok(_) => None,
        }
    }
}

mod palette {
    use egui::Color32;
    pub const BACKDROP: Color32 = Color32::from_rgba_premultiplied(12, 12, 16, 200);
    pub const TRACK: Color32 = Color32::from_rgb(60, 60, 70);
    pub const WINDOW: Color32 = Color32::from_rgba_premultiplied(70, 110, 160, 160);
    pub const TEXT: Color32 = Color32::from_rgb(235, 235, 240);
    pub const MUTED: Color32 = Color32::from_rgb(150, 150, 160);
    pub const AHEAD: Color32 = Color32::from_rgb(90, 200, 120);
    pub const ONTIME: Color32 = Color32::from_rgb(110, 170, 255);
    pub const BEHIND: Color32 = Color32::from_rgb(240, 90, 90);
    pub const WARN: Color32 = Color32::from_rgb(240, 180, 60);
    /// Translucent amber wash over the whole bar on the "on" half of a blink.
    pub const FLASH: Color32 = Color32::from_rgba_premultiplied(90, 60, 10, 90);
    pub const TORTOISE: Color32 = Color32::from_rgb(120, 190, 110);
    pub const HARE: Color32 = Color32::from_rgb(240, 200, 140);
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        self.ingest(now);
        let pacing = Pacing::compute(&self.schedule, &self.timer, self.last_slide, now);
        let status = self.status_line();

        let show_legend = now < self.legend_until;
        self.flash_started = match (pacing.countdown, self.flash_started) {
            (None, _) => None,
            (Some(_), None) => Some(now),
            (Some(_), started) => started,
        };
        let blink = self
            .flash_started
            .is_some_and(|t| blink_on(now.saturating_duration_since(t)));
        draw(
            ui,
            &self.schedule,
            &pacing,
            status.as_ref(),
            show_legend,
            blink,
        );

        // Smooth tortoise motion; the poller also wakes us on each new snapshot.
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

fn draw(
    ui: &mut egui::Ui,
    schedule: &Schedule,
    p: &Pacing,
    status: Option<&(String, Color32)>,
    show_legend: bool,
    blink_on: bool,
) {
    let full = ui.max_rect();
    let painter = ui.painter();
    painter.rect_filled(full, CornerRadius::ZERO, palette::BACKDROP);
    if blink_on {
        painter.rect_filled(full, CornerRadius::ZERO, palette::FLASH);
    }

    let h = full.height();
    let margin = (h * 0.25).clamp(12.0, 40.0);
    let font_big = FontId::proportional((h * 0.34).clamp(14.0, 40.0));
    let font_small = FontId::proportional((h * 0.22).clamp(11.0, 24.0));
    let emoji_size = (h * 0.30).clamp(14.0, 36.0);

    // Left block: elapsed / total and state.
    let left_w = (h * 2.6).clamp(120.0, 260.0);
    let (phase_label, phase_color) = match p.phase {
        Phase::Idle => (
            match &schedule.title {
                Some(t) => format!("待命 · {t}"),
                None => "待命".to_owned(),
            },
            palette::MUTED,
        ),
        Phase::Running => ("播放中".to_owned(), palette::ONTIME),
        Phase::Paused => ("暫停".to_owned(), palette::WARN),
    };
    painter.text(
        pos2(full.left() + margin, full.center().y - h * 0.08),
        Align2::LEFT_BOTTOM,
        format!("{} / {}", fmt_clock(p.elapsed), fmt_clock(p.total)),
        font_big.clone(),
        palette::TEXT,
    );
    painter.text(
        pos2(full.left() + margin, full.center().y + h * 0.08),
        Align2::LEFT_TOP,
        phase_label,
        font_small.clone(),
        phase_color,
    );

    // Right block: slide number and verdict.
    let right_w = (h * 3.2).clamp(150.0, 320.0);
    let slide_text = match p.keynote_slide {
        Some(n) if p.slide_clamped => format!("第 {n} 頁 (設定只到 {})", schedule.slide_count()),
        Some(n) => format!("第 {n} / {} 頁", schedule.slide_count()),
        None => format!("— / {} 頁", schedule.slide_count()),
    };
    let (verdict_text, verdict_color) = match (p.verdict, p.countdown) {
        (_, Some(left)) => (format!("換頁倒數 {}", fmt_span(left.ceil())), palette::WARN),
        (Verdict::Ahead(s), _) => (format!("超前 {}", fmt_signed(s)), palette::AHEAD),
        (Verdict::OnTime(s), _) => (format!("本頁剩 {}", fmt_span(s)), palette::ONTIME),
        (Verdict::Behind(s), _) => (format!("落後 {}", fmt_signed(-s)), palette::BEHIND),
    };
    let verdict_text_color = match (p.phase, blink_on) {
        (Phase::Idle, _) => palette::MUTED,
        (_, true) => palette::TEXT,
        _ => verdict_color,
    };
    painter.text(
        pos2(full.right() - margin, full.center().y - h * 0.08),
        Align2::RIGHT_BOTTOM,
        verdict_text,
        if p.countdown.is_some() {
            FontId::proportional(font_big.size * 1.15)
        } else {
            font_big
        },
        verdict_text_color,
    );
    painter.text(
        pos2(full.right() - margin, full.center().y + h * 0.08),
        Align2::RIGHT_TOP,
        slide_text,
        font_small.clone(),
        palette::MUTED,
    );

    // Track in the middle.
    let track_left = full.left() + margin + left_w;
    let track_right = full.right() - margin - right_w;
    if track_right - track_left < 80.0 {
        return;
    }
    let track_y = full.center().y;
    let track_h = (h * 0.12).clamp(4.0, 12.0);
    let track = Rect::from_min_max(
        pos2(track_left, track_y - track_h / 2.0),
        pos2(track_right, track_y + track_h / 2.0),
    );
    painter.rect_filled(track, track_h / 2.0, palette::TRACK);

    let x_at = |ratio: f64| track_left + (track_right - track_left) * ratio as f32;

    // Planned window of the current slide.
    let win = Rect::from_min_max(
        pos2(x_at(p.hare_start), track.top() - 2.0),
        pos2(
            x_at(p.hare_end).max(x_at(p.hare_start) + 3.0),
            track.bottom() + 2.0,
        ),
    );
    painter.rect_filled(
        win,
        track_h / 2.0,
        if blink_on {
            palette::WARN
        } else {
            palette::WINDOW
        },
    );

    // Slide boundaries as faint ticks.
    for i in 1..schedule.slide_count() {
        let x = x_at(schedule.start_ratio(i));
        painter.line_segment(
            [pos2(x, track.top() - 3.0), pos2(x, track.bottom() + 3.0)],
            Stroke::new(1.0, Color32::from_rgba_premultiplied(255, 255, 255, 40)),
        );
    }

    // Elapsed fill.
    let fill = Rect::from_min_max(track.min, pos2(x_at(p.tortoise), track.max.y));
    painter.rect_filled(fill, track_h / 2.0, verdict_color.gamma_multiply(0.6));

    // Runners: hare above the track at the slide's planned start, tortoise below at the clock.
    let emoji = FontId::proportional(emoji_size);
    painter.text(
        pos2(x_at(p.hare_start), track.top() - 2.0),
        Align2::CENTER_BOTTOM,
        "🐇",
        emoji.clone(),
        palette::HARE,
    );
    painter.text(
        pos2(x_at(p.tortoise), track.bottom() + 2.0),
        Align2::CENTER_TOP,
        "🐢",
        emoji,
        palette::TORTOISE,
    );

    // Bottom line: a warning if there is one, otherwise the colour legend
    // for the first few seconds.
    let foot = FontId::proportional(font_small.size * 0.8);
    match status {
        Some((text, color)) => {
            painter.text(
                pos2(full.center().x, full.bottom() - 2.0),
                Align2::CENTER_BOTTOM,
                text,
                foot,
                *color,
            );
        }
        None if show_legend => {
            draw_legend(painter, pos2(full.center().x, full.bottom() - 2.0), foot)
        }
        None => {}
    }
}

/// `🐢 時間  🐇 目前頁  ● 超前  ● 準時  ● 落後`, centred on `anchor`.
fn draw_legend(painter: &egui::Painter, anchor: egui::Pos2, font: FontId) {
    let items: [(&str, Color32); 5] = [
        ("🐢 實際時間", palette::TORTOISE),
        ("🐇 目前頁預定位置", palette::HARE),
        ("● 超前", palette::AHEAD),
        ("● 準時", palette::ONTIME),
        ("● 落後", palette::BEHIND),
    ];
    let gap = font.size * 1.2;
    let galleys: Vec<_> = items
        .iter()
        .map(|(text, color)| painter.layout_no_wrap((*text).to_owned(), font.clone(), *color))
        .collect();
    let total: f32 =
        galleys.iter().map(|g| g.size().x).sum::<f32>() + gap * (galleys.len() as f32 - 1.0);
    let mut x = anchor.x - total / 2.0;
    for g in galleys {
        let w = g.size().x;
        let h = g.size().y;
        painter.galley(pos2(x, anchor.y - h), g, Color32::WHITE);
        x += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ResumePolicy;

    fn sched() -> Schedule {
        Schedule::from_durations(vec![30.0, 90.0, 120.0], None, ResumePolicy::Continue).unwrap()
    }

    fn running_for(secs: u64) -> (Timer, Instant) {
        let t0 = Instant::now();
        let mut timer = Timer::new(ResumePolicy::Continue);
        timer.observe(true, t0);
        (timer, t0 + Duration::from_secs(secs))
    }

    #[test]
    fn idle_pacing_sits_at_start() {
        let s = sched();
        let now = Instant::now();
        let p = Pacing::compute(&s, &Timer::new(ResumePolicy::Continue), None, now);
        assert_eq!(p.phase, Phase::Idle);
        assert_eq!(p.tortoise, 0.0);
        assert_eq!(p.hare_start, 0.0);
        assert_eq!(p.verdict, Verdict::OnTime(30.0));
    }

    #[test]
    fn ahead_when_slide_flipped_early() {
        let s = sched();
        let (timer, now) = running_for(10);
        let p = Pacing::compute(&s, &timer, Some(3), now);
        assert_eq!(p.verdict, Verdict::Ahead(110.0));
        assert_eq!(p.hare_start, 0.5);
    }

    #[test]
    fn behind_when_lingering() {
        let s = sched();
        let (timer, now) = running_for(60);
        let p = Pacing::compute(&s, &timer, Some(1), now);
        assert_eq!(p.verdict, Verdict::Behind(30.0));
        assert_eq!(p.tortoise, 0.25);
    }

    #[test]
    fn on_time_inside_window() {
        let s = sched();
        let (timer, now) = running_for(60);
        let p = Pacing::compute(&s, &timer, Some(2), now);
        assert_eq!(p.verdict, Verdict::OnTime(60.0));
        assert_eq!(p.countdown, None);
    }

    #[test]
    fn countdown_starts_in_final_ten_seconds() {
        let s = sched();
        let (timer, now) = running_for(112);
        let p = Pacing::compute(&s, &timer, Some(2), now);
        assert_eq!(p.verdict, Verdict::OnTime(8.0));
        assert_eq!(p.countdown, Some(8.0));
        // Past the end it is "behind", not a countdown.
        let (timer, now) = running_for(121);
        assert_eq!(Pacing::compute(&s, &timer, Some(2), now).countdown, None);
    }

    #[test]
    fn flash_runs_three_blinks_then_stops() {
        let half = FLASH_HALF_PERIOD;
        assert!(blink_on(Duration::ZERO));
        assert!(!blink_on(half));
        assert!(blink_on(half * 2));
        assert!(!blink_on(half * 3));
        assert!(blink_on(half * 4));
        assert!(!blink_on(half * 5));
        assert!(!blink_on(half * 6));
        assert!(!blink_on(half * 60));
    }

    #[test]
    fn countdown_needs_playback() {
        let s = sched();
        let t0 = Instant::now();
        let mut timer = Timer::new(ResumePolicy::Continue);
        timer.observe(true, t0);
        timer.observe(false, t0 + Duration::from_secs(115));
        let p = Pacing::compute(&s, &timer, Some(2), t0 + Duration::from_secs(300));
        assert_eq!(p.phase, Phase::Paused);
        assert_eq!(p.countdown, None);
    }

    #[test]
    fn tortoise_clamps_past_total() {
        let s = sched();
        let (timer, now) = running_for(1000);
        let p = Pacing::compute(&s, &timer, Some(99), now);
        assert_eq!(p.tortoise, 1.0);
        assert!(p.slide_clamped);
        assert_eq!(p.slide_idx, 2);
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_clock(0.0), "00:00");
        assert_eq!(fmt_clock(2400.0), "40:00");
        assert_eq!(fmt_clock(-5.0), "00:00");
        assert_eq!(fmt_clock(3725.0), "1:02:05");
        assert_eq!(fmt_span(59.4), "59s");
        assert_eq!(fmt_span(60.0), "1:00");
        assert_eq!(fmt_span(754.0), "12:34");
        assert_eq!(fmt_signed(12.4), "+12s");
        assert_eq!(fmt_signed(-12.6), "-13s");
        assert_eq!(fmt_signed(95.0), "+1:35");
        assert_eq!(fmt_signed(-3600.0), "-60:00");
    }
}

#[cfg(test)]
mod font_tests {
    use std::sync::Arc;

    /// The bar is labelled in Traditional Chinese and uses two emoji; egui's
    /// bundled fonts have neither, so the system font fallback must supply them.
    #[test]
    fn system_fallback_covers_cjk_and_runners() {
        let ctx = egui::Context::default();
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
        let text = "待命播放中暫停超前準時落後本頁剩第頁設定只到注意有頁檔實際時間目前預定位置翻後開始計🐢🐇●";
        let font = egui::FontId::proportional(20.0);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.fonts_mut(|f| {
                let _ = f.layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE);
            });
        });
        out.textures_delta.clear();
        let missing: Vec<char> =
            ctx.fonts_mut(|f| text.chars().filter(|c| !f.has_glyph(&font, *c)).collect());
        assert!(missing.is_empty(), "no font for {missing:?}");
    }
}
