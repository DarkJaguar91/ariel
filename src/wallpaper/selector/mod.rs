//! Wallpaper selector: a full-screen overlay on the focused output. Every
//! picture and video in the configured directories becomes a card, fanned
//! out along the bottom of the screen like a hand of cards; the middle one
//! is selected and shown full screen behind the hand, the way it would look
//! (windows and bars are covered). Left/right arrows or the scroll wheel
//! turn the hand like a carousel (it wraps), clicking a card brings it to
//! the middle, and Enter or clicking the middle card applies it. Esc
//! leaves everything as it was.
//!
//! On the way in the preview fades over the windows while the hand rises
//! from the bottom; on the way out the hand sinks and the preview fades
//! away. A playing video can't fade, so a still of its current frame takes
//! its place first.
//!
//! Thumbnails are made one at a time in the background, nearest the
//! selection first, and cached, so later opens are instant. The
//! full-screen preview is the picture scaled to the output with the
//! configured fit, made once the selection rests for a moment; until it's
//! ready the card's thumbnail stands in. Both are made by a child process
//! (`tiles::thumbnail_in_child`), which keeps decoding out of the shell's
//! memory.
//!
//! Like the launcher, the surface only exists while open, and it takes the
//! keyboard exclusively. Nothing is kept once it closes; each open scans
//! the directories again (a few ms), so new files show up.

mod fan;

use super::fade::{Fade, Picture};
use super::tiles::Prepared;
use super::video::{self, Video};
use super::{Handoff, Kind, kind, tiles};
use crate::app;
use crate::config::expand_home;
use crate::config::{Config, WallpaperFit};
use iced::keyboard::{self, key};
use iced::widget::{column, container, image, stack};
use iced::window;
use iced::{Color, Element, Event, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const NAMESPACE: &str = "ariel-wallpaper-selector";
const BACKGROUND_NAMESPACE: &str = "ariel-wallpaper-selector-background";
/// How long the selection must rest before the full preview is made.
const PREVIEW_DELAY: Duration = Duration::from_millis(140);
/// Between one card's picture and the next.
const FADE: Duration = Duration::from_millis(120);
/// The preview appearing over the windows, and going away.
const REVEAL: Duration = Duration::from_millis(340);
/// If something doesn't report back, leave anyway: after applying (the
/// wallpaper has to load), and otherwise.
const LEAVE_TIMEOUT: Duration = Duration::from_secs(9);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
enum Thumb {
    Pending,
    Ready(image::Handle),
    Failed,
}

#[derive(Debug, Clone)]
struct Entry {
    path: PathBuf,
    video: bool,
    thumb: Thumb,
}

#[derive(Default)]
pub struct Selector {
    /// The cards, on the overlay layer, with a transparent background.
    window: Option<window::Id>,
    /// The still preview, on the top layer: above windows, below the
    /// cards. A video's mpvpaper goes on the top layer too, created after
    /// it and so stacked above it. Whatever the video shows while it
    /// starts, what's behind it is this, never the windows.
    background: Option<window::Id>,
    output: Option<String>,
    entries: Vec<Entry>,
    selected: usize,
    /// The output's size in pixels.
    size: (u32, u32),
    /// Card thumbnails' size in pixels: the output's shape.
    thumb_size: (u32, u32),
    /// A thumbnail is being made (one at a time).
    working: bool,
    /// Full-screen preview, and the file it shows.
    preview: Option<(PathBuf, Prepared)>,
    /// The selected video, playing.
    video: Option<Video>,
    /// Applied, cards gone: the preview stays up until the wallpaper under
    /// it shows this file.
    leaving: Option<PathBuf>,
    /// On the way out: the cards are sinking or gone.
    closing: bool,
    /// The preview is fading out.
    hiding: bool,
    /// It has: only the cards may be left.
    hidden: bool,
    /// The video's last frame, to fade out in its place.
    frame: Option<Prepared>,
    /// Bumped on every selection change, to drop stale preview timers.
    preview_generation: u64,
    /// Bumped on every open, to drop results meant for an earlier one.
    session: u64,
    /// Apply to every output (Shift+Enter) is worth mentioning.
    multiple_outputs: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    Close,
    /// Turn the hand by this many cards.
    Move(i32),
    /// Jump to the first or last card.
    Jump(bool),
    /// A card was clicked: select it, or apply it if it's selected.
    Clicked(usize),
    /// Apply the selected card here, or on every output.
    Apply {
        all: bool,
    },
    Thumb {
        session: u64,
        index: usize,
        result: Result<PathBuf, String>,
    },
    /// The wallpaper under the preview is this file now.
    Settled {
        output: String,
        file: PathBuf,
    },
    /// The cards have sunk out of the screen.
    CardsGone,
    /// The preview has faded out.
    Hidden,
    /// A still of the video's current frame, if that worked.
    Frozen(u64, Option<Prepared>),
    /// And it's on screen, so the video can go.
    FrameShown,
    /// Waited long enough.
    LeaveAnyway(u64),
    PreviewDue(u64),
    Preview {
        file: PathBuf,
        result: Result<Prepared, String>,
    },
}

/// What the selector needs from the wallpaper state when it opens.
pub struct Opening<'a> {
    pub output: Option<&'a str>,
    /// The output's size in pixels.
    pub size: Option<(u32, u32)>,
    /// What it shows now; selected first.
    pub current: Option<PathBuf>,
    pub multiple_outputs: bool,
}

impl Selector {
    pub fn window(&self) -> Option<window::Id> {
        self.window
    }

    pub fn background(&self) -> Option<window::Id> {
        self.background
    }

    pub fn is_open(&self) -> bool {
        self.window.is_some() && !self.closing
    }

    /// Either surface going means the selector is done.
    pub fn closed(&mut self, id: window::Id) -> Task<app::Message> {
        // The cards went on purpose; the preview follows when it's time.
        if self.closing && self.background != Some(id) {
            return Task::none();
        }
        if self.window == Some(id) || self.background == Some(id) {
            if self.window == Some(id) {
                self.window = None;
            }
            if self.background == Some(id) {
                self.background = None;
            }
            return self.close();
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        if !self.is_open() {
            return Subscription::none();
        }
        iced::event::listen_with(|event, _, _| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => match key.as_ref() {
                keyboard::Key::Named(key::Named::Escape) => Some(Message::Close),
                keyboard::Key::Named(key::Named::ArrowLeft) | keyboard::Key::Character("h") => Some(Message::Move(-1)),
                keyboard::Key::Named(key::Named::ArrowRight) | keyboard::Key::Character("l") => Some(Message::Move(1)),
                keyboard::Key::Named(key::Named::Tab) if modifiers.shift() => Some(Message::Move(-1)),
                keyboard::Key::Named(key::Named::Tab) => Some(Message::Move(1)),
                keyboard::Key::Named(key::Named::PageUp) => Some(Message::Move(-(fan::SIDE as i32))),
                keyboard::Key::Named(key::Named::PageDown) => Some(Message::Move(fan::SIDE as i32)),
                keyboard::Key::Named(key::Named::Home) => Some(Message::Jump(false)),
                keyboard::Key::Named(key::Named::End) => Some(Message::Jump(true)),
                keyboard::Key::Named(key::Named::Enter | key::Named::Space) => {
                    Some(Message::Apply { all: modifiers.shift() })
                }
                _ => None,
            },
            _ => None,
        })
    }

    pub fn update(&mut self, message: Message, cfg: &Config, opening: Opening<'_>) -> Task<app::Message> {
        match message {
            Message::Toggle if self.is_open() => self.leave(None),
            Message::Toggle => self.open(cfg, opening),
            Message::Close => self.leave(None),
            Message::Move(by) => {
                let n = self.entries.len() as i32;
                if n == 0 {
                    return Task::none();
                }
                self.select((self.selected as i32 + by).rem_euclid(n) as usize)
            }
            Message::Jump(end) => {
                let last = self.entries.len().saturating_sub(1);
                self.select(if end { last } else { 0 })
            }
            Message::Clicked(i) if i == self.selected => self.apply(false),
            Message::Clicked(i) => self.select(i),
            Message::Apply { all } => self.apply(all),
            Message::Thumb { session, index, result } => {
                if session != self.session {
                    return Task::none();
                }
                self.working = false;
                if let Some(entry) = self.entries.get_mut(index) {
                    entry.thumb = match result {
                        Ok(path) => Thumb::Ready(image::Handle::from_path(path)),
                        Err(e) => {
                            eprintln!("ariel: wallpaper selector: {e}");
                            Thumb::Failed
                        }
                    };
                }
                self.next_thumbnail()
            }
            Message::Settled { output, file } => {
                if self.leaving.as_ref() == Some(&file) && self.output.as_ref() == Some(&output) {
                    self.leaving = None;
                    self.hide()
                } else {
                    Task::none()
                }
            }
            Message::CardsGone => {
                let window = self.window.take().map_or_else(Task::none, window::close);
                Task::batch([window, self.finish()])
            }
            Message::Hidden => {
                self.hidden = true;
                self.finish()
            }
            Message::Frozen(session, frame) if session == self.session && self.closing => {
                match frame {
                    // Goes once the frame is up.
                    Some(frame) => self.frame = Some(frame),
                    None => {
                        self.video = None;
                        self.hiding = true;
                    }
                }
                Task::none()
            }
            Message::Frozen(_, frame) => {
                if let Some(frame) = frame {
                    tiles::drop_preview(&frame);
                }
                Task::none()
            }
            Message::FrameShown => {
                if self.closing && self.frame.is_some() {
                    self.video = None;
                    self.hiding = true;
                }
                Task::none()
            }
            Message::LeaveAnyway(session) if session == self.session && self.closing => self.close(),
            Message::LeaveAnyway(_) => Task::none(),
            Message::PreviewDue(generation) if generation == self.preview_generation => {
                self.play_video(cfg);
                self.make_preview(cfg.wallpaper.fit)
            }
            Message::PreviewDue(_) => Task::none(),
            Message::Preview { file, result } => {
                match result {
                    // Only if it's still what's selected; a newer one is on its way otherwise.
                    Ok(prepared)
                        if self.is_open() && self.entries.get(self.selected).is_some_and(|e| e.path == file) =>
                    {
                        self.preview = Some((file, prepared));
                    }
                    Ok(_) => {}
                    Err(e) => eprintln!("ariel: wallpaper selector: preview: {e}"),
                }
                Task::none()
            }
        }
    }

    fn open(&mut self, cfg: &Config, opening: Opening<'_>) -> Task<app::Message> {
        // Still leaving from last time.
        let last = self.close();
        let (w, h) = opening.size.filter(|&(w, h)| w > 0 && h > 0).unwrap_or((1920, 1080));
        self.size = (w, h);
        // About the size the middle card is drawn at.
        let tw = (w as f32 * 0.3).clamp(480.0, 960.0).round() as u32;
        self.thumb_size = (tw, (tw as f32 * h as f32 / w as f32).round() as u32);
        self.output = opening.output.map(str::to_owned);
        self.multiple_outputs = opening.multiple_outputs;
        self.session += 1;
        self.working = false;
        self.preview = None;

        let dirs = [
            expand_home(cfg.wallpaper.images.trim()),
            expand_home(cfg.wallpaper.videos.trim()),
        ];
        let (tw, th) = self.thumb_size;
        self.entries = scan(&dirs)
            .into_iter()
            .map(|(path, video)| Entry {
                thumb: tiles::cached_thumbnail(&path, tw, th)
                    .map_or(Thumb::Pending, |p| Thumb::Ready(image::Handle::from_path(p))),
                path,
                video,
            })
            .collect();
        self.selected = opening
            .current
            .and_then(|c| self.entries.iter().position(|e| e.path == c))
            .unwrap_or(0);

        let (id, background) = (window::Id::unique(), window::Id::unique());
        self.window = Some(id);
        self.background = Some(background);
        self.preview_generation += 1;
        let generation = self.preview_generation;
        Task::batch([
            last,
            // The background first, so it's there before any video.
            Task::done(app::Message::NewLayerShell {
                settings: background_surface(opening.output),
                id: background,
            }),
            Task::done(app::Message::NewLayerShell {
                settings: surface(opening.output),
                id,
            }),
            self.next_thumbnail(),
            // The first still right away; there's nothing to wait for.
            self.make_preview(cfg.wallpaper.fit),
            // A video only once the background surface exists.
            Task::perform(async { tokio::time::sleep(PREVIEW_DELAY).await }, move |()| {
                app::Message::WallpaperSelector(Message::PreviewDue(generation))
            }),
        ])
    }

    /// Start the selected video behind the cards (replacing any other).
    fn play_video(&mut self, cfg: &Config) {
        let Some(entry) = self.entries.get(self.selected) else {
            return;
        };
        if !entry.video {
            self.video = None;
            return;
        }
        if self.video.as_ref().is_some_and(|v| v.file == entry.path) {
            return;
        }
        let Some(output) = &self.output else { return };
        self.video = None;
        // Starts where the still frame was taken, so the switch is seamless.
        let options = &cfg.wallpaper.video_options;
        match Video::play(output, &entry.path, video::START, options, Some("top")) {
            Ok(v) => self.video = Some(v),
            Err(e) => eprintln!("ariel: wallpaper selector: mpvpaper: {e}"),
        }
    }

    /// Start leaving: the cards sink, and the preview fades out, at once or,
    /// after choosing `file`, when that's on screen underneath.
    fn leave(&mut self, file: Option<PathBuf>) -> Task<app::Message> {
        let (Some(cards), Some(_)) = (self.window, self.background) else {
            return self.close();
        };
        self.closing = true;
        self.leaving = file;
        let limit = if self.leaving.is_some() {
            LEAVE_TIMEOUT
        } else {
            CANCEL_TIMEOUT
        };
        let session = self.session;
        let hide = if self.leaving.is_none() {
            self.hide()
        } else {
            Task::none()
        };
        Task::batch([
            // The windows can have the keyboard back already.
            Task::done(app::Message::KeyboardInteractivityChange {
                id: cards,
                keyboard_interactivity: KeyboardInteractivity::None,
            }),
            hide,
            Task::perform(async move { tokio::time::sleep(limit).await }, move |()| {
                app::Message::WallpaperSelector(Message::LeaveAnyway(session))
            }),
        ])
    }

    /// Fade the preview out; a playing video is replaced by a still first.
    fn hide(&mut self) -> Task<app::Message> {
        let Some(video) = &self.video else {
            self.hiding = true;
            return Task::none();
        };
        let (socket, session, (w, h)) = (video.socket.clone(), self.session, self.size);
        let file = socket.with_extension("jpg");
        Task::perform(
            async move {
                let frozen = video::freeze(socket, file.clone()).await;
                let source = file.clone();
                let tiles = match frozen {
                    // Videos always fill the screen, whatever the fit.
                    Some(()) => blocking(move || tiles::preview_in_child(&source, false, w, h, WallpaperFit::Cover))
                        .await
                        .inspect_err(|e| eprintln!("ariel: wallpaper selector: last frame: {e}"))
                        .ok(),
                    None => None,
                };
                let _ = std::fs::remove_file(file);
                tiles
            },
            move |frame| app::Message::WallpaperSelector(Message::Frozen(session, frame)),
        )
    }

    /// Done once both the cards and the preview are gone.
    fn finish(&mut self) -> Task<app::Message> {
        if self.closing && self.hidden && self.window.is_none() {
            self.close()
        } else {
            Task::none()
        }
    }

    /// Close both surfaces at once and forget everything; the next open
    /// scans again.
    fn close(&mut self) -> Task<app::Message> {
        let windows = [self.window.take(), self.background.take()];
        self.session += 1;
        self.preview = None;
        self.video = None;
        self.working = false;
        self.leaving = None;
        self.closing = false;
        self.hiding = false;
        self.hidden = false;
        if let Some(frame) = self.frame.take() {
            tiles::drop_preview(&frame);
        }
        self.entries = Vec::new();
        Task::batch(windows.into_iter().flatten().map(window::close))
    }

    fn select(&mut self, index: usize) -> Task<app::Message> {
        if index == self.selected || index >= self.entries.len() {
            return Task::none();
        }
        self.selected = index;
        // The still for the new card is already behind it.
        if self.video.as_ref().is_some_and(|v| v.file != self.entries[index].path) {
            self.video = None;
        }
        self.preview_generation += 1;
        let generation = self.preview_generation;
        // The thumbnail queue follows the selection on its own: it always
        // picks the nearest missing one next.
        Task::batch([
            Task::perform(async { tokio::time::sleep(PREVIEW_DELAY).await }, move |()| {
                app::Message::WallpaperSelector(Message::PreviewDue(generation))
            }),
            self.next_thumbnail(),
        ])
    }

    fn apply(&mut self, all: bool) -> Task<app::Message> {
        let Some(entry) = self.entries.get(self.selected) else {
            return Task::none();
        };
        let outputs = if all {
            None
        } else {
            self.output.clone().map(|o| vec![o])
        };
        let file = entry.path.clone();
        let choice = (outputs, file.clone());
        let preview = self
            .preview
            .as_ref()
            .filter(|(f, _)| *f == file)
            .map(|(_, p)| p.clone());
        let playing = self.video.as_ref().filter(|v| v.file == file).map(|v| v.socket.clone());
        let output = self.output.clone();
        let choose = Task::perform(
            async move {
                match playing {
                    Some(socket) => video::position(socket).await,
                    None => None,
                }
            },
            move |position| {
                app::Message::Wallpaper(super::Message::Choose {
                    outputs: choice.0.clone(),
                    file: choice.1.clone(),
                    handoff: output.clone().map(|output| Handoff {
                        output,
                        preview: preview.clone(),
                        position,
                    }),
                })
            },
        );
        // Without a known output nothing will report back.
        if self.output.is_none() || self.background.is_none() {
            return Task::batch([choose, self.close()]);
        }
        Task::batch([choose, self.leave(Some(file))])
    }

    /// Start on the missing thumbnail nearest the selection, if none is
    /// being made.
    fn next_thumbnail(&mut self) -> Task<app::Message> {
        if self.working || !self.is_open() {
            return Task::none();
        }
        let n = self.entries.len();
        let Some(index) = (0..n)
            .filter(|&i| matches!(self.entries[i].thumb, Thumb::Pending))
            .min_by_key(|&i| ring_distance(i, self.selected, n))
        else {
            return Task::none();
        };
        self.working = true;
        let entry = &self.entries[index];
        let (path, video, (w, h), session) = (entry.path.clone(), entry.video, self.thumb_size, self.session);
        Task::perform(
            blocking(move || tiles::thumbnail_in_child(&path, video, w, h)),
            move |result| app::Message::WallpaperSelector(Message::Thumb { session, index, result }),
        )
    }

    fn make_preview(&mut self, fit: WallpaperFit) -> Task<app::Message> {
        let Some(entry) = self.entries.get(self.selected) else {
            return Task::none();
        };
        if self.preview.as_ref().is_some_and(|(f, _)| *f == entry.path) {
            return Task::none();
        }
        let (file, video, (w, h)) = (entry.path.clone(), entry.video, self.size);
        let source = file.clone();
        Task::perform(
            blocking(move || tiles::preview_in_child(&source, video, w, h, fit)),
            move |result| {
                app::Message::WallpaperSelector(Message::Preview {
                    file: file.clone(),
                    result,
                })
            },
        )
    }

    /// The background surface: the selected card as it would look.
    ///
    /// The real preview once made (exactly what the wallpaper will look
    /// like), and the card's thumbnail, stretched, until then. `Fade` keeps
    /// the last picture up until the next one is loaded; before the first,
    /// the surface is see-through. Videos play above all this, in their
    /// own surface.
    pub fn background_view(&self) -> Element<'_, Message> {
        let selected = self.entries.get(self.selected);
        let preview = self
            .preview
            .as_ref()
            .filter(|(f, _)| selected.is_some_and(|e| e.path == *f));
        let picture = match (preview, selected) {
            (Some((_, p)), _) => Some(Picture::tiled(p)),
            (None, Some(e)) => match &e.thumb {
                Thumb::Ready(h) => Some(Picture::single(e.path.clone(), h.clone())),
                _ => None,
            },
            _ => None,
        };
        let fade = match &self.frame {
            // Exactly what the video shows, so no fade between them.
            Some(frame) => Fade::new(Some(Picture::tiled(frame)), Duration::ZERO).on_shown(Message::FrameShown),
            None => Fade::new(picture, FADE),
        };
        fade.reveal(!self.hiding, REVEAL, Message::Hidden).into()
    }

    /// The cards and hints, over a transparent background.
    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, Message> {
        let selected = self.entries.get(self.selected);

        let cards: Vec<fan::Card> = self
            .entries
            .iter()
            .map(|e| fan::Card {
                image: match &e.thumb {
                    Thumb::Ready(h) => Some(h.clone()),
                    _ => None,
                },
                failed: matches!(e.thumb, Thumb::Failed),
                video: e.video,
            })
            .collect();
        let title = selected.map(|e| {
            let name = e
                .path
                .file_stem()
                .unwrap_or(e.path.as_os_str())
                .to_string_lossy()
                .into_owned();
            if e.video { format!("\u{f0567}  {name}") } else { name }
        });
        let fan = fan::Fan::new(cards, self.selected, cfg, Message::Clicked, Message::Move).title(title);
        if self.closing {
            return fan.leave(Message::CardsGone).into();
        }
        if self.entries.is_empty() {
            let dirs = format!("No wallpapers in {} or {}", cfg.wallpaper.images, cfg.wallpaper.videos);
            return container(
                column![hint(dirs, cfg, 1.2), hint("Esc to close".into(), cfg, 1.0)]
                    .spacing(6)
                    .align_x(iced::Alignment::Center),
            )
            .center(Length::Fill)
            .into();
        }
        let mut keys = String::from("←  →  browse    Enter  apply    Esc  cancel");
        if self.multiple_outputs {
            keys.push_str("    Shift+Enter  all screens");
        }
        fan.hint(keys).into()
    }
}

/// Muted text with a shadow, readable over any wallpaper.
fn hint<'a>(text: String, cfg: &Config, scale: f32) -> Element<'a, Message> {
    let size = cfg.font.size * scale;
    let shadow = crate::theme::label(text.clone(), cfg)
        .size(size)
        .color(Color::from_rgba(0.0, 0.0, 0.0, 0.7));
    let label = crate::theme::label(text, cfg)
        .size(size)
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85));
    stack![container(shadow).padding(iced::Padding::ZERO.top(1).left(1)), label].into()
}

/// Steps between two cards on a ring of `n`.
fn ring_distance(a: usize, b: usize, n: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(n - d)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Pictures and videos under each directory (subfolders too, hidden ones
/// skipped), each directory's files sorted by name, then the next's.
fn scan(dirs: &[PathBuf]) -> Vec<(PathBuf, bool)> {
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        walk(dir, 0, &mut files);
        files.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
        for path in files {
            if !out.iter().any(|(p, _)| *p == path) {
                let video = kind(&path) == Some(Kind::Video);
                out.push((path, video));
            }
        }
    }
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() && depth < 4 => walk(&path, depth + 1, out),
            // Empty files are failed downloads; nothing to show.
            Ok(m) if m.is_file() && m.len() > 0 && kind(&path).is_some() => out.push(path),
            _ => {}
        }
    }
}

fn background_surface(output: Option<&str>) -> NewLayerShellSettings {
    NewLayerShellSettings {
        layer: Layer::Top,
        keyboard_interactivity: KeyboardInteractivity::None,
        events_transparent: true,
        namespace: Some(BACKGROUND_NAMESPACE.into()),
        ..surface(output)
    }
}

fn surface(output: Option<&str>) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        // Above windows and bars: the preview has the whole screen.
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
    fn ring() {
        assert_eq!(ring_distance(0, 9, 10), 1);
        assert_eq!(ring_distance(2, 7, 10), 5);
        assert_eq!(ring_distance(3, 3, 10), 0);
    }

    #[test]
    fn scans_both_kinds() {
        let dir = std::env::temp_dir().join(format!("ariel-selector-{}", std::process::id()));
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        for (name, len) in [
            ("b.png", 1),
            ("A.jpg", 1),
            ("empty.jpg", 0),
            ("notes.txt", 1),
            (".hidden.png", 1),
        ] {
            std::fs::write(dir.join(name), vec![0; len]).unwrap();
        }
        std::fs::write(sub.join("clip.mp4"), [0]).unwrap();
        let found = scan(&[dir.clone(), sub.clone()]);
        let names: Vec<_> = found
            .iter()
            .map(|(p, v)| (p.file_name().unwrap().to_str().unwrap().to_owned(), *v))
            .collect();
        assert_eq!(
            names,
            [
                ("A.jpg".into(), false),
                ("b.png".into(), false),
                ("clip.mp4".into(), true)
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
