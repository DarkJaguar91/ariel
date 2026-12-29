//! Small building blocks shared by the control center's tabs.

use super::Message;
use crate::config::Config;
use crate::theme;
use iced::widget::{Column, Row, Space, Text, button, column, container, progress_bar, row, text};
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

/// `heading` for text made on the spot.
pub fn heading_text<'a>(cfg: &Config, text: String) -> iced::widget::Text<'a> {
    theme::label(text, cfg)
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
            // The glyphs differ in width; the names should line up.
            icon(cfg, glyph).width(24).center(),
            column![
                theme::label(name, cfg),
                theme::label(truncate(&detail, 19), cfg).size(cfg.font.size * 0.85)
            ],
        ]
        .spacing(10)
        .height(Length::Fill)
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

/// Shown in place of a "Forget" button once it's pressed.
pub fn confirm_forget<'a>(cfg: &Config, forget: Message, keep: Message) -> Element<'a, Message> {
    let answer = |label: &'a str, press| {
        button(theme::label(label, cfg).size(cfg.font.size * 0.9))
            .padding([5, 10])
            .style(theme::tile(cfg, false))
            .on_press(press)
    };
    row![
        theme::label("Forget it?", cfg).size(cfg.font.size * 0.9),
        answer("Forget", forget),
        answer("Keep", keep),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

/// One small square per value (0–100), more accent the higher it is.
pub fn heat<'a>(cfg: &Config, values: &[f64]) -> Element<'a, Message> {
    const PER_ROW: usize = 16;
    let (idle, busy) = (cfg.colors.surface, cfg.colors.accent);
    let cell = |v: &f64| {
        // Brings out differences between small loads, a little.
        let color = theme::mix(idle, busy, (*v as f32 / 100.0).clamp(0.0, 1.0).powf(0.8));
        container(Space::new().height(10))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(color)),
                border: Border::default().rounded(3),
                ..container::Style::default()
            })
    };
    let rows = values.chunks(PER_ROW).map(|chunk| {
        // Short rows keep their cells the same size.
        let blank = (chunk.len()..PER_ROW.min(values.len())).map(|_| Space::new().width(Length::Fill).into());
        Row::with_children(chunk.iter().map(|v| cell(v).into()).chain(blank))
            .spacing(3)
            .into()
    });
    Column::with_children(rows).spacing(3).into()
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
