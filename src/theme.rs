//! Turns the config's colours and font into iced styling, so widgets share
//! one look instead of each picking its own colours.

use crate::config::{Colors, Config};
use iced::theme::Palette;
use iced::widget::{Text, button, container, scrollable, slider as slider_widget, text, text_input};
use iced::{Background, Border, Color, Element, Theme};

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
    /// The page you're on: quieter than `Focused`.
    Here,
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
            Pill::Focused => (Some(c.accent), on_accent(&c)),
            Pill::Urgent => (Some(c.urgent), on_accent(&c)),
            Pill::Here => (Some(selected_background(&c)), c.accent),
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
            (c.accent, on_accent(&c))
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

/// One of several choices (a page, a device, a network): tinted when it's
/// the chosen one. `tile` is for things that are on or off; if both were
/// solid, nothing would stand out.
pub fn choice(cfg: &Config, chosen: bool) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if chosen { selected_background(&c) } else { c.surface };
        button::Style {
            background: Some(Background::Color(if hovered { lighten(bg, 0.08) } else { bg })),
            text_color: c.foreground,
            border: if chosen {
                Border::default()
                    .rounded(12)
                    .color(mix(c.surface, c.accent, 0.6))
                    .width(1)
            } else {
                Border::default().rounded(12)
            },
            ..button::Style::default()
        }
    }
}

/// A clickable widget in the bar. It's as tall as the bar, so the screen's
/// edge can be clicked too; the see-through border keeps the highlight
/// smaller than that.
pub fn bar_item(cfg: &Config) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| {
        let background = match status {
            button::Status::Hovered => Some(c.surface),
            button::Status::Pressed => Some(lighten(c.surface, 0.08)),
            _ => None,
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: c.foreground,
            border: Border::default().rounded(9).color(Color::TRANSPARENT).width(3),
            ..button::Style::default()
        }
    }
}

/// A row in a list with one selected (launcher, clipboard). No highlight of
/// its own on hover: pointing at a row selects it (`crate::pick`).
pub fn list_row(cfg: &Config, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style + 'static {
    let style = tile(cfg, selected);
    move |theme, _| style(theme, button::Status::Active)
}

/// Text field with the same corners as what's around it.
pub fn field(cfg: &Config) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + 'static {
    let c = cfg.colors.clone();
    move |_, status| text_input::Style {
        background: Background::Color(on_accent(&c)),
        border: Border::default().rounded(12).width(1).color(match status {
            text_input::Status::Focused { .. } => c.accent,
            text_input::Status::Hovered => c.muted,
            _ => c.surface,
        }),
        icon: c.muted,
        placeholder: c.muted,
        value: c.foreground,
        selection: mix(c.surface, c.accent, 0.5),
    }
}

/// `content`, scrolling if it's too tall. The scrollbar is thin, and takes
/// room beside the content only when there is something to scroll.
pub fn scroll<'a, Message: 'a>(
    cfg: &Config,
    content: impl Into<Element<'a, Message>>,
) -> scrollable::Scrollable<'a, Message> {
    let c = cfg.colors.clone();
    let bar = scrollable::Scrollbar::new().width(5).scroller_width(5).spacing(7);
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar))
        .style(move |theme, status| {
            let used = match status {
                scrollable::Status::Active { .. } => false,
                scrollable::Status::Hovered {
                    is_vertical_scrollbar_hovered: on,
                    ..
                }
                | scrollable::Status::Dragged {
                    is_vertical_scrollbar_dragged: on,
                    ..
                } => on,
            };
            let mut style = scrollable::default(theme, status);
            style.vertical_rail = scrollable::Rail {
                background: None,
                border: Border::default(),
                scroller: scrollable::Scroller {
                    background: Background::Color(if used { c.muted } else { mix(c.surface, c.muted, 0.4) }),
                    border: Border::default().rounded(3),
                },
            };
            style
        })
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

/// Text on the accent: the background's colour, but never see-through.
pub fn on_accent(c: &Colors) -> Color {
    Color { a: 1.0, ..c.background }
}

fn selected_background(c: &Colors) -> Color {
    mix(c.surface, c.accent, 0.22)
}

/// `a` with `amount` (0–1) of `b` in it.
pub fn mix(a: Color, b: Color, amount: f32) -> Color {
    let between = |a: f32, b: f32| a + (b - a) * amount;
    Color {
        r: between(a.r, b.r),
        g: between(a.g, b.g),
        b: between(a.b, b.b),
        a: between(a.a, b.a),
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
