//! The top bar: its layer-shell surface and how widgets are arranged in it.

use crate::app::{App, Message};
use iced::alignment::Horizontal;
use iced::widget::{container, row};
use iced::{Alignment, Element, Length};
use iced_layershell::reexport::{Anchor, Layer, NewLayerShellSettings, OutputOption};

pub const HEIGHT: u32 = 32;
pub const NAMESPACE: &str = "ariel-bar";

/// Layer-shell settings for a bar pinned to `output`.
pub fn surface(output: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, HEIGHT)),
        layer: Layer::Top,
        anchor: Anchor::Top | Anchor::Left | Anchor::Right,
        exclusive_zone: Some(HEIGHT as i32),
        output_option: OutputOption::OutputName(output.to_owned()),
        namespace: Some(NAMESPACE.into()),
        ..Default::default()
    }
}

pub fn view<'a>(app: &'a App, output: &'a str) -> Element<'a, Message> {
    let left = app.workspaces.view(output).map(Message::Workspaces);
    let center = app.clock.view().map(Message::Clock);
    let right: Element<_> = row![].into();

    row![
        container(left).width(Length::Fill),
        center,
        container(right).width(Length::Fill).align_x(Horizontal::Right),
    ]
    .padding([0, 8])
    .align_y(Alignment::Center)
    .height(Length::Fill)
    .into()
}
