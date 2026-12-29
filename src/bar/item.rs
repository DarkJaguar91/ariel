//! What every clickable bar widget sits in, so they all look and feel
//! clickable: a highlight on hover, and the bar's full height to aim at.

use crate::config::Config;
use crate::theme;
use iced::widget::{Button, button, container};
use iced::{Element, Length};

pub fn item<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    press: Message,
    cfg: &Config,
) -> Button<'a, Message> {
    button(container(content).center_y(Length::Fill))
        .padding([0, 7])
        .height(Length::Fill)
        .style(theme::bar_item(cfg))
        .on_press(press)
}
