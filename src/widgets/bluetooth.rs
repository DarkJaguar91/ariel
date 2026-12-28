use crate::config::Config;
use crate::format;
use crate::services::bluetooth::{self, Bluetooth};
use crate::theme;
use iced::widget::mouse_area;
use iced::{Element, Subscription, Task};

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
    TogglePower,
    Toggled(Result<(), String>),
}

impl BluetoothWidget {
    pub fn new() -> Self {
        Self { state: None }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(bluetooth::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Updated(state) => self.state = state,
            Message::TogglePower => {
                if let Some(bt) = &self.state {
                    return Task::perform(
                        bluetooth::set_powered(bt.adapter.clone(), !bt.powered),
                        Message::Toggled,
                    );
                }
            }
            Message::Toggled(Err(e)) => eprintln!("ariel: bluetooth power toggle failed: {e}"),
            Message::Toggled(Ok(())) => {}
        }
        Task::none()
    }

    /// Hidden without an adapter. Click toggles the adapter's power.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let bt = self.state.as_ref()?;
        let icon = match (bt.powered, bt.connected.is_empty()) {
            (false, _) => OFF,
            (true, true) => ON,
            (true, false) => CONNECTED,
        };
        let devices = bt
            .connected
            .iter()
            .map(|d| match d.battery {
                Some(b) => format!("{} {b}%", d.name),
                None => d.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let count = if bt.connected.is_empty() { String::new() } else { bt.connected.len().to_string() };
        let text = format::fill(
            &cfg.bluetooth.format,
            &[("icon", icon), ("devices", &devices), ("count", &count)],
        );
        let mut label = theme::label(text, cfg);
        if !bt.powered {
            label = label.color(cfg.colors.muted);
        }
        Some(mouse_area(label).on_press(Message::TogglePower).into())
    }
}
