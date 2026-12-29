//! Colours from the wallpaper: a scheme is made from the picture (or a
//! video's still frame), used for ariel itself and handed to umbriel and to
//! GTK and Qt apps.
//!
//! Reading a big picture happens in a child process (`ariel __cache
//! scheme`, see `wallpaper::tiles`), which caches the result, so a
//! wallpaper seen before is instant. The last scheme is also kept by
//! itself, for the first frames after a start.

mod apps;
mod oklch;
pub mod scheme;
mod umbriel_theme;

use crate::app;
use crate::config::Config;
use crate::services::umbriel;
use crate::wallpaper::{self, tiles};
use iced::Task;
use scheme::Scheme;
use std::path::PathBuf;

/// umbriel's whole colour table; one override covers it.
const UMBRIEL_KEY: &str = "colors";

#[derive(Default)]
pub struct Palette {
    /// Wallpaper the scheme is (or is being) made from.
    source: Option<PathBuf>,
    scheme: Option<Scheme>,
    /// What umbriel was last given.
    sent: Option<Scheme>,
    /// What other apps' files were last given; `None` before the first time.
    apps: Option<apps::Wanted>,
    /// One write at a time, so an older one can't finish last.
    writing: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Ready(PathBuf, Result<Scheme, String>),
    /// umbriel took the colours, or why it didn't.
    Sent(Result<(), String>),
    /// Other apps' files are written, or what went wrong.
    Written(Result<(), String>),
}

impl Palette {
    /// Starts with the last scheme, if the config wants one.
    pub fn new(cfg: &Config) -> Self {
        Self {
            scheme: cfg.colors_from_wallpaper().then(tiles::last_scheme).flatten(),
            ..Self::default()
        }
    }

    /// For ariel's own colours; `None` to use the config's.
    pub fn scheme(&self, cfg: &Config) -> Option<&Scheme> {
        self.scheme.as_ref().filter(|_| cfg.colors_from_wallpaper())
    }

    /// The wallpaper (or the config) may have changed.
    pub fn follow(&mut self, wallpaper: Option<PathBuf>, cfg: &Config) -> Task<app::Message> {
        let others = Task::batch([self.sync_umbriel(cfg), self.sync_apps(cfg)]);
        if !cfg.colors_from_wallpaper() {
            self.source = None;
            return others;
        }
        let Some(file) = wallpaper.filter(|f| self.source.as_ref() != Some(f)) else {
            return others;
        };
        self.source = Some(file.clone());
        let make = Task::perform(
            async move {
                let src = file.clone();
                let result =
                    tokio::task::spawn_blocking(move || tiles::scheme_in_child(&src, wallpaper::is_video(&src)))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                (file, result)
            },
            |(file, result)| app::Message::Palette(Message::Ready(file, result)),
        );
        Task::batch([others, make])
    }

    /// umbriel went away: a new one won't have our colours.
    pub fn umbriel_gone(&mut self) {
        self.sent = None;
    }

    pub fn update(&mut self, message: Message, cfg: &Config) -> Task<app::Message> {
        match message {
            // Not if the wallpaper changed again meanwhile.
            Message::Ready(file, Ok(scheme)) if self.source.as_ref() == Some(&file) => {
                self.scheme = Some(scheme);
                return Task::batch([self.sync_umbriel(cfg), self.sync_apps(cfg)]);
            }
            Message::Ready(file, Err(e)) => {
                eprintln!("ariel: colours from {}: {e}", file.display());
            }
            Message::Ready(..) | Message::Sent(Ok(())) => {}
            Message::Sent(Err(e)) => eprintln!("ariel: umbriel's colours: {e}"),
            Message::Written(result) => {
                self.writing = false;
                if let Err(e) = result {
                    eprintln!("ariel: colours for other apps: {e}");
                }
                // They may have changed meanwhile.
                return self.sync_apps(cfg);
            }
        }
        Task::none()
    }

    /// Give umbriel the scheme, or its own colours back. Runtime overrides
    /// only: its files aren't touched.
    fn sync_umbriel(&mut self, cfg: &Config) -> Task<app::Message> {
        let wanted = self.scheme(cfg).filter(|_| cfg.palette.umbriel).copied();
        if wanted == self.sent {
            return Task::none();
        }
        self.sent = wanted;
        let sent = |r| app::Message::Palette(Message::Sent(r));
        match wanted {
            Some(s) => Task::perform(umbriel::set_config(UMBRIEL_KEY, umbriel_theme::table(&s)), sent),
            None => Task::perform(umbriel::unset_config(UMBRIEL_KEY), sent),
        }
    }

    /// Write the scheme where GTK and Qt apps find it, or take it out again.
    fn sync_apps(&mut self, cfg: &Config) -> Task<app::Message> {
        let scheme = self.scheme(cfg).copied();
        // Still being made: that's no reason to take the old one out.
        if self.writing || (scheme.is_none() && cfg.colors_from_wallpaper()) {
            return Task::none();
        }
        let wanted = apps::Wanted {
            gtk: scheme.filter(|_| cfg.palette.gtk),
            qt: scheme.filter(|_| cfg.palette.qt),
        };
        if self.apps == Some(wanted) {
            return Task::none();
        }
        self.apps = Some(wanted);
        self.writing = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || apps::write(&wanted))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| app::Message::Palette(Message::Written(r)),
        )
    }
}
