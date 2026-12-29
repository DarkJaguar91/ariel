mod app;
mod backdrop;
mod bar;
mod capture;
mod clipboard;
mod config;
mod control_center;
mod fit;
mod format;
mod grow;
mod idle;
mod ipc;
mod launcher;
mod lock;
mod notifications;
mod osd;
mod palette;
mod panel;
mod pick;
mod services;
mod theme;
mod wallpaper;

use app::App;
use iced::Pixels;
use iced_layershell::daemon;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

fn main() -> std::process::ExitCode {
    prepare_graphics();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("msg") => return ipc::client(&args[1..]),
        Some("lock") => return lock::run(&args[1..]),
        Some("__cache") => return wallpaper::cache_job(&args[1..]),
        Some("__thumbnail") => return services::thumbnail::child_main(&args[1..]),
        Some("__activation-token") => return services::umbriel::token_child_main(&args[1..]),
        Some("__screenshot") => return capture::screenshot::child_main(&args[1..]),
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

/// Have Mesa offer the ordinary 8-bit format first on Vulkan.
///
/// iced takes the first one, which was a 10-bit colour format with 2 bits
/// of alpha: every see-through part of the shell was rounded to thirds, so
/// the bar was solid and fades jumped.
fn prepare_graphics() {
    let set = |name: &str, value: &str| {
        if std::env::var_os(name).is_none() {
            // SAFETY: called first thing in `main`, with no other threads.
            unsafe { std::env::set_var(name, value) };
        }
    };
    set("vk_wsi_force_bgra8_unorm_first", "true");
    // Otherwise Mesa announces the line above for every surface.
    set("MESA_DEBUG", "silent");
}

/// Async workers for iced's tokio runtime. Its default is one per CPU (32 on
/// this laptop), but the shell's async work is a few sockets, D-Bus
/// connections and timers; heavy or blocking work goes to
/// `spawn_blocking` threads, which come and go.
const WORKER_THREADS: &str = "2";

fn run() -> Result<(), iced_layershell::Error> {
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        // SAFETY: still single-threaded here; nothing else reads the
        // environment concurrently. tokio reads this when iced builds the
        // runtime.
        unsafe { std::env::set_var("TOKIO_WORKER_THREADS", WORKER_THREADS) };
    }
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
