# Tortoise & Hare

English | [繁體中文](README.zh-TW.md)

![The bar during a one-minute demo talk: waiting on the cover, starting on the first advance, counting down, falling behind, skipping ahead, catching up and resetting](docs/demo.gif)

A pacing bar for slide talks. It sits across the bottom of the screen, above
Keynote's full-screen slideshow, and shows two runners on one track:

- **Tortoise**: the clock. It moves steadily from left to right as the talk
  goes on.
- **Hare**: your slides. It jumps to the planned start of the slide Keynote is
  showing, with that slide's planned time window highlighted.

Keep the tortoise inside the hare's window and you are on time. The text on the
right says whether you are ahead, on time (with the seconds left on this slide)
or behind.

## Features

- **Starts when you do.** Enter play mode early and wait on the cover: the
  clock starts on your first slide change, not when the slideshow starts.
- **Timings live in the deck.** Put `[talk 20m]` in the presenter notes and
  the time is shared out across the slides; tag the slides that need their own
  time. No second file to keep in sync, and timings follow slides when you
  reorder or delete them.
- **Stays out of the way.** The bar is click-through and never takes keyboard
  focus, so your clicker keeps driving Keynote.
- **A countdown** in the last 10 seconds of each slide.
- **Reset by button or key**, with a second press to confirm, for when the
  clock started by accident.
- **Your own runners**: swap the emoji for any GIF or PNG.
- **English or Traditional Chinese labels**, following your system language.

## Requirements

- **macOS and Keynote, for now.** Other presentation apps and Linux are planned
  but not implemented.
- **A Rust toolchain** to build it: a recent stable release, for example from
  [rustup](https://rustup.rs).
- **Automation permission.** The first time you run it, macOS asks to allow the
  program to control Keynote. Approve it, or the bar shows an error.

## Install

```sh
cargo install --git https://github.com/xavierforge/tortoise-and-hare
```

Or from a clone of this repository: `cargo install --path .`. Either way the
command is called `tortoise-and-hare`.

## Quick start

Optionally, put `[talk 20m]` in the presenter notes of any slide (or pass
`--minutes 20` later). Then:

1. **Open the deck in Keynote and run `tortoise-and-hare`**, in either order.
   Add `--screen 1` to put the bar on the external display.
2. **Enter play mode and wait on the cover slide.** The clock is held: the bar
   says "Advance a slide to start".
3. **Advance to the next slide when you start talking.** The clock starts.

If you speak over your cover slide, duplicate it: the first copy is the slide
you wait on, and you press next (to the identical copy) when you start talking.

If Keynote has no deck open yet, the bar waits for one and says so on the
terminal; it never launches Keynote itself. If no talk length is found, it asks
for one on the terminal.

## Reading the bar

The labels below are the English ones. The bar also speaks Traditional
Chinese (the demo GIF above shows it) and picks one from your system language;
[User config](#user-config) explains how to choose.

| Element | Meaning |
| --- | --- |
| 🐢 below the track | The clock: real elapsed time |
| 🐇 above the track | Planned start of the slide Keynote is showing |
| Light blue band | That slide's planned time window |
| Green, "Ahead +Ns" | Ahead: the clock has not reached this slide's start yet |
| Blue, "Ns left" | On time: N seconds left on this slide |
| Amber, "Next slide in Ns" | On time, last 10 seconds of this slide (the bar flashes three times) |
| Red, "Behind -Ns" | Behind: the clock is past this slide's planned end |
| "Slide 2 / 6" | The slide Keynote is showing, of the schedule's slides |
| "Advance a slide to start" | Waiting on the cover: advance to start the clock |
| "Reset" / "Reset?" | Reset button / click again to confirm |
| "Press ⌃⌥R again to reset" | Reset armed: press the key again to confirm |
| Yellow line at the bottom | A warning, for example the slide count changed |
| Grey | Idle, waiting, or Keynote not available |

## Planning the time

### Time tags in presenter notes

By default the schedule is read from the presenter notes of the deck open in
Keynote, once, when the bar starts. Tags are in square brackets, are
case-insensitive and can sit anywhere among your own notes.

| Tag | Meaning |
| --- | --- |
| `[talk 30m]`, `[talk 1h]`, `[talk 45m30s]` | Length of the whole talk (on any slide; the first one counts) |
| `[90s]`, `[2m]`, `[1m30s]` | Time for this slide |

A duration is whole numbers with `h`, `m`, `s`, in that order. Anything else in
brackets, like `[click]`, `[90]` or `[1.5m]`, is not a tag and is ignored.

How the time is shared out:

- Tagged slides get their tag; the other slides share what is left equally.
- Skipped slides get no time, and neither does the cover you wait on.
- The talk length comes from `--minutes`, else `[talk ...]`, else a question on
  the terminal. If every slide is tagged, no length is needed.
- Tags adding up to more than the talk length stop the bar with an error.

### Check the plan before the talk

`tortoise-and-hare --plan` prints every slide's planned start and time, and
where each came from (`tag`, `shared`, `skipped`, `waiting`), plus the runners,
reset key and language in use, then exits without opening the bar.

### Schedule file instead of notes

`--config <file>` reads the schedule from a TOML file and ignores the presenter
notes. `slides.example.toml` is a commented example; copy it to `slides.toml`
(git ignores that name) and edit it.

```toml
title = "Demo talk"
on_resume = "continue"   # or "reset"
start_on = "advance"     # or "play"
slides = [30, 90, 120, 120, 180]   # seconds per slide, in order
```

## During the talk

### When the clock starts and stops

- **Start**: on the first slide change after the slideshow starts
  (`start_on = "advance"`, the default). The slide you waited on gets no time,
  so both runners start together. With `--start-on play` the clock starts as
  soon as the slideshow plays.
- **Pause**: when you leave the slideshow. On the next play the clock carries
  on (`on_resume = "continue"`, the default) or starts over
  (`--on-resume reset`).
- **Rehearse from the middle**: `--start-slide N` starts the clock at slide N's
  planned start; start the slideshow from that slide too.

### Reset

Once the clock has started, a "Reset" button sits left of the track. Click it,
and it turns into "Reset?" for 3 seconds; click again in that time to reset.
The clock goes back to its start and waits for your next slide change.

During a slideshow the mouse pointer is hidden, so the same reset is on a
keyboard shortcut: press **⌃⌥R** (Control-Option-R) twice within 3 seconds. A
click and a key press also confirm each other. The shortcut works system-wide
while the bar runs (Keynote does not see it) and needs no extra macOS
permission. If another app already uses it, the bar prints a warning and runs
without it. Change it in the [user config](#user-config) or with
`--reset-key`.

Only the button takes clicks; the rest of the bar is click-through, and
clicking the button does not take focus from Keynote. `--no-buttons` hides the
button; the shortcut still works.

## User config

Personal settings that apply to every talk live in
`~/.config/tortoise-and-hare/config.toml` (or under `$XDG_CONFIG_HOME` when it
is set). Everything is optional; without the file the bar uses its defaults.

```toml
[tortoise]
image = "tortoise.gif"   # GIF (animated or still) or PNG, relative to this file
flip = false             # mirror it horizontally

[hare]
image = "~/Pictures/hare.png"

[keys]
reset = "ctrl+alt+r"     # "none" turns the shortcut off

[ui]
language = "auto"        # "en", "zh-TW", or "auto" for the system language
```

**Runners.** An image replaces that runner's emoji, in the bar and in the
legend. It animates only while the clock runs. Transparent borders are trimmed
and both runners are scaled to look the same size, whatever their shape; pixel
art stays crisp. A 64x64 image with a transparent background is plenty.
`--tortoise <file>` and `--hare <file>` swap an image for one run.

**Reset shortcut.** Modifiers and one letter or digit, joined by `+`: `ctrl`,
`alt` (or `option`), `shift`, `cmd`, plus at least one of ctrl, alt or cmd.
Avoid plain R: Keynote's presenter display uses it to reset its own timer.

**Language.** The bar's labels come in English and Traditional Chinese. By
default (`"auto"`) the bar follows the first language in your macOS language
settings: Traditional Chinese (Taiwan, Hong Kong, Macau) gets Chinese labels,
anything else gets English. `zh-tw`, `zh_TW` and `zh-Hant` also mean
Traditional Chinese. `--lang` picks one for a single run. Terminal output is
always in English.

A missing image, an unsupported file, or a typo in this file stops the bar at
startup with a message, so you find out before the talk, not on stage.
`--plan` checks all of it too.

## Command line

```sh
tortoise-and-hare                        # bar on the main display
tortoise-and-hare --screen 1             # bar on the external display
tortoise-and-hare --plan                 # print the plan and exit
tortoise-and-hare --minutes 25 --plan    # try a 25-minute plan
tortoise-and-hare --config slides.toml   # schedule from a file
```

| Flag | Meaning |
| --- | --- |
| `--minutes <N>` | Talk length in minutes (fractions allowed); overrides `[talk ...]`, not with `--config` |
| `--config <file>` | Read the schedule from a TOML file instead of the presenter notes |
| `--screen <N>` | Display to draw on: 0 = main (default), 1 = first external, and so on |
| `--list-screens` | Print the attached displays and exit |
| `--height <points>` | Height of the bar (default 72) |
| `--start-on advance\|play` | When the clock starts (default `advance`) |
| `--on-resume continue\|reset` | What the clock does after you leave and re-enter the slideshow (default `continue`) |
| `--start-slide <N>` | Start the clock at slide N's planned start, for rehearsing |
| `--reset-key <shortcut>` | Reset shortcut for this run, like `ctrl+alt+r`; `none` turns it off |
| `--lang en\|zh-TW\|auto` | Language of the bar's labels for this run (default: the system language) |
| `--no-buttons` | No reset button; the whole bar is click-through |
| `--tortoise <file>`, `--hare <file>` | Runner image for this run |
| `--plan` | Print the schedule, runners, reset key and language, then exit |
| `--check` | Ask Keynote for its state once, print it and exit |
| `--poll-ms <ms>` | How often to ask Keynote for its state (default 500) |

## How it works

- A background thread asks Keynote through `osascript` every 500 ms whether a
  slideshow is playing and which slide is up. Builds within a slide do not move
  the hare, and jumping around the deck snaps it to the right place.
- `eframe`/`egui` draws the bar in a borderless transparent window, which
  `objc2-app-kit` raises above Keynote's full-screen slideshow on every Space,
  makes click-through and hides from the Dock.
- The window becomes a non-activating `NSPanel` that never takes key status,
  and turns click-through off only while the pointer is over the reset button,
  so clicking it does not take focus from Keynote.
- The reset shortcut is a Carbon `RegisterEventHotKey` hotkey (through the
  `global-hotkey` crate), which needs no Accessibility permission.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
