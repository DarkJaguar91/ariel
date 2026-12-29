use crate::config::Config;
use crate::theme;
use chrono::{DateTime, Local};
use iced::widget::mouse_area;
use iced::{Element, Subscription, time};
use std::fmt::Write;
use std::time::Duration;

pub struct Clock {
    now: DateTime<Local>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    /// The app opens the control center's calendar tab.
    Clicked,
}

impl Clock {
    pub fn new() -> Self {
        Self { now: Local::now() }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        time::every(Duration::from_secs(1)).map(|_| Message::Tick)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Tick => self.now = Local::now(),
            Message::Clicked => {}
        }
    }

    pub fn view(&self, cfg: &Config) -> Element<'_, Message> {
        // An invalid strftime string makes `to_string` panic; write it
        // fallibly so a config typo shows an error instead.
        let mut out = String::new();
        if write!(out, "{}", self.now.format(&cfg.clock.format)).is_err() {
            out = format!("bad clock format: {}", cfg.clock.format);
        }
        mouse_area(theme::label(out, cfg)).on_press(Message::Clicked).into()
    }
}
