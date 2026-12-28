use crate::config::Config;
use crate::theme::{self, Pill};
use iced::widget::{button, row};
use iced::{Alignment, Element, Subscription, time};
use std::time::{Duration, Instant};

/// Nerd Font "record" glyph.
const ICON: &str = "\u{f044a}";

/// Shows while a recording runs (`crate::capture::recording`): a red dot
/// and how long it's been going. Click to stop. Hidden otherwise.
#[derive(Default)]
pub struct RecordingWidget;

#[derive(Debug, Clone)]
pub enum Message {
    Stop,
    /// Once a second while recording, to move the timer on.
    Tick,
}

impl RecordingWidget {
    pub fn view(&self, since: Option<Instant>, cfg: &Config) -> Option<Element<'_, Message>> {
        let secs = since?.elapsed().as_secs();
        let time = if secs >= 3600 {
            format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
        } else {
            format!("{}:{:02}", secs / 60, secs % 60)
        };
        let content = row![
            theme::label(ICON, cfg).color(cfg.colors.urgent),
            theme::label(time, cfg)
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        Some(
            button(content)
                .padding([2, 8])
                .style(theme::pill(cfg, Pill::Empty))
                .on_press(Message::Stop)
                .into(),
        )
    }

    pub fn subscription(&self, recording: bool) -> Subscription<Message> {
        if recording {
            time::every(Duration::from_secs(1)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        }
    }
}
