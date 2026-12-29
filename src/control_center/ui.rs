//! Small building blocks shared by the control center's tabs.

use super::Message;
use crate::config::Config;
use crate::theme;
use iced::widget::{Text, button, column, container, progress_bar, row, text};
use iced::{Alignment, Background, Border, Element, Length};

pub fn icon<'a>(cfg: &Config, glyph: &'a str) -> Text<'a> {
    text(glyph).font(cfg.font()).size(cfg.font.size * 1.5)
}

/// Section heading, in the muted colour.
pub fn heading<'a>(cfg: &Config, title: &'a str) -> Text<'a> {
    theme::label(title, cfg)
        .size(cfg.font.size * 0.85)
        .color(cfg.colors.muted)
}

/// Quick-settings tile: icon, name and a one-line detail.
pub fn tile<'a>(
    cfg: &Config,
    glyph: &'a str,
    name: &'a str,
    detail: String,
    on: bool,
    press: Message,
) -> Element<'a, Message> {
    button(
        row![
            icon(cfg, glyph),
            column![
                theme::label(name, cfg),
                theme::label(truncate(&detail, 16), cfg).size(cfg.font.size * 0.85)
            ],
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([8, 12])
    .width(Length::Fill)
    .height(56)
    .style(theme::tile(cfg, on))
    .on_press(press)
    .into()
}

pub fn slider_row<'a>(
    cfg: &Config,
    glyph: &'a str,
    slider: iced::widget::Slider<'a, f32, Message>,
    value: f32,
) -> Element<'a, Message> {
    row![
        icon(cfg, glyph).width(28),
        slider.style(theme::slider(cfg)),
        theme::label(format!("{value:.0}%"), cfg)
            .width(44)
            .align_x(iced::alignment::Horizontal::Right),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

/// "Label ........ value" line.
pub fn stat<'a>(cfg: &Config, name: &'a str, value: String) -> Element<'a, Message> {
    row![
        theme::label(name, cfg).color(cfg.colors.muted).width(Length::Fill),
        theme::label(value, cfg),
    ]
    .into()
}

/// Thin horizontal meter, 0–100.
pub fn meter<'a, M: 'a>(cfg: &Config, percent: f32, urgent: bool) -> Element<'a, M> {
    let c = cfg.colors.clone();
    let fill = if urgent { c.urgent } else { c.accent };
    progress_bar(0.0..=100.0, percent.clamp(0.0, 100.0))
        .girth(6)
        .length(Length::Fill)
        .style(move |_| progress_bar::Style {
            background: Background::Color(c.surface),
            bar: Background::Color(fill),
            border: Border::default().rounded(3),
        })
        .into()
}

/// Vertical meter `height` px tall, for per-core and history bars.
pub fn column_meter<'a>(cfg: &Config, percent: f32, width: f32, height: f32) -> Element<'a, Message> {
    let c = cfg.colors.clone();
    progress_bar(0.0..=100.0, percent.clamp(0.0, 100.0))
        .vertical()
        .girth(width)
        .length(height)
        .style(move |_| progress_bar::Style {
            background: Background::Color(c.surface),
            bar: Background::Color(c.accent),
            border: Border::default().rounded(2),
        })
        .into()
}

/// A rounded card around a group of controls.
pub fn card<'a>(cfg: &Config, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let surface = cfg.colors.surface;
    container(content)
        .padding(12)
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: Border::default().rounded(12).color(surface).width(1),
            ..container::Style::default()
        })
        .into()
}

pub fn profile_label(profile: &str) -> (&'static str, &'static str) {
    match profile {
        "power-saver" => ("\u{f032a}", "Power saver"),
        "performance" => ("\u{f04c5}", "Performance"),
        _ => ("\u{f05d1}", "Balanced"),
    }
}

/// At most `max` characters, with "…" if cut.
pub fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_owned(),
    }
}

/// "3h 05m", "12m"; "" for 0.
pub fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, seconds) {
        (_, 0) => String::new(),
        (0, _) => format!("{minutes}m"),
        (h, _) if h >= 48 => format!("{}d {}h", h / 24, h % 24),
        (h, _) => format!("{h}h {:02}m", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_by_chars() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("exactly ten", 11), "exactly ten");
        assert_eq!(truncate("a long title here", 6), "a long…");
        assert_eq!(truncate("héllo wörld", 5), "héllo…");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(0), "");
        assert_eq!(duration(12 * 60), "12m");
        assert_eq!(duration(3900), "1h 05m");
        assert_eq!(duration(3 * 86400 + 7200), "3d 2h");
    }
}
