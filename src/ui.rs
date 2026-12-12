//! The egui overlay: a race track across the bottom of the screen.
//!
//! * Tortoise = wall clock. Moves left to right at `elapsed / total`.
//! * Hare     = your slides. Sits at the planned start of the current slide,
//!   with the slide's planned time window highlighted on the track.
//! * On schedule means the tortoise is inside the hare's highlighted window.

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Stroke, TextureHandle,
    TextureId, TextureOptions, Vec2, ViewportCommand, pos2, vec2,
};

use crate::config::Schedule;
use crate::i18n::Strings;
use crate::keynote::{KeynoteStatus, Poller, Snapshot};
use crate::sprite::{self, Sprite};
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

/// Where the schedule came from, for wording the slide count warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `--config` file.
    Config,
    /// The deck's presenter notes, read once at startup.
    Deck,
}

/// The warning shown when Keynote's slide count differs from the schedule's.
pub fn slide_count_warning(t: &Strings, source: Source, keynote: usize, schedule: usize) -> String {
    match source {
        Source::Config => (t.count_config)(keynote, schedule),
        Source::Deck => (t.count_deck)(keynote, schedule),
    }
}

/// A custom runner image, uploaded to egui once at startup.
pub struct Art {
    frames: Vec<TextureHandle>,
    delays: Vec<Duration>,
    aspect: f32,
    coverage: f32,
}

impl Art {
    pub fn upload(ctx: &egui::Context, name: &str, sprite: Sprite) -> Self {
        let aspect = sprite.aspect();
        let coverage = sprite.coverage();
        let frames = sprite
            .frames
            .iter()
            .enumerate()
            .map(|(i, img)| {
                let size = [img.width() as usize, img.height() as usize];
                let image = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                ctx.load_texture(format!("{name}-{i}"), image, Self::ART_TEXTURE)
            })
            .collect();
        Self {
            frames,
            delays: sprite.delays,
            aspect,
            coverage,
        }
    }

    /// Runner art is usually small (often pixel art) and drawn larger than its
    /// pixels: keep the pixels crisp when magnifying, smooth when shrinking.
    const ART_TEXTURE: TextureOptions = TextureOptions {
        magnification: egui::TextureFilter::Nearest,
        ..TextureOptions::LINEAR
    };

    /// The frame to show `anim` into the animation, or the first frame
    /// when it is not animating.
    fn frame(&self, anim: Option<Duration>) -> TextureId {
        let i = anim.map_or(0, |t| sprite::frame_at(&self.delays, t));
        self.frames[i].id()
    }
}

/// Custom images for the runners; None draws the emoji.
#[derive(Default)]
pub struct Runners {
    pub tortoise: Option<Art>,
    pub hare: Option<Art>,
}

/// Size of a runner image with width over height `aspect`, fitted inside a
/// `side` by `side` square (like an emoji glyph). Wide art such as a tortoise
/// gets shorter rather than wider, so two runners drawn at the same `side`
/// keep the size relation their artwork has.
pub fn fit_size(aspect: f32, side: f32) -> Vec2 {
    if aspect >= 1.0 {
        vec2(side, side / aspect)
    } else {
        vec2(side * aspect, side)
    }
}

/// Share of the emoji box's area that a runner image's visible pixels cover
/// on screen; tuned so typical sprite art reads about as large as the emoji.
const RUNNER_VISIBLE_SHARE: f32 = 0.55;

/// On-screen size of a runner image so that its visible pixels cover the same
/// area whatever its shape: `aspect` is width over height and `coverage` the
/// visible share of the frame (see `Sprite::coverage`). A wide, solid tortoise
/// and a tall, airy hare then look the same size. Capped at `max_h` tall and
/// three times `side` wide.
pub fn runner_size(aspect: f32, coverage: f32, side: f32, max_h: f32) -> Vec2 {
    let visible = RUNNER_VISIBLE_SHARE * side * side;
    let mut h = (visible / (coverage * aspect)).sqrt();
    h = h.min(max_h).min(3.0 * side / aspect);
    vec2(h * aspect, h)
}

/// What the bar needs from the platform window to offer its reset button
/// while staying click-through everywhere else.
pub trait Host {
    /// Cursor position in window points, origin top-left (egui coordinates),
    /// read even while the window ignores the mouse.
    fn cursor(&self) -> Option<Pos2>;
    /// If a click on the bar activated this app, hand activation back to
    /// Keynote. Returns whether it had to.
    fn return_focus(&self) -> bool;
}

/// Convert a global AppKit mouse location (points, origin bottom-left of the
/// main screen, y up) into window coordinates (origin top-left, y down) for
/// a window whose frame has bottom-left `(x, y)` and height `height`.
/// Works on any screen, since AppKit frames share the global space.
pub fn window_point(mouse: (f64, f64), frame: (f64, f64, f64)) -> Pos2 {
    let (x, y, height) = frame;
    pos2((mouse.0 - x) as f32, (y + height - mouse.1) as f32)
}

/// How long the reset button waits for its confirming second click.
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(3);

/// Two-click confirmation: the first click arms, a second click within
/// [`CONFIRM_WINDOW`] confirms, otherwise it disarms by itself.
#[derive(Debug, Default)]
pub struct Confirm {
    armed_until: Option<Instant>,
}

impl Confirm {
    /// Register a click at `now`; true when it confirms the action.
    pub fn click(&mut self, now: Instant) -> bool {
        if self.armed(now) {
            self.armed_until = None;
            true
        } else {
            self.armed_until = Some(now + CONFIRM_WINDOW);
            false
        }
    }

    pub fn armed(&self, now: Instant) -> bool {
        self.armed_until.is_some_and(|until| now < until)
    }

    pub fn cancel(&mut self) {
        self.armed_until = None;
    }
}

/// What one press of the reset button or the reset key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetPress {
    /// The clock has not started: nothing to reset.
    Ignored,
    /// First press: waiting for a second one within [`CONFIRM_WINDOW`].
    Armed,
    /// Second press in time: reset the clock.
    Reset,
}

/// Decide what a press does. The button and the key share `confirm`, so a
/// click followed by the key (or the other way round) also confirms. Only
/// acts once the clock has started (running or paused).
pub fn reset_press(phase: Phase, confirm: &mut Confirm, now: Instant) -> ResetPress {
    if phase == Phase::Idle {
        ResetPress::Ignored
    } else if confirm.click(now) {
        ResetPress::Reset
    } else {
        ResetPress::Armed
    }
}

/// A registered global reset shortcut.
pub struct ResetKey {
    /// Display form for the status line, like `⌃⌥R`.
    pub label: String,
    /// One message per key-down.
    pub presses: Receiver<()>,
}

/// The button's state for one frame, for drawing. Present whenever buttons
/// are enabled, so its slot stays reserved while it is hidden.
struct ResetButton {
    rect: Rect,
    /// Shown once the clock has started (running or paused).
    visible: bool,
    armed: bool,
    hovered: bool,
}

/// After a press on the button, hand focus back once the mouse is released,
/// or after this long if the release never reaches us.
const FOCUS_RETURN_TIMEOUT: Duration = Duration::from_millis(500);

pub struct App {
    schedule: Schedule,
    source: Source,
    timer: Timer,
    gate: StartGate,
    poller: Poller,
    /// None with `--no-buttons`: fully click-through, no reset button.
    host: Option<Box<dyn Host>>,
    reset_confirm: Confirm,
    /// None when the shortcut is off or could not be registered.
    reset_key: Option<ResetKey>,
    /// Whether the window currently takes clicks (cursor over the button).
    clickable: bool,
    /// Set by a press on the button until focus has been handed back.
    focus_return_due: Option<Instant>,
    /// Latest (playing, slide) fed to the gate, re-applied after a reset.
    last_observed: Option<(bool, usize)>,
    last_snapshot: Option<Snapshot>,
    /// Last slide number Keynote reported while a document was open.
    last_slide: Option<usize>,
    /// The colour legend stays visible until this instant.
    legend_until: Instant,
    /// When the current slide's countdown began, so the flash can run its
    /// three blinks and then stop.
    flash_started: Option<Instant>,
    runners: Runners,
    /// The interface language's strings.
    text: &'static Strings,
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
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        schedule: Schedule,
        source: Source,
        timer: Timer,
        gate: StartGate,
        poller: Poller,
        host: Option<Box<dyn Host>>,
        runners: Runners,
        text: &'static Strings,
    ) -> Self {
        Self {
            schedule,
            source,
            timer,
            gate,
            poller,
            host,
            reset_confirm: Confirm::default(),
            reset_key: None,
            clickable: false,
            focus_return_due: None,
            last_observed: None,
            last_snapshot: None,
            last_slide: None,
            legend_until: Instant::now() + Duration::from_secs(LEGEND_SECS),
            flash_started: None,
            runners,
            text,
        }
    }

    /// Listen to a registered reset shortcut.
    pub fn with_reset_key(mut self, key: Option<ResetKey>) -> Self {
        self.reset_key = key;
        self
    }

    fn ingest(&mut self, now: Instant) {
        if let Some(snap) = self.poller.latest() {
            if let Ok(status) = &snap.status {
                let (playing, slide) = match status {
                    KeynoteStatus::Document { playing, slide, .. } => (*playing, *slide),
                    _ => (false, 0),
                };
                if let KeynoteStatus::Document { slide, .. } = status
                    && self.last_slide != Some(*slide)
                {
                    self.last_slide = Some(*slide);
                    eprintln!(
                        "[{}] slide -> {slide}",
                        fmt_clock(self.timer.elapsed(now).as_secs_f64())
                    );
                }
                self.last_observed = Some((playing, slide));
                self.apply(playing, slide, now);
            }
            self.last_snapshot = Some(snap);
        }
    }

    /// Feed one observation through the gate into the timer.
    fn apply(&mut self, playing: bool, slide: usize, now: Instant) {
        let running = self.gate.observe(playing, slide);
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

    /// Back to the configured offset with the gate re-armed; if Keynote is
    /// still playing, this waits on the current slide again (or, under
    /// `start_on = play`, restarts at once).
    fn reset_clock(&mut self, now: Instant) {
        eprintln!(
            "[{}] reset by hand",
            fmt_clock(self.timer.elapsed(now).as_secs_f64())
        );
        self.gate.reset();
        self.timer.reset();
        if let Some((playing, slide)) = self.last_observed {
            self.apply(playing, slide, now);
        }
    }

    /// Act on reset key presses since the last frame.
    fn reset_hotkey(&mut self, now: Instant) {
        let Some(key) = &self.reset_key else {
            return;
        };
        let presses = key.presses.try_iter().count();
        for _ in 0..presses {
            if reset_press(self.timer.phase(), &mut self.reset_confirm, now) == ResetPress::Reset {
                self.reset_clock(now);
            }
        }
    }

    /// Handle the reset button for this frame: decide whether the window
    /// takes clicks, act on a press, and hand focus back after one.
    fn reset_button(&mut self, ui: &egui::Ui, now: Instant) -> Option<ResetButton> {
        let cursor = self.host.as_ref()?.cursor();
        let rect = button_rect(ui.max_rect());
        let visible = self.timer.phase() != Phase::Idle;
        let hovered = visible && cursor.is_some_and(|p| rect.contains(p));
        if hovered != self.clickable {
            self.clickable = hovered;
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::MousePassthrough(!hovered));
        }

        let pressed = ui.input(|i| {
            i.pointer.primary_pressed()
                && i.pointer.press_origin().is_some_and(|p| rect.contains(p))
        });
        if visible && pressed {
            self.focus_return_due = Some(now + FOCUS_RETURN_TIMEOUT);
            if reset_press(self.timer.phase(), &mut self.reset_confirm, now) == ResetPress::Reset {
                self.reset_clock(now);
            }
        }
        if let Some(due) = self.focus_return_due {
            let released = !ui.input(|i| i.pointer.any_down());
            if released || now >= due {
                self.focus_return_due = None;
                if self.host.as_ref().is_some_and(|h| h.return_focus()) {
                    eprintln!("click activated the bar; handed focus back to Keynote");
                }
            }
        }

        // The press may have reset the clock to idle, which hides the button.
        Some(ResetButton {
            rect,
            visible: self.timer.phase() != Phase::Idle,
            armed: self.reset_confirm.armed(now),
            hovered,
        })
    }

    /// The bottom line: Keynote trouble and the slide count warning first,
    /// then the reset key hint while a reset is armed, then the waiting note.
    fn status_line(&self, now: Instant) -> Option<(String, Color32)> {
        let snap = self.last_snapshot.as_ref()?;
        let t = self.text;
        let hint = match &self.reset_key {
            Some(key) if self.reset_confirm.armed(now) => Some((t.reset_hint)(&key.label)),
            _ => None,
        };
        match &snap.status {
            Err(e) => Some(((t.query_error)(e), palette::BEHIND)),
            Ok(KeynoteStatus::NotRunning) => Some((t.not_running.into(), palette::MUTED)),
            Ok(KeynoteStatus::NoDocument) => Some((t.no_document.into(), palette::MUTED)),
            Ok(KeynoteStatus::Document { slide_count, .. })
                if *slide_count != self.schedule.slide_count() =>
            {
                Some((
                    slide_count_warning(t, self.source, *slide_count, self.schedule.slide_count()),
                    palette::WARN,
                ))
            }
            Ok(_) if hint.is_some() => hint.map(|text| (text, palette::WARN)),
            Ok(_) if self.gate.waiting() => Some((t.waiting.into(), palette::MUTED)),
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
    pub const BUTTON: Color32 = Color32::from_rgb(60, 60, 70);
    pub const BUTTON_HOVER: Color32 = Color32::from_rgb(85, 85, 98);
    /// Armed reset: a dark red that keeps the white label readable.
    pub const CONFIRM: Color32 = Color32::from_rgb(150, 50, 50);
    pub const CONFIRM_HOVER: Color32 = Color32::from_rgb(180, 62, 62);
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        self.ingest(now);
        self.reset_hotkey(now);
        // Nothing to confirm once the clock is back to idle, however that
        // happened (a reset, or Keynote restarting under on_resume = reset).
        if self.timer.phase() == Phase::Idle {
            self.reset_confirm.cancel();
        }
        let reset = self.reset_button(ui, now);
        let pacing = Pacing::compute(&self.schedule, &self.timer, self.last_slide, now);
        let status = self.status_line(now);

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
            reset.as_ref(),
            &self.runners,
            self.text,
        );

        // Smooth tortoise motion; the poller also wakes us on each new snapshot.
        // This also keeps the cursor check over the reset button within a
        // frame, picks up reset key presses, and lets an unconfirmed reset
        // revert on time.
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// The large status text on the right and its colour, or None before the
/// clock has started (idle, waiting on the cover, or just reset): with no
/// time on the clock there is nothing to be ahead of or behind yet.
pub fn verdict_label(p: &Pacing, t: &Strings) -> Option<(String, Color32)> {
    if p.phase == Phase::Idle {
        return None;
    }
    let (text, color) = match (p.verdict, p.countdown) {
        (_, Some(left)) => ((t.countdown)(&fmt_span(left.ceil())), palette::WARN),
        (Verdict::Ahead(s), _) => ((t.ahead)(&fmt_signed(s)), palette::AHEAD),
        (Verdict::OnTime(s), _) => ((t.on_time)(&fmt_span(s)), palette::ONTIME),
        (Verdict::Behind(s), _) => ((t.behind)(&fmt_signed(-s)), palette::BEHIND),
    };
    Some((text, color))
}

#[allow(clippy::too_many_arguments)]
fn draw(
    ui: &mut egui::Ui,
    schedule: &Schedule,
    p: &Pacing,
    status: Option<&(String, Color32)>,
    show_legend: bool,
    blink_on: bool,
    reset: Option<&ResetButton>,
    runners: &Runners,
    t: &Strings,
) {
    let full = ui.max_rect();
    let painter = ui.painter();
    painter.rect_filled(full, CornerRadius::ZERO, palette::BACKDROP);
    if blink_on {
        painter.rect_filled(full, CornerRadius::ZERO, palette::FLASH);
    }

    let h = full.height();
    let margin = margin(h);
    let font_big = FontId::proportional(big_size(h));
    let font_small = FontId::proportional(small_size(h));
    let emoji_size = (h * 0.30).clamp(14.0, 36.0);

    // Left block: elapsed / total and state.
    let left_w = left_width(h);
    let (phase_label, phase_color) = match p.phase {
        Phase::Idle => (
            match &schedule.title {
                Some(title) => (t.idle_titled)(title),
                None => t.idle.to_owned(),
            },
            palette::MUTED,
        ),
        Phase::Running => (t.playing.to_owned(), palette::ONTIME),
        Phase::Paused => (t.paused.to_owned(), palette::WARN),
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
    let right_w = right_width(h, t);
    let slide_text = match p.keynote_slide {
        Some(n) if p.slide_clamped => (t.slide_clamped)(n, schedule.slide_count()),
        Some(n) => (t.slide)(n, schedule.slide_count()),
        None => (t.slide_unknown)(schedule.slide_count()),
    };
    if let Some((verdict_text, verdict_color)) = verdict_label(p, t) {
        let verdict_text_color = if blink_on {
            palette::TEXT
        } else {
            verdict_color
        };
        painter.text(
            pos2(full.right() - margin, full.center().y - h * 0.08),
            Align2::RIGHT_BOTTOM,
            verdict_text,
            if p.countdown.is_some() {
                FontId::proportional(font_big.size * COUNTDOWN_SCALE)
            } else {
                font_big
            },
            verdict_text_color,
        );
    }
    painter.text(
        pos2(full.right() - margin, full.center().y + h * 0.08),
        Align2::RIGHT_TOP,
        slide_text,
        font_small.clone(),
        palette::MUTED,
    );

    // Reset button between the left block and the track. Its slot is kept
    // whenever buttons are enabled, so the track does not jump when it shows.
    if let Some(b) = reset
        && b.visible
    {
        draw_reset(painter, b, font_small.clone(), t);
    }

    // Track in the middle.
    let track_left = if let Some(b) = reset {
        b.rect.right() + margin * 0.5
    } else {
        full.left() + margin + left_w
    };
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
    let fill_color = verdict_label(p, t).map_or(palette::MUTED, |(_, c)| c);
    painter.rect_filled(fill, track_h / 2.0, fill_color.gamma_multiply(0.6));

    // Runners: hare above the track at the slide's planned start, tortoise
    // below at the clock. Custom images animate only while the clock runs.
    let anim = (p.phase == Phase::Running).then(|| Duration::from_secs_f64(p.elapsed));
    // Room between the track and the bar's edge, the most a runner may take.
    let art_h = track.top() - 2.0 - full.top() - 1.0;
    let runner = |anchor: Pos2, align: Align2, art: Option<&Art>, emoji: &str, color| match art {
        Some(art) => {
            let rect = align.anchor_size(
                anchor,
                runner_size(art.aspect, art.coverage, emoji_size, art_h),
            );
            painter.image(
                art.frame(anim),
                rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            painter.text(
                anchor,
                align,
                emoji,
                FontId::proportional(emoji_size),
                color,
            );
        }
    };
    runner(
        pos2(x_at(p.hare_start), track.top() - 2.0),
        Align2::CENTER_BOTTOM,
        runners.hare.as_ref(),
        "🐇",
        palette::HARE,
    );
    runner(
        pos2(x_at(p.tortoise), track.bottom() + 2.0),
        Align2::CENTER_TOP,
        runners.tortoise.as_ref(),
        "🐢",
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
        None if show_legend => draw_legend(
            painter,
            pos2(full.center().x, full.bottom() - 2.0),
            foot,
            runners,
            t,
        ),
        None => {}
    }
}

fn margin(h: f32) -> f32 {
    (h * 0.25).clamp(12.0, 40.0)
}

fn left_width(h: f32) -> f32 {
    (h * 2.6).clamp(120.0, 260.0)
}

fn big_size(h: f32) -> f32 {
    (h * 0.34).clamp(14.0, 40.0)
}

/// The countdown is drawn this much larger than the other verdicts.
const COUNTDOWN_SCALE: f32 = 1.15;

fn small_size(h: f32) -> f32 {
    (h * 0.22).clamp(11.0, 24.0)
}

/// Width kept for the right block (verdict and slide counter).
fn right_width(h: f32, t: &Strings) -> f32 {
    (h * t.right_block).clamp(150.0, 100.0 * t.right_block)
}

/// Where the reset button sits on a bar filling `full`: right of the clock
/// block, vertically centred, clear of the track and the bottom line. Both
/// drawing and hit-testing use this one rect.
pub fn button_rect(full: Rect) -> Rect {
    let h = full.height();
    let font = small_size(h);
    let size = vec2(font * 6.0, font * 1.8);
    let left = full.left() + margin(h) + left_width(h) + font * 0.5;
    Rect::from_min_size(pos2(left, full.center().y - size.y / 2.0), size)
}

fn draw_reset(painter: &egui::Painter, b: &ResetButton, font: FontId, t: &Strings) {
    let (label, fill) = match (b.armed, b.hovered) {
        (true, true) => (t.reset_confirm, palette::CONFIRM_HOVER),
        (true, false) => (t.reset_confirm, palette::CONFIRM),
        (false, true) => (t.reset, palette::BUTTON_HOVER),
        (false, false) => (t.reset, palette::BUTTON),
    };
    let radius = b.rect.height() * 0.3;
    painter.rect_filled(b.rect, radius, fill);
    painter.rect_stroke(
        b.rect,
        radius,
        Stroke::new(1.0, palette::MUTED),
        egui::StrokeKind::Inside,
    );
    painter.text(
        b.rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        palette::TEXT,
    );
}

/// `🐢 Elapsed  🐇 Slide's planned start  ● Ahead  ● On time  ● Behind`,
/// centred on `anchor`. A runner with a custom image shows its first frame,
/// text high, instead of the emoji.
fn draw_legend(
    painter: &egui::Painter,
    anchor: egui::Pos2,
    font: FontId,
    runners: &Runners,
    t: &Strings,
) {
    let items: [(Option<&Art>, &str, &str, Color32); 5] = [
        (
            runners.tortoise.as_ref(),
            "🐢 ",
            t.legend_elapsed,
            palette::TORTOISE,
        ),
        (runners.hare.as_ref(), "🐇 ", t.legend_hare, palette::HARE),
        (None, "● ", t.legend_ahead, palette::AHEAD),
        (None, "● ", t.legend_on_time, palette::ONTIME),
        (None, "● ", t.legend_behind, palette::BEHIND),
    ];
    let gap = font.size * 1.2;
    let icon_gap = font.size * 0.3;
    let laid: Vec<_> = items
        .iter()
        .map(|(art, mark, label, color)| {
            let text = match art {
                Some(_) => (*label).to_owned(),
                None => format!("{mark}{label}"),
            };
            let icon = art.map(|a| (a.frame(None), fit_size(a.aspect, font.size)));
            (icon, painter.layout_no_wrap(text, font.clone(), *color))
        })
        .collect();
    let width = |(icon, g): &(Option<(TextureId, Vec2)>, std::sync::Arc<egui::Galley>)| {
        icon.map_or(0.0, |(_, size)| size.x + icon_gap) + g.size().x
    };
    let total: f32 = laid.iter().map(width).sum::<f32>() + gap * (laid.len() as f32 - 1.0);
    let mut x = anchor.x - total / 2.0;
    for item in laid {
        let w = width(&item);
        let (icon, g) = item;
        let h = g.size().y;
        if let Some((texture, size)) = icon {
            let centre = pos2(x + size.x / 2.0, anchor.y - h / 2.0);
            painter.image(
                texture,
                Rect::from_center_size(centre, size),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.galley(pos2(x + size.x + icon_gap, anchor.y - h), g, Color32::WHITE);
        } else {
            painter.galley(pos2(x, anchor.y - h), g, Color32::WHITE);
        }
        x += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ResumePolicy;
    use crate::i18n::{EN, ZH_TW};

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
    fn no_verdict_before_the_clock_starts() {
        let s = sched();
        let now = Instant::now();
        // Idle on slide 3: the hare is ahead of the tortoise, but no verdict.
        let idle = Pacing::compute(&s, &Timer::new(ResumePolicy::Continue), Some(3), now);
        assert_eq!(verdict_label(&idle, &ZH_TW), None);
        // After a reset the clock is idle again.
        let (mut timer, now) = running_for(10);
        timer.reset();
        assert_eq!(
            verdict_label(&Pacing::compute(&s, &timer, Some(3), now), &ZH_TW),
            None
        );
        // Running shows it.
        let (timer, now) = running_for(10);
        let running = Pacing::compute(&s, &timer, Some(3), now);
        assert_eq!(verdict_label(&running, &ZH_TW).unwrap().0, "超前 +1:50");
        assert_eq!(verdict_label(&running, &EN).unwrap().0, "Ahead +1:50");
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
    fn confirm_needs_a_second_click_within_the_window() {
        let t0 = Instant::now();
        let mut c = Confirm::default();
        assert!(!c.armed(t0));
        assert!(!c.click(t0));
        assert!(c.armed(t0 + Duration::from_secs(1)));
        assert!(c.click(t0 + Duration::from_millis(2900)));
        // Confirming disarms it.
        assert!(!c.armed(t0 + Duration::from_millis(2950)));
    }

    #[test]
    fn confirm_reverts_after_the_window() {
        let t0 = Instant::now();
        let mut c = Confirm::default();
        c.click(t0);
        assert!(!c.armed(t0 + CONFIRM_WINDOW));
        // A late click only arms it again.
        assert!(!c.click(t0 + CONFIRM_WINDOW));
        assert!(c.armed(t0 + CONFIRM_WINDOW + Duration::from_secs(1)));
        assert!(c.click(t0 + CONFIRM_WINDOW + Duration::from_secs(2)));
    }

    #[test]
    fn confirm_cancel_disarms() {
        let t0 = Instant::now();
        let mut c = Confirm::default();
        c.click(t0);
        c.cancel();
        assert!(!c.armed(t0));
        assert!(!c.click(t0 + Duration::from_secs(1)));
    }

    #[test]
    fn reset_press_is_ignored_while_idle() {
        let t0 = Instant::now();
        let mut c = Confirm::default();
        assert_eq!(reset_press(Phase::Idle, &mut c, t0), ResetPress::Ignored);
        assert!(!c.armed(t0), "an ignored press does not arm");
        assert_eq!(
            reset_press(Phase::Idle, &mut c, t0 + Duration::from_secs(1)),
            ResetPress::Ignored
        );
    }

    #[test]
    fn reset_press_arms_then_resets_within_the_window() {
        let t0 = Instant::now();
        for phase in [Phase::Running, Phase::Paused] {
            let mut c = Confirm::default();
            assert_eq!(reset_press(phase, &mut c, t0), ResetPress::Armed);
            assert!(c.armed(t0 + Duration::from_secs(1)));
            assert_eq!(
                reset_press(phase, &mut c, t0 + Duration::from_millis(2900)),
                ResetPress::Reset
            );
            assert!(!c.armed(t0 + Duration::from_millis(2950)));
        }
    }

    #[test]
    fn reset_press_after_the_window_arms_again() {
        let t0 = Instant::now();
        let mut c = Confirm::default();
        assert_eq!(reset_press(Phase::Running, &mut c, t0), ResetPress::Armed);
        let late = t0 + CONFIRM_WINDOW;
        assert_eq!(reset_press(Phase::Running, &mut c, late), ResetPress::Armed);
        assert_eq!(
            reset_press(Phase::Running, &mut c, late + Duration::from_secs(2)),
            ResetPress::Reset
        );
    }

    #[test]
    fn click_then_key_and_key_then_click_complete_the_reset() {
        let t0 = Instant::now();
        // The button and the key both press through `reset_press` on the
        // app's one `Confirm`: whichever comes first arms, the other confirms.
        let (click, key) = (t0, t0 + Duration::from_secs(1));
        let mut shared = Confirm::default();
        assert_eq!(
            reset_press(Phase::Running, &mut shared, click),
            ResetPress::Armed
        );
        assert_eq!(
            reset_press(Phase::Running, &mut shared, key),
            ResetPress::Reset
        );
        let (key, click) = (t0, t0 + Duration::from_secs(2));
        let mut shared = Confirm::default();
        assert_eq!(
            reset_press(Phase::Paused, &mut shared, key),
            ResetPress::Armed
        );
        assert_eq!(
            reset_press(Phase::Paused, &mut shared, click),
            ResetPress::Reset
        );
    }

    #[test]
    fn window_point_flips_y_on_the_main_screen() {
        // A 72 pt bar along the bottom of a 1440x900 main screen.
        let frame = (0.0, 0.0, 72.0);
        assert_eq!(window_point((100.0, 72.0), frame), pos2(100.0, 0.0));
        assert_eq!(window_point((100.0, 0.0), frame), pos2(100.0, 72.0));
        assert_eq!(window_point((10.0, 50.0), frame), pos2(10.0, 22.0));
    }

    #[test]
    fn window_point_on_a_secondary_screen() {
        // External display left of and below the main one.
        let frame = (-1920.0, -300.0, 72.0);
        assert_eq!(window_point((-1900.0, -250.0), frame), pos2(20.0, 22.0));
        // The same point on the main screen is far outside this window.
        let p = window_point((20.0, 22.0), frame);
        assert!(p.x > 1900.0 && p.y < 0.0);
    }

    #[test]
    fn button_hit_test_matches_its_slot() {
        let full = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 72.0));
        let b = button_rect(full);
        let frame = (0.0, 0.0, 72.0);
        // Centre of the button in AppKit coordinates (y up).
        let centre = (b.center().x as f64, 72.0 - b.center().y as f64);
        assert!(b.contains(window_point(centre, frame)));
        // The clock block, the track and the bottom line are outside it.
        assert!(!b.contains(window_point((30.0, 36.0), frame)));
        assert!(!b.contains(window_point((720.0, 36.0), frame)));
        assert!(!b.contains(window_point((b.center().x as f64, 2.0), frame)));
        // Clear of the left block and inside the bar.
        assert!(b.left() > margin(72.0) + left_width(72.0));
        assert!(b.top() > 0.0 && b.bottom() < 72.0);
        // Room for the armed label in the button font.
        assert!(b.width() >= small_size(72.0) * 5.5);
    }

    #[test]
    fn slide_count_warning_names_the_source() {
        assert_eq!(
            slide_count_warning(&ZH_TW, Source::Config, 12, 10),
            "注意: Keynote 有 12 頁，設定檔有 10 頁"
        );
        assert_eq!(
            slide_count_warning(&ZH_TW, Source::Deck, 12, 10),
            "簡報頁數已變動（原 10 頁，現 12 頁），請重開工具"
        );
        assert_eq!(
            slide_count_warning(&EN, Source::Config, 12, 10),
            "Keynote has 12 slides, schedule has 10"
        );
        assert_eq!(
            slide_count_warning(&EN, Source::Deck, 12, 10),
            "Deck changed (was 10, now 12 slides): restart the bar"
        );
    }

    #[test]
    fn runners_of_different_shapes_cover_the_same_area() {
        let side = 20.0;
        let visible = |v: Vec2, coverage: f32| v.x * v.y * coverage;
        let square = runner_size(1.0, 0.5, side, 100.0);
        let wide = runner_size(2.0, 0.8, side, 100.0);
        assert!((visible(square, 0.5) - visible(wide, 0.8)).abs() < 0.01);
        assert!((wide.x / wide.y - 2.0).abs() < 1e-4);
        // Capped by the room above or below the track.
        assert_eq!(runner_size(1.0, 0.01, side, 25.0).y, 25.0);
    }

    #[test]
    fn images_fit_inside_the_runner_square() {
        assert_eq!(fit_size(1.0, 30.0), vec2(30.0, 30.0));
        assert_eq!(fit_size(2.0, 30.0), vec2(30.0, 15.0));
        assert_eq!(fit_size(0.5, 30.0), vec2(15.0, 30.0));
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

    /// The bar can be labelled in Traditional Chinese and uses two emoji;
    /// egui's bundled fonts have neither, so the system font fallback must
    /// supply them. Every string in the zh-TW table is checked.
    #[test]
    fn system_fallback_covers_cjk_and_runners() {
        let ctx = egui::Context::default();
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
        let text = crate::i18n::ZH_TW.samples().concat() + "⌃⌥⇧⌘R🐢🐇●";
        let font = egui::FontId::proportional(20.0);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.fonts_mut(|f| {
                let _ = f.layout_no_wrap(text.clone(), font.clone(), egui::Color32::WHITE);
            });
        });
        out.textures_delta.clear();
        let missing: Vec<char> =
            ctx.fonts_mut(|f| text.chars().filter(|c| !f.has_glyph(&font, *c)).collect());
        assert!(missing.is_empty(), "no font for {missing:?}");
    }

    /// The longest labels of each language fit their slots, measured with
    /// the fonts the bar draws with, from a short bar to a tall one.
    #[test]
    fn labels_fit_their_slots() {
        use super::*;
        use crate::i18n::{EN, ZH_TW};

        let ctx = egui::Context::default();
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let width = |text: String, size: f32| {
            let font = FontId::proportional(size);
            ctx.fonts_mut(|f| f.layout_no_wrap(text, font, Color32::WHITE).size().x)
        };
        for t in [&EN, &ZH_TW] {
            for h in [40.0, 72.0, 120.0] {
                let right = right_width(h, t);
                let big = big_size(h);
                let small = small_size(h);
                for (text, size) in [
                    ((t.countdown)("10s"), big * COUNTDOWN_SCALE),
                    ((t.behind)("-12:34"), big),
                    ((t.ahead)("+12:34"), big),
                    ((t.slide_clamped)(88, 60), small),
                    ((t.slide)(88, 88), small),
                ] {
                    let w = width(text.clone(), size);
                    assert!(
                        w <= right,
                        "{text:?} is {w} wide at h = {h}, right block {right}"
                    );
                }
                let button = button_rect(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, h)));
                for label in [t.reset, t.reset_confirm] {
                    let w = width(label.to_owned(), small);
                    assert!(w <= button.width() * 0.9, "{label:?} at h = {h}");
                }
            }
            // The legend, centred on a 1280 pt wide bar of the default
            // height, stays clear of the reset button and the right block.
            let h = 72.0;
            let foot = small_size(h) * 0.8;
            let legend: f32 = [
                format!("🐢 {}", t.legend_elapsed),
                format!("🐇 {}", t.legend_hare),
                format!("● {}", t.legend_ahead),
                format!("● {}", t.legend_on_time),
                format!("● {}", t.legend_behind),
            ]
            .into_iter()
            .map(|s| width(s, foot))
            .sum::<f32>()
                + foot * 1.2 * 4.0;
            let full = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, h));
            let free_left = button_rect(full).right();
            let free_right = full.right() - margin(h) - right_width(h, t);
            assert!(
                640.0 - legend / 2.0 > free_left && 640.0 + legend / 2.0 < free_right,
                "legend {legend} wide"
            );
        }
    }
}
