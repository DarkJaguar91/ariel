//! The bar: its layer-shell surface, how widgets are arranged in it, and
//! the widgets themselves (`widgets/`). Other surfaces that grow widgets
//! (lock screen, desktop) get their own `widgets/` folder, not this one.

mod item;
pub mod spot;
pub mod widgets;

use crate::app::{App, Message};
use crate::config::{Config, Position};
use crate::theme;
use iced::alignment::Horizontal;
use iced::widget::{container, row};
use iced::{Alignment, Element, Length};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use widgets::Kind;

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
        // The default is on_demand, which takes keyboard focus when the bar
        // maps; the bar never needs the keyboard.
        keyboard_interactivity: KeyboardInteractivity::None,
        output_option: OutputOption::OutputName(output.to_owned()),
        namespace: Some(NAMESPACE.into()),
        ..Default::default()
    }
}

pub fn view<'a>(app: &'a App, output: &'a str) -> Element<'a, Message> {
    let cfg = &app.config;
    let section = |kinds: &[Kind]| {
        row(kinds
            .iter()
            .filter_map(|kind| widget(app, *kind, output))
            .map(|w| spot::spotted(w, output, Message::BarPressed).into()))
        .spacing(f32::from(cfg.bar.spacing))
        .align_y(Alignment::Center)
    };

    let mut right = section(&cfg.bar.right);
    if let Some(err) = &app.config_error {
        right = right.push(iced::widget::tooltip(
            theme::label("⚠ config", cfg).color(cfg.colors.urgent),
            container(theme::label(err.as_str(), cfg))
                .padding(8)
                .style(container::bordered_box),
            iced::widget::tooltip::Position::Bottom,
        ));
    }

    // Surfaces are transparent (so the OSD can have rounded corners); the
    // bar paints its own background.
    let bg = cfg.colors.background;
    container(
        row![
            container(section(&cfg.bar.left)).width(Length::Fill),
            section(&cfg.bar.center),
            container(right).width(Length::Fill).align_x(Horizontal::Right),
        ]
        .padding([0, cfg.bar.padding])
        .align_y(Alignment::Center)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(bg.into()),
        ..container::Style::default()
    })
    .into()
}

/// `None` when the widget has nothing to show, so it takes no space.
fn widget<'a>(app: &'a App, kind: Kind, output: &str) -> Option<Element<'a, Message>> {
    let cfg = &app.config;
    match kind {
        Kind::Workspaces => Some(app.workspaces.view(output, cfg).map(Message::Workspaces)),
        Kind::Clock => Some(app.clock.view(cfg).map(Message::Clock)),
        Kind::Battery => app.battery.view(cfg).map(|e| e.map(Message::Battery)),
        Kind::Sound => app.sound.view(cfg).map(|e| e.map(Message::Sound)),
        Kind::Network => app.network.view(cfg).map(|e| e.map(Message::Network)),
        Kind::Bluetooth => app.bluetooth.view(cfg).map(|e| e.map(Message::Bluetooth)),
        Kind::Performance => app.performance.view(cfg).map(|e| e.map(Message::Performance)),
        Kind::ControlCenter => Some(app.control_center_button.view(cfg).map(Message::ControlCenterButton)),
        Kind::Launcher => Some(app.launcher_button.view(cfg).map(Message::LauncherButton)),
        Kind::Notifications => app
            .notifications_widget
            .view(&app.notifications, cfg)
            .map(|e| e.map(Message::NotificationsWidget)),
        Kind::Media => app.media.view(cfg).map(|e| e.map(Message::Media)),
        Kind::Recording => app
            .recording
            .view(app.recorder.since(), cfg)
            .map(|e| e.map(Message::Recording)),
    }
}
