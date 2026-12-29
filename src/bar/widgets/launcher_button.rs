use crate::bar::item::item;
use crate::config::Config;
use crate::theme;
use iced::Element;

/// Nerd Font "apps" glyph.
const ICON: &str = "\u{f003b}";

/// Bar button that opens the app launcher (`crate::launcher`).
#[derive(Default)]
pub struct LauncherButton;

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
}

impl LauncherButton {
    pub fn view(&self, cfg: &Config) -> Element<'_, Message> {
        item(theme::label(ICON, cfg), Message::Toggle, cfg).into()
    }
}
