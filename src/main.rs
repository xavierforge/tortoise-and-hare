//! Tortoise & Hare: a click-through pacing bar for Keynote talks on macOS.
//!
//! The tortoise walks the planned total time; the hare jumps to wherever your
//! current slide should be. Keep the tortoise inside the hare's window.

mod config;
mod keynote;
#[cfg(target_os = "macos")]
mod macos;
mod timer;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;

use crate::config::{ResumePolicy, Schedule};
use crate::keynote::Poller;
use crate::timer::Timer;

#[derive(Parser, Debug)]
#[command(name = "tortoise_and_hare", version, about)]
struct Cli {
    /// TOML schedule with per-slide seconds.
    #[arg(short, long, default_value = "slides.toml")]
    config: PathBuf,

    /// Which display to draw on: 0 = main (usually your laptop / presenter
    /// display), 1 = the first external display, and so on.
    #[arg(short, long, default_value_t = 0)]
    screen: usize,

    /// Height of the bar in points.
    #[arg(long, default_value_t = 72.0)]
    height: f64,

    /// How often to ask Keynote for its state, in milliseconds.
    #[arg(long, default_value_t = 500)]
    poll_ms: u64,

    /// Override the schedule's on_resume policy.
    #[arg(long, value_enum)]
    on_resume: Option<ResumePolicy>,

    /// Start the clock as if slides before this one were already delivered on
    /// time: the tortoise begins at this slide's planned start. Use it when
    /// rehearsing from the middle of the deck (1-based slide number).
    #[arg(long, value_name = "N")]
    start_slide: Option<usize>,

    /// Print the attached displays and exit.
    #[arg(long)]
    list_screens: bool,

    /// Query Keynote once, print the result, and exit.
    #[arg(long)]
    check: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.check {
        match keynote::query_once() {
            Ok(status) => println!("{status:?}"),
            Err(e) => bail!("{e}"),
        }
        return Ok(());
    }

    let mut schedule = Schedule::load(&cli.config)?;
    if let Some(policy) = cli.on_resume {
        schedule.on_resume = policy;
    }
    let offset = match cli.start_slide {
        None => Duration::ZERO,
        Some(n) if n >= 1 && n <= schedule.slide_count() => {
            Duration::from_secs_f64(schedule.start_of(n - 1))
        }
        Some(n) => bail!(
            "--start-slide {n} is out of range (schedule has {} slides)",
            schedule.slide_count()
        ),
    };
    eprintln!(
        "{} slides, {} total, on_resume = {:?}, clock starts at {} (slide {})",
        schedule.slide_count(),
        ui::fmt_clock(schedule.total),
        schedule.on_resume,
        ui::fmt_clock(offset.as_secs_f64()),
        cli.start_slide.unwrap_or(1)
    );

    run(cli, schedule, offset)
}

#[cfg(target_os = "macos")]
fn run(cli: Cli, schedule: Schedule, offset: Duration) -> Result<()> {
    use objc2::MainThreadMarker;

    let mtm = MainThreadMarker::new().context("must start on the main thread")?;
    let screens = macos::screens(mtm);
    if cli.list_screens {
        for (i, s) in screens.iter().enumerate() {
            println!("screen {i}: {}x{} at ({}, {})", s.width, s.height, s.x, s.y);
        }
        return Ok(());
    }
    let Some(target) = screens.get(cli.screen).copied() else {
        bail!(
            "screen {} does not exist ({} attached); try --list-screens",
            cli.screen,
            screens.len()
        );
    };
    let height = cli.height;
    let timer = Timer::new(schedule.on_resume).with_offset(offset);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Tortoise & Hare")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_resizable(false)
            .with_has_shadow(false)
            .with_inner_size([target.width as f32, height as f32]),
        ..Default::default()
    };

    let poll = Duration::from_millis(cli.poll_ms.max(100));
    eframe::run_native(
        "Tortoise & Hare",
        options,
        Box::new(move |cc| {
            let mtm = MainThreadMarker::new().expect("eframe creation runs on the main thread");
            macos::hide_from_dock(mtm);
            let window = macos::ns_window(cc).expect("resolve NSWindow");
            macos::make_overlay(&window);
            macos::pin_to_bottom(&window, target, height);

            let ctx = cc.egui_ctx.clone();
            let poller = Poller::spawn(poll, move || ctx.request_repaint());
            Ok(Box::new(ui::App::new(schedule, timer, poller)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe: {e}"))
}

#[cfg(not(target_os = "macos"))]
fn run(_cli: Cli, _schedule: Schedule, _offset: Duration) -> Result<()> {
    bail!("this tool drives Keynote and only runs on macOS")
}
