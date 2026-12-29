//! Wallpapers, one per output. Two renderers, picked per file:
//! - Still images are drawn by ariel itself on a background layer surface,
//!   reusing the GPU context it already has. Decoded once and uploaded; no
//!   work while idle.
//! - Videos go to mpvpaper (libmpv with hardware decoding straight into
//!   OpenGL). Doing video in iced would mean copying every frame through the
//!   CPU. mpvpaper runs with `--auto-pause`, dies with ariel (parent-death
//!   signal) and is restarted per wallpaper change rather than left running a
//!   long playlist.
//!
//! A configured path can be a file or a directory; a directory is a
//! slideshow that picks a random file every `interval` seconds.
//!
//! Stills are pre-scaled and tiled first (see `tiles.rs`).
//!
//! The selector (`selector/`) saves a choice per output in
//! `$XDG_STATE_HOME/ariel/wallpaper.json`. A choice remembers what the config
//! said for that output when it was made and only holds while the config
//! still says that, so editing the config's wallpaper takes over again.

pub mod selector;
pub mod tiles;

use crate::config::{Config, expand_home};
use crate::services::umbriel;
use iced::widget::{Column, Row, image};
use iced::window::{self, Id};
use iced::{ContentFit, Element, Length, Subscription, Task, time};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tiles::Prepared;

pub const NAMESPACE: &str = "ariel-wallpaper";

const IMAGES: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];
const VIDEOS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v", "gif"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Video,
}

fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGES.contains(&ext.as_str()) {
        Some(Kind::Image)
    } else if VIDEOS.contains(&ext.as_str()) {
        Some(Kind::Video)
    } else {
        None
    }
}

pub fn is_video(path: &Path) -> bool {
    kind(path) == Some(Kind::Video)
}

/// What one output shows.
#[derive(Default)]
struct Slot {
    /// Configured file or directory.
    source: PathBuf,
    /// File being shown.
    current: Option<PathBuf>,
    /// Still image surface.
    surface: Option<Id>,
    /// Video process, and the file it's playing.
    mpv: Option<Child>,
    video_file: Option<PathBuf>,
    /// Scaled tiles for `current`, once ready.
    prepared: Option<(PathBuf, Prepared)>,
}

impl Slot {
    fn stop_video(&mut self) {
        if let Some(mut child) = self.mpv.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.stop_video();
    }
}

/// A file picked in the selector for one output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Choice {
    file: PathBuf,
    /// What the config said for the output at the time.
    over: Option<PathBuf>,
}

pub struct Wallpaper {
    slots: HashMap<String, Slot>,
    /// Still surface id → output.
    surfaces: HashMap<Id, String>,
    /// Outputs currently enabled, from umbriel, with their pixel size.
    outputs: Vec<(String, (u32, u32))>,
    /// Selector choices by output.
    choices: HashMap<String, Choice>,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            surfaces: HashMap::new(),
            outputs: Vec::new(),
            choices: load_choices(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Slideshow tick, or `ariel msg wallpaper-next`.
    Next,
    Prepared {
        output: String,
        file: PathBuf,
        result: Result<Prepared, String>,
    },
    /// Chosen in the selector: show `file` on these outputs (all if `None`)
    /// from now on.
    Choose {
        outputs: Option<Vec<String>>,
        file: PathBuf,
    },
}

impl Wallpaper {
    /// Which outputs exist changed.
    pub fn set_outputs(&mut self, outputs: &[umbriel::Output], cfg: &Config) -> Task<crate::app::Message> {
        self.outputs = outputs
            .iter()
            .filter(|o| o.enabled)
            .map(|o| (o.name.clone(), o.physical_size()))
            .collect();
        self.sync(cfg, false)
    }

    /// Config changed (or outputs did): bring every output in line with it.
    /// `advance` picks a new file for slideshows.
    pub fn sync(&mut self, cfg: &Config, advance: bool) -> Task<crate::app::Message> {
        let mut tasks = Vec::new();

        // Outputs that went away, or lost their wallpaper.
        let gone: Vec<String> = self
            .slots
            .keys()
            .filter(|o| !self.outputs.iter().any(|(n, _)| n == *o) || self.source(cfg, o).is_none())
            .cloned()
            .collect();
        for output in gone {
            if let Some(slot) = self.slots.remove(&output) {
                tasks.extend(slot.surface.map(|id| {
                    self.surfaces.remove(&id);
                    window::close(id)
                }));
            }
        }

        for (output, _) in self.outputs.clone() {
            let Some(src) = self.source(cfg, &output) else { continue };
            let slot = self.slots.entry(output.clone()).or_default();
            let changed_source = slot.source != src;
            let still_valid = slot.current.as_ref().is_some_and(|c| c.exists());
            if changed_source || advance || !still_valid {
                slot.source = src.clone();
                let previous = slot.current.clone();
                slot.current = pick(&src, previous.as_deref());
            }
            tasks.push(self.apply(&output, cfg));
        }
        Task::batch(tasks)
    }

    /// Show the slot's current file with the right renderer.
    fn apply(&mut self, output: &str, cfg: &Config) -> Task<crate::app::Message> {
        let Some(slot) = self.slots.get_mut(output) else {
            return Task::none();
        };
        let Some(file) = slot.current.clone() else {
            slot.stop_video();
            return close_surface(slot, &mut self.surfaces);
        };
        match kind(&file) {
            Some(Kind::Video) => {
                let running = slot.mpv.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                if !running || slot_video_file(slot) != Some(&file) {
                    slot.stop_video();
                    match spawn_mpv(output, &file, &cfg.wallpaper.video_options) {
                        Ok(child) => slot.mpv = Some(child),
                        Err(e) => eprintln!("ariel: wallpaper: mpvpaper: {e}"),
                    }
                    slot.video_file = Some(file.clone());
                    // Have the lock screen's still frame ready before it's needed.
                    std::thread::spawn(move || {
                        if let Err(e) = tiles::video_still(&file).and_then(|f| tiles::fit_within(&f, 2048)) {
                            eprintln!("ariel: wallpaper: lock screen frame: {e}");
                        }
                    });
                }
                close_surface(slot, &mut self.surfaces)
            }
            Some(Kind::Image) => {
                slot.stop_video();
                slot.video_file = None;
                let size = self
                    .outputs
                    .iter()
                    .find(|(n, _)| n == output)
                    .map_or((0, 0), |(_, s)| *s);
                let fit = cfg.wallpaper.fit;
                // Prepare tiles first (cached after the first time); the
                // surface opens once they exist. Re-done on every apply so
                // a changed fit or output size is picked up; cheap when cached.
                let (output, file2) = (output.to_owned(), file.clone());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || tiles::prepare(&file2, size.0, size.1, fit))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    move |result| {
                        crate::app::Message::Wallpaper(Message::Prepared {
                            output: output.clone(),
                            file: file.clone(),
                            result,
                        })
                    },
                )
            }
            None => Task::none(),
        }
    }

    pub fn closed(&mut self, id: Id) {
        if let Some(output) = self.surfaces.remove(&id)
            && let Some(slot) = self.slots.get_mut(&output)
        {
            slot.surface = None;
        }
    }

    pub fn subscription(&self, cfg: &Config) -> Subscription<Message> {
        let slideshow = self.slots.values().any(|s| s.source.is_dir());
        if slideshow && cfg.wallpaper.interval > 0 {
            time::every(Duration::from_secs(cfg.wallpaper.interval)).map(|_| Message::Next)
        } else {
            Subscription::none()
        }
    }

    pub fn update(&mut self, message: Message, cfg: &Config) -> Task<crate::app::Message> {
        match message {
            Message::Next => self.sync(cfg, true),
            Message::Choose { outputs, file } => {
                let outputs = outputs.unwrap_or_else(|| self.outputs.iter().map(|(n, _)| n.clone()).collect());
                for output in outputs {
                    let over = configured(cfg, &output);
                    self.choices.insert(
                        output,
                        Choice {
                            file: file.clone(),
                            over,
                        },
                    );
                }
                save_choices(&self.choices);
                self.sync(cfg, false)
            }
            Message::Prepared { output, file, result } => {
                let Some(slot) = self.slots.get_mut(&output) else {
                    return Task::none();
                };
                // A newer pick replaced this one meanwhile.
                if slot.current.as_ref() != Some(&file) {
                    return Task::none();
                }
                let prepared = match result {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("ariel: wallpaper: {e}");
                        return Task::none();
                    }
                };
                slot.prepared = Some((file, prepared));
                if slot.surface.is_some() {
                    return Task::none();
                }
                let id = Id::unique();
                slot.surface = Some(id);
                self.surfaces.insert(id, output.clone());
                Task::done(crate::app::Message::NewLayerShell {
                    settings: surface(&output),
                    id,
                })
            }
        }
    }

    pub fn owns(&self, id: Id) -> bool {
        self.surfaces.contains_key(&id)
    }

    /// The tiles, each sized by its share of the screen so they meet
    /// exactly at any scale.
    pub fn view<'a, M: 'a>(&'a self, id: Id) -> Element<'a, M> {
        let prepared = self
            .surfaces
            .get(&id)
            .and_then(|o| self.slots.get(o))
            .and_then(|s| s.prepared.as_ref());
        match prepared {
            Some((_, p)) => tiled(p),
            None => iced::widget::Space::new().into(),
        }
    }
}

/// Tiles in a grid, each sized by its share of the screen so they meet
/// exactly at any scale.
pub fn tiled<'a, M: 'a>(p: &Prepared) -> Element<'a, M> {
    Column::with_children(p.rows.iter().map(|row| {
        let height = row.first().map_or(1, |t| t.height);
        Row::with_children(row.iter().map(|t| {
            image(image::Handle::from_path(&t.path))
                .content_fit(ContentFit::Fill)
                .width(Length::FillPortion(t.width as u16))
                .height(Length::Fill)
                .into()
        }))
        .height(Length::FillPortion(height as u16))
        .into()
    }))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// `ariel __cache …`: the child process that makes selector thumbnails
/// and previews (see `tiles::child_main`).
pub fn cache_job(args: &[String]) -> std::process::ExitCode {
    tiles::child_main(args)
}

/// Background image for the lock screen: `current` (what the shell shows
/// on the focused output) if given, else the configured default file. A
/// video gives its still frame. Scaled to fit iced's atlas. Blocking; the
/// locker calls it once at start.
pub fn lock_background(cfg: &Config, current: Option<PathBuf>) -> Option<PathBuf> {
    let src = current.or_else(|| cfg.wallpaper.path.as_deref().map(|p| expand_home(p.trim())))?;
    let image = match kind(&src)? {
        Kind::Image => src,
        Kind::Video => tiles::video_still(&src)
            .inspect_err(|e| eprintln!("ariel lock: background: {e}"))
            .ok()?,
    };
    tiles::fit_within(&image, 2048)
        .inspect_err(|e| eprintln!("ariel lock: background: {e}"))
        .ok()
}

impl Wallpaper {
    /// An output's size in pixels, once umbriel has reported it.
    pub fn output_size(&self, output: &str) -> Option<(u32, u32)> {
        self.outputs.iter().find(|(n, _)| n == output).map(|(_, s)| *s)
    }

    /// Whether more than one output is showing a wallpaper.
    pub fn multiple_outputs(&self) -> bool {
        self.outputs.len() > 1
    }

    /// What `output` shows: the selector's choice while it holds, else
    /// the config's entry.
    fn source(&self, cfg: &Config, output: &str) -> Option<PathBuf> {
        let configured = configured(cfg, output);
        match self.choices.get(output) {
            Some(c) if c.over == configured && c.file.is_file() => Some(c.file.clone()),
            _ => configured,
        }
    }

    /// The file shown on `output` (or any output), for the lock screen.
    pub fn current(&self, output: Option<&str>) -> Option<PathBuf> {
        output
            .and_then(|o| self.slots.get(o))
            .or_else(|| self.slots.values().next())
            .and_then(|s| s.current.clone())
    }
}

fn slot_video_file(slot: &Slot) -> Option<&PathBuf> {
    slot.video_file.as_ref()
}

fn close_surface(slot: &mut Slot, surfaces: &mut HashMap<Id, String>) -> Task<crate::app::Message> {
    match slot.surface.take() {
        Some(id) => {
            surfaces.remove(&id);
            window::close(id)
        }
        None => Task::none(),
    }
}

/// The configured wallpaper for `output`: its own entry, else the default.
fn configured(cfg: &Config, output: &str) -> Option<PathBuf> {
    let w = &cfg.wallpaper;
    let raw = w.outputs.get(output).or(w.path.as_ref())?;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    Some(expand_home(raw))
}

fn choices_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("ariel").join("wallpaper.json")
}

fn load_choices() -> HashMap<String, Choice> {
    let path = choices_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            eprintln!("ariel: wallpaper: {}: {e}", path.display());
            HashMap::new()
        }),
        Err(_) => HashMap::new(),
    }
}

/// Written to a temporary file and renamed, so a crash never leaves half a file.
fn save_choices(choices: &HashMap<String, Choice>) {
    let path = choices_path();
    let result = (|| {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(choices)?)?;
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = result {
        eprintln!("ariel: wallpaper: saving {}: {e}", path.display());
    }
}

/// A file to show: `src` itself, or a random usable file from the
/// directory (not `previous`, when there's a choice).
fn pick(src: &Path, previous: Option<&Path>) -> Option<PathBuf> {
    if !src.is_dir() {
        return kind(src).is_some().then(|| src.to_path_buf());
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(src)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && kind(p).is_some())
        .collect();
    files.sort();
    if files.len() > 1
        && let Some(prev) = previous
    {
        files.retain(|f| f != prev);
    }
    if files.is_empty() {
        return None;
    }
    Some(files[random(files.len())].clone())
}

/// Good-enough randomness for picking a wallpaper; no crate needed.
fn random(n: usize) -> usize {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    (x % n as u64) as usize
}

fn spawn_mpv(output: &str, file: &Path, extra: &str) -> std::io::Result<Child> {
    mpvpaper(output, file, extra, None)
}

/// mpvpaper on `output`, on the background layer, or on `layer` (the
/// selector's preview, which doesn't auto-pause: it's under a mostly
/// transparent overlay that might count as covering it).
fn mpvpaper(output: &str, file: &Path, extra: &str, layer: Option<&str>) -> std::io::Result<Child> {
    let options = format!("no-audio loop-file=inf panscan=1.0 hwdec=auto-safe {extra}");
    let mut cmd = Command::new("mpvpaper");
    match layer {
        Some(layer) => cmd.arg("--layer").arg(layer),
        None => cmd.arg("--auto-pause"),
    };
    cmd.arg("-o")
        .arg(options.trim())
        .arg(output)
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe, which is all pre_exec requires.
    // Kills mpvpaper if ariel dies, so it never outlives the shell.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn()
}

fn surface(output: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        layer: Layer::Background,
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        margin: Some((0, 0, 0, 0)),
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::None,
        // Clicks on the desktop go to the compositor, not us.
        events_transparent: true,
        output_option: OutputOption::OutputName(output.to_owned()),
        namespace: Some(NAMESPACE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind(Path::new("a.JPG")), Some(Kind::Image));
        assert_eq!(kind(Path::new("a.mp4")), Some(Kind::Video));
        assert_eq!(kind(Path::new("a.txt")), None);
        assert_eq!(kind(Path::new("noext")), None);
    }

    #[test]
    fn random_in_range() {
        for n in 1..20 {
            assert!(random(n) < n);
        }
    }
}
