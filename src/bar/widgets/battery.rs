use crate::config::Config;
use crate::format;
use crate::services::battery::{self, Battery, State};
use crate::theme;
use iced::widget::mouse_area;
use iced::{Element, Subscription};

/// Nerd Font Material Design battery glyphs, 10% to 100%.
const LEVELS: &[&str] = &[
    "\u{f007a}",
    "\u{f007b}",
    "\u{f007c}",
    "\u{f007d}",
    "\u{f007e}",
    "\u{f007f}",
    "\u{f0080}",
    "\u{f0081}",
    "\u{f0082}",
    "\u{f0079}",
];
const CHARGING: &str = "\u{f0084}";
const PLUGGED: &str = "\u{f06a5}";

pub struct BatteryWidget {
    battery: Option<Battery>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Option<Battery>),
    /// Clicked; the app opens the control center's battery tab.
    Clicked,
}

impl BatteryWidget {
    pub fn new() -> Self {
        Self { battery: None }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(battery::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Updated(b) => self.battery = b,
            Message::Clicked => {}
        }
    }

    /// Hidden on machines without a battery.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let b = self.battery.as_ref()?;
        let icon = match b.state {
            State::Charging => CHARGING,
            State::Full | State::NotCharging => PLUGGED,
            _ => format::level_icon(LEVELS, b.percent),
        };
        let percent = format!("{:.0}", b.percent);
        let time = duration(b.seconds_left);
        let text = format::fill(
            &cfg.battery.format,
            &[("icon", icon), ("percent", &percent), ("time", &time)],
        );
        let low = b.state == State::Discharging && b.percent <= f64::from(cfg.battery.warning);
        let mut label = theme::label(text, cfg);
        if low {
            label = label.color(cfg.colors.urgent);
        }
        Some(mouse_area(label).on_press(Message::Clicked).into())
    }
}

/// "1h 05m", "12m", or "" when unknown.
fn duration(seconds: i64) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let minutes = seconds / 60;
    match minutes / 60 {
        0 => format!("{minutes}m"),
        h => format!("{h}h {:02}m", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn duration() {
        assert_eq!(super::duration(0), "");
        assert_eq!(super::duration(59), "0m");
        assert_eq!(super::duration(12 * 60), "12m");
        assert_eq!(super::duration(3900), "1h 05m");
    }
}
