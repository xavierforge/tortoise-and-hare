//! User config: personal settings that apply to every talk, as opposed to
//! the per-talk schedule in `config.rs`: custom images for the two runners,
//! the reset key and the interface language.
//!
//! Read from `$XDG_CONFIG_HOME/tortoise-and-hare/config.toml`, or
//! `~/.config/tortoise-and-hare/config.toml` when that variable is unset or
//! empty (on macOS too). A missing file means no custom settings.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// The whole user config file.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prefs {
    #[serde(default)]
    pub tortoise: RunnerPrefs,
    #[serde(default)]
    pub hare: RunnerPrefs,
    #[serde(default)]
    pub keys: KeyPrefs,
    #[serde(default)]
    pub ui: UiPrefs,
}

/// The `[ui]` section.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPrefs {
    /// The interface language as written, like `en`, `zh-TW` or `auto`.
    /// Parsed by `i18n::parse_choice`.
    #[serde(default)]
    pub language: Option<String>,
}

/// The `[keys]` section.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPrefs {
    /// The reset shortcut as written, like `ctrl+alt+r`; `""` or `"none"`
    /// turns it off. Parsed by `shortcut::Shortcut::parse`.
    #[serde(default)]
    pub reset: Option<String>,
}

/// One runner's section, `[tortoise]` or `[hare]`.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerPrefs {
    /// GIF or PNG to draw instead of the emoji, as written in the file.
    #[serde(default)]
    pub image: Option<String>,
    /// Mirror the image horizontally.
    #[serde(default)]
    pub flip: bool,
}

impl Prefs {
    pub fn from_toml(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }

    /// Read the user config at `path`; a missing file is `None`, any other
    /// read or parse failure is an error naming the path.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(e).with_context(|| format!("reading user config {}", path.display()));
            }
        };
        Self::from_toml(&text)
            .map(Some)
            .with_context(|| format!("parsing user config {}", path.display()))
    }
}

/// Where the user config lives, from the values of `XDG_CONFIG_HOME` and
/// `HOME`. An empty value counts as unset. None when neither is usable.
pub fn config_path(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let base = match xdg_config_home.filter(|v| !v.is_empty()) {
        Some(xdg) => PathBuf::from(xdg),
        None => Path::new(home.filter(|v| !v.is_empty())?).join(".config"),
    };
    Some(base.join("tortoise-and-hare").join("config.toml"))
}

/// Resolve an image path written in the user config: a leading `~` is the
/// home directory, a relative path is relative to the config file's folder.
pub fn resolve_path(raw: &str, config_dir: &Path, home: Option<&Path>) -> PathBuf {
    if let Some(home) = home {
        if raw == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = raw.strip_prefix("~/") {
            return home.join(rest);
        }
    }
    config_dir.join(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_has_no_custom_runners() {
        let p = Prefs::from_toml("").unwrap();
        assert_eq!(p, Prefs::default());
        assert_eq!(p.tortoise.image, None);
        assert!(!p.hare.flip);
    }

    #[test]
    fn parses_both_sections() {
        let p = Prefs::from_toml(
            r#"
            [tortoise]
            image = "~/Pictures/turtle.gif"
            flip = true
            [hare]
            image = "hare.png"
            "#,
        )
        .unwrap();
        assert_eq!(p.tortoise.image.as_deref(), Some("~/Pictures/turtle.gif"));
        assert!(p.tortoise.flip);
        assert_eq!(p.hare.image.as_deref(), Some("hare.png"));
        assert!(!p.hare.flip, "flip defaults to false");
    }

    #[test]
    fn flip_alone_is_allowed() {
        let p = Prefs::from_toml("[hare]\nflip = true").unwrap();
        assert_eq!(p.hare.image, None);
        assert!(p.hare.flip);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(Prefs::from_toml("[tortoise]\nimg = \"a.gif\"").is_err());
        assert!(Prefs::from_toml("[snail]\nimage = \"a.gif\"").is_err());
        assert!(Prefs::from_toml("theme = \"dark\"").is_err());
        assert!(Prefs::from_toml("[keys]\npause = \"ctrl+p\"").is_err());
    }

    #[test]
    fn keys_section_keeps_the_reset_text() {
        let p = Prefs::from_toml("[keys]\nreset = \"cmd+shift+r\"").unwrap();
        assert_eq!(p.keys.reset.as_deref(), Some("cmd+shift+r"));
        let off = Prefs::from_toml("[keys]\nreset = \"\"").unwrap();
        assert_eq!(off.keys.reset.as_deref(), Some(""));
        // Without the section or the key, nothing is set here.
        assert_eq!(Prefs::from_toml("[keys]").unwrap().keys.reset, None);
        assert_eq!(Prefs::from_toml("").unwrap().keys, KeyPrefs::default());
        assert!(Prefs::from_toml("[keys]\nreset = 1").is_err());
    }

    #[test]
    fn ui_section_keeps_the_language_text() {
        let p = Prefs::from_toml("[ui]\nlanguage = \"zh-TW\"").unwrap();
        assert_eq!(p.ui.language.as_deref(), Some("zh-TW"));
        assert_eq!(Prefs::from_toml("[ui]").unwrap().ui.language, None);
        assert_eq!(Prefs::from_toml("").unwrap().ui, UiPrefs::default());
        assert!(Prefs::from_toml("[ui]\nlang = \"en\"").is_err());
        assert!(Prefs::from_toml("[ui]\ntheme = \"dark\"").is_err());
        assert!(Prefs::from_toml("[ui]\nlanguage = 1").is_err());
    }

    #[test]
    fn missing_file_is_none_and_bad_file_names_its_path() {
        let dir = std::env::temp_dir().join(format!("tah-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Prefs::load(&dir.join("absent.toml")).unwrap(), None);
        let bad = dir.join("config.toml");
        std::fs::write(&bad, "[tortoise]\ncolour = 1\n").unwrap();
        let err = format!("{:#}", Prefs::load(&bad).unwrap_err());
        assert!(err.contains(&bad.display().to_string()), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn xdg_wins_over_home_unless_empty() {
        let os = |s: &'static str| Some(OsStr::new(s));
        assert_eq!(
            config_path(os("/x"), os("/home/me")),
            Some(PathBuf::from("/x/tortoise-and-hare/config.toml"))
        );
        assert_eq!(
            config_path(os(""), os("/home/me")),
            Some(PathBuf::from(
                "/home/me/.config/tortoise-and-hare/config.toml"
            ))
        );
        assert_eq!(
            config_path(None, os("/home/me")),
            Some(PathBuf::from(
                "/home/me/.config/tortoise-and-hare/config.toml"
            ))
        );
        assert_eq!(config_path(None, None), None);
        assert_eq!(config_path(os(""), os("")), None);
    }

    #[test]
    fn resolves_tilde_relative_and_absolute_paths() {
        let dir = Path::new("/cfg/tortoise-and-hare");
        let home = Some(Path::new("/home/me"));
        assert_eq!(
            resolve_path("~/Pictures/t.gif", dir, home),
            PathBuf::from("/home/me/Pictures/t.gif")
        );
        assert_eq!(resolve_path("~", dir, home), PathBuf::from("/home/me"));
        assert_eq!(
            resolve_path("hare.png", dir, home),
            PathBuf::from("/cfg/tortoise-and-hare/hare.png")
        );
        assert_eq!(
            resolve_path("sub/h.png", dir, home),
            PathBuf::from("/cfg/tortoise-and-hare/sub/h.png")
        );
        assert_eq!(
            resolve_path("/abs/h.gif", dir, home),
            PathBuf::from("/abs/h.gif")
        );
        // `~user` is not expanded.
        assert_eq!(
            resolve_path("~bob/h.gif", dir, home),
            PathBuf::from("/cfg/tortoise-and-hare/~bob/h.gif")
        );
    }
}
