//! On-screen display for volume, brightness and short notices: a small overlay surface on
//! the focused output that closes itself after `osd.timeout` ms. It grows
//! out of the bar's middle by default, and shrinks back. The surface only
//! exists while it's visible.

use crate::app;
use crate::config::{Config, OsdPosition, Position};
use crate::grow::{self, Grow, Origin, Span};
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
    /// Shrinking; another show makes it grow again.
    hiding: bool,
    content: Option<Content>,
    /// Bumped on every show; a hide timer only closes the surface if no
    /// show happened after it started.
    generation: u64,
}

#[derive(Debug, Clone)]
pub enum Message {
    Hide(u64),
    /// Shrunk away.
    Gone(u64),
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
        self.hiding = false;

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
            Message::Hide(generation) if generation == self.generation && self.window.is_some() => {
                self.hiding = true;
                // In case no frames are drawn, with the screen off, say.
                Task::perform(grow::closed(), move |()| app::Message::Osd(Message::Gone(generation)))
            }
            Message::Gone(generation) if generation == self.generation && self.hiding => {
                self.hiding = false;
                self.window.take().map_or_else(Task::none, window::close)
            }
            Message::Hide(_) | Message::Gone(_) => Task::none(),
        }
    }

    pub fn closed(&mut self, id: Id) {
        if self.window == Some(id) {
            self.window = None;
            self.hiding = false;
        }
    }

    pub fn view(&self, cfg: &Config) -> Element<'_, app::Message> {
        let Some(content) = self.content else {
            return row![].into();
        };
        if let Content::Notice { icon, text: message } = content {
            let c = cfg.colors.clone();
            let size = cfg.font.size * 1.6;
            let content = container(
                row![
                    text(icon).font(cfg.font()).size(size).color(c.accent),
                    theme::label(message, cfg)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .padding([0, 20])
            .center(Length::Fill);
            return self.framed(content, cfg);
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

        let content = container(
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
        .width(Length::Fill);
        self.framed(content, cfg)
    }

    fn framed<'a>(&self, content: impl Into<Element<'a, app::Message>>, cfg: &Config) -> Element<'a, app::Message> {
        let style = container::Style {
            background: Some(Background::Color(cfg.colors.background)),
            border: Border::default().rounded(14),
            ..container::Style::default()
        };
        // About as wide as the clock it comes out of.
        let width = cfg.osd.width as f32;
        let middle = Some(Span {
            x: width / 3.0,
            width: width / 3.0,
        });
        let origin = match cfg.osd.position {
            OsdPosition::Bar => Origin::Edge(cfg.bar.position, middle),
            OsdPosition::Top => Origin::Edge(Position::Top, middle),
            OsdPosition::Bottom => Origin::Edge(Position::Bottom, middle),
            OsdPosition::Center => Origin::Center,
        };
        let gone = app::Message::Osd(Message::Gone(self.generation));
        Grow::new(content, origin, style)
            .closing(self.hiding.then_some(gone))
            .into()
    }
}

fn surface(output: Option<&str>, cfg: &Config) -> NewLayerShellSettings {
    let m = cfg.osd.margin;
    let position = match (cfg.osd.position, cfg.bar.position) {
        (OsdPosition::Bar, Position::Top) => OsdPosition::Top,
        (OsdPosition::Bar, Position::Bottom) => OsdPosition::Bottom,
        (other, _) => other,
    };
    let (anchor, margin) = match position {
        OsdPosition::Top | OsdPosition::Bar => (Anchor::Top, (m, 0, 0, 0)),
        OsdPosition::Bottom => (Anchor::Bottom, (0, 0, m, 0)),
        OsdPosition::Center => (Anchor::empty(), (0, 0, 0, 0)),
    };
    NewLayerShellSettings {
        size: Some((cfg.osd.width, cfg.osd.height)),
        layer: Layer::Overlay,
        anchor,
        margin: Some(margin),
        // 0: beside the bar; -1: measured from the screen's edge, over it.
        exclusive_zone: Some(if cfg.osd.position == OsdPosition::Bar { 0 } else { -1 }),
        keyboard_interactivity: KeyboardInteractivity::None,
        events_transparent: true,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}
