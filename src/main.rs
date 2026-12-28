mod app;
mod bar;
mod services;
mod widgets;

use app::App;
use iced_layershell::daemon;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

fn main() -> Result<(), iced_layershell::Error> {
    // Start with no surfaces; the app opens one bar per output as umbriel
    // reports them, and follows hotplug from there.
    daemon(App::new, App::namespace, App::update, App::view)
        .style(App::style)
        .subscription(App::subscription)
        .settings(Settings {
            layer_settings: LayerShellSettings {
                start_mode: StartMode::Background,
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}
