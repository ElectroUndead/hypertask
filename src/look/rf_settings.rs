//! The four rustyfiles settings HyperTask follows: light/dark/black, accent, window material and theme folder. Read
//! from rustyfiles' own `settings.toml` and never written: rustyfiles owns that file.

use std::path::PathBuf;

use super::accent::parse_hex;

/// rustyfiles' `ThemePref` (`settings.rs` there), stored lowercase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
    Black,
}

impl ThemePref {
    /// The value as rustyfiles stores it (and passes it in `--theme`); anything unknown follows the system.
    pub fn code(&self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
            ThemePref::Black => "black",
        }
    }

    pub fn from_setting(value: &str) -> ThemePref {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => ThemePref::Light,
            "dark" => ThemePref::Dark,
            "black" => ThemePref::Black,
            _ => ThemePref::System,
        }
    }
}

/// rustyfiles' `AnimPref` (Settings > Appearance > Animations): the charts glide only when it allows motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Animations {
    /// As Windows' "Animation effects" says.
    #[default]
    System,
    On,
    Off,
}

/// rustyfiles' `BackdropPref`, stored lowercase. `Glass` is rustyfiles' HyperGlass, which HyperTask doesn't reproduce.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
    Glass,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RfLook {
    pub theme: ThemePref,
    /// The user's own accent as 0xRRGGBB; `None` means Windows' accent.
    pub accent: Option<u32>,
    pub backdrop: Backdrop,
    pub theme_folder: Option<String>,
    pub animations: Animations,
}

/// Reads the keys one by one instead of deserializing the whole file: a newer rustyfiles may write a value HyperTask
/// doesn't know, and that must fall back to the default for that key, not throw away the whole look.
pub fn parse_settings(text: &str) -> Result<RfLook, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let str_of = |key: &str| table.get(key).and_then(|v| v.as_str()).map(str::trim);
    let theme = str_of("theme").map_or(ThemePref::System, ThemePref::from_setting);
    let backdrop = match str_of("backdrop") {
        Some("micaalt") => Backdrop::MicaAlt,
        Some("acrylic") => Backdrop::Acrylic,
        Some("solid") => Backdrop::Solid,
        Some("glass") => Backdrop::Glass,
        _ => Backdrop::Mica,
    };
    let animations = match str_of("animations") {
        Some("on") => Animations::On,
        Some("off") => Animations::Off,
        _ => Animations::System,
    };
    Ok(RfLook {
        animations,
        theme,
        accent: str_of("accent_color").and_then(parse_hex),
        backdrop,
        theme_folder: str_of("theme_folder")
            .filter(|s| !s.is_empty())
            .map(String::from),
    })
}

/// rustyfiles' settings folder: `RUSTYFILES_CONFIG_DIR` when set (its test copies), else `%APPDATA%\rustyfiles`.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(
        std::env::var_os("RUSTYFILES_CONFIG_DIR"),
        std::env::var_os("APPDATA"),
    )
}

fn config_dir_from(
    override_dir: Option<std::ffi::OsString>,
    appdata: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => appdata
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("rustyfiles")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_four_keys() {
        let l = parse_settings(
            "theme = \"black\"\naccent_color = \"#FF8800\"\nbackdrop = \"solid\"\ntheme_folder = \"Nord\"\nother = 1",
        )
        .unwrap();
        assert_eq!(
            l,
            RfLook {
                theme: ThemePref::Black,
                accent: Some(0xFF8800),
                backdrop: Backdrop::Solid,
                theme_folder: Some("Nord".into()),
                animations: Animations::System,
            }
        );
        assert_eq!(parse_settings("animations = \"on\"").unwrap().animations, Animations::On);
        assert_eq!(parse_settings("animations = \"off\"").unwrap().animations, Animations::Off);
    }

    #[test]
    fn every_backdrop_value_is_known() {
        for (v, b) in [
            ("mica", Backdrop::Mica),
            ("micaalt", Backdrop::MicaAlt),
            ("acrylic", Backdrop::Acrylic),
            ("solid", Backdrop::Solid),
            ("glass", Backdrop::Glass),
        ] {
            assert_eq!(
                parse_settings(&format!("backdrop = \"{v}\""))
                    .unwrap()
                    .backdrop,
                b
            );
        }
    }

    #[test]
    fn missing_keys_and_empty_values_mean_default() {
        assert_eq!(parse_settings("").unwrap(), RfLook::default());
        assert_eq!(
            parse_settings("accent_color = \"\"\ntheme_folder = \"\"").unwrap(),
            RfLook::default()
        );
    }

    #[test]
    fn unknown_values_mean_default() {
        let l = parse_settings(
            "theme = \"sepia\"\nbackdrop = \"glass2\"\naccent_color = \"red\"\ntheme_folder = 5",
        )
        .unwrap();
        assert_eq!(l, RfLook::default());
    }

    #[test]
    fn broken_toml_is_an_error() {
        assert!(parse_settings("theme = \"dark").is_err());
    }

    #[test]
    fn config_dir_prefers_the_test_folder() {
        assert_eq!(
            config_dir_from(
                Some(r"D:\cfg".into()),
                Some(r"C:\Users\u\AppData\Roaming".into())
            ),
            Some(PathBuf::from(r"D:\cfg"))
        );
        assert_eq!(
            config_dir_from(Some("".into()), Some(r"C:\Roaming".into())),
            Some(PathBuf::from(r"C:\Roaming\rustyfiles"))
        );
        assert_eq!(config_dir_from(None, None), None);
    }
}
