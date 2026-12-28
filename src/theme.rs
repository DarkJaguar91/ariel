//! Turns the config's colours and font into iced styling, so widgets share
//! one look instead of each picking its own colours.

use crate::config::Config;
use iced::theme::Palette;
use iced::widget::{Text, button, text};
use iced::{Background, Border, Color, Theme};

/// iced's built-in widgets (text inputs, scrollbars, …) read this palette.
pub fn iced_theme(cfg: &Config) -> Theme {
    let c = &cfg.colors;
    Theme::custom(
        "ariel".to_string(),
        Palette {
            background: c.background,
            text: c.foreground,
            primary: c.accent,
            success: c.accent,
            warning: c.urgent,
            danger: c.urgent,
        },
    )
}

/// Text in the configured font and size.
pub fn label<'a>(content: impl text::IntoFragment<'a>, cfg: &Config) -> Text<'a> {
    text(content).font(cfg.font()).size(cfg.font.size)
}

#[derive(Debug, Clone, Copy)]
pub enum Pill {
    Focused,
    Urgent,
    Occupied,
    Empty,
}

/// Rounded button style used for workspace indicators.
pub fn pill(cfg: &Config, kind: Pill) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, fg) = match kind {
            Pill::Focused => (Some(c.accent), c.background),
            Pill::Urgent => (Some(c.urgent), c.background),
            Pill::Occupied => (Some(c.surface), c.foreground),
            Pill::Empty if hovered => (Some(c.surface), c.foreground),
            Pill::Empty => (None, c.muted),
        };
        let bg = bg.map(|bg| if hovered { lighten(bg, 0.08) } else { bg });
        button::Style {
            background: bg.map(Background::Color),
            text_color: fg,
            border: Border::default().rounded(6),
            ..button::Style::default()
        }
    }
}

fn lighten(c: Color, amount: f32) -> Color {
    Color {
        r: (c.r + amount).min(1.0),
        g: (c.g + amount).min(1.0),
        b: (c.b + amount).min(1.0),
        a: c.a,
    }
}
