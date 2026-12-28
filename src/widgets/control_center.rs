use crate::config::Config;
use crate::theme::{self, Pill};
use iced::Element;
use iced::widget::button;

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
        button(theme::label(ICON, cfg))
            .padding([2, 8])
            .style(theme::pill(cfg, Pill::Empty))
            .on_press(Message::Toggle)
            .into()
    }
}
