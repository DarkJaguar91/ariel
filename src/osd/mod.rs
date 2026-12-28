//! On-screen display for volume, brightness and short notices: a small overlay surface on
//! the focused output that closes itself after `osd.timeout` ms. The surface
//! only exists while it's visible.

use crate::app;
use crate::config::{Config, OsdPosition};
use crate::theme;
use iced::widget::{container, progress_bar, row, text};
use iced::window::{self, Id};
use iced::{Alignment, Background, Border, Element, Length, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use std::time::Duration;

pub const NAMESPACE: &str = "ariel-osd";

const VOLUME: &[&str] = &["\u{f057f}", "\u{f0580}", "\u{f057e}"];
const MUTED: &str = "\u{f0581}";
const BRIGHTNESS: &[&str] = &["\u{f00de}", "\u{f00df}", "\u{f00e0}"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Content {
    Volume {
        percent: u32,
        muted: bool,
    },
    Brightness {
        percent: u8,
    },
    /// A one-line message: "Screenshot saved", "Recording failed"…
    Notice {
        icon: &'static str,
        text: &'static str,
    },
}

#[derive(Default)]
pub struct Osd {
    window: Option<Id>,
    content: Option<Content>,
    /// Bumped on every show; a hide timer only closes the surface if no
    /// show happened after it started.
    generation: u64,
}

#[derive(Debug, Clone)]
pub enum Message {
    Hide(u64),
}

impl Osd {
    pub fn window(&self) -> Option<Id> {
        self.window
    }

    /// Show (or refresh) the OSD on `output`, or wherever the compositor
    /// puts it if unknown, and restart the hide timer.
    pub fn show(&mut self, content: Content, output: Option<&str>, cfg: &Config) -> Task<app::Message> {
        if !cfg.osd.enabled {
            return Task::none();
        }
        self.content = Some(content);
        self.generation += 1;

        let mut tasks = Vec::new();
        if self.window.is_none() {
            let id = Id::unique();
            self.window = Some(id);
            tasks.push(Task::done(app::Message::NewLayerShell {
                settings: surface(output, cfg),
                id,
            }));
        }
        let generation = self.generation;
        let timeout = Duration::from_millis(cfg.osd.timeout);
        tasks.push(Task::perform(tokio::time::sleep(timeout), move |_| {
            app::Message::Osd(Message::Hide(generation))
        }));
        Task::batch(tasks)
    }

    pub fn update(&mut self, message: Message) -> Task<app::Message> {
        match message {
            Message::Hide(generation) if generation == self.generation => match self.window.take() {
                Some(id) => window::close(id),
                None => Task::none(),
            },
            Message::Hide(_) => Task::none(),
        }
    }

    pub fn closed(&mut self, id: Id) {
        if self.window == Some(id) {
            self.window = None;
        }
    }

    pub fn view(&self, cfg: &Config) -> Element<'_, app::Message> {
        let Some(content) = self.content else {
            return row![].into();
        };
        if let Content::Notice { icon, text: message } = content {
            let c = cfg.colors.clone();
            let size = cfg.font.size * 1.6;
            let bg = c.background;
            return container(
                row![
                    text(icon).font(cfg.font()).size(size).color(c.accent),
                    theme::label(message, cfg)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .padding([0, 20])
            .center(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(bg)),
                border: Border::default().rounded(14),
                ..container::Style::default()
            })
            .into();
        }
        let (icon, value, dim) = match content {
            Content::Volume { muted: true, percent } => (MUTED, percent as f32, true),
            Content::Volume { percent, .. } => (
                crate::format::level_icon(VOLUME, f64::from(percent)),
                percent as f32,
                false,
            ),
            Content::Brightness { percent } => (
                crate::format::level_icon(BRIGHTNESS, f64::from(percent)),
                f32::from(percent),
                false,
            ),
            Content::Notice { .. } => unreachable!("drawn above"),
        };
        let c = cfg.colors.clone();
        let fill = if dim { c.muted } else { c.accent };
        let track = c.surface;
        let bar = progress_bar(0.0..=100.0, value.min(100.0))
            .girth(6)
            .length(Length::Fill)
            .style(move |_| progress_bar::Style {
                background: Background::Color(track),
                bar: Background::Color(fill),
                border: Border::default().rounded(3),
            });
        let size = cfg.font.size * 1.6;
        let label = theme::label(format!("{value:.0}%"), cfg)
            .width(44)
            .align_x(iced::alignment::Horizontal::Right);

        let bg = c.background;
        container(
            row![
                text(icon)
                    .font(cfg.font())
                    .size(size)
                    .color(if dim { c.muted } else { c.foreground }),
                bar,
                label
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .padding([0, 20])
        .center_y(Length::Fill)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border::default().rounded(14),
            ..container::Style::default()
        })
        .into()
    }
}

fn surface(output: Option<&str>, cfg: &Config) -> NewLayerShellSettings {
    let m = cfg.osd.margin;
    let (anchor, margin) = match cfg.osd.position {
        OsdPosition::Top => (Anchor::Top, (m, 0, 0, 0)),
        OsdPosition::Bottom => (Anchor::Bottom, (0, 0, m, 0)),
        OsdPosition::Center => (Anchor::empty(), (0, 0, 0, 0)),
    };
    NewLayerShellSettings {
        size: Some((cfg.osd.width, cfg.osd.height)),
        layer: Layer::Overlay,
        anchor,
        margin: Some(margin),
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::None,
        events_transparent: true,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}
