//! `~/.config/ariel/config.toml`. Every key is optional; missing keys use the
//! defaults below (also documented in `config.example.toml`). Reloaded live
//! by [`watch`].

mod color;
pub mod watch;

use crate::widgets::Kind;
use iced::Color;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub bar: Bar,
    pub colors: Colors,
    pub font: Font,
    pub clock: Clock,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub position: Position,
    pub height: u32,
    /// Space between the bar's edges and its outermost widgets.
    pub padding: u16,
    /// Space between widgets within a section.
    pub spacing: u16,
    pub left: Vec<Kind>,
    pub center: Vec<Kind>,
    pub right: Vec<Kind>,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            position: Position::Top,
            height: 32,
            padding: 8,
            spacing: 12,
            left: vec![Kind::Workspaces],
            center: vec![Kind::Clock],
            right: vec![],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    #[serde(deserialize_with = "color::hex")]
    pub background: Color,
    #[serde(deserialize_with = "color::hex")]
    pub foreground: Color,
    #[serde(deserialize_with = "color::hex")]
    pub muted: Color,
    #[serde(deserialize_with = "color::hex")]
    pub surface: Color,
    #[serde(deserialize_with = "color::hex")]
    pub accent: Color,
    #[serde(deserialize_with = "color::hex")]
    pub urgent: Color,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            background: Color::from_rgba8(0x1a, 0x1b, 0x26, 0.92),
            foreground: Color::from_rgb8(0xc0, 0xca, 0xf5),
            muted: Color::from_rgb8(0x56, 0x5f, 0x89),
            surface: Color::from_rgb8(0x29, 0x2e, 0x42),
            accent: Color::from_rgb8(0x7a, 0xa2, 0xf7),
            urgent: Color::from_rgb8(0xf7, 0x76, 0x8e),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    /// Installed font family; `None` uses iced's default sans-serif.
    pub family: Option<String>,
    pub size: f32,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            family: None,
            size: 13.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clock {
    /// chrono strftime format.
    pub format: String,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            format: "%a %b %-d  %H:%M".into(),
        }
    }
}

impl Config {
    pub fn font(&self) -> iced::Font {
        match &self.font.family {
            Some(name) => iced::Font::with_name(intern(name)),
            None => iced::Font::DEFAULT,
        }
    }
}

/// iced wants `&'static str` font names. Leak each distinct family once, so
/// reloading the same config doesn't leak again.
fn intern(name: &str) -> &'static str {
    static NAMES: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Default::default);
    let mut names = NAMES.lock().unwrap();
    names
        .entry(name.to_owned())
        .or_insert_with(|| Box::leak(name.to_owned().into_boxed_str()))
}

/// `$XDG_CONFIG_HOME/ariel/config.toml`, else `~/.config/ariel/config.toml`.
pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ariel").join("config.toml")
}

/// Load the config. A missing file is not an error: it means all defaults.
pub fn load() -> Result<Config, String> {
    let path = path();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
