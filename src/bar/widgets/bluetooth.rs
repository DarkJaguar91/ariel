use crate::config::Config;
use crate::format;
use crate::services::bluetooth::{self, Bluetooth};
use crate::theme;
use iced::widget::mouse_area;
use iced::{Element, Subscription};

/// Nerd Font Material Design bluetooth glyphs.
const ON: &str = "\u{f00af}";
const CONNECTED: &str = "\u{f00b1}";
const OFF: &str = "\u{f00b2}";

pub struct BluetoothWidget {
    state: Option<Bluetooth>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Option<Bluetooth>),
    /// Clicked; the app opens the control center's Bluetooth page.
    Clicked,
}

impl BluetoothWidget {
    pub fn new() -> Self {
        Self { state: None }
    }

    pub fn state(&self) -> Option<&Bluetooth> {
        self.state.as_ref()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(bluetooth::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Updated(state) => self.state = state,
            Message::Clicked => {}
        }
    }

    /// Hidden without an adapter. Click opens the Bluetooth page.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let bt = self.state.as_ref()?;
        let connected = bt.connected();
        let icon = match (bt.powered, connected.is_empty()) {
            (false, _) => OFF,
            (true, true) => ON,
            (true, false) => CONNECTED,
        };
        let devices = connected
            .iter()
            .map(|d| match d.battery {
                Some(b) => format!("{} {b}%", d.name),
                None => d.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let count = if connected.is_empty() {
            String::new()
        } else {
            connected.len().to_string()
        };
        let text = format::fill(
            &cfg.bluetooth.format,
            &[("icon", icon), ("devices", &devices), ("count", &count)],
        );
        let mut label = theme::label(text, cfg);
        if !bt.powered {
            label = label.color(cfg.colors.muted);
        }
        Some(mouse_area(label).on_press(Message::Clicked).into())
    }
}
