//! Turns the config's colours and font into iced styling, so widgets share
//! one look instead of each picking its own colours.

use crate::config::Config;
use iced::theme::Palette;
use iced::widget::{Text, button, container, slider as slider_widget, text};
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

/// Quick-settings tile: accent when on, surface when off.
pub fn tile(cfg: &Config, on: bool) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let (bg, fg) = if on {
            (c.accent, c.background)
        } else {
            (c.surface, c.foreground)
        };
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered { lighten(bg, 0.08) } else { bg })),
            text_color: fg,
            border: Border::default().rounded(12),
            ..button::Style::default()
        }
    }
}

/// Borderless icon button (media controls); surface on hover.
pub fn icon_button(cfg: &Config) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then_some(Background::Color(c.surface)),
            text_color: if matches!(status, button::Status::Disabled) {
                c.muted
            } else {
                c.foreground
            },
            border: Border::default().rounded(8),
            ..button::Style::default()
        }
    }
}

pub fn slider(cfg: &Config) -> impl Fn(&Theme, slider_widget::Status) -> slider_widget::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let handle = if matches!(status, slider_widget::Status::Active) {
            c.foreground
        } else {
            lighten(c.foreground, 0.1)
        };
        slider_widget::Style {
            rail: slider_widget::Rail {
                backgrounds: (Background::Color(c.accent), Background::Color(c.surface)),
                width: 6.0,
                border: Border::default().rounded(3),
            },
            handle: slider_widget::Handle {
                shape: slider_widget::HandleShape::Circle { radius: 8.0 },
                background: Background::Color(handle),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }
}

/// Background of a popup panel.
pub fn panel(cfg: &Config) -> impl Fn(&Theme) -> container::Style + 'static {
    let c = cfg.colors.clone();
    move |_| container::Style {
        background: Some(Background::Color(c.background)),
        border: Border::default().rounded(16).color(c.surface).width(1),
        ..container::Style::default()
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
