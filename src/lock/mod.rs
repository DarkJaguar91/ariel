//! The lock screen: `ariel lock`, a separate process using
//! `ext-session-lock-v1` (through iced_sessionlock). A separate process
//! because iced can't run a lock and the shell's layer surfaces in one
//! program, and because it's safer: if this ever crashes, umbriel keeps the
//! session locked until a new locker unlocks it.
//!
//! Every output gets the same screen: the wallpaper, dimmed, a clock, the
//! date and a password box. The password is checked with PAM.

mod auth;
mod preloaded;

use crate::config::{self, Config};
use crate::theme;
use chrono::{DateTime, Local};
use iced::keyboard::{self, key};
use iced::widget::{Id, Space, column, container, image, operation, stack, text_input};
use iced::window;
use iced::{Alignment, Background, Color, ContentFit, Element, Event, Length, Subscription, Task, time};
use iced_sessionlock::to_session_message;
use std::fmt::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

fn input_id() -> Id {
    Id::new("lock-password")
}

struct Lock {
    cfg: Config,
    user: String,
    service: String,
    password: String,
    checking: bool,
    error: Option<String>,
    now: DateTime<Local>,
    /// One handle shared by every output, so it's decoded from disk once.
    background: Option<image::Handle>,
}

#[to_session_message]
#[derive(Debug, Clone)]
enum Message {
    Input(String),
    Submit,
    Checked(Result<(), String>),
    Tick,
    Opened,
    Clear,
}

impl Lock {
    fn new(cfg: Config, background: Option<PathBuf>) -> (Self, Task<Message>) {
        let user = auth::current_user()
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_default();
        let service = auth::service(cfg.lock.pam_service.as_deref());
        (
            Self {
                cfg,
                user,
                service,
                password: String::new(),
                checking: false,
                error: None,
                now: Local::now(),
                background: background.map(image::Handle::from_path),
            },
            Task::none(),
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            time::every(Duration::from_secs(1)).map(|_| Message::Tick),
            iced::event::listen_with(|event, _, _| match event {
                Event::Window(window::Event::Opened { .. }) | Event::Window(window::Event::Focused) => {
                    Some(Message::Opened)
                }
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Escape),
                    ..
                }) => Some(Message::Clear),
                _ => None,
            }),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Input(p) if !self.checking => {
                self.password = p;
                self.error = None;
            }
            Message::Input(_) => {}
            Message::Submit if self.checking || self.password.is_empty() => {}
            Message::Submit => {
                self.checking = true;
                let (service, user) = (self.service.clone(), self.user.clone());
                let password = std::mem::take(&mut self.password);
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || auth::authenticate(&service, &user, &password))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::Checked,
                );
            }
            Message::Checked(Ok(())) => return Task::done(Message::UnLock),
            Message::Checked(Err(e)) => {
                self.checking = false;
                self.error = Some(e);
                return operation::focus(input_id());
            }
            Message::Tick => self.now = Local::now(),
            Message::Opened => return operation::focus(input_id()),
            Message::Clear => {
                if !self.checking {
                    self.password.clear();
                }
            }
            Message::UnLock => {}
        }
        Task::none()
    }

    fn view(&self, _id: window::Id) -> Element<'_, Message> {
        let cfg = &self.cfg;
        let format = cfg.lock.clock_format.as_deref().unwrap_or("%H:%M");
        let mut clock = String::new();
        if write!(clock, "{}", self.now.format(format)).is_err() {
            clock = self.now.format("%H:%M").to_string();
        }
        let date = self.now.format("%A, %B %-d").to_string();

        let status: Element<'_, Message> = match (&self.error, self.checking) {
            (_, true) => theme::label("Checking…", cfg).color(cfg.colors.muted).into(),
            (Some(e), _) => theme::label(e.as_str(), cfg).color(cfg.colors.urgent).into(),
            (None, false) => Space::new().height(cfg.font.size * 1.4).into(),
        };
        let input = text_input("Password", &self.password)
            .id(input_id())
            .secure(true)
            .on_input(Message::Input)
            .on_submit(Message::Submit)
            .padding([10, 16])
            .width(320)
            .font(cfg.font())
            .size(cfg.font.size * 1.2)
            .style(theme::field(cfg));

        let fg = cfg.colors.foreground;
        let content = column![
            theme::label(clock, cfg).size(cfg.font.size * 7.0).color(fg),
            theme::label(date, cfg).size(cfg.font.size * 1.6).color(fg),
            Space::new().height(48),
            theme::label(self.user.as_str(), cfg)
                .size(cfg.font.size * 1.2)
                .color(fg),
            input,
            status,
        ]
        .spacing(10)
        .align_x(Alignment::Center);

        let shade = Color {
            a: 0.55,
            ..Color::BLACK
        };
        let base = cfg.colors.background;
        let mut layers = stack![
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| {
                    container::Style {
                        background: Some(Background::Color(Color { a: 1.0, ..base })),
                        ..container::Style::default()
                    }
                })
        ];
        if let Some(bg) = &self.background {
            let inner = image(bg.clone())
                .content_fit(ContentFit::Cover)
                .width(Length::Fill)
                .height(Length::Fill);
            layers = layers.push(preloaded::Preloaded::new(bg.clone(), inner));
        }
        layers
            .push(
                container(Space::new())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(shade)),
                        ..container::Style::default()
                    }),
            )
            .push(container(content).center(Length::Fill))
            .into()
    }
}

/// `ariel lock [--background <file>]`. The shell passes the wallpaper on
/// the focused output; run by hand, the configured default is used.
pub fn run(args: &[String]) -> ExitCode {
    let mut cfg = config::load().unwrap_or_default();
    if cfg.colors_from_wallpaper() {
        // What the shell is using.
        cfg.resolve_colors(crate::wallpaper::tiles::last_scheme().as_ref());
    }
    let current = args
        .iter()
        .position(|a| a == "--background")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let background = crate::wallpaper::lock_background(&cfg, current);
    let settings = iced_sessionlock::settings::Settings {
        default_font: cfg.font(),
        default_text_size: iced::Pixels(cfg.font.size),
        ..Default::default()
    };
    let theme_cfg = cfg.clone();
    let result = iced_sessionlock::application(
        move || Lock::new(cfg.clone(), background.clone()),
        Lock::update,
        Lock::view,
    )
    .subscription(Lock::subscription)
    .theme(move |_: &Lock| theme::iced_theme(&theme_cfg))
    .settings(settings)
    .run();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel lock: {e}");
            ExitCode::FAILURE
        }
    }
}
