# Tortoise & Hare

A click-through pacing bar for Keynote talks on macOS. It sits across the
bottom of a screen, above Keynote's full-screen slideshow and presenter
display, and shows two runners on one track:

- **Tortoise**: the wall clock. Moves steadily from left to right at
  `elapsed / total planned time`.
- **Hare**: your slides. Jumps to the planned start of whatever slide Keynote
  is showing, with that slide's planned time window highlighted.

Keep the tortoise inside the hare's window and you are on schedule. The text
on the right says whether you are ahead, on time (with seconds left on the
current slide), or behind.

Nothing is driven by keyboard hooks. A background thread asks Keynote every
500 ms whether a slideshow is playing and which slide is up, so builds and
animations within a slide do not move the hare, and jumping back or forward
snaps it to the right place immediately.

## Schedule file

```toml
title = "Demo talk"
on_resume = "continue"   # or "reset"
slides = [30, 90, 120, 120, 180]   # seconds per slide, in order
```

The total talk length and each slide's planned start/end are derived from the
list. See `slides.toml` for a commented example.

## Running

```sh
cargo run --release -- --config slides.toml            # bar on the main display
cargo run --release -- --config slides.toml --screen 1 # bar on the external display
cargo run --release -- --list-screens                  # see what is attached
cargo run --release -- --check                         # one Keynote query, then exit
```

Flags: `--height <points>` (default 72), `--poll-ms <ms>` (default 500),
`--on-resume continue|reset` overrides the file, `--start-slide N` starts the
clock at slide N's planned start (for rehearsing from the middle of the deck;
start the Keynote slideshow from that same slide).

The timer starts the moment Keynote begins playing, pauses when the slideshow
is exited, and either continues or resets on the next play depending on
`on_resume`.

The first time you run it, macOS will ask to allow the program to control
Keynote (Automation permission). Approve it, or the poller will report an error
in the bar's status line.

## How it is built

- `eframe`/`egui` draws the bar in a borderless transparent window.
- `objc2-app-kit` then raises that window to `NSScreenSaverWindowLevel`, adds
  `CanJoinAllSpaces | FullScreenAuxiliary | Stationary`, turns on
  `ignoresMouseEvents`, hides the app from the Dock (`Accessory` policy), and
  pins the frame to the bottom of the chosen `NSScreen`.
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
| Grey | Idle or Keynote not available |

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
