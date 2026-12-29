//! How one notification looks, as a popup and in the history.
//!
//! A layer surface needs its height up front, so popup text is measured
//! (with iced's own text layout) and cut to a few lines when it arrives.

use super::glint::{Countdown, Glint};
use super::{Item, Message};
use crate::config::{Config, Position};
use crate::grow::{Grow, Motion, Origin};
use crate::services::notifications::{Icon, Notification};
use crate::theme;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{Alignment as TextAlignment, LineHeight, Paragraph as _, Shaping, Text, Wrapping};
use iced::widget::{Column, Space, button, column, container, image, mouse_area, progress_bar, row, stack, svg, text};
use iced::{Alignment, Background, Border, Element, Font, Length, Pixels, Size, alignment, font};

const RADIUS: f32 = 14.0;
const PADDING: u32 = 12;
const ICON: u32 = 40;
/// Between the icon and the text.
const ICON_GAP: u32 = 12;
/// Between the rows of text.
const GAP: u32 = 4;
const HEADER: u32 = 20;
const METER: u32 = 6;
const BUTTONS: u32 = 30;
const MAX_BUTTONS: usize = 3;

const SUMMARY_LINES: u32 = 2;
const BODY_LINES: u32 = 4;
/// The history scrolls, so it shows more.
const HISTORY_BODY: usize = 500;

const CLOSE: &str = "\u{f0156}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Popup,
    History,
}

/// A picture ready to draw. Kept, because every new pixel handle would be
/// uploaded again.
#[derive(Clone)]
pub enum Picture {
    Image(image::Handle),
    Svg(svg::Handle),
}

impl Picture {
    pub fn new(icon: &Icon) -> Self {
        match icon {
            Icon::File(p) if p.extension().is_some_and(|e| e == "svg") => Self::Svg(svg::Handle::from_path(p)),
            Icon::File(p) => Self::Image(image::Handle::from_path(p)),
            Icon::Pixels(p) => Self::Image(image::Handle::from_rgba(p.width, p.height, p.data.clone())),
        }
    }

    fn view<'a>(&self) -> Element<'a, Message> {
        let size = ICON as f32;
        match self {
            Self::Image(h) => image(h.clone()).width(size).height(size).border_radius(8).into(),
            Self::Svg(h) => svg(h.clone()).width(size).height(size).into(),
        }
    }
}

/// Text cut to fit a popup, and how tall that makes it.
#[derive(Clone)]
pub struct Fitted {
    summary: String,
    body: String,
    pub height: u32,
}

fn bold(cfg: &Config) -> Font {
    Font {
        weight: font::Weight::Bold,
        ..cfg.font()
    }
}

/// Height of `content` wrapped at `width`, as a `text` widget draws it.
fn measure(content: &str, width: f32, size: f32, font: Font) -> f32 {
    Paragraph::with_text(Text {
        content,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(size),
        line_height: LineHeight::default(),
        font,
        align_x: TextAlignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
    })
    .min_bounds()
    .height
}

/// Cut `content` to at most `lines` lines; returns it and its height.
fn fit_lines(content: &str, lines: u32, width: f32, size: f32, font: Font) -> (String, u32) {
    if content.is_empty() {
        return (String::new(), 0);
    }
    let line = LineHeight::default().to_absolute(Pixels(size)).0;
    // Half a line of slack for rounding.
    let max = line * (lines as f32 + 0.5);
    let height = measure(content, width, size, font);
    if height <= max {
        return (content.to_owned(), height.ceil() as u32);
    }
    // The longest cut that fits, by bisection on characters.
    let ends: Vec<usize> = content.char_indices().map(|(i, _)| i).collect();
    let cut = |n: usize| format!("{}…", content[..ends[n]].trim_end());
    let fitting = |n: &usize| measure(&cut(*n), width, size, font) <= max;
    let (mut low, mut high) = (0, ends.len() - 1);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fitting(&middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let text = cut(low);
    let height = measure(&text, width, size, font);
    (text, height.ceil() as u32)
}

pub fn fit(n: &Notification, picture: bool, cfg: &Config) -> Fitted {
    let beside = if picture { ICON + ICON_GAP } else { 0 };
    let width = cfg.notifications.width.saturating_sub(2 * PADDING + beside).max(50) as f32;
    let size = cfg.font.size;
    let (summary, summary_height) = fit_lines(&n.summary, SUMMARY_LINES, width, size, bold(cfg));
    let (body, body_height) = fit_lines(&n.body, BODY_LINES, width, size, cfg.font());
    let rows = [
        summary_height,
        body_height,
        if n.progress.is_some() { METER } else { 0 },
        if n.actions.is_empty() { 0 } else { BUTTONS },
    ];
    let rows: u32 = rows.into_iter().filter(|h| *h > 0).map(|h| h + GAP).sum();
    let content = HEADER + rows;
    Fitted {
        summary,
        body,
        height: 2 * PADDING + if picture { content.max(ICON) } else { content },
    }
}

pub fn popup<'a>(
    item: &'a Item,
    fitted: &'a Fitted,
    countdown: Option<Countdown>,
    closing: Option<Message>,
    motion: Motion,
    cfg: &'a Config,
) -> Element<'a, Message> {
    let c = &cfg.colors;
    let (background, border) = (c.background, if item.critical() { c.urgent } else { c.surface });
    let content = content(item, &fitted.summary, fitted.body.clone(), Place::Popup, cfg);
    let card = container(content)
        .padding(PADDING as u16)
        .width(Length::Fill)
        .height(fitted.height)
        .clip(true);
    let frame = container::Style {
        background: Some(Background::Color(background)),
        border: Border::default().rounded(RADIUS).color(border).width(1),
        ..container::Style::default()
    };
    let edge = if cfg.notifications.position.is_bottom() {
        Position::Bottom
    } else {
        Position::Top
    };
    // Drawn over the border it seems to belong to.
    let glint = countdown.map(|countdown| {
        container(Glint {
            countdown,
            color: c.accent,
            spark: c.foreground,
            radius: RADIUS,
        })
        .height(fitted.height)
    });
    let card = clickable(item, stack![card].push(glint), Place::Popup);
    Grow::new(card, Origin::Edge(edge, None), frame)
        .closing(closing)
        .stacked(super::SPACING as f32, motion)
        .into()
}

pub fn history<'a>(item: &'a Item, cfg: &'a Config) -> Element<'a, Message> {
    let color = if item.critical() {
        cfg.colors.urgent
    } else {
        cfg.colors.surface
    };
    let body = match item.n.body.char_indices().nth(HISTORY_BODY) {
        Some((i, _)) => format!("{}…", item.n.body[..i].trim_end()),
        None => item.n.body.clone(),
    };
    let card = container(content(item, &item.n.summary, body, Place::History, cfg))
        .padding(PADDING as u16)
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: Border::default().rounded(12).color(color).width(1),
            ..container::Style::default()
        });
    clickable(item, card, Place::History)
}

fn clickable<'a>(item: &Item, card: impl Into<Element<'a, Message>>, place: Place) -> Element<'a, Message> {
    let id = item.n.id;
    let area = mouse_area(card)
        .on_right_press(Message::Dismiss(id))
        .on_middle_press(Message::Dismiss(id));
    if place == Place::Popup || item.has_default() {
        area.on_press(Message::Activate(id, place)).into()
    } else {
        area.into()
    }
}

fn content<'a>(item: &'a Item, summary: &'a str, body: String, place: Place, cfg: &'a Config) -> Element<'a, Message> {
    let c = &cfg.colors;
    let n = &item.n;
    let small = cfg.font.size * 0.85;

    let mut header = row![
        theme::label(n.app.as_str(), cfg)
            .size(small)
            .color(c.muted)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill)
    ]
    .spacing(8)
    .height(HEADER)
    .align_y(Alignment::Center);
    if place == Place::History {
        let today = item.at.date_naive() == chrono::Local::now().date_naive();
        let format = if today { "%H:%M" } else { "%b %-d %H:%M" };
        header = header.push(
            theme::label(item.at.format(format).to_string(), cfg)
                .size(small)
                .color(c.muted),
        );
    }
    header = header.push(
        button(theme::label(CLOSE, cfg).size(small))
            .padding([1, 5])
            .style(theme::icon_button(cfg))
            .on_press(Message::Dismiss(n.id)),
    );

    let wrapped = |s: String| {
        theme::label(s, cfg)
            .shaping(Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
    };
    let mut rows = column![header].spacing(GAP).width(Length::Fill);
    if !summary.is_empty() {
        rows = rows.push(wrapped(summary.to_owned()).font(bold(cfg)));
    }
    if !body.is_empty() {
        rows = rows.push(wrapped(body));
    }
    if let Some(value) = n.progress {
        rows = rows.push(meter(value, cfg));
    }
    if item.live && !n.actions.is_empty() {
        let buttons = n.actions.iter().take(MAX_BUTTONS).map(|a| {
            let label = theme::label(a.label.as_str(), cfg).wrapping(text::Wrapping::None);
            button(
                container(label)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .clip(true),
            )
            .padding([0, 8])
            .width(Length::Fill)
            .height(BUTTONS)
            .style(theme::tile(cfg, false))
            .on_press(Message::Action(n.id, a.key.clone()))
            .into()
        });
        rows = rows.push(iced::widget::Row::with_children(buttons).spacing(6));
    }

    match &item.picture {
        Some(p) => row![p.view(), Space::new().width(ICON_GAP), rows].into(),
        None => Column::new().push(rows).into(),
    }
}

fn meter<'a>(value: u8, cfg: &Config) -> Element<'a, Message> {
    let (track, fill) = (cfg.colors.surface, cfg.colors.accent);
    progress_bar(0.0..=100.0, f32::from(value))
        .girth(METER)
        .length(Length::Fill)
        .style(move |_| progress_bar::Style {
            background: Background::Color(track),
            bar: Background::Color(fill),
            border: Border::default().rounded(3),
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_to_lines() {
        let line = LineHeight::default().to_absolute(Pixels(13.0)).0;
        let fit = |s: &str, lines| fit_lines(s, lines, 200.0, 13.0, Font::DEFAULT);
        assert_eq!(fit("", 2), (String::new(), 0));
        let (text, height) = fit("short", 2);
        assert_eq!((text.as_str(), height), ("short", line.ceil() as u32));

        let long = "wörds and more words ".repeat(40);
        let (text, height) = fit(&long, 4);
        assert!(text.ends_with('…') && text.len() < long.len());
        assert_eq!(height, (line * 4.0).ceil() as u32);
        // One endless word, and many short lines.
        assert_eq!(fit(&"x".repeat(900), 2).1, (line * 2.0).ceil() as u32);
        assert_eq!(fit(&"a\n".repeat(50), 4).1, (line * 4.0).ceil() as u32);
    }
}
