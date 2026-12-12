//! The bar's interface language: which one to use, and every string the bar
//! draws, in one table per language. Terminal output stays English.

use std::fmt;

/// An interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    ZhTw,
}

impl Lang {
    /// The tag as written in the config and printed by `--plan`.
    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhTw => "zh-TW",
        }
    }

    pub fn strings(self) -> &'static Strings {
        match self {
            Lang::En => &EN,
            Lang::ZhTw => &ZH_TW,
        }
    }
}

/// Parse a `--lang` or `[ui] language` value, case-insensitively, with `_`
/// accepted for `-`. `Ok(None)` is `auto`: use the system language.
pub fn parse_choice(raw: &str) -> Result<Option<Lang>, String> {
    match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "auto" => Ok(None),
        "en" => Ok(Some(Lang::En)),
        "zh-tw" | "zh-hant" => Ok(Some(Lang::ZhTw)),
        _ => Err("unknown language (use en, zh-TW or auto)".into()),
    }
}

/// The interface language for a system language tag such as macOS's first
/// preferred language (`zh-Hant-TW`, `en-US`): Traditional Chinese tags give
/// zh-TW, everything else (Simplified Chinese included) gives English.
pub fn from_system_tag(tag: &str) -> Lang {
    let mut parts = tag.split(['-', '_']);
    let chinese = parts.next().is_some_and(|p| p.eq_ignore_ascii_case("zh"));
    let traditional = parts.next().is_some_and(|p| {
        ["hant", "tw", "hk", "mo"]
            .iter()
            .any(|t| p.eq_ignore_ascii_case(t))
    });
    if chinese && traditional {
        Lang::ZhTw
    } else {
        Lang::En
    }
}

/// Where the language choice came from, for `--plan` and the startup line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangSource {
    Flag,
    Config,
    System,
    Default,
}

impl fmt::Display for LangSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LangSource::Flag => "--lang",
            LangSource::Config => "config",
            LangSource::System => "system",
            LangSource::Default => "default",
        })
    }
}

/// Pick the language from already parsed choices: the flag, else the user
/// config, else the system language tag, else English. Each choice is
/// `Some(None)` for `auto`, which defers to the system.
pub fn resolve(
    flag: Option<Option<Lang>>,
    config: Option<Option<Lang>>,
    system: Option<&str>,
) -> (Lang, LangSource) {
    match (flag, config) {
        (Some(Some(lang)), _) => (lang, LangSource::Flag),
        (None, Some(Some(lang))) => (lang, LangSource::Config),
        _ => match system.filter(|t| !t.is_empty()) {
            Some(tag) => (from_system_tag(tag), LangSource::System),
            None => (Lang::En, LangSource::Default),
        },
    }
}

/// Every user-visible string the bar draws, for one language. Strings with
/// numbers or names in them are small formatting functions.
pub struct Strings {
    pub idle: &'static str,
    pub idle_titled: fn(&str) -> String,
    pub playing: &'static str,
    pub paused: &'static str,
    /// Takes a signed span like `+5s`.
    pub ahead: fn(&str) -> String,
    /// Takes a span like `14s`.
    pub on_time: fn(&str) -> String,
    /// Takes a signed span like `-3s`.
    pub behind: fn(&str) -> String,
    /// Takes a span like `3s`.
    pub countdown: fn(&str) -> String,
    /// Slide `n` of `total`.
    pub slide: fn(usize, usize) -> String,
    /// Slide `n`, past the schedule's `total`.
    pub slide_clamped: fn(usize, usize) -> String,
    /// No slide known yet, schedule of `total`.
    pub slide_unknown: fn(usize) -> String,
    pub waiting: &'static str,
    pub reset: &'static str,
    pub reset_confirm: &'static str,
    /// Takes the key label like `⌃⌥R`.
    pub reset_hint: fn(&str) -> String,
    pub not_running: &'static str,
    pub no_document: &'static str,
    pub query_error: fn(&str) -> String,
    /// Keynote's and the config file's slide counts differ.
    pub count_config: fn(keynote: usize, schedule: usize) -> String,
    /// The deck's slide count changed since the schedule was read from it.
    pub count_deck: fn(keynote: usize, schedule: usize) -> String,
    pub legend_elapsed: &'static str,
    pub legend_hare: &'static str,
    pub legend_ahead: &'static str,
    pub legend_on_time: &'static str,
    pub legend_behind: &'static str,
    /// Width of the right block (verdict and slide counter) in bar heights.
    pub right_block: f32,
}

pub static ZH_TW: Strings = Strings {
    idle: "待命",
    idle_titled: |t| format!("待命 · {t}"),
    playing: "播放中",
    paused: "暫停",
    ahead: |d| format!("超前 {d}"),
    on_time: |s| format!("本頁剩 {s}"),
    behind: |d| format!("落後 {d}"),
    countdown: |s| format!("換頁倒數 {s}"),
    slide: |n, total| format!("第 {n} / {total} 頁"),
    slide_clamped: |n, total| format!("第 {n} 頁 (設定只到 {total})"),
    slide_unknown: |total| format!("- / {total} 頁"),
    waiting: "翻頁後開始計時",
    reset: "重設",
    reset_confirm: "確定重設？",
    reset_hint: |key| format!("再按一次 {key} 重設"),
    not_running: "Keynote 未啟動",
    no_document: "Keynote 沒有開啟的文件",
    query_error: |e| format!("Keynote 查詢失敗: {e}"),
    count_config: |keynote, schedule| {
        format!("注意: Keynote 有 {keynote} 頁，設定檔有 {schedule} 頁")
    },
    count_deck: |keynote, schedule| {
        format!("簡報頁數已變動（原 {schedule} 頁，現 {keynote} 頁），請重開工具")
    },
    legend_elapsed: "實際時間",
    legend_hare: "目前頁預定位置",
    legend_ahead: "超前",
    legend_on_time: "準時",
    legend_behind: "落後",
    right_block: 3.2,
};

pub static EN: Strings = Strings {
    idle: "Idle",
    idle_titled: |t| format!("Idle · {t}"),
    playing: "Playing",
    paused: "Paused",
    ahead: |d| format!("Ahead {d}"),
    on_time: |s| format!("{s} left"),
    behind: |d| format!("Behind {d}"),
    countdown: |s| format!("Next slide in {s}"),
    slide: |n, total| format!("Slide {n} / {total}"),
    slide_clamped: |n, total| format!("Slide {n} (schedule has {total})"),
    slide_unknown: |total| format!("- / {total}"),
    waiting: "Advance a slide to start",
    reset: "Reset",
    reset_confirm: "Reset?",
    reset_hint: |key| format!("Press {key} again to reset"),
    not_running: "Keynote is not running",
    no_document: "No deck open in Keynote",
    query_error: |e| format!("Keynote query failed: {e}"),
    count_config: |keynote, schedule| {
        format!("Keynote has {keynote} slides, schedule has {schedule}")
    },
    count_deck: |keynote, schedule| {
        format!("Deck changed (was {schedule}, now {keynote} slides): restart the bar")
    },
    legend_elapsed: "Elapsed",
    legend_hare: "Slide's planned start",
    legend_ahead: "Ahead",
    legend_on_time: "On time",
    legend_behind: "Behind",
    // "Next slide in 10s" is wider than its Chinese form.
    right_block: 3.4,
};

#[cfg(test)]
impl Strings {
    /// Every string in the table, the formatted ones with sample values.
    pub fn samples(&self) -> Vec<String> {
        let fixed = [
            self.idle,
            self.playing,
            self.paused,
            self.waiting,
            self.reset,
            self.reset_confirm,
            self.not_running,
            self.no_document,
            self.legend_elapsed,
            self.legend_hare,
            self.legend_ahead,
            self.legend_on_time,
            self.legend_behind,
        ];
        let mut all: Vec<String> = fixed.iter().map(|s| (*s).to_owned()).collect();
        all.extend([
            (self.idle_titled)("Talk"),
            (self.ahead)("+5s"),
            (self.on_time)("14s"),
            (self.behind)("-3s"),
            (self.countdown)("3s"),
            (self.slide)(2, 6),
            (self.slide_clamped)(8, 6),
            (self.slide_unknown)(6),
            (self.reset_hint)("⌃⌥R"),
            (self.query_error)("timeout"),
            (self.count_config)(7, 6),
            (self.count_deck)(7, 6),
        ]);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_tags_map_traditional_chinese_only() {
        for tag in ["zh-Hant-TW", "zh-TW", "zh-HK", "zh-MO", "zh-Hant", "zh_TW"] {
            assert_eq!(from_system_tag(tag), Lang::ZhTw, "{tag}");
        }
        for tag in [
            "zh-Hans-CN",
            "zh-CN",
            "zh",
            "en-US",
            "en",
            "ja",
            "ja-JP",
            "",
        ] {
            assert_eq!(from_system_tag(tag), Lang::En, "{tag}");
        }
    }

    #[test]
    fn choices_parse_with_aliases() {
        for raw in ["zh-TW", "zh-tw", "zh_TW", "ZH_tw", "zh-Hant", "zh-hant"] {
            assert_eq!(parse_choice(raw), Ok(Some(Lang::ZhTw)), "{raw}");
        }
        for raw in ["en", "EN", "En"] {
            assert_eq!(parse_choice(raw), Ok(Some(Lang::En)), "{raw}");
        }
        assert_eq!(parse_choice("auto"), Ok(None));
        assert_eq!(parse_choice("AUTO"), Ok(None));
        for raw in ["fr", "zh-Hans", "zh-CN", "zh", "english", ""] {
            assert!(parse_choice(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn flag_beats_config_beats_system_beats_default() {
        let (en, zh) = (Some(Some(Lang::En)), Some(Some(Lang::ZhTw)));
        let auto = Some(None);
        assert_eq!(resolve(en, zh, Some("zh-TW")), (Lang::En, LangSource::Flag));
        assert_eq!(
            resolve(None, zh, Some("en-US")),
            (Lang::ZhTw, LangSource::Config)
        );
        assert_eq!(
            resolve(None, None, Some("zh-Hant-TW")),
            (Lang::ZhTw, LangSource::System)
        );
        assert_eq!(
            resolve(None, None, Some("ja-JP")),
            (Lang::En, LangSource::System)
        );
        assert_eq!(resolve(None, None, None), (Lang::En, LangSource::Default));
        assert_eq!(
            resolve(None, None, Some("")),
            (Lang::En, LangSource::Default)
        );
        // `auto` defers to the system, even over a lower-priority setting.
        assert_eq!(
            resolve(auto, zh, Some("en-US")),
            (Lang::En, LangSource::System)
        );
        assert_eq!(
            resolve(None, auto, Some("zh-HK")),
            (Lang::ZhTw, LangSource::System)
        );
        assert_eq!(resolve(auto, None, None), (Lang::En, LangSource::Default));
    }

    #[test]
    fn tags_and_sources_print_as_documented() {
        assert_eq!(Lang::En.tag(), "en");
        assert_eq!(Lang::ZhTw.tag(), "zh-TW");
        assert_eq!(parse_choice(Lang::ZhTw.tag()), Ok(Some(Lang::ZhTw)));
        let shown: Vec<String> = [
            LangSource::Flag,
            LangSource::Config,
            LangSource::System,
            LangSource::Default,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(shown, ["--lang", "config", "system", "default"]);
    }

    #[test]
    fn zh_tw_strings_are_unchanged() {
        let t = &ZH_TW;
        assert_eq!((t.idle_titled)("Talk"), "待命 · Talk");
        assert_eq!((t.ahead)("+5s"), "超前 +5s");
        assert_eq!((t.on_time)("14s"), "本頁剩 14s");
        assert_eq!((t.behind)("-3s"), "落後 -3s");
        assert_eq!((t.countdown)("3s"), "換頁倒數 3s");
        assert_eq!((t.slide)(2, 6), "第 2 / 6 頁");
        assert_eq!((t.slide_clamped)(8, 6), "第 8 頁 (設定只到 6)");
        assert_eq!((t.slide_unknown)(6), "- / 6 頁");
        assert_eq!((t.reset_hint)("⌃⌥R"), "再按一次 ⌃⌥R 重設");
        assert_eq!((t.query_error)("boom"), "Keynote 查詢失敗: boom");
        assert_eq!(
            (t.count_config)(12, 10),
            "注意: Keynote 有 12 頁，設定檔有 10 頁"
        );
        assert_eq!(
            (t.count_deck)(12, 10),
            "簡報頁數已變動（原 10 頁，現 12 頁），請重開工具"
        );
    }

    #[test]
    fn english_strings() {
        let t = &EN;
        assert_eq!((t.idle_titled)("Talk"), "Idle · Talk");
        assert_eq!((t.ahead)("+5s"), "Ahead +5s");
        assert_eq!((t.on_time)("14s"), "14s left");
        assert_eq!((t.behind)("-3s"), "Behind -3s");
        assert_eq!((t.countdown)("3s"), "Next slide in 3s");
        assert_eq!((t.slide)(2, 6), "Slide 2 / 6");
        assert_eq!((t.slide_clamped)(8, 6), "Slide 8 (schedule has 6)");
        assert_eq!((t.slide_unknown)(6), "- / 6");
        assert_eq!((t.reset_hint)("⌃⌥R"), "Press ⌃⌥R again to reset");
        assert_eq!((t.query_error)("boom"), "Keynote query failed: boom");
        assert_eq!(
            (t.count_config)(7, 6),
            "Keynote has 7 slides, schedule has 6"
        );
        assert_eq!(
            (t.count_deck)(7, 6),
            "Deck changed (was 6, now 7 slides): restart the bar"
        );
        assert_eq!(
            [t.reset, t.reset_confirm, t.waiting],
            ["Reset", "Reset?", "Advance a slide to start"]
        );
    }

    fn is_cjk(c: char) -> bool {
        matches!(c,
            '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
    }

    #[test]
    fn english_has_no_cjk_and_no_table_has_long_dashes() {
        for s in EN.samples() {
            assert!(!s.chars().any(is_cjk), "CJK in {s:?}");
        }
        for s in EN.samples().iter().chain(&ZH_TW.samples()) {
            assert!(!s.contains(['\u{2014}', '\u{2013}']), "dash in {s:?}");
        }
    }
}
