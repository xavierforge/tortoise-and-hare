//! Background poller that asks Keynote (via `osascript`) whether a
//! slideshow is playing and which slide is showing.
//!
//! The AppleScript query takes 100-700 ms, so it lives on its own thread and
//! publishes the latest snapshot into a shared slot; the UI thread only ever
//! locks the mutex for a copy.

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What Keynote looked like at the last successful poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeynoteStatus {
    /// Keynote is not launched.
    NotRunning,
    /// Keynote is up but has no open document.
    NoDocument,
    /// A document is open.
    Document {
        playing: bool,
        slide: usize,
        slide_count: usize,
    },
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub status: Result<KeynoteStatus, String>,
}

/// Checking `is running` first avoids launching Keynote just by asking.
const SCRIPT: &str = r#"
if application "Keynote" is running then
    tell application "Keynote"
        set p to playing
        if (count of documents) is 0 then return "nodoc"
        set n to slide number of current slide of front document
        set c to count of slides of front document
        return "doc," & p & "," & n & "," & c
    end tell
else
    return "notrunning"
end if
"#;

pub fn query_once() -> Result<KeynoteStatus, String> {
    let out = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .output()
        .map_err(|e| format!("spawning osascript: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("osascript failed: {}", err.trim()));
    }
    parse_reply(String::from_utf8_lossy(&out.stdout).trim())
}

pub fn parse_reply(reply: &str) -> Result<KeynoteStatus, String> {
    let mut parts = reply.split(',');
    match parts.next() {
        Some("notrunning") => Ok(KeynoteStatus::NotRunning),
        Some("nodoc") => Ok(KeynoteStatus::NoDocument),
        Some("doc") => {
            let playing = match parts.next() {
                Some("true") => true,
                Some("false") => false,
                other => return Err(format!("bad playing flag {other:?} in {reply:?}")),
            };
            let slide = parts
                .next()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| format!("bad slide number in {reply:?}"))?;
            let slide_count = parts
                .next()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| format!("bad slide count in {reply:?}"))?;
            Ok(KeynoteStatus::Document {
                playing,
                slide,
                slide_count,
            })
        }
        _ => Err(format!("unrecognised reply {reply:?}")),
    }
}

/// One slide of the open deck, as read for planning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckSlide {
    pub notes: String,
    pub skipped: bool,
}

/// The front document's name and slides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deck {
    pub name: String,
    pub slides: Vec<DeckSlide>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeckQuery {
    NotRunning,
    NoDocument,
    Deck(Deck),
}

/// Record separator between the reply's fields.
const RS: char = '\u{1e}';
/// Unit separator between the per-slide items of a field.
const US: char = '\u{1f}';

/// Reads every slide's presenter notes and skipped flag in two bulk queries
/// (a per-slide loop is far slower), then joins them with control characters
/// that do not appear in notes: `deck RS name RS skipped... RS notes...`,
/// items separated by US. Notes go last so the parser can take the rest whole.
const DECK_SCRIPT: &str = r#"
if application "Keynote" is running then
    tell application "Keynote"
        if (count of documents) is 0 then return "nodoc"
        set d to front document
        set nm to name of d
        set ns to presenter notes of every slide of d
        set sk to skipped of every slide of d
    end tell
    set saved to AppleScript's text item delimiters
    set AppleScript's text item delimiters to character id 31
    set notesText to ns as text
    set skippedText to sk as text
    set AppleScript's text item delimiters to saved
    set rs to character id 30
    return "deck" & rs & nm & rs & skippedText & rs & notesText
else
    return "notrunning"
end if
"#;

pub fn query_deck() -> Result<DeckQuery, String> {
    let out = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(DECK_SCRIPT)
        .output()
        .map_err(|e| format!("spawning osascript: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("osascript failed: {}", err.trim()));
    }
    // osascript appends one newline; do not trim further, notes may end in
    // whitespace that is part of the last slide's text.
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_deck_reply(stdout.strip_suffix('\n').unwrap_or(&stdout))
}

pub fn parse_deck_reply(reply: &str) -> Result<DeckQuery, String> {
    match reply {
        "notrunning" => return Ok(DeckQuery::NotRunning),
        "nodoc" => return Ok(DeckQuery::NoDocument),
        _ => {}
    }
    let mut fields = reply.splitn(4, RS);
    if fields.next() != Some("deck") {
        return Err(format!("unrecognised deck reply {reply:?}"));
    }
    let (Some(name), Some(skipped), Some(notes)) = (fields.next(), fields.next(), fields.next())
    else {
        return Err(format!("truncated deck reply {reply:?}"));
    };
    // An empty field is zero slides, not one slide with an empty item.
    let items = |field: &str| -> Vec<String> {
        if field.is_empty() {
            Vec::new()
        } else {
            field.split(US).map(str::to_owned).collect()
        }
    };
    let skipped = items(skipped)
        .iter()
        .map(|s| match s.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!("bad skipped flag {other:?} in deck reply")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut notes = items(notes);
    // A single slide with empty notes also yields an empty field.
    if notes.is_empty() && skipped.len() == 1 {
        notes.push(String::new());
    }
    if notes.len() != skipped.len() {
        return Err(format!(
            "deck reply has {} notes for {} slides",
            notes.len(),
            skipped.len()
        ));
    }
    Ok(DeckQuery::Deck(Deck {
        name: name.to_owned(),
        slides: notes
            .into_iter()
            .zip(skipped)
            .map(|(notes, skipped)| DeckSlide { notes, skipped })
            .collect(),
    }))
}

/// Handle to the shared latest snapshot.
#[derive(Clone)]
pub struct Poller {
    latest: Arc<Mutex<Option<Snapshot>>>,
}

impl Poller {
    /// Start polling every `interval`. `on_update` runs on the poller thread
    /// after each snapshot is stored (used to wake the UI).
    pub fn spawn(interval: Duration, on_update: impl Fn() + Send + 'static) -> Self {
        let latest: Arc<Mutex<Option<Snapshot>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&latest);
        std::thread::Builder::new()
            .name("keynote-poller".into())
            .spawn(move || {
                loop {
                    let started = Instant::now();
                    let status = query_once();
                    let latency = started.elapsed();
                    *slot.lock().unwrap() = Some(Snapshot { status });
                    on_update();
                    if let Some(rest) = interval.checked_sub(latency) {
                        std::thread::sleep(rest);
                    }
                }
            })
            .expect("spawn keynote poller thread");
        Self { latest }
    }

    pub fn latest(&self) -> Option<Snapshot> {
        self.latest.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replies() {
        assert_eq!(parse_reply("notrunning"), Ok(KeynoteStatus::NotRunning));
        assert_eq!(parse_reply("nodoc"), Ok(KeynoteStatus::NoDocument));
        assert_eq!(
            parse_reply("doc,true,7,67"),
            Ok(KeynoteStatus::Document {
                playing: true,
                slide: 7,
                slide_count: 67
            })
        );
        assert!(parse_reply("doc,maybe,7,67").is_err());
        assert!(parse_reply("garbage").is_err());
    }

    fn slide(notes: &str, skipped: bool) -> DeckSlide {
        DeckSlide {
            notes: notes.to_owned(),
            skipped,
        }
    }

    #[test]
    fn parses_deck_replies() {
        assert_eq!(parse_deck_reply("notrunning"), Ok(DeckQuery::NotRunning));
        assert_eq!(parse_deck_reply("nodoc"), Ok(DeckQuery::NoDocument));
        let reply = "deck\u{1e}My, talk\u{1e}false\u{1f}true\u{1f}false\u{1e}\
                     [talk 30m] hello, world\nline two [click]\u{1f}\u{1f}a, b\r\n[90s] [x]";
        assert_eq!(
            parse_deck_reply(reply),
            Ok(DeckQuery::Deck(Deck {
                name: "My, talk".into(),
                slides: vec![
                    slide("[talk 30m] hello, world\nline two [click]", false),
                    slide("", true),
                    slide("a, b\r\n[90s] [x]", false),
                ],
            }))
        );
    }

    #[test]
    fn parses_decks_with_empty_notes() {
        let all_empty = "deck\u{1e}D\u{1e}false\u{1f}false\u{1f}true\u{1e}\u{1f}\u{1f}";
        let Ok(DeckQuery::Deck(d)) = parse_deck_reply(all_empty) else {
            panic!("expected a deck");
        };
        assert_eq!(
            d.slides,
            vec![slide("", false), slide("", false), slide("", true)]
        );
        let one = "deck\u{1e}D\u{1e}false\u{1e}";
        let Ok(DeckQuery::Deck(d)) = parse_deck_reply(one) else {
            panic!("expected a deck");
        };
        assert_eq!(d.slides, vec![slide("", false)]);
        let none = "deck\u{1e}D\u{1e}\u{1e}";
        let Ok(DeckQuery::Deck(d)) = parse_deck_reply(none) else {
            panic!("expected a deck");
        };
        assert!(d.slides.is_empty());
    }

    #[test]
    fn rejects_bad_deck_replies() {
        assert!(parse_deck_reply("deck\u{1e}D\u{1e}maybe\u{1e}x").is_err());
        assert!(parse_deck_reply("deck\u{1e}D\u{1e}false").is_err());
        assert!(
            parse_deck_reply("deck\u{1e}D\u{1e}false\u{1f}false\u{1e}a\u{1f}b\u{1f}c").is_err()
        );
        assert!(parse_deck_reply("garbage").is_err());
    }
}
