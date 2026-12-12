//! Tortoise & Hare: a click-through pacing bar for slide talks. Only Keynote
//! on macOS is supported today.
//!
//! The tortoise walks the planned total time; the hare jumps to wherever your
//! current slide should be. Keep the tortoise inside the hare's window.

mod config;
mod i18n;
mod keynote;
#[cfg(target_os = "macos")]
mod macos;
mod notes;
mod prefs;
mod shortcut;
mod sprite;
mod timer;
mod ui;

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;

use crate::config::{ResumePolicy, Schedule, StartPolicy};
use crate::i18n::{Lang, LangSource};
use crate::keynote::{Deck, DeckQuery, Poller};
use crate::prefs::Prefs;
use crate::shortcut::Shortcut;
use crate::sprite::Sprite;
use crate::timer::{StartGate, Timer};

/// A pacing bar for slide talks: a tortoise for the clock, a hare for your
/// slides. Only Keynote on macOS is supported today.
#[derive(Parser, Debug)]
#[command(name = "tortoise-and-hare", version)]
struct Cli {
    /// TOML schedule with per-slide seconds. Without it the schedule is read
    /// from the presenter notes of the deck open in Keynote.
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Planned talk length in minutes, for slides without a time tag in
    /// their presenter notes. Overrides a `[talk ...]` tag; not allowed with
    /// --config.
    #[arg(long, value_name = "MINUTES")]
    minutes: Option<f64>,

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

    /// Override the schedule's start_on policy: `advance` holds the clock on
    /// the slide the show starts on until you move to another slide, `play`
    /// starts it as soon as the slideshow plays.
    #[arg(long, value_enum)]
    start_on: Option<StartPolicy>,

    /// Start the clock as if slides before this one were already delivered on
    /// time: the tortoise begins at this slide's planned start. Use it when
    /// rehearsing from the middle of the deck (1-based slide number).
    #[arg(long, value_name = "N")]
    start_slide: Option<usize>,

    /// No reset button: the whole bar stays click-through, as in earlier
    /// versions.
    #[arg(long)]
    no_buttons: bool,

    /// Image for the tortoise (GIF or PNG) for this run, overriding the user
    /// config's `[tortoise] image`.
    #[arg(long, value_name = "PATH")]
    tortoise: Option<PathBuf>,

    /// Image for the hare (GIF or PNG) for this run, overriding the user
    /// config's `[hare] image`.
    #[arg(long, value_name = "PATH")]
    hare: Option<PathBuf>,

    /// Global shortcut that resets the clock (press twice within 3 s), like
    /// `ctrl+alt+r`; overrides the user config's `[keys] reset`. `none`
    /// turns it off.
    #[arg(long, value_name = "SHORTCUT")]
    reset_key: Option<String>,

    /// Language of the bar's labels: `en`, `zh-TW`, or `auto` for the
    /// system language (the default); overrides the user config's
    /// `[ui] language`.
    #[arg(long, value_name = "LANG")]
    lang: Option<String>,

    /// Print the attached displays and exit.
    #[arg(long)]
    list_screens: bool,

    /// Query Keynote once, print the result, and exit.
    #[arg(long)]
    check: bool,

    /// Print the resolved schedule and exit without opening the bar.
    #[arg(long)]
    plan: bool,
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

    if cli.list_screens {
        return list_screens();
    }

    // Before waiting on Keynote, so a bad image or key stops us at once.
    let setup = load_user_setup(&cli)?;

    let first_slide = cli.start_slide.unwrap_or(1);
    let loaded = match &cli.config {
        Some(path) => from_config(&cli, path)?,
        None => from_deck(&cli)?,
    };
    let schedule = loaded.schedule;
    let offset = Duration::from_secs_f64(schedule.start_of(first_slide - 1));

    if cli.plan {
        print_plan(
            &schedule,
            &loaded.origins,
            &loaded.source,
            &loaded.total_from,
        );
        setup.print();
        return Ok(());
    }

    let wait_note = match schedule.start_on {
        StartPolicy::Advance => format!(", slide {first_slide} not timed (waiting slide)"),
        StartPolicy::Play => String::new(),
    };
    eprintln!(
        "{}: {} slides, {} total ({}), on_resume = {:?}, start_on = {:?}{wait_note}, clock starts at {} (slide {first_slide}), reset key {}, language {} ({})",
        loaded.source,
        schedule.slide_count(),
        ui::fmt_clock(schedule.total),
        loaded.total_from,
        schedule.on_resume,
        schedule.start_on,
        ui::fmt_clock(offset.as_secs_f64()),
        shortcut::describe(setup.reset_key),
        setup.lang.0.tag(),
        setup.lang.1,
    );

    run(cli, schedule, offset, setup)
}

/// The runner images and reset key for this run, and where they came from.
struct UserSetup {
    /// The user config path looked at, and whether it existed.
    config: Option<(PathBuf, bool)>,
    tortoise: Option<(PathBuf, Sprite)>,
    hare: Option<(PathBuf, Sprite)>,
    /// None when turned off.
    reset_key: Option<Shortcut>,
    lang: (Lang, LangSource),
}

impl UserSetup {
    fn print(&self) {
        match &self.config {
            Some((path, true)) => println!("user config: {}", path.display()),
            Some((path, false)) => {
                println!("user config: none ({} does not exist)", path.display())
            }
            None => println!("user config: none (neither XDG_CONFIG_HOME nor HOME is set)"),
        }
        for (name, runner) in [("tortoise", &self.tortoise), ("hare", &self.hare)] {
            match runner {
                None => println!("{name}: emoji"),
                Some((path, s)) => println!(
                    "{name}: {} ({} frame{}, {}x{})",
                    path.display(),
                    s.frames.len(),
                    if s.frames.len() == 1 { "" } else { "s" },
                    s.source_size.0,
                    s.source_size.1,
                ),
            }
        }
        println!("reset key: {}", shortcut::describe(self.reset_key));
        println!("language: {} ({})", self.lang.0.tag(), self.lang.1);
    }
}

/// The reset key from `--reset-key`, else the user config, else the
/// default. A bad value is an error naming where it came from.
fn resolve_reset_key(
    flag: Option<&str>,
    config: Option<&str>,
    path: &Path,
) -> Result<Option<Shortcut>> {
    match (flag, config) {
        (Some(raw), _) => {
            Shortcut::parse(raw).map_err(|e| anyhow::anyhow!("--reset-key {raw:?}: {e}"))
        }
        (None, Some(raw)) => Shortcut::parse(raw).map_err(|e| {
            anyhow::anyhow!(
                "user config {}: [keys] reset = {raw:?}: {e}",
                path.display()
            )
        }),
        (None, None) => Ok(Shortcut::parse(shortcut::DEFAULT_RESET).expect("valid default")),
    }
}

/// The interface language from `--lang`, else the user config, else the
/// system's preferred language `system`, else English. A bad value is an
/// error naming where it came from.
fn resolve_language(
    flag: Option<&str>,
    config: Option<&str>,
    path: &Path,
    system: Option<&str>,
) -> Result<(Lang, LangSource)> {
    let flag = flag
        .map(|raw| i18n::parse_choice(raw).map_err(|e| anyhow::anyhow!("--lang {raw:?}: {e}")))
        .transpose()?;
    let config = config
        .map(|raw| {
            i18n::parse_choice(raw).map_err(|e| {
                anyhow::anyhow!(
                    "user config {}: [ui] language = {raw:?}: {e}",
                    path.display()
                )
            })
        })
        .transpose()?;
    Ok(i18n::resolve(flag, config, system))
}

#[cfg(target_os = "macos")]
fn system_language() -> Option<String> {
    macos::preferred_language()
}

#[cfg(not(target_os = "macos"))]
fn system_language() -> Option<String> {
    None
}

/// Read the user config and decode the runner images and reset key it or
/// the flags name.
fn load_user_setup(cli: &Cli) -> Result<UserSetup> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    let path = prefs::config_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        home.as_deref(),
    );
    let prefs = match &path {
        Some(path) => Prefs::load(path)?,
        None => None,
    };
    let config = path.map(|p| (p, prefs.is_some()));
    let prefs = prefs.unwrap_or_default();
    let config_dir = config
        .as_ref()
        .and_then(|(p, _)| p.parent())
        .unwrap_or(Path::new("."));
    let reset_key = resolve_reset_key(
        cli.reset_key.as_deref(),
        prefs.keys.reset.as_deref(),
        config.as_ref().map_or(Path::new(""), |(p, _)| p),
    )?;
    let lang = resolve_language(
        cli.lang.as_deref(),
        prefs.ui.language.as_deref(),
        config.as_ref().map_or(Path::new(""), |(p, _)| p),
        system_language().as_deref(),
    )?;
    let home = home.map(PathBuf::from);
    let runner = |name: &str, flag: &Option<PathBuf>, p: &prefs::RunnerPrefs| -> Result<_> {
        let path = match (flag, &p.image) {
            (Some(flag), _) => flag.clone(),
            (None, Some(raw)) => prefs::resolve_path(raw, config_dir, home.as_deref()),
            (None, None) => return Ok(None),
        };
        let sprite = Sprite::load(name, &path, p.flip)?;
        Ok(Some((path, sprite)))
    };
    Ok(UserSetup {
        tortoise: runner("tortoise", &cli.tortoise, &prefs.tortoise)?,
        hare: runner("hare", &cli.hare, &prefs.hare)?,
        reset_key,
        lang,
        config,
    })
}

/// The schedule plus what `--plan` and the startup line say about it.
struct Loaded {
    schedule: Schedule,
    /// Per slide: where its planned time came from.
    origins: Vec<&'static str>,
    /// Deck name or config path.
    source: String,
    /// Where the total came from.
    total_from: String,
}

fn check_start_slide(cli: &Cli, slide_count: usize) -> Result<()> {
    match cli.start_slide {
        Some(n) if n == 0 || n > slide_count => {
            bail!("--start-slide {n} is out of range (schedule has {slide_count} slides)")
        }
        _ => Ok(()),
    }
}

/// `--config`: the file sets every slide; presenter notes are not read.
fn from_config(cli: &Cli, path: &Path) -> Result<Loaded> {
    if cli.minutes.is_some() {
        bail!(
            "--minutes cannot be combined with --config: the file already sets every slide's time"
        );
    }
    let mut schedule = Schedule::load(path)?;
    if let Some(policy) = cli.on_resume {
        schedule.on_resume = policy;
    }
    if let Some(policy) = cli.start_on {
        schedule.start_on = policy;
    }
    check_start_slide(cli, schedule.slide_count())?;
    let mut origins = vec!["file"; schedule.slide_count()];
    // The waiting slide's planned time is not counted, so the tortoise and the
    // hare both sit at its planned start when the clock opens on the advance.
    // Zeroing slide N leaves slide N's own start (the offset) unchanged.
    if schedule.start_on == StartPolicy::Advance {
        let idx = cli.start_slide.unwrap_or(1) - 1;
        schedule.zero_slide(idx)?;
        origins[idx] = "waiting";
    }
    Ok(Loaded {
        schedule,
        origins,
        source: format!("config {}", path.display()),
        total_from: "sum of the file".into(),
    })
}

/// No `--config`: plan from the open deck's presenter notes. `--plan` needs
/// the deck now; opening the bar waits until one is open.
fn from_deck(cli: &Cli) -> Result<Loaded> {
    let (deck, waited) = if cli.plan {
        (deck_now(keynote::query_deck())?, false)
    } else {
        wait_for_deck(
            keynote::query_deck,
            || eprintln!("Waiting for a Keynote deck: open your presentation (Ctrl+C to quit)"),
            || std::thread::sleep(Duration::from_secs(1)),
        )?
    };
    let flag_total = match cli.minutes {
        None => None,
        Some(m) if m.is_finite() && m > 0.0 => Some(m * 60.0),
        Some(m) => bail!("--minutes {m} must be a positive number"),
    };
    let on_resume = cli.on_resume.unwrap_or_default();
    let start_on = cli.start_on.unwrap_or_default();
    check_start_slide(cli, deck.slides.len())?;
    let waiting = (start_on == StartPolicy::Advance).then(|| cli.start_slide.unwrap_or(1) - 1);

    let plan = notes::allocate(&deck.slides, waiting, flag_total, || ask_minutes(waited))?;
    for message in &plan.messages {
        eprintln!("{message}");
    }
    let mut schedule =
        Schedule::from_durations(plan.durations, Some(deck.name.clone()), on_resume)?;
    schedule.start_on = start_on;
    Ok(Loaded {
        schedule,
        origins: plan.origins.iter().map(|o| o.label()).collect(),
        source: format!("deck \"{}\"", deck.name),
        total_from: plan.total_source.to_string(),
    })
}

/// The deck as one query found it, or why there is none.
fn deck_now(query: Result<DeckQuery, String>) -> Result<Deck> {
    match query {
        Ok(DeckQuery::Deck(deck)) => Ok(deck),
        Ok(DeckQuery::NotRunning) => {
            bail!("Keynote is not running: open the deck in Keynote first, or pass --config <file>")
        }
        Ok(DeckQuery::NoDocument) => {
            bail!("Keynote has no open document: open the deck first, or pass --config <file>")
        }
        Err(e) => bail!("reading the deck from Keynote: {e}"),
    }
}

/// Query until a deck is open, calling `announce` once before the first
/// wait and `sleep` between queries. Keynote not running or without a
/// document is waited out; any other query error ends the wait. Returns the
/// deck and whether it had to wait.
fn wait_for_deck(
    mut query: impl FnMut() -> Result<DeckQuery, String>,
    announce: impl FnOnce(),
    mut sleep: impl FnMut(),
) -> Result<(Deck, bool)> {
    let mut announce = Some(announce);
    loop {
        match query() {
            Ok(DeckQuery::NotRunning | DeckQuery::NoDocument) => {}
            other => return deck_now(other).map(|deck| (deck, announce.is_none())),
        }
        if let Some(announce) = announce.take() {
            announce();
        }
        sleep();
    }
}

/// Ask for the talk length on the terminal, in seconds. After waiting for
/// the deck, ring the bell first: the speaker is probably looking at Keynote.
fn ask_minutes(waited: bool) -> Result<f64> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        bail!("no talk length: add [talk 30m] to a slide's presenter notes, or pass --minutes <N>");
    }
    if waited {
        eprint!("\x07");
    }
    eprint!("Planned talk length in minutes: ");
    std::io::stderr().flush()?;
    let mut line = String::new();
    stdin.lock().read_line(&mut line)?;
    match line.trim().parse::<f64>() {
        Ok(m) if m.is_finite() && m > 0.0 => Ok(m * 60.0),
        _ => bail!("{:?} is not a positive number of minutes", line.trim()),
    }
}

fn print_plan(schedule: &Schedule, origins: &[&str], source: &str, total_from: &str) {
    println!("slide  start     planned   from");
    for (i, origin) in origins.iter().enumerate() {
        println!(
            "{:>5}  {:<8}  {:<8}  {origin}",
            i + 1,
            ui::fmt_clock(schedule.start_of(i)),
            ui::fmt_clock(schedule.durations[i]),
        );
    }
    println!(
        "total  {} ({total_from}), {} slides, from {source}",
        ui::fmt_clock(schedule.total),
        schedule.slide_count(),
    );
}

#[cfg(target_os = "macos")]
fn list_screens() -> Result<()> {
    use objc2::MainThreadMarker;

    let mtm = MainThreadMarker::new().context("must start on the main thread")?;
    for (i, s) in macos::screens(mtm).iter().enumerate() {
        println!("screen {i}: {}x{} at ({}, {})", s.width, s.height, s.x, s.y);
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn list_screens() -> Result<()> {
    bail!("this tool drives Keynote and only runs on macOS")
}

#[cfg(target_os = "macos")]
fn run(cli: Cli, schedule: Schedule, offset: Duration, setup: UserSetup) -> Result<()> {
    use objc2::MainThreadMarker;

    let mtm = MainThreadMarker::new().context("must start on the main thread")?;
    let screens = macos::screens(mtm);
    let Some(target) = screens.get(cli.screen).copied() else {
        bail!(
            "screen {} does not exist ({} attached); try --list-screens",
            cli.screen,
            screens.len()
        );
    };
    let height = cli.height;
    let source = match cli.config {
        Some(_) => ui::Source::Config,
        None => ui::Source::Deck,
    };
    let buttons = !cli.no_buttons;
    let timer = Timer::new(schedule.on_resume).with_offset(offset);
    let gate = StartGate::new(schedule.start_on, schedule.on_resume);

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
        // winit activates the app at launch by default, which would take
        // keyboard focus from Keynote, even mid-slideshow. The bar is still
        // shown by `orderFrontRegardless` in `pin_to_bottom`.
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        })),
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
            let host: Option<Box<dyn ui::Host>> = if buttons {
                if !macos::make_nonactivating(&window) {
                    eprintln!(
                        "could not make the bar a non-activating panel; a click on the \
                         reset button hands focus back to Keynote instead"
                    );
                }
                Some(Box::new(macos::Host::new(window.clone(), mtm)))
            } else {
                None
            };
            macos::make_overlay(&window);
            macos::pin_to_bottom(&window, target, height);

            let art = |name: &str, image: Option<(PathBuf, Sprite)>| {
                image.map(|(_, sprite)| ui::Art::upload(&cc.egui_ctx, name, sprite))
            };
            let runners = ui::Runners {
                tortoise: art("tortoise", setup.tortoise),
                hare: art("hare", setup.hare),
            };
            let reset_key = setup.reset_key.and_then(|shortcut| {
                let ctx = cc.egui_ctx.clone();
                let presses = macos::register_reset_key(shortcut, move || ctx.request_repaint())?;
                Some(ui::ResetKey {
                    label: shortcut.to_string(),
                    presses,
                })
            });
            let ctx = cc.egui_ctx.clone();
            let poller = Poller::spawn(poll, move || ctx.request_repaint());
            let text = setup.lang.0.strings();
            Ok(Box::new(
                ui::App::new(schedule, source, timer, gate, poller, host, runners, text)
                    .with_reset_key(reset_key),
            ))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe: {e}"))
}

#[cfg(not(target_os = "macos"))]
fn run(_cli: Cli, _schedule: Schedule, _offset: Duration, _setup: UserSetup) -> Result<()> {
    bail!("this tool drives Keynote and only runs on macOS")
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::VecDeque;

    use super::*;
    use crate::keynote::DeckSlide;

    fn deck() -> Deck {
        Deck {
            name: "Talk".into(),
            slides: vec![DeckSlide {
                notes: "[talk 10m]".into(),
                skipped: false,
            }],
        }
    }

    /// Run `wait_for_deck` over scripted replies; returns its result, how
    /// often it announced, and how often it slept.
    fn wait_over(replies: Vec<Result<DeckQuery, String>>) -> (Result<(Deck, bool)>, usize, usize) {
        let mut replies = VecDeque::from(replies);
        let announced = Cell::new(0);
        let slept = Cell::new(0);
        let result = wait_for_deck(
            || replies.pop_front().expect("queried past the script"),
            || announced.set(announced.get() + 1),
            || slept.set(slept.get() + 1),
        );
        (result, announced.get(), slept.get())
    }

    #[test]
    fn reset_key_flag_beats_config_beats_default() {
        let path = Path::new("/home/me/.config/tortoise-and-hare/config.toml");
        let shown =
            |flag, config| shortcut::describe(resolve_reset_key(flag, config, path).unwrap());
        assert_eq!(shown(None, None), "⌃⌥R");
        assert_eq!(shown(None, Some("cmd+shift+r")), "⇧⌘R");
        assert_eq!(shown(Some("ctrl+1"), Some("cmd+shift+r")), "⌃1");
        assert_eq!(shown(Some("none"), None), "off");
        assert_eq!(shown(None, Some("")), "off");
    }

    #[test]
    fn bad_reset_key_names_its_source() {
        let path = Path::new("/home/me/.config/tortoise-and-hare/config.toml");
        let err = resolve_reset_key(None, Some("ctrl+f5"), path)
            .unwrap_err()
            .to_string();
        assert!(err.contains(&path.display().to_string()), "{err}");
        assert!(err.contains("\"ctrl+f5\""), "{err}");
        let err = resolve_reset_key(Some("r"), None, path)
            .unwrap_err()
            .to_string();
        assert!(err.contains("--reset-key \"r\""), "{err}");
    }

    #[test]
    fn language_flag_beats_config_beats_system() {
        let path = Path::new("/home/me/.config/tortoise-and-hare/config.toml");
        let lang = |flag, config, system| resolve_language(flag, config, path, system).unwrap();
        assert_eq!(
            lang(None, None, Some("zh-Hant-TW")),
            (Lang::ZhTw, LangSource::System)
        );
        assert_eq!(
            lang(None, Some("zh_tw"), Some("en-US")),
            (Lang::ZhTw, LangSource::Config)
        );
        assert_eq!(
            lang(Some("en"), Some("zh-TW"), Some("zh-TW")),
            (Lang::En, LangSource::Flag)
        );
        assert_eq!(
            lang(Some("auto"), Some("zh-TW"), Some("en-GB")),
            (Lang::En, LangSource::System)
        );
        assert_eq!(lang(None, None, None), (Lang::En, LangSource::Default));
    }

    #[test]
    fn bad_language_names_its_source() {
        let path = Path::new("/home/me/.config/tortoise-and-hare/config.toml");
        let err = resolve_language(None, Some("fr"), path, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(&path.display().to_string()), "{err}");
        assert!(err.contains("[ui] language = \"fr\""), "{err}");
        let err = resolve_language(Some("zh-CN"), None, path, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("--lang \"zh-CN\""), "{err}");
    }

    #[test]
    fn deck_open_at_once_does_not_wait() {
        let (result, announced, slept) = wait_over(vec![Ok(DeckQuery::Deck(deck()))]);
        assert_eq!(result.unwrap(), (deck(), false));
        assert_eq!((announced, slept), (0, 0));
    }

    #[test]
    fn waits_through_keynote_starting_up() {
        let (result, announced, slept) = wait_over(vec![
            Ok(DeckQuery::NotRunning),
            Ok(DeckQuery::NotRunning),
            Ok(DeckQuery::NoDocument),
            Ok(DeckQuery::Deck(deck())),
        ]);
        assert_eq!(result.unwrap(), (deck(), true));
        assert_eq!((announced, slept), (1, 3));
    }

    #[test]
    fn query_errors_end_the_wait() {
        let (result, announced, slept) = wait_over(vec![
            Ok(DeckQuery::NoDocument),
            Err("osascript failed: not authorized".into()),
        ]);
        let err = result.unwrap_err().to_string();
        assert!(err.contains("not authorized"), "{err}");
        assert_eq!((announced, slept), (1, 1));
    }
}
