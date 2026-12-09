//! Planned times read from tags in Keynote presenter notes, and how the talk
//! total is shared out between the slides. Pure: the caller supplies the deck
//! and a way to ask for the total, so all of it is unit tested.
//!
//! Tags are bracketed, case-insensitive and may sit anywhere in a note:
//! `[talk 30m]` is the planned length of the whole talk, `[90s]`, `[2m]`,
//! `[1m30s]` or `[1h]` the planned time of that slide. A duration is one or
//! more `<integer><unit>` parts with units `h`, `m`, `s` in that order, each at
//! most once, adding up to more than zero. Anything else in brackets
//! (`[click]`, `[1]`, `[0s]`, `[1.5m]`, `[30s 1m]`) is not a tag and is ignored.

use anyhow::{Result, bail};

use crate::keynote::DeckSlide;
use crate::ui::fmt_clock;

/// The first tag of each kind found in one slide's notes, in seconds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tags {
    pub talk: Option<u64>,
    pub slide: Option<u64>,
}

pub fn parse_tags(note: &str) -> Tags {
    let mut tags = Tags::default();
    let mut rest = note;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        let inner = &after[..close];
        // `[a [90s]`: restart at the inner bracket so it can still match.
        if let Some(nested) = inner.rfind('[') {
            rest = &after[nested..];
            continue;
        }
        rest = &after[close + 1..];
        let inner = inner.to_lowercase();
        let words: Vec<&str> = inner.split_whitespace().collect();
        match words.as_slice() {
            ["talk", d] if tags.talk.is_none() => tags.talk = parse_duration(d),
            [d] if tags.slide.is_none() => tags.slide = parse_duration(d),
            _ => {}
        }
    }
    tags
}

/// `1h`, `45m30s`, `90s` and so on (lowercase) to seconds; `None` if it is
/// not a positive duration in that form.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut rest = text;
    // Units must come strictly in h, m, s order.
    let mut last_rank = u8::MAX;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let value: u64 = rest[..digits].parse().ok()?;
        let (rank, unit) = match rest[digits..].chars().next()? {
            'h' => (2, 3600),
            'm' => (1, 60),
            's' => (0, 1),
            _ => return None,
        };
        if rank >= last_rank {
            return None;
        }
        last_rank = rank;
        total = total.checked_add(value.checked_mul(unit)?)?;
        rest = &rest[digits + 1..];
    }
    (total > 0).then_some(total)
}

/// Why a slide got the time it got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Its own `[90s]` style tag.
    Tag,
    /// An equal share of what the tags leave of the total.
    Shared,
    /// Skipped in Keynote, so never shown.
    Skipped,
    /// The slide the clock waits on under `start_on = advance`.
    Waiting,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::Tag => "tag",
            Origin::Shared => "shared",
            Origin::Skipped => "skipped",
            Origin::Waiting => "waiting",
        }
    }
}

/// Where the talk total came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TotalSource {
    /// `--minutes`.
    Flag,
    /// `[talk ...]` on this 1-based slide.
    TalkTag(usize),
    /// Asked on the terminal.
    Prompt,
    /// Every timed slide is tagged; the total is their sum.
    TagSum,
}

impl std::fmt::Display for TotalSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TotalSource::Flag => write!(f, "--minutes"),
            TotalSource::TalkTag(n) => write!(f, "[talk] on slide {n}"),
            TotalSource::Prompt => write!(f, "entered at the prompt"),
            TotalSource::TagSum => write!(f, "sum of slide tags"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Planned seconds per slide (index 0 == slide 1).
    pub durations: Vec<f64>,
    pub origins: Vec<Origin>,
    pub total: f64,
    pub total_source: TotalSource,
    /// Warnings and notes for the startup output, already prefixed.
    pub messages: Vec<String>,
}

/// Share the talk out between `slides`.
///
/// `waiting` is the 0-based waiting slide (with `start_on = advance`), which
/// like skipped slides gets no time and does not count towards the total.
/// `flag_total` (seconds, from `--minutes`) beats a `[talk ...]` tag;
/// `ask_total` (seconds) is called only when a total is still needed.
pub fn allocate(
    slides: &[DeckSlide],
    waiting: Option<usize>,
    flag_total: Option<f64>,
    ask_total: impl FnOnce() -> Result<f64>,
) -> Result<Plan> {
    if slides.is_empty() {
        bail!("the deck has no slides");
    }
    let mut messages = Vec::new();
    let tags: Vec<Tags> = slides.iter().map(|s| parse_tags(&s.notes)).collect();

    let talk_slides: Vec<usize> = (0..slides.len())
        .filter(|&i| tags[i].talk.is_some())
        .collect();
    let talk = talk_slides.first().map(|&i| (i, tags[i].talk.unwrap()));
    if talk_slides.len() > 1 {
        let list: Vec<String> = talk_slides.iter().map(|i| (i + 1).to_string()).collect();
        messages.push(format!(
            "warning: [talk ...] is on slides {}; using slide {} ({})",
            list.join(", "),
            talk_slides[0] + 1,
            fmt_clock(talk.unwrap().1 as f64)
        ));
    }

    let mut origins = Vec::with_capacity(slides.len());
    let mut durations = vec![0.0; slides.len()];
    let mut tagged_sum = 0.0;
    let mut untagged = 0usize;
    for (i, slide) in slides.iter().enumerate() {
        let tag = tags[i].slide;
        let origin = if slide.skipped {
            Origin::Skipped
        } else if waiting == Some(i) {
            Origin::Waiting
        } else if let Some(secs) = tag {
            durations[i] = secs as f64;
            tagged_sum += secs as f64;
            Origin::Tag
        } else {
            untagged += 1;
            Origin::Shared
        };
        if let (Some(secs), Origin::Skipped | Origin::Waiting) = (tag, origin) {
            let why = match origin {
                Origin::Skipped => "it is skipped",
                _ => "it is the waiting slide (not timed with start_on = advance)",
            };
            messages.push(format!(
                "note: slide {}: its slide tag ({}) is ignored, {why}",
                i + 1,
                fmt_clock(secs as f64)
            ));
        }
        origins.push(origin);
    }
    if untagged == 0 && tagged_sum == 0.0 {
        bail!(
            "no slide is left to time: every slide is skipped or the waiting slide \
             (try --start-on play)"
        );
    }

    let known = match (flag_total, talk) {
        (Some(secs), Some((i, _))) => {
            messages.push(format!(
                "note: --minutes overrides [talk ...] on slide {}",
                i + 1
            ));
            Some((secs, TotalSource::Flag))
        }
        (Some(secs), None) => Some((secs, TotalSource::Flag)),
        (None, Some((i, secs))) => Some((secs as f64, TotalSource::TalkTag(i + 1))),
        (None, None) => None,
    };

    let (total, total_source) = if untagged == 0 {
        match known {
            None => (tagged_sum, TotalSource::TagSum),
            Some((total, _)) if tagged_sum > total => bail!(too_much(tagged_sum, total)),
            Some((total, _)) if tagged_sum < total => {
                messages.push(format!(
                    "note: every timed slide is tagged; planning their sum {} instead of the \
                     total {}",
                    fmt_clock(tagged_sum),
                    fmt_clock(total)
                ));
                (tagged_sum, TotalSource::TagSum)
            }
            Some(known) => known,
        }
    } else {
        let (total, source) = match known {
            Some(known) => known,
            None => (ask_total()?, TotalSource::Prompt),
        };
        if tagged_sum > total {
            bail!(too_much(tagged_sum, total));
        }
        if tagged_sum == total {
            bail!(
                "slide tags add up to the whole talk ({}), leaving 0 s for {untagged} untagged \
                 slide(s); shorten a tag or raise the total",
                fmt_clock(total)
            );
        }
        let share = (total - tagged_sum) / untagged as f64;
        for (d, o) in durations.iter_mut().zip(&origins) {
            if *o == Origin::Shared {
                *d = share;
            }
        }
        (total, source)
    };

    Ok(Plan {
        durations,
        origins,
        total,
        total_source,
        messages,
    })
}

fn too_much(tagged: f64, total: f64) -> String {
    format!(
        "slide tags add up to {} but the talk total is {}; shorten a tag or raise the total",
        fmt_clock(tagged),
        fmt_clock(total)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(talk: Option<u64>, slide: Option<u64>) -> Tags {
        Tags { talk, slide }
    }

    #[test]
    fn parses_each_duration_form() {
        assert_eq!(parse_duration("90s"), Some(90));
        assert_eq!(parse_duration("2m"), Some(120));
        assert_eq!(parse_duration("1m30s"), Some(90));
        assert_eq!(parse_duration("1h"), Some(3600));
        assert_eq!(parse_duration("45m30s"), Some(2730));
        assert_eq!(parse_duration("1h2m3s"), Some(3723));
    }

    #[test]
    fn rejects_zero_and_malformed_durations() {
        for bad in [
            "",
            "0s",
            "0m0s",
            "90",
            "1",
            "1.5m",
            "m",
            "s30",
            "30s1m",
            "1m1m",
            "1d",
            "-5s",
            "1m 30s",
            "1m30",
            "99999999999999999999h",
        ] {
            assert_eq!(parse_duration(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn finds_tags_in_any_case() {
        assert_eq!(parse_tags("[90s]"), tags(None, Some(90)));
        assert_eq!(parse_tags("[2M]"), tags(None, Some(120)));
        assert_eq!(parse_tags("[1M30S]"), tags(None, Some(90)));
        assert_eq!(parse_tags("[TALK 30m]"), tags(Some(1800), None));
        assert_eq!(parse_tags("[Talk 1h]"), tags(Some(3600), None));
        assert_eq!(parse_tags("[ talk  45m30s ]"), tags(Some(2730), None));
    }

    #[test]
    fn ignores_non_tags() {
        assert_eq!(
            parse_tags("[click] [demo] [1] [0s] [talk] [talk 0m] [talk 30] [a b] [] [1.5m]"),
            Tags::default()
        );
        assert_eq!(parse_tags("no brackets, at all"), Tags::default());
        assert_eq!(parse_tags("unclosed [90s"), Tags::default());
        assert_eq!(parse_tags("] stray [ then [2m]"), tags(None, Some(120)));
    }

    #[test]
    fn finds_tags_mid_text_and_across_lines() {
        let note = "Intro, say hi.\n[click] show the chart\nthen [2m] for Q&A\n[talk 30m]";
        assert_eq!(parse_tags(note), tags(Some(1800), Some(120)));
        assert_eq!(parse_tags("a [b [90s] c"), tags(None, Some(90)));
    }

    #[test]
    fn talk_and_slide_tags_are_separate_and_first_wins() {
        assert_eq!(
            parse_tags("[talk 30m] [1m] [talk 20m] [2m]"),
            tags(Some(1800), Some(60))
        );
        // A malformed first tag does not block a later good one.
        assert_eq!(parse_tags("[0s] [45s]"), tags(None, Some(45)));
    }

    fn deck(notes: &[&str]) -> Vec<DeckSlide> {
        notes
            .iter()
            .map(|n| DeckSlide {
                notes: n.to_string(),
                skipped: false,
            })
            .collect()
    }

    fn no_prompt() -> Result<f64> {
        panic!("the total should not be asked for")
    }

    #[test]
    fn splits_a_total_evenly() {
        let p = allocate(&deck(&["[talk 4m]", "", "", ""]), None, None, no_prompt).unwrap();
        assert_eq!(p.durations, vec![60.0; 4]);
        assert_eq!(p.origins, vec![Origin::Shared; 4]);
        assert_eq!(p.total, 240.0);
        assert_eq!(p.total_source, TotalSource::TalkTag(1));
        assert!(p.messages.is_empty());
    }

    #[test]
    fn mixes_tagged_and_shared_slides() {
        let p = allocate(
            &deck(&["[talk 10m]", "[4m]", "", "x [1m] y"]),
            None,
            None,
            no_prompt,
        )
        .unwrap();
        assert_eq!(p.durations, vec![150.0, 240.0, 150.0, 60.0]);
        assert_eq!(
            p.origins,
            vec![Origin::Shared, Origin::Tag, Origin::Shared, Origin::Tag]
        );
        assert_eq!(p.total, 600.0);
    }

    #[test]
    fn skipped_slides_get_nothing() {
        let mut slides = deck(&["[talk 3m]", "[5m]", "", ""]);
        slides[1].skipped = true;
        let p = allocate(&slides, None, None, no_prompt).unwrap();
        assert_eq!(p.durations, vec![60.0, 0.0, 60.0, 60.0]);
        assert_eq!(p.origins[1], Origin::Skipped);
        assert_eq!(p.messages.len(), 1);
        assert!(p.messages[0].contains("slide 2"));
    }

    #[test]
    fn waiting_slide_is_excluded_and_total_kept() {
        let p = allocate(&deck(&["[talk 3m]", "", "", ""]), Some(0), None, no_prompt).unwrap();
        assert_eq!(p.durations, vec![0.0, 60.0, 60.0, 60.0]);
        assert_eq!(p.origins[0], Origin::Waiting);
        assert_eq!(p.total, 180.0);
        assert_eq!(p.durations.iter().sum::<f64>(), 180.0);
    }

    #[test]
    fn waiting_slide_tag_is_ignored_with_a_note() {
        let p = allocate(
            &deck(&["", "[talk 2m] [5m]", "", ""]),
            Some(1),
            None,
            no_prompt,
        )
        .unwrap();
        assert_eq!(p.durations, vec![40.0, 0.0, 40.0, 40.0]);
        assert_eq!(p.total_source, TotalSource::TalkTag(2));
        assert_eq!(p.messages.len(), 1);
        assert!(p.messages[0].contains("waiting slide"));
    }

    #[test]
    fn flag_beats_talk_tag_and_prompt() {
        let p = allocate(&deck(&["[talk 30m]", ""]), None, Some(120.0), no_prompt).unwrap();
        assert_eq!(p.total, 120.0);
        assert_eq!(p.total_source, TotalSource::Flag);
        assert!(p.messages[0].contains("--minutes overrides"));
    }

    #[test]
    fn asks_only_when_a_total_is_needed() {
        let p = allocate(&deck(&["", "[1m]", ""]), None, None, || Ok(300.0)).unwrap();
        assert_eq!(p.durations, vec![120.0, 60.0, 120.0]);
        assert_eq!(p.total_source, TotalSource::Prompt);
        let err = allocate(&deck(&["", ""]), None, None, || bail!("no tty")).unwrap_err();
        assert_eq!(err.to_string(), "no tty");
    }

    #[test]
    fn warns_on_several_talk_tags() {
        let p = allocate(
            &deck(&["[talk 2m]", "[talk 9m]", "[talk 2m]"]),
            None,
            None,
            no_prompt,
        )
        .unwrap();
        assert_eq!(p.total, 120.0);
        assert_eq!(p.total_source, TotalSource::TalkTag(1));
        assert!(p.messages[0].contains("slides 1, 2, 3"));
    }

    #[test]
    fn all_tagged_without_total_uses_the_sum() {
        let p = allocate(&deck(&["[30s]", "[1m]"]), None, None, no_prompt).unwrap();
        assert_eq!(p.total, 90.0);
        assert_eq!(p.total_source, TotalSource::TagSum);
        assert_eq!(p.origins, vec![Origin::Tag; 2]);
    }

    #[test]
    fn all_tagged_under_the_total_uses_the_sum_with_a_note() {
        let p = allocate(&deck(&["[talk 5m] [1m]", "[1m]"]), None, None, no_prompt).unwrap();
        assert_eq!(p.total, 120.0);
        assert_eq!(p.total_source, TotalSource::TagSum);
        assert!(p.messages[0].contains("02:00"));
        // Exactly matching is fine and keeps the tag as the source.
        let p = allocate(&deck(&["[talk 2m] [1m]", "[1m]"]), None, None, no_prompt).unwrap();
        assert_eq!(p.total_source, TotalSource::TalkTag(1));
        assert!(p.messages.is_empty());
    }

    #[test]
    fn tags_over_the_total_are_an_error() {
        let err = allocate(
            &deck(&["[talk 2m] [2m]", "[1m]", ""]),
            None,
            None,
            no_prompt,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("03:00") && err.contains("02:00"), "{err}");
        // Also when every slide is tagged.
        assert!(allocate(&deck(&["[talk 2m] [2m]", "[1m]"]), None, None, no_prompt).is_err());
    }

    #[test]
    fn tags_filling_the_total_with_untagged_left_is_an_error() {
        let err = allocate(
            &deck(&["[talk 2m] [1m]", "[1m]", ""]),
            None,
            None,
            no_prompt,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("1 untagged"), "{err}");
    }

    #[test]
    fn nothing_to_time_is_an_error() {
        assert!(allocate(&deck(&["[talk 5m]"]), Some(0), None, no_prompt).is_err());
        let mut slides = deck(&["", ""]);
        slides[1].skipped = true;
        assert!(allocate(&slides, Some(0), None, no_prompt).is_err());
        assert!(allocate(&[], None, None, no_prompt).is_err());
    }
}
