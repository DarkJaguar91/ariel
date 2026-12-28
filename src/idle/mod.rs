//! What happens when you walk away: dim → lock → screen off → suspend, each
//! after its own `[idle]` timeout, plus locking before the machine sleeps
//! and on `loginctl lock-session` / `ariel msg lock`.
//!
//! Locking starts `ariel lock` as its own process (see `crate::lock`). It
//! isn't tied to the shell's lifetime: if the shell dies, the screen stays
//! locked.

use crate::app;
use crate::config::Config;
use crate::services::{idle, logind, umbriel};
use iced::widget::{Space, container};
use iced::window::{self, Id};
use iced::{Background, Color, Element, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use serde_json::json;
use std::process::{Child, Command};

pub const DIM_NAMESPACE: &str = "ariel-dim";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Dim,
    Lock,
    ScreenOff,
    Suspend,
}

/// Enabled steps with their timeouts, in a fixed order. The idle watcher
/// reports by index into this list.
fn steps(cfg: &Config) -> Vec<(Step, u32)> {
    let i = &cfg.idle;
    [
        (Step::Dim, i.dim),
        (Step::Lock, i.lock),
        (Step::ScreenOff, i.screen_off),
        (Step::Suspend, i.suspend),
    ]
    .into_iter()
    .filter(|(_, t)| *t > 0)
    .collect()
}

#[derive(Default)]
pub struct Idle {
    locker: Option<Child>,
    /// Dim overlays, one per output.
    dims: Vec<Id>,
    screen_off: bool,
    /// Passed to the locker as its background.
    wallpaper: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Idle(idle::Event),
    Logind(logind::Event),
    Lock,
    Done(Result<(), String>),
}

impl Idle {
    pub fn subscription(&self, cfg: &Config) -> Subscription<Message> {
        let timeouts: Vec<u32> = steps(cfg).into_iter().map(|(_, t)| t).collect();
        Subscription::batch([
            Subscription::run_with(timeouts, idle::events).map(Message::Idle),
            Subscription::run_with(cfg.idle.lock_before_sleep, logind::events).map(Message::Logind),
        ])
    }

    pub fn owns(&self, id: Id) -> bool {
        self.dims.contains(&id)
    }

    pub fn closed(&mut self, id: Id) {
        self.dims.retain(|d| *d != id);
    }

    /// `outputs`: where to put dim overlays. `wallpaper`: what the focused
    /// output shows, for the lock screen's background.
    pub fn update(
        &mut self,
        message: Message,
        cfg: &Config,
        outputs: &[String],
        wallpaper: Option<std::path::PathBuf>,
    ) -> Task<app::Message> {
        self.wallpaper = wallpaper;
        let done = |t: Task<Message>| t.map(app::Message::Idle);
        match message {
            Message::Idle(idle::Event::Idle(i)) => match steps(cfg).get(i).map(|(s, _)| *s) {
                Some(Step::Dim) => return self.dim(outputs),
                Some(Step::Lock) => return Task::batch([self.undim(), self.lock()]),
                Some(Step::ScreenOff) => {
                    self.screen_off = true;
                    return done(dpms(false));
                }
                Some(Step::Suspend) => {
                    let lock = self.lock();
                    return Task::batch([lock, done(Task::perform(logind::suspend(), Message::Done))]);
                }
                None => {}
            },
            // Any activity undoes the visual steps; lock and suspend stay.
            Message::Idle(idle::Event::Active(_)) => {
                let mut tasks = vec![self.undim()];
                if std::mem::take(&mut self.screen_off) {
                    tasks.push(done(dpms(true)));
                }
                return Task::batch(tasks);
            }
            Message::Logind(logind::Event::Sleeping | logind::Event::LockRequested) | Message::Lock => {
                return Task::batch([self.undim(), self.lock()]);
            }
            Message::Done(Err(e)) => eprintln!("ariel: idle: {e}"),
            Message::Done(Ok(())) => {}
        }
        Task::none()
    }

    /// Start the lock screen unless it's already up.
    fn lock(&mut self) -> Task<app::Message> {
        if let Some(child) = &mut self.locker
            && matches!(child.try_wait(), Ok(None))
        {
            return Task::none();
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| "ariel".into());
        let mut cmd = Command::new(exe);
        cmd.arg("lock");
        if let Some(w) = &self.wallpaper {
            cmd.arg("--background").arg(w);
        }
        match cmd.spawn() {
            Ok(child) => self.locker = Some(child),
            Err(e) => eprintln!("ariel: couldn't start the lock screen: {e}"),
        }
        Task::none()
    }

    fn dim(&mut self, outputs: &[String]) -> Task<app::Message> {
        if !self.dims.is_empty() {
            return Task::none();
        }
        Task::batch(outputs.iter().map(|output| {
            let id = Id::unique();
            self.dims.push(id);
            Task::done(app::Message::NewLayerShell {
                settings: dim_surface(output),
                id,
            })
        }))
    }

    fn undim(&mut self) -> Task<app::Message> {
        Task::batch(self.dims.drain(..).map(window::close))
    }

    pub fn view<'a, M: 'a>(&self, cfg: &Config) -> Element<'a, M> {
        let shade = Color {
            a: cfg.idle.dim_opacity.clamp(0.0, 1.0),
            ..Color::BLACK
        };
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(shade)),
                ..container::Style::default()
            })
            .into()
    }
}

/// Screens off or back on, through umbriel.
fn dpms(on: bool) -> Task<Message> {
    let action = if on { "dpms-on" } else { "dpms-off" };
    Task::perform(
        async move {
            umbriel::request(json!({"cmd": "action", "action": action}))
                .await
                .map(|_| ())
        },
        Message::Done,
    )
}

fn dim_surface(output: &str) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((0, 0)),
        layer: Layer::Overlay,
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        margin: Some((0, 0, 0, 0)),
        exclusive_zone: Some(-1),
        keyboard_interactivity: KeyboardInteractivity::None,
        // The click or key that wakes you up goes where you meant it.
        events_transparent: true,
        output_option: OutputOption::OutputName(output.to_owned()),
        namespace: Some(DIM_NAMESPACE.into()),
    }
}
