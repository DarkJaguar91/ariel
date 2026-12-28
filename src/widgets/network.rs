use crate::config::Config;
use crate::format;
use crate::services::network::{self, Network, Status};
use crate::theme;
use iced::widget::mouse_area;
use iced::{Element, Subscription};

/// Nerd Font Material Design wifi glyphs, weakest to strongest.
const WIFI: &[&str] = &["\u{f092f}", "\u{f091f}", "\u{f0922}", "\u{f0925}", "\u{f0928}"];
const WIFI_OFF: &str = "\u{f05aa}";
const WIRED: &str = "\u{f0200}";
const OTHER: &str = "\u{f0318}";
const CONNECTING: &str = "\u{f0928}";

pub struct NetworkWidget {
    network: Option<Status>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Option<Status>),
    /// Clicked; the app opens the control center's Wi-Fi tab.
    Clicked,
}

impl NetworkWidget {
    pub fn new() -> Self {
        Self { network: None }
    }

    pub fn status(&self) -> Option<&Status> {
        self.network.as_ref()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(network::events).map(Message::Updated)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Updated(n) => self.network = n,
            Message::Clicked => {}
        }
    }

    /// Hidden when NetworkManager isn't running.
    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let status = self.network.as_ref()?;
        let net = &status.connection;
        let (icon, name, strength) = match net {
            Network::Disconnected if status.wifi_enabled => (WIFI[0], "", 0),
            Network::Disconnected => (WIFI_OFF, "", 0),
            Network::Connecting => (CONNECTING, "…", 0),
            Network::Wifi { ssid, strength } => {
                (format::level_icon(WIFI, f64::from(*strength)), ssid.as_str(), *strength)
            }
            Network::Wired { name } => (WIRED, name.as_str(), 100),
            Network::Other { name } => (OTHER, name.as_str(), 100),
        };
        let strength = strength.to_string();
        let text = format::fill(
            &cfg.network.format,
            &[("icon", icon), ("name", name), ("strength", &strength)],
        );
        let mut label = theme::label(text, cfg);
        if matches!(net, Network::Disconnected | Network::Connecting) {
            label = label.color(cfg.colors.muted);
        }
        Some(mouse_area(label).on_press(Message::Clicked).into())
    }
}
