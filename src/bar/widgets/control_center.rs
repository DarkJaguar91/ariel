use crate::bar::item::item;
use crate::config::Config;
use crate::theme;
use iced::Element;

/// Nerd Font "tune" glyph.
const ICON: &str = "\u{f062e}";

/// Bar button that opens the control center. The panel itself lives in
/// `crate::control_center`; this only asks for it.
#[derive(Default)]
pub struct ControlCenterButton;

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
}

impl ControlCenterButton {
    pub fn view(&self, cfg: &Config) -> Element<'_, Message> {
        item(theme::label(ICON, cfg), Message::Toggle, cfg).into()
    }
}
