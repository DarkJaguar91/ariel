use crate::config::Config;
use crate::theme::{self, Pill};
use iced::Element;
use iced::widget::button;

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
        button(theme::label(ICON, cfg))
            .padding([2, 8])
            .style(theme::pill(cfg, Pill::Empty))
            .on_press(Message::Toggle)
            .into()
    }
}
