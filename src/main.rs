mod app;
mod backdrop;
mod bar;
mod config;
mod control_center;
mod format;
mod idle;
mod ipc;
mod launcher;
mod lock;
mod osd;
mod services;
mod theme;
mod wallpaper;
mod widgets;

use app::App;
use iced::Pixels;
use iced_layershell::daemon;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("msg") => return ipc::client(&args[1..]),
        Some("lock") => return lock::run(),
        _ => {}
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), iced_layershell::Error> {
    let (config, error) = match config::load() {
        Ok(cfg) => (cfg, None),
        Err(e) => {
            eprintln!("ariel: using default config: {e}");
            (config::Config::default(), Some(e))
        }
    };
    let settings = Settings {
        default_font: config.font(),
        default_text_size: Pixels(config.font.size),
        // Start with no surfaces; the app opens one bar per output as umbriel
        // reports them, and follows hotplug from there.
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..Default::default()
        },
        ..Default::default()
    };

    daemon(
        move || App::new(config.clone(), error.clone()),
        App::namespace,
        App::update,
        App::view,
    )
    .theme(App::theme)
    .style(App::style)
    .subscription(App::subscription)
    .settings(settings)
    .run()
}
