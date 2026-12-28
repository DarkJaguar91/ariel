//! Screenshot review: umbriel captures (and, for regions, lets you drag
//! the area on a frozen screen), pipes the PNG to `ariel __screenshot`,
//! and the shell shows it full screen with a bar at the bottom. Save
//! (Enter) copies it to `screenshot.path`, Copy (c or Ctrl+C) puts it on
//! the clipboard, Esc discards it. The bar has room for editing tools.
//!
//! The child decodes the PNG and cuts it into ≤1024 px tiles (iced's atlas
//! can't draw a large image in one piece, and decoding in the shell would
//! leave its memory behind), so the shell only ever loads small files.

use super::{Mode, cache_dir, shell_quote};
use crate::app;
use crate::config::{Config, timestamped_path};
use crate::osd;
use crate::services::umbriel;
use crate::theme::{self, Pill};
use crate::wallpaper::tiled;
use crate::wallpaper::tiles::{self, Prepared};
use iced::keyboard::{self, key};
use iced::widget::{Space, button, column, container, responsive, row};
use iced::window::{self, Id};
use iced::{Alignment, Background, Border, Color, Element, Event, Length, Shadow, Subscription, Task, Vector};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use serde_json::json;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

pub const NAMESPACE: &str = "ariel-screenshot";
const BAR_HEIGHT: f32 = 56.0;
const MARGIN: f32 = 32.0;
const PNG: &str = "shot.png";

const COPY_ICON: &str = "\u{f018f}";
const SAVE_ICON: &str = "\u{f0193}";
const CAMERA_ICON: &str = "\u{f0100}";
const ERROR_ICON: &str = "\u{f0026}";

struct Shot {
    dir: PathBuf,
    size: (u32, u32),
    tiles: Prepared,
}

impl Shot {
    fn png(&self) -> PathBuf {
        self.dir.join(PNG)
    }
}

#[derive(Default)]
pub struct Screenshot {
    window: Option<Id>,
    shot: Option<Shot>,
    /// Saving or copying; keys and buttons wait for it.
    busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Save,
    Copy,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// umbriel's answer to the capture request.
    Requested(Result<(), String>),
    Do(Action),
    Discard,
    Done(Action, Result<(), String>),
}

impl Screenshot {
    pub fn window(&self) -> Option<Id> {
        self.window
    }

    /// Ask umbriel for a capture, piped to `ariel __screenshot`.
    pub fn take(&mut self, mode: Mode, output: Option<&str>) -> Task<app::Message> {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return failed(&format!("screenshot: {e}")),
        };
        let dir = shots_dir().join(chrono::Local::now().format("%Y%m%d-%H%M%S%.3f").to_string());
        let pipe = format!(
            "{} __screenshot {} {}",
            shell_quote(&exe.to_string_lossy()),
            shell_quote(&dir.to_string_lossy()),
            shell_quote(&crate::ipc::socket_path().to_string_lossy()),
        );
        let mut request = match mode {
            Mode::Window => json!({"cmd": "action", "action": "screenshot-window", "pipe": pipe}),
            Mode::Region => json!({"cmd": "action", "action": "screenshot-region", "pipe": pipe}),
            Mode::Screen => json!({"cmd": "action", "action": "screenshot-output", "pipe": pipe}),
        };
        if let (Mode::Screen, Some(output)) = (mode, output) {
            request["output"] = json!(output);
        }
        Task::perform(umbriel::request(request), |r| {
            app::Message::Screenshot(Message::Requested(r.map(drop)))
        })
    }

    /// The child has the capture in `dir`: show it.
    pub fn ready(&mut self, dir: PathBuf, output: Option<&str>) -> Task<app::Message> {
        // The path comes over the command socket, and the shot's directory
        // is deleted afterwards: never take one that isn't ours.
        if !is_shot_dir(&dir) {
            return failed(&format!(
                "screenshot: {} isn't in {}",
                dir.display(),
                shots_dir().display()
            ));
        }
        let size = match image::image_dimensions(dir.join(PNG)) {
            Ok(size) => size,
            Err(e) => return failed(&format!("screenshot: {}: {e}", dir.display())),
        };
        let tiles = tiles::screenshot_tiles(&dir, size.0, size.1);
        // The one shown before, and any left behind by a crash.
        if let Ok(entries) = std::fs::read_dir(shots_dir()) {
            for entry in entries.flatten().filter(|e| e.path() != dir) {
                remove(&entry.path());
            }
        }
        self.shot = Some(Shot { dir, size, tiles });
        self.busy = false;
        if self.window.is_some() {
            return Task::none();
        }
        let id = Id::unique();
        self.window = Some(id);
        Task::done(app::Message::NewLayerShell {
            settings: surface(output),
            id,
        })
    }

    pub fn closed(&mut self, id: Id) {
        if self.window == Some(id) {
            self.window = None;
            self.forget();
        }
    }

    fn close(&mut self) -> Task<app::Message> {
        self.forget();
        self.window.take().map_or_else(Task::none, window::close)
    }

    fn forget(&mut self) {
        if let Some(shot) = self.shot.take() {
            remove(&shot.dir);
        }
        self.busy = false;
    }

    pub fn subscription(&self) -> Subscription<Message> {
        if self.window.is_none() {
            return Subscription::none();
        }
        iced::event::listen_with(|event, _, _| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => match key.as_ref() {
                keyboard::Key::Named(key::Named::Escape) => Some(Message::Discard),
                keyboard::Key::Named(key::Named::Enter) => Some(Message::Do(Action::Save)),
                // c, with or without Ctrl.
                keyboard::Key::Character(c) if c.eq_ignore_ascii_case("c") => Some(Message::Do(Action::Copy)),
                _ => None,
            },
            _ => None,
        })
    }

    pub fn update(&mut self, message: Message, cfg: &Config) -> Task<app::Message> {
        match message {
            Message::Requested(Ok(())) => Task::none(),
            // e.g. another capture is still being selected.
            Message::Requested(Err(e)) => failed(&format!("screenshot: {e}")),
            Message::Do(action) => {
                let Some(shot) = &self.shot else { return Task::none() };
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                let png = shot.png();
                let pattern = cfg.screenshot.path.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || match action {
                            Action::Save => save(&png, &pattern),
                            Action::Copy => copy(&png),
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    move |r| app::Message::Screenshot(Message::Done(action, r)),
                )
            }
            Message::Discard => self.close(),
            Message::Done(action, Ok(())) => {
                let text = match action {
                    Action::Save => "Screenshot saved",
                    Action::Copy => "Screenshot copied",
                };
                Task::batch([self.close(), notice(CAMERA_ICON, text)])
            }
            // Keep the shot up, so the other button can still be used.
            Message::Done(action, Err(e)) => {
                self.busy = false;
                eprintln!("ariel: screenshot: {action:?}: {e}");
                notice(
                    ERROR_ICON,
                    match action {
                        Action::Save => "Couldn't save the screenshot",
                        Action::Copy => "Couldn't copy the screenshot",
                    },
                )
            }
        }
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, Message> {
        let Some(shot) = &self.shot else {
            return Space::new().into();
        };
        let (w, h) = (shot.size.0 as f32, shot.size.1 as f32);
        let border = cfg.colors.surface;
        let picture = responsive(move |space| {
            // Fit the space, never larger than one pixel per logical pixel.
            let fit = ((space.width - 2.0 * MARGIN) / w)
                .min((space.height - 2.0 * MARGIN) / h)
                .clamp(0.01, 1.0);
            let framed = container(tiled(&shot.tiles))
                .width(w * fit)
                .height(h * fit)
                .style(move |_| container::Style {
                    border: Border::default().color(border).width(1),
                    shadow: Shadow {
                        color: Color::from_rgba(0.0, 0.0, 0.0, 0.6),
                        offset: Vector::new(0.0, 8.0),
                        blur_radius: 32.0,
                    },
                    ..container::Style::default()
                });
            container(framed).center(Length::Fill).into()
        });

        let action = |icon: &'static str, name: &'static str, key: &'static str, message: Message, pill: Pill| {
            let content = row![
                theme::label(icon, cfg),
                theme::label(name, cfg),
                theme::label(key, cfg)
                    .color(cfg.colors.muted)
                    .size(cfg.font.size * 0.85),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let b = button(content).padding([8, 14]).style(theme::pill(cfg, pill));
            if self.busy { b } else { b.on_press(message) }
        };
        let info = theme::label(format!("{} × {}", shot.size.0, shot.size.1), cfg).color(cfg.colors.muted);
        let bar = container(
            row![
                info,
                Space::new().width(Length::Fill),
                theme::label("Esc  discard", cfg).color(cfg.colors.muted),
                action(COPY_ICON, "Copy", "C", Message::Do(Action::Copy), Pill::Empty),
                action(SAVE_ICON, "Save", "Enter", Message::Do(Action::Save), Pill::Focused),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        )
        .padding([0, 20])
        .height(BAR_HEIGHT)
        .center_y(BAR_HEIGHT)
        .width(Length::Fill)
        .style(theme::panel(cfg));

        let shade = Color::from_rgba(0.0, 0.0, 0.0, 0.85);
        container(column![picture, bar])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style::default().background(Background::Color(shade)))
            .into()
    }
}

/// `ariel __screenshot <dir> <socket>`: run by umbriel with the PNG on
/// stdin. Stores it, cuts the display tiles, and tells the shell.
pub fn child_main(args: &[String]) -> ExitCode {
    let result = (|| {
        let [dir, socket] = args else {
            return Err("usage: ariel __screenshot <dir> <socket>".to_owned());
        };
        let dir = Path::new(dir);
        let mut png = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut png).map_err(|e| e.to_string())?;
        if png.is_empty() {
            return Err("no image on stdin".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(PNG);
        std::fs::write(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
        tiles::cut_screenshot(&path, dir)?;
        crate::ipc::send_to(Path::new(socket), &format!("screenshot-ready {}", dir.display()))
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel __screenshot: {e}");
            ExitCode::FAILURE
        }
    }
}

fn shots_dir() -> PathBuf {
    cache_dir().join("screenshots")
}

/// A directory directly inside [`shots_dir`]. `Path::starts_with` alone
/// isn't enough: it compares components without resolving them, so
/// `screenshots/../..` would pass.
fn is_shot_dir(dir: &Path) -> bool {
    dir.parent() == Some(shots_dir().as_path()) && matches!(dir.components().next_back(), Some(Component::Normal(_)))
}

fn remove(dir: &Path) {
    // Only ever our own directories.
    if is_shot_dir(dir) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn save(png: &Path, pattern: &str) -> Result<(), String> {
    let dest = timestamped_path(pattern);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::copy(png, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(())
}

/// wl-copy keeps serving the clipboard after we return (it forks).
fn copy(png: &Path) -> Result<(), String> {
    let file = std::fs::File::open(png).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(file)
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("wl-copy: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("wl-copy: {status}"))
    }
}

fn notice(icon: &'static str, text: &'static str) -> Task<app::Message> {
    Task::done(app::Message::Notice(osd::Content::Notice { icon, text }))
}

fn failed(error: &str) -> Task<app::Message> {
    eprintln!("ariel: {error}");
    notice(ERROR_ICON, "Screenshot failed")
}

fn surface(output: Option<&str>) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        layer: Layer::Overlay,
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        margin: Some((0, 0, 0, 0)),
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        events_transparent: false,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_shot_dirs() {
        let base = shots_dir();
        assert!(is_shot_dir(&base.join("20260101-120000.000")));
        assert!(!is_shot_dir(&base));
        assert!(!is_shot_dir(&base.join("..")));
        assert!(!is_shot_dir(&base.join("../../..")));
        assert!(!is_shot_dir(&base.join("a/b")));
        assert!(!is_shot_dir(Path::new("/home")));
    }
}
