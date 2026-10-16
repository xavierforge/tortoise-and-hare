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
}
