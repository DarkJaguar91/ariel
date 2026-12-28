//! Full-screen, invisible click catcher placed just under a popup (control
//! center, launcher) so that any click outside the popup closes it, on the
//! bar, the desktop or over fullscreen apps alike. Created right before the
//! popup on the overlay layer so it stacks below it. Measured cost while
//! open: about 0.3 MB.

use iced::widget::{Space, mouse_area};
use iced::{Element, Length};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};

pub fn surface(output: Option<&str>, namespace: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        layer: Layer::Overlay,
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        margin: Some((0, 0, 0, 0)),
        // -1: cover everything, bars included.
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::None,
        events_transparent: false,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(namespace.into()),
    }
}

/// Sends `dismiss` on any mouse button.
pub fn view<'a, M: Clone + 'a>(dismiss: M) -> Element<'a, M> {
    mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(dismiss.clone())
        .on_right_press(dismiss.clone())
        .on_middle_press(dismiss)
        .into()
}
