use crate::config::Config;
use crate::format;
use crate::services::sound::{self, Sink};
use crate::theme;
use iced::mouse::ScrollDelta;
use iced::widget::mouse_area;
use iced::{Element, Subscription};

/// Nerd Font Material Design volume glyphs: low, medium, high.
const LEVELS: &[&str] = &["\u{f057f}", "\u{f0580}", "\u{f057e}"];
const MUTED: &str = "\u{f0581}";

/// Touchpads scroll in pixels; this many make one volume step.
const PIXELS_PER_STEP: f32 = 30.0;

pub struct SoundWidget {
    sink: Option<Sink>,
    /// Unspent touchpad scroll, in pixels.
    scrolled: f32,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Option<Sink>),
    ToggleMute,
    Scroll(ScrollDelta),
}

impl SoundWidget {
    pub fn new() -> Self {
        Self { sink: None, scrolled: 0.0 }
    }

    pub fn sink(&self) -> Option<&Sink> {
        self.sink.as_ref()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(sound::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message, cfg: &Config) {
        match message {
            Message::Updated(sink) => self.sink = sink,
            Message::ToggleMute => sound::toggle_mute(),
            Message::Scroll(delta) => {
                let steps = match delta {
                    ScrollDelta::Lines { y, .. } => y.signum() as i32,
                    ScrollDelta::Pixels { y, .. } => {
                        self.scrolled += y;
                        let steps = (self.scrolled / PIXELS_PER_STEP).trunc();
                        self.scrolled -= steps * PIXELS_PER_STEP;
                        steps as i32
                    }
                };
                if steps != 0 {
                    sound::adjust_volume(steps * i32::from(cfg.sound.step), u32::from(cfg.sound.max));
                }
            }
        }
    }

    /// Click toggles mute; scroll changes the volume.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let sink = self.sink.as_ref()?;
        let icon = if sink.muted {
            MUTED
        } else {
            format::level_icon(LEVELS, f64::from(sink.volume))
        };
        let volume = sink.volume.to_string();
        let text = format::fill(
            &cfg.sound.format,
            &[("icon", icon), ("volume", &volume), ("device", &sink.description)],
        );
        let mut label = theme::label(text, cfg);
        if sink.muted {
            label = label.color(cfg.colors.muted);
        }
        Some(
            mouse_area(label)
                .on_press(Message::ToggleMute)
                .on_scroll(Message::Scroll)
                .into(),
        )
    }
}
