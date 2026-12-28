use chrono::{DateTime, Local};
use iced::widget::text;
use iced::{Element, Subscription, time};
use std::time::Duration;

const FORMAT: &str = "%a %b %-d  %H:%M";

pub struct Clock {
    now: DateTime<Local>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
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
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        text(self.now.format(FORMAT).to_string()).size(14).into()
    }
}
