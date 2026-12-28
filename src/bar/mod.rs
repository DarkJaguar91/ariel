//! The bar: its layer-shell surface and how widgets are arranged in it.

use crate::app::{App, Message};
use crate::config::{Config, Position};
use crate::theme;
use crate::widgets::Kind;
use iced::alignment::Horizontal;
use iced::widget::{container, row};
use iced::{Alignment, Element, Length};
use iced_layershell::reexport::{Anchor, Layer, NewLayerShellSettings, OutputOption};

pub const NAMESPACE: &str = "ariel-bar";

pub fn anchor(position: Position) -> Anchor {
    let edge = match position {
        Position::Top => Anchor::Top,
        Position::Bottom => Anchor::Bottom,
    };
    edge | Anchor::Left | Anchor::Right
}

/// Layer-shell settings for a bar pinned to `output`.
pub fn surface(output: &str, cfg: &Config) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, cfg.bar.height)),
        layer: Layer::Top,
        anchor: anchor(cfg.bar.position),
        exclusive_zone: Some(cfg.bar.height as i32),
        output_option: OutputOption::OutputName(output.to_owned()),
        namespace: Some(NAMESPACE.into()),
        ..Default::default()
    }
}

pub fn view<'a>(app: &'a App, output: &'a str) -> Element<'a, Message> {
    let cfg = &app.config;
    let section = |kinds: &[Kind]| {
        row(kinds.iter().map(|kind| widget(app, *kind, output)))
            .spacing(f32::from(cfg.bar.spacing))
            .align_y(Alignment::Center)
    };

    let mut right = section(&cfg.bar.right);
    if let Some(err) = &app.config_error {
        right = right.push(
            iced::widget::tooltip(
                theme::label("⚠ config", cfg).color(cfg.colors.urgent),
                container(theme::label(err.as_str(), cfg))
                    .padding(8)
                    .style(container::bordered_box),
                iced::widget::tooltip::Position::Bottom,
            ),
        );
    }

    row![
        container(section(&cfg.bar.left)).width(Length::Fill),
        section(&cfg.bar.center),
        container(right).width(Length::Fill).align_x(Horizontal::Right),
    ]
    .padding([0, cfg.bar.padding])
    .align_y(Alignment::Center)
    .height(Length::Fill)
    .into()
}

fn widget<'a>(app: &'a App, kind: Kind, output: &str) -> Element<'a, Message> {
    let cfg = &app.config;
    match kind {
        Kind::Workspaces => app.workspaces.view(output, cfg).map(Message::Workspaces),
        Kind::Clock => app.clock.view(cfg).map(Message::Clock),
    }
}
