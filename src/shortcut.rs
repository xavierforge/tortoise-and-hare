//! Keyboard shortcuts as written in the user config and on the command line,
//! like `ctrl+alt+r`, and their macOS display form, like `⌃⌥R`.

use std::fmt;

/// The reset key when neither the user config nor `--reset-key` sets one.
/// Not plain R: Keynote's presenter display uses R to reset its own timer.
pub const DEFAULT_RESET: &str = "ctrl+alt+r";

/// Modifiers plus one letter or digit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    /// An uppercase ASCII letter or a digit.
    pub key: char,
}

impl Shortcut {
    /// Parse `ctrl+alt+r` style text: modifiers `ctrl`/`control`,
    /// `alt`/`option`, `shift`, `cmd`/`command`/`super`, then one letter or
    /// digit, joined by `+` and case-insensitive. `""` and `"none"` mean no
    /// shortcut. At least one of ctrl, alt or cmd is required, since the key
    /// is taken from every app while the bar runs.
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let text = text.trim();
        if text.is_empty() || text.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let tokens: Vec<String> = text
            .split('+')
            .map(|t| t.trim().to_ascii_lowercase())
            .collect();
        let (key, mods) = tokens
            .split_last()
            .expect("split yields at least one token");
        let mut s = Shortcut {
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
            key: ' ',
        };
        for m in mods {
            match m.as_str() {
                "ctrl" | "control" => s.ctrl = true,
                "alt" | "option" => s.alt = true,
                "shift" => s.shift = true,
                "cmd" | "command" | "super" => s.cmd = true,
                "" => return Err("empty part between `+` signs".into()),
                other => {
                    return Err(format!(
                        "unknown modifier `{other}` (use ctrl, alt, shift or cmd)"
                    ));
                }
            }
        }
        let mut chars = key.chars();
        s.key = match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase(),
            _ => {
                return Err(format!(
                    "the last part must be one letter or digit, not `{key}`"
                ));
            }
        };
        if !(s.ctrl || s.alt || s.cmd) {
            return Err("needs ctrl, alt or cmd, or it would take that key from every app".into());
        }
        Ok(Some(s))
    }
}

/// The macOS menu form: `⌃⌥⇧⌘` in that order, then the key.
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, symbol) in [
            (self.ctrl, '⌃'),
            (self.alt, '⌥'),
            (self.shift, '⇧'),
            (self.cmd, '⌘'),
        ] {
            if on {
                write!(f, "{symbol}")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

/// `⌃⌥R`, or `off` when there is no shortcut.
pub fn describe(shortcut: Option<Shortcut>) -> String {
    shortcut.map_or_else(|| "off".into(), |s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        describe(Shortcut::parse(text).unwrap())
    }

    #[test]
    fn default_is_control_option_r() {
        let s = Shortcut::parse(DEFAULT_RESET).unwrap().unwrap();
        assert_eq!(
            s,
            Shortcut {
                ctrl: true,
                alt: true,
                shift: false,
                cmd: false,
                key: 'R'
            }
        );
        assert_eq!(s.to_string(), "⌃⌥R");
    }

    #[test]
    fn aliases_and_case_are_accepted() {
        assert_eq!(shown("control+option+r"), "⌃⌥R");
        assert_eq!(shown("CTRL+Alt+R"), "⌃⌥R");
        assert_eq!(shown(" ctrl + alt + r "), "⌃⌥R");
        assert_eq!(shown("cmd+shift+5"), "⇧⌘5");
        assert_eq!(shown("command+k"), "⌘K");
        assert_eq!(shown("super+k"), "⌘K");
        // Display order is fixed, whatever order the text uses.
        assert_eq!(shown("cmd+shift+alt+ctrl+x"), "⌃⌥⇧⌘X");
    }

    #[test]
    fn empty_and_none_turn_it_off() {
        assert_eq!(Shortcut::parse("").unwrap(), None);
        assert_eq!(Shortcut::parse("  ").unwrap(), None);
        assert_eq!(Shortcut::parse("none").unwrap(), None);
        assert_eq!(Shortcut::parse("NONE").unwrap(), None);
        assert_eq!(describe(None), "off");
    }

    #[test]
    fn invalid_values_are_rejected() {
        for bad in [
            "r",
            "shift+r",
            "ctrl+",
            "ctrl++r",
            "ctrl+alt",
            "ctrl+f5",
            "ctrl+space",
            "hyper+r",
            "ctrl+r+alt",
            "ctrl+é",
            "ctrl+-",
        ] {
            assert!(Shortcut::parse(bad).is_err(), "{bad:?} should be rejected");
        }
        let err = Shortcut::parse("meta+r").unwrap_err();
        assert!(err.contains("meta"), "{err}");
    }
}
