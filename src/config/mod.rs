//! `~/.config/ariel/config.toml`. Every key is optional; missing keys use the
//! defaults below (also documented in `config.example.toml`). Reloaded live
//! by [`watch`].

mod color;
pub mod watch;

use crate::bar::widgets::Kind;
use crate::palette::scheme::{Rgb, Scheme};
use iced::Color;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub bar: Bar,
    /// The colours in use. [`Config::resolve_colors`] fills them in.
    #[serde(skip)]
    pub colors: Colors,
    /// `[colors]` as written.
    #[serde(rename = "colors")]
    pub palette: ColorSettings,
    pub font: Font,
    pub clock: Clock,
    pub calendar: Calendar,
    pub weather: Weather,
    pub battery: Battery,
    pub sound: Sound,
    pub network: Network,
    pub bluetooth: Bluetooth,
    pub performance: Performance,
    pub media: Media,
    pub brightness: Brightness,
    pub osd: Osd,
    pub notifications: Notifications,
    pub control_center: ControlCenter,
    pub launcher: Launcher,
    pub clipboard: Clipboard,
    pub wallpaper: Wallpaper,
    pub screenshot: Screenshot,
    pub recording: Recording,
    pub idle: Idle,
    pub lock: Lock,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub position: Position,
    pub height: u32,
    /// Space between the bar's edges and its outermost widgets.
    pub padding: u16,
    /// Space between widgets within a section, besides the padding that
    /// clickable ones have of their own.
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
            spacing: 4,
            left: vec![Kind::Launcher, Kind::Workspaces, Kind::Media],
            center: vec![Kind::Clock],
            right: vec![
                Kind::Recording,
                Kind::Performance,
                Kind::Network,
                Kind::Bluetooth,
                Kind::Sound,
                Kind::Battery,
                Kind::Notifications,
                Kind::ControlCenter,
            ],
        }
    }
}

impl Bar {
    /// Whether `kind` is placed anywhere in the bar.
    pub fn uses(&self, kind: Kind) -> bool {
        [&self.left, &self.center, &self.right]
            .iter()
            .any(|section| section.contains(&kind))
    }
}

/// The calendar in the control center.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Calendar {
    pub week_start: WeekStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    #[default]
    Sunday,
    Monday,
}

/// The weather above the calendar, from Open-Meteo.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Weather {
    pub enabled: bool,
    /// "City", "City, Region" or "latitude, longitude"; empty for the
    /// timezone's city.
    pub location: String,
    pub units: Units,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            enabled: true,
            location: String::new(),
            units: Units::Metric,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColorSettings {
    /// Make the colours from the wallpaper. Those set below still win.
    pub from_wallpaper: bool,
    /// Give umbriel the wallpaper's colours too.
    pub umbriel: bool,
    /// Write them to the files GTK apps read.
    pub gtk: bool,
    /// Write them to the files Qt and KDE apps read.
    pub qt: bool,
    #[serde(deserialize_with = "color::optional")]
    pub background: Option<Color>,
    #[serde(deserialize_with = "color::optional")]
    pub foreground: Option<Color>,
    #[serde(deserialize_with = "color::optional")]
    pub muted: Option<Color>,
    #[serde(deserialize_with = "color::optional")]
    pub surface: Option<Color>,
    #[serde(deserialize_with = "color::optional")]
    pub accent: Option<Color>,
    #[serde(deserialize_with = "color::optional")]
    pub urgent: Option<Color>,
}

impl Default for ColorSettings {
    fn default() -> Self {
        Self {
            from_wallpaper: true,
            umbriel: true,
            gtk: true,
            qt: true,
            background: None,
            foreground: None,
            muted: None,
            surface: None,
            accent: None,
            urgent: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Colors {
    pub background: Color,
    pub foreground: Color,
    pub muted: Color,
    pub surface: Color,
    pub accent: Color,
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

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Battery {
    /// Placeholders: {icon} {percent} {time}
    pub format: String,
    /// At or below this percent (while not charging) the battery shows in
    /// the urgent colour.
    pub warning: u8,
}

impl Default for Battery {
    fn default() -> Self {
        Self {
            format: "{icon} {percent}%".into(),
            warning: 20,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sound {
    /// Placeholders: {icon} {volume} {device}
    pub format: String,
    /// Percent per scroll step.
    pub step: u8,
    /// Scrolling won't raise the volume past this percent.
    pub max: u16,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            format: "{icon} {volume}%".into(),
            step: 5,
            max: 100,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Network {
    /// Placeholders: {icon} {name} (SSID or connection name) {strength}
    pub format: String,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            format: "{icon} {name}".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bluetooth {
    /// Placeholders: {icon} {devices} (connected device names) {count}
    pub format: String,
}

impl Default for Bluetooth {
    fn default() -> Self {
        Self {
            format: "{icon} {devices}".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Performance {
    /// Placeholders: {cpu} {memory} {temp}
    pub format: String,
    /// Seconds between readings.
    pub interval: u64,
    /// hwmon sensor name (`cat /sys/class/hwmon/*/name`); unset picks the
    /// first known CPU sensor.
    pub sensor: Option<String>,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            format: "\u{f0ee0} {cpu}%  \u{f035b} {memory}%  \u{f050f} {temp}°".into(),
            interval: 2,
            sensor: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Media {
    /// Longest text, in characters.
    pub max_length: usize,
    /// Bars behind the text that follow the sound.
    pub visualizer: bool,
    /// Keep the widget (without bars) while paused.
    pub show_paused: bool,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            max_length: 40,
            visualizer: true,
            show_paused: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Brightness {
    /// Percent per `ariel msg brightness-up/down`.
    pub step: u8,
    /// /sys/class/backlight device; unset uses the first one.
    pub device: Option<String>,
}

impl Default for Brightness {
    fn default() -> Self {
        Self { step: 5, device: None }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Osd {
    pub enabled: bool,
    pub position: OsdPosition,
    /// Distance from the bar, or from the screen edge.
    pub margin: i32,
    pub width: u32,
    pub height: u32,
    /// Milliseconds before it hides.
    pub timeout: u64,
}

impl Default for Osd {
    fn default() -> Self {
        Self {
            enabled: true,
            position: OsdPosition::Bar,
            margin: 8,
            width: 320,
            height: 56,
            timeout: 1500,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OsdPosition {
    /// Next to the bar, in the middle.
    Bar,
    Top,
    Bottom,
    Center,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    /// Be the session's notification server.
    pub enabled: bool,
    pub position: NotificationPosition,
    /// Distance from the screen edges (and the bar).
    pub margin: i32,
    pub width: u32,
    /// Milliseconds a popup stays; 0 keeps it until dismissed. Apps may
    /// ask for something else.
    pub timeout: u64,
    /// The same for critical ones.
    pub critical_timeout: u64,
    /// Most popups at once; older ones move to the history.
    pub max_visible: usize,
    /// How many the history keeps.
    pub history: usize,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            position: NotificationPosition::TopRight,
            margin: 8,
            width: 380,
            timeout: 6000,
            critical_timeout: 0,
            max_visible: 5,
            history: 100,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationPosition {
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl NotificationPosition {
    pub fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::Bottom | Self::BottomRight)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlCenter {
    /// Horizontal placement; it opens on the bar's edge (top or bottom).
    /// Opened from a bar widget, it appears at that widget instead.
    pub position: PanelPosition,
    pub width: u32,
}

impl Default for ControlCenter {
    fn default() -> Self {
        Self {
            position: PanelPosition::Right,
            width: 380,
        }
    }
}

/// Seconds of inactivity before each step; 0 turns a step off. Video
/// players and other idle inhibitors hold all of them back.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Idle {
    pub dim: u32,
    pub lock: u32,
    pub screen_off: u32,
    pub suspend: u32,
    /// Lock when the machine is about to sleep (lid, menu, `systemctl suspend`).
    pub lock_before_sleep: bool,
    /// 0–1: how dark the dim step makes the screen.
    pub dim_opacity: f32,
}

impl Default for Idle {
    fn default() -> Self {
        // Lock, screen-off and suspend match the Noctalia setup this replaces.
        Self {
            dim: 540,
            lock: 600,
            screen_off: 660,
            suspend: 900,
            lock_before_sleep: true,
            dim_opacity: 0.6,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lock {
    /// PAM service to check the password with. Unset: `ariel` if
    /// `/etc/pam.d/ariel` exists, else `login`.
    pub pam_service: Option<String>,
    /// Clock format on the lock screen (chrono strftime).
    pub clock_format: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wallpaper {
    /// Image, video, or a directory of them (slideshow). Unset: none.
    pub path: Option<String>,
    /// Per-output overrides, by output name.
    pub outputs: HashMap<String, String>,
    /// Seconds between slideshow changes; 0 keeps one until restart.
    pub interval: u64,
    pub fit: WallpaperFit,
    /// Extra mpv options for video wallpapers.
    pub video_options: String,
    /// Where the wallpaper selector finds pictures, and videos (subfolders
    /// included). Either directory may hold both kinds.
    pub images: String,
    pub videos: String,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            path: None,
            outputs: HashMap::new(),
            interval: 0,
            fit: WallpaperFit::default(),
            video_options: String::new(),
            images: "~/Pictures/Wallpapers".into(),
            videos: "~/Videos/Wallpapers".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Screenshot {
    /// Where Save puts a screenshot: `~/` and strftime markers allowed;
    /// a number is added rather than overwrite.
    pub path: String,
}

impl Default for Screenshot {
    fn default() -> Self {
        Self {
            path: "~/Pictures/Screenshots/screenshot_%Y%m%d_%H%M%S.png".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    /// Like `screenshot.path`; the extension picks the container.
    pub path: String,
    /// Record the default audio input too.
    pub audio: bool,
    /// wf-recorder codec (`-c`), e.g. "h264_vaapi"; empty uses its default.
    pub codec: String,
    /// More wf-recorder arguments, split on spaces.
    pub options: String,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            path: "~/Videos/Recordings/recording_%Y%m%d_%H%M%S.mp4".into(),
            audio: false,
            codec: String::new(),
            options: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperFit {
    /// Fill the screen, cropping the overflow.
    #[default]
    Cover,
    /// Whole image visible, bars where the shapes differ.
    Contain,
    /// Stretch to the screen.
    Fill,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Launcher {
    /// Runs apps marked `Terminal=true`, as `<terminal> -e <command>`.
    pub terminal: String,
    pub width: u32,
    pub height: u32,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            terminal: "kitty".into(),
            width: 640,
            height: 520,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clipboard {
    /// Remember what's copied. In memory only.
    pub enabled: bool,
    /// How many copies to keep.
    pub history: usize,
    /// Paste a chosen entry into the window you came from.
    pub paste: bool,
    /// More app ids to paste into with Ctrl+Shift+V.
    pub terminals: Vec<String>,
    pub width: u32,
    pub height: u32,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self {
            enabled: true,
            history: 100,
            paste: true,
            terminals: Vec::new(),
            width: 640,
            height: 520,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelPosition {
    Left,
    Center,
    Right,
}

impl Config {
    pub fn colors_from_wallpaper(&self) -> bool {
        self.palette.from_wallpaper
    }

    /// Settle the colours: those in the config, else the wallpaper's
    /// `scheme`, else the defaults.
    pub fn resolve_colors(&mut self, scheme: Option<&Scheme>) {
        let default = Colors::default();
        let made = scheme.map(|s| {
            let solid = |[r, g, b]: Rgb| Color::from_rgb8(r, g, b);
            Colors {
                // As see-through as the default.
                background: Color {
                    a: default.background.a,
                    ..solid(s.background)
                },
                foreground: solid(s.foreground),
                muted: solid(s.muted),
                surface: solid(s.surface),
                accent: solid(s.accent),
                urgent: solid(s.urgent),
            }
        });
        let base = made.unwrap_or(default);
        let set = &self.palette;
        self.colors = Colors {
            background: set.background.unwrap_or(base.background),
            foreground: set.foreground.unwrap_or(base.foreground),
            muted: set.muted.unwrap_or(base.muted),
            surface: set.surface.unwrap_or(base.surface),
            accent: set.accent.unwrap_or(base.accent),
            urgent: set.urgent.unwrap_or(base.urgent),
        };
    }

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

/// `~/rest` → `$HOME/rest`; anything else as is.
pub fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}

/// A file path from a pattern with `~/` and strftime markers (an invalid
/// marker is left out rather than panic), made unique by adding `_1`,
/// `_2`… before the extension if the file exists.
pub fn timestamped_path(pattern: &str) -> PathBuf {
    use std::fmt::Write;
    let mut name = String::new();
    if write!(name, "{}", chrono::Local::now().format(pattern.trim())).is_err() {
        name = pattern.trim().replace('%', "");
    }
    let path = expand_home(&name);
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..)
        .map(|n| path.with_file_name(format!("{stem}_{n}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(path)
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
        Ok(text) => {
            let mut cfg: Config = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            cfg.resolve_colors(None);
            Ok(cfg)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_set_by_hand_win() {
        let mut cfg: Config = toml::from_str("[colors]\naccent = \"#010203\"").unwrap();
        let scheme = Scheme::from_pixels(std::iter::repeat_n([200, 60, 60], 20));
        cfg.resolve_colors(Some(&scheme));
        assert_eq!(cfg.colors.accent, Color::from_rgb8(1, 2, 3));
        let [r, g, b] = scheme.foreground;
        assert_eq!(cfg.colors.foreground, Color::from_rgb8(r, g, b));
        assert_eq!(cfg.colors.background.a, Colors::default().background.a);
        cfg.resolve_colors(None);
        assert_eq!(cfg.colors.accent, Color::from_rgb8(1, 2, 3));
        assert_eq!(cfg.colors.muted, Colors::default().muted);
    }

    #[test]
    fn example_config_parses() {
        let text = include_str!("../../config.example.toml");
        let cfg: Config = toml::from_str(text).expect("config.example.toml");
        assert_eq!(cfg.performance.format, Performance::default().format);
    }
}
