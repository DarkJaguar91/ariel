use crate::bar::item::item;
use crate::config::Config;
use crate::format;
use crate::services::sound::{self, Audio, Device, Target};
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
    audio: Option<Audio>,
    /// Unspent touchpad scroll, in pixels.
    scrolled: f32,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Option<Audio>),
    ToggleMute,
    Scroll(ScrollDelta),
    /// Clicked; the app opens the control center's sound tab.
    OpenTab,
}

impl SoundWidget {
    pub fn new() -> Self {
        Self {
            audio: None,
            scrolled: 0.0,
        }
    }

    pub fn audio(&self) -> Option<&Audio> {
        self.audio.as_ref()
    }

    /// The default output.
    pub fn output(&self) -> Option<&Device> {
        self.audio.as_ref()?.output()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(sound::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message, cfg: &Config) {
        match message {
            Message::Updated(audio) => self.audio = audio,
            Message::ToggleMute => sound::toggle_mute(Target::DefaultOutput),
            Message::OpenTab => {}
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

    /// Click opens the sound tab, middle-click toggles mute, scroll changes
    /// the volume.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let sink = self.output()?;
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
            mouse_area(item(label, Message::OpenTab, cfg))
                .on_middle_press(Message::ToggleMute)
                .on_scroll(Message::Scroll)
                .into(),
        )
    }
}
