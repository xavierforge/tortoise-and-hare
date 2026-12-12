# Tortoise & Hare

![The bar during a one-minute demo talk: waiting on the cover, starting on the first advance, counting down, falling behind, skipping ahead, catching up and resetting](docs/demo.gif)

A click-through pacing bar for slide talks. It sits across the bottom of a
screen, above Keynote's full-screen slideshow and presenter display, and shows
two runners on one track:

- **Tortoise**: the wall clock. Moves steadily from left to right at
  `elapsed / total planned time`.
- **Hare**: your slides. Jumps to the planned start of whatever slide Keynote
  is showing, with that slide's planned time window highlighted.

Keep the tortoise inside the hare's window and you are on schedule. The text
on the right says whether you are ahead, on time (with seconds left on the
current slide), or behind.

Slide tracking is not driven by keyboard hooks. A background thread asks
Keynote every 500 ms whether a slideshow is playing and which slide is up, so
builds and
animations within a slide do not move the hare, and jumping back or forward
snaps it to the right place immediately.

## Status and requirements

- **macOS and Keynote only, today.** Other presentation apps and Linux are
  planned but not implemented.
- **A Rust toolchain** to build it: a recent stable release, for example from
  [rustup](https://rustup.rs).
- **Automation permission.** The first time you run it, macOS will ask to
  allow the program to control Keynote (Automation permission). Approve it, or
  the poller will report an error in the bar's status line.
- **Labels are in Traditional Chinese** for now (for example "翻頁後開始計時"
  and "重設").

## Install

```sh
cargo install --git https://github.com/xavierforge/tortoise-and-hare
```

Or from a clone of this repository:

```sh
cargo install --path .
```

Either way the binary is called `tortoise-and-hare`.

## Quick start

Before the talk, optionally put `[talk 30m]` in any slide's presenter notes
(or pass `--minutes 30`), and time tags like `[2m]` on slides that need their
own time (see [Time tags](#time-tags-in-presenter-notes)). Then:

1. **Open the deck in Keynote and start the bar**, in either order:
   `tortoise-and-hare` (or `tortoise-and-hare --screen 1` for the external
   display).
2. **Enter play mode and wait on the cover slide.** The clock is held: the
   bar shows "翻頁後開始計時" and the tortoise does not move yet.
3. **Advance to the next slide** when you start talking. The clock starts.

If you speak over your cover slide, duplicate it: the first copy is the waiting
slide, and you press next when you start talking.

If Keynote is not running or has no open document yet, the bar prints
"Waiting for a Keynote deck: open your presentation (Ctrl+C to quit)" and
checks again about once a second; it never launches Keynote itself. `--plan`
and `--check` do not wait: they report the missing deck and exit.

The schedule is read once at startup from the front document's presenter
notes, so the timings live inside the deck and follow slides when you reorder,
duplicate or delete them. If no total is found and some slides are untagged,
it asks "Planned talk length in minutes: " on the terminal (with a bell if it
had to wait for the deck).

## Time tags in presenter notes

Tags are bracketed, case-insensitive, and may sit anywhere in a slide's notes,
among your own text. Only the first tag of each kind on a slide counts.

| Tag | Meaning |
| --- | --- |
| `[talk 30m]`, `[talk 1h]`, `[talk 45m30s]` | Planned length of the whole talk (any slide; the first one wins, with a warning if there are more) |
| `[90s]`, `[2m]`, `[1m30s]`, `[1h]` | Planned time for this slide |

A duration is whole numbers with units `h`, `m`, `s` in that order, adding up to
more than zero. Anything else in brackets, like `[click]`, `[demo]`, `[1]`,
`[0s]` or `[1.5m]`, is not a tag and is ignored.

How the time is shared out:

- Skipped slides get no time. Neither does the waiting slide (see below) with
  `start_on = advance`; a slide tag on it is ignored, with a note at startup.
- Tagged slides get their tag.
- The other slides share what is left of the total equally.
- The total comes from `--minutes`, else `[talk ...]`, else the prompt. If
  every timed slide is tagged, no total is needed: the plan is their sum (also
  when that sum is under a given total, with a note).
- Tags adding up to more than the total are an error, and so are tags that
  use up the whole total while untagged slides are left.

`--plan` prints each slide's planned start, planned time and where it came
from (`tag`, `shared`, `skipped`, `waiting`), then the total and its source.

## Schedule file (override)

`--config <file>` uses a TOML file instead, and the presenter notes are not read
at all (`--minutes` cannot be combined with it):

```toml
title = "Demo talk"
on_resume = "continue"   # or "reset"
start_on = "advance"     # or "play"
slides = [30, 90, 120, 120, 180]   # seconds per slide, in order
```

The total talk length and each slide's planned start/end are derived from the
list. `slides.example.toml` is a commented example: copy it to `slides.toml`
(which git ignores) and edit that. Without a file, `on_resume` and `start_on`
come from the flags below or their defaults.

## Running

```sh
tortoise-and-hare                          # bar on the main display
tortoise-and-hare --screen 1               # bar on the external display
tortoise-and-hare --plan                   # print the planned schedule and exit
tortoise-and-hare --minutes 25 --plan      # check a plan for 25 minutes
tortoise-and-hare --config slides.toml     # schedule from a file
tortoise-and-hare --list-screens           # see what is attached
tortoise-and-hare --check                  # one Keynote query, then exit
```

| Flag | Meaning |
| --- | --- |
| `--config <file>` | Read the schedule from a TOML file instead of the presenter notes |
| `--minutes <N>` | Planned talk length in minutes, fractions allowed; overrides `[talk ...]`, not allowed with `--config` |
| `--screen <N>` | Display to draw on: 0 = main (default), 1 = the first external display, and so on |
| `--height <points>` | Height of the bar (default 72) |
| `--poll-ms <ms>` | How often to ask Keynote for its state (default 500) |
| `--on-resume continue\|reset` | Override the file's or the default `on_resume` |
| `--start-on advance\|play` | Override the file's or the default `start_on` |
| `--start-slide <N>` | Start the clock at slide N's planned start, for rehearsing from the middle of the deck; start the Keynote slideshow from that same slide |
| `--no-buttons` | Hide the reset button and keep the whole bar click-through (the reset key still works) |
| `--reset-key <shortcut>` | Reset key for this run, like `ctrl+alt+r`, overriding the user config; `none` turns it off (see [Reset key](#reset-key)) |
| `--tortoise <file>`, `--hare <file>` | Draw that runner as a GIF or PNG for this run (see [Custom runners](#custom-runners)) |
| `--plan` | Print the resolved schedule and exit |
| `--list-screens` | Print the attached displays and exit |
| `--check` | Query Keynote once, print the result, and exit |

## When the clock starts and stops

By default (`start_on = "advance"`) the timer waits while you sit on the slide
the slideshow started on, so you can enter play mode early; the bar shows
"翻頁後開始計時" and the clock starts the first time you move to another slide.
That waiting slide (slide 1, or slide N with `--start-slide N`) gets no planned
time, so both runners line up when the clock starts. With `start_on = "play"`
the timer starts the moment Keynote begins playing. Either way it pauses when
the slideshow is exited, and either continues or resets on the next play
depending on `on_resume` (a reset waits on the slide it restarts on again).

## Reset button

Once the clock has started (playing or paused), a small "重設" button sits
between the clock and the track, for when the clock was started by accident.
The first click turns it into "確定重設？" for 3 seconds; a second click in that
time resets, otherwise it turns back. A reset puts the clock back to where it
starts (0, or slide N's planned start with `--start-slide N`) and waits again:
if the slideshow is still playing, the bar holds on the slide that is showing
and the clock starts on your next slide change. With `start_on = "play"` it
restarts from that point at once while the slideshow plays.

Only the button takes clicks; the rest of the bar stays click-through, so
clicks there still reach Keynote. Clicking the button does not take keyboard
focus from Keynote, so a clicker keeps advancing slides. Pass `--no-buttons`
for a bar with no button at all.

## Reset key

During a slideshow the mouse pointer is hidden, so the reset also has a
keyboard shortcut: ⌃⌥R (`ctrl+alt+r`) by default. It works like the button and
shares its confirmation: the first press arms the reset (the button turns into
"確定重設？" and the bottom line says "再按一次 ⌃⌥R 重設"), and a second press
within 3 seconds resets. A click and a key press also confirm each other, in
either order. Before the clock has started the key does nothing. It also works
with `--no-buttons`, where the bottom line is the only sign it is armed.

The key is captured system-wide while the bar runs: Keynote and every other
app stop seeing ⌃⌥R until the bar quits. It is registered as a global hotkey,
which needs no extra macOS permission (no Accessibility or Input Monitoring).
If another app already holds the same shortcut, the bar prints a warning and
runs without it. Plain R is not a good choice: Keynote's presenter display uses
it to reset its own timer.

Change it in the user config (see [Custom runners](#custom-runners) for where
that file lives), or for one run with `--reset-key <shortcut>`:

```toml
[keys]
reset = "ctrl+alt+r"   # "" or "none" turns the shortcut off
```

A shortcut is modifiers and one letter or digit joined by `+`, in any case:
`ctrl` (or `control`), `alt` (or `option`), `shift`, `cmd` (or `command`,
`super`). It needs at least one of ctrl, alt or cmd. Any other value stops the
program at startup with a message naming the value and where it came from.
`--plan` prints it as `reset key: ⌃⌥R`, or `reset key: off`.

## Custom runners

Either runner can be your own image instead of the emoji: an animated GIF, a
still GIF or a PNG. Set it once in your user config, which applies to every
talk (it is separate from the per-talk schedule file):
`$XDG_CONFIG_HOME/tortoise-and-hare/config.toml`, or
`~/.config/tortoise-and-hare/config.toml` when `XDG_CONFIG_HOME` is not set
(also on macOS).

```toml
[tortoise]
image = "~/Pictures/turtle.gif"   # GIF (animated or still) or PNG
flip = false                      # optional: mirror it horizontally
[hare]
image = "hare.png"                # relative to this file's folder
```

Both sections and both keys are optional; a runner without an image keeps its
emoji, and with no file at all the bar looks as usual. `--tortoise <file>` and
`--hare <file>` replace the file's `image` for one run (relative to the current
directory; `flip` still comes from the file).

The image takes the emoji's place, and the legend shows it too. Transparent
borders around the art are trimmed, and each image is scaled so its visible
pixels cover about the same area as the other runner's, whatever its shape: a
wide tortoise and a tall hare look the same size. Art drawn larger than its
pixels stays crisp, so pixel art works well; 64x64 with a transparent
background is plenty for the default bar height. Animations follow each frame's delay, but only while the clock is
running: idle, waiting on the cover slide, or paused, both runners hold their
first frame.

Images are loaded at startup, so a missing file, a format other than GIF or
PNG, a file over 20 MB, an animation over 500 frames or a user config with an
unknown key stops the program before the bar opens. `--plan` loads them too
and prints the user config it read, one line per runner, such as
`tortoise: /Users/me/Pictures/turtle.gif (24 frames, 128x96)` or
`hare: emoji`, and the reset key, so you can check your setup without opening
the bar. The same file also sets the reset key, in a `[keys]` section (see
[Reset key](#reset-key)).


## How it is built

- `eframe`/`egui` draws the bar in a borderless transparent window.
- `objc2-app-kit` then raises that window to `NSScreenSaverWindowLevel`, adds
  `CanJoinAllSpaces | FullScreenAuxiliary | Stationary`, turns on
  `ignoresMouseEvents`, hides the app from the Dock (`Accessory` policy), and
  pins the frame to the bottom of the chosen `NSScreen`.
- For the reset button, the window's class is swapped at startup for an
  `NSPanel` subclass that refuses key and main status, with the
  `NonactivatingPanel` style, so a click on it neither activates the app nor
  takes focus from Keynote. Each frame (about 30 a second) the bar reads the
  global cursor position (`NSEvent::mouseLocation`), converts it to window
  coordinates, and turns `ignoresMouseEvents` off only while the cursor is
  over the visible button. If a click activates the app anyway, activation is
  handed straight back to Keynote, and a line saying so is printed.
  `--no-buttons` skips all of this.
- The reset key is a Carbon `RegisterEventHotKey` hotkey, through the
  `global-hotkey` crate, registered once the window exists. The key-down
  arrives on the main thread, is passed to the bar over a channel and wakes it
  for a repaint.
- `osascript` is run from a background thread; the UI thread only reads the
  latest snapshot.
- Labels are in Traditional Chinese; eframe's `system_fonts` feature pulls the
  CJK glyphs and the two runner emoji from the system fonts on demand.

## Reading the bar

| Element | Meaning |
| --- | --- |
| 🐢 below the track | Real elapsed time, moving at `elapsed / total` |
| 🐇 above the track | Planned start of the slide Keynote is showing |
| Light blue band | That slide's planned time window (start to end) |
| Green text / fill | Ahead: the clock has not yet reached this slide's start |
| Blue text / fill | On time: the clock is inside the slide's window; shows seconds left |
| Red text / fill | Behind: the clock is past the slide's planned end |
| Yellow bottom line | Warning, e.g. slide count differs from the schedule |
| "重設" button | Reset the clock; click again on "確定重設？" within 3 s to confirm (or press ⌃⌥R twice) |
| Grey | Idle, waiting for the first slide change, or Keynote not available |

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
