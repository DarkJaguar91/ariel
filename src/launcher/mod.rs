//! App launcher: a centered search box over every installed app. Type to
//! filter (fuzzy), arrows to move, Enter or click to launch, Esc or click
//! outside to close. Opened with `ariel msg launcher` or the bar button.
//!
//! The app list is re-read on every open (a few ms), so new installs show up
//! without a restart. Like the control center, the surface only exists while
//! open, with a backdrop under it to catch outside clicks. It takes the
//! keyboard exclusively, since typing is the whole point.

mod history;

use crate::app;
use crate::config::Config;
use crate::services::apps::{self, App};
use crate::theme;
use history::History;
use iced::keyboard::{self, key};
use iced::widget::{Column, Id, button, column, container, image, operation, row, scrollable, svg, text_input};
use iced::window;
use iced::{Alignment, Element, Event, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Matcher, Utf32Str};

pub const NAMESPACE: &str = "ariel-launcher";
const BACKDROP_NAMESPACE: &str = "ariel-launcher-backdrop";
/// Results drawn at most; more than a screenful is never useful.
const MAX_RESULTS: usize = 60;
const ROW_HEIGHT: f32 = 52.0;
const ROW_SPACING: f32 = 4.0;
const ICON_SIZE: f32 = 32.0;

fn input_id() -> Id {
    Id::new("launcher-search")
}

fn list_id() -> Id {
    Id::new("launcher-list")
}

#[derive(Default)]
pub struct Launcher {
    window: Option<window::Id>,
    backdrop: Option<window::Id>,
    apps: Vec<App>,
    loaded: bool,
    query: String,
    /// Indexes into `apps`, best first.
    results: Vec<usize>,
    selected: usize,
    /// List scroll position and visible height, to keep the selection in view.
    scroll: (f32, f32),
    history: Option<History>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    Dismiss,
    Opened(window::Id),
    Loaded(Vec<App>),
    Query(String),
    Move(i32),
    /// Launch the selected result, or the one at this index.
    Activate(Option<usize>),
    Scrolled(f32, f32),
    Launched(Result<(), String>),
}

impl Launcher {
    pub fn window(&self) -> Option<window::Id> {
        self.window
    }

    pub fn backdrop(&self) -> Option<window::Id> {
        self.backdrop
    }

    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    pub fn closed(&mut self, id: window::Id) -> Task<app::Message> {
        if self.window == Some(id) || self.backdrop == Some(id) {
            if self.window == Some(id) {
                self.window = None;
            }
            if self.backdrop == Some(id) {
                self.backdrop = None;
            }
            return self.close();
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        if !self.is_open() {
            return Subscription::none();
        }
        iced::event::listen_with(|event, _, id| match event {
            Event::Window(window::Event::Opened { .. }) => Some(Message::Opened(id)),
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => match key {
                keyboard::Key::Named(key::Named::Escape) => Some(Message::Dismiss),
                keyboard::Key::Named(key::Named::ArrowDown) => Some(Message::Move(1)),
                keyboard::Key::Named(key::Named::ArrowUp) => Some(Message::Move(-1)),
                keyboard::Key::Named(key::Named::Tab) if modifiers.shift() => Some(Message::Move(-1)),
                keyboard::Key::Named(key::Named::Tab) => Some(Message::Move(1)),
                keyboard::Key::Named(key::Named::PageDown) => Some(Message::Move(8)),
                keyboard::Key::Named(key::Named::PageUp) => Some(Message::Move(-8)),
                _ => None,
            },
            _ => None,
        })
    }

    pub fn update(&mut self, message: Message, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        let wrap = |t: Task<Message>| t.map(app::Message::Launcher);
        match message {
            Message::Toggle if self.is_open() => return self.close(),
            Message::Toggle => return self.open(cfg, output),
            Message::Dismiss => return self.close(),
            // Focus the search box once the surface exists.
            Message::Opened(id) if Some(id) == self.window => return operation::focus(input_id()),
            Message::Opened(_) => {}
            Message::Loaded(apps) => {
                self.apps = apps;
                self.loaded = true;
                self.search();
            }
            Message::Query(q) => {
                self.query = q;
                self.search();
                return wrap(operation::snap_to(list_id(), scrollable::RelativeOffset::START));
            }
            Message::Move(by) => {
                if self.results.is_empty() {
                    return Task::none();
                }
                let last = self.results.len() as i32 - 1;
                self.selected = (self.selected as i32 + by).clamp(0, last) as usize;
                return wrap(self.scroll_into_view());
            }
            Message::Scrolled(offset, height) => self.scroll = (offset, height),
            Message::Activate(index) => {
                let i = index.unwrap_or(self.selected);
                let Some(&app) = self.results.get(i) else {
                    return Task::none();
                };
                let app = self.apps[app].clone();
                if let Some(h) = &mut self.history {
                    h.record(&app.id);
                }
                let launch = Task::perform(apps::launch(app, cfg.launcher.terminal.clone()), Message::Launched);
                return Task::batch([wrap(launch), self.close()]);
            }
            Message::Launched(Err(e)) => eprintln!("ariel: launch failed: {e}"),
            Message::Launched(Ok(())) => {}
        }
        Task::none()
    }

    fn open(&mut self, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        let (panel, backdrop) = (window::Id::unique(), window::Id::unique());
        self.window = Some(panel);
        self.backdrop = Some(backdrop);
        self.query.clear();
        self.selected = 0;
        self.scroll = (0.0, 0.0);
        if self.history.is_none() {
            self.history = Some(History::load());
        }
        // Show the previous list right away; the fresh scan replaces it.
        self.search();
        Task::batch([
            Task::done(app::Message::NewLayerShell {
                settings: crate::backdrop::surface(output, BACKDROP_NAMESPACE),
                id: backdrop,
            }),
            Task::done(app::Message::NewLayerShell {
                settings: surface(output, cfg),
                id: panel,
            }),
            Task::perform(apps::load(), |a| app::Message::Launcher(Message::Loaded(a))),
        ])
    }

    fn close(&mut self) -> Task<app::Message> {
        let windows = [self.window.take(), self.backdrop.take()];
        Task::batch(windows.into_iter().flatten().map(window::close))
    }

    /// Rank apps against the query (or by frecency when it's empty).
    fn search(&mut self) {
        let history = self.history.as_ref();
        let frecency = |a: &App| history.map_or(0.0, |h| h.score(&a.id));
        let query = self.query.trim();

        let mut scored: Vec<(f64, usize)> = if query.is_empty() {
            self.apps.iter().enumerate().map(|(i, a)| (frecency(a), i)).collect()
        } else {
            let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
            let mut matcher = Matcher::new(nucleo_matcher::Config::DEFAULT);
            let mut buf = Vec::new();
            let mut score = |s: &str| pattern.score(Utf32Str::new(s, &mut buf), &mut matcher);
            self.apps
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    // The name counts double; other words only if the name misses.
                    let s = score(&a.name)
                        .map(|s| f64::from(s) * 2.0)
                        .or_else(|| score(&a.search).map(f64::from))?;
                    Some((s + frecency(a) * 10.0, i))
                })
                .collect()
        };
        // Stable sort keeps alphabetical order among equal scores.
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.results = scored.into_iter().take(MAX_RESULTS).map(|(_, i)| i).collect();
        self.selected = 0;
    }

    fn scroll_into_view(&self) -> Task<Message> {
        let (offset, height) = self.scroll;
        let top = self.selected as f32 * (ROW_HEIGHT + ROW_SPACING);
        let bottom = top + ROW_HEIGHT;
        let y = if top < offset {
            top
        } else if height > 0.0 && bottom > offset + height {
            bottom - height
        } else {
            return Task::none();
        };
        operation::scroll_to(list_id(), scrollable::AbsoluteOffset { x: 0.0, y })
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, Message> {
        let search = text_input("Search apps", &self.query)
            .id(input_id())
            .on_input(Message::Query)
            .on_submit(Message::Activate(None))
            .padding([10, 14])
            .font(cfg.font())
            .size(cfg.font.size * 1.3);

        let list: Element<'_, Message> = if self.results.is_empty() {
            let msg = match (self.loaded || !self.apps.is_empty(), self.query.is_empty()) {
                (false, _) => "Loading…",
                (true, true) => "No apps found",
                (true, false) => "No matches",
            };
            container(theme::label(msg, cfg).color(cfg.colors.muted))
                .padding(12)
                .into()
        } else {
            scrollable(
                Column::with_children(
                    self.results
                        .iter()
                        .enumerate()
                        .map(|(i, &a)| self.row(cfg, &self.apps[a], i == self.selected, i)),
                )
                .spacing(ROW_SPACING)
                .padding(iced::Padding::ZERO.right(10)),
            )
            .id(list_id())
            .on_scroll(|v| Message::Scrolled(v.absolute_offset().y, v.bounds().height))
            .height(Length::Fill)
            .into()
        };

        container(column![search, list].spacing(12))
            .padding(14)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::panel(cfg))
            .into()
    }

    fn row<'a>(&'a self, cfg: &'a Config, a: &'a App, selected: bool, index: usize) -> Element<'a, Message> {
        let icon: Element<'_, Message> = match &a.icon {
            Some(p) if p.extension().is_some_and(|e| e == "svg") => {
                svg(svg::Handle::from_path(p)).width(ICON_SIZE).height(ICON_SIZE).into()
            }
            Some(p) => image(image::Handle::from_path(p))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .into(),
            None => container(theme::label("\u{f003b}", cfg).size(ICON_SIZE * 0.8))
                .width(ICON_SIZE)
                .center_x(ICON_SIZE)
                .into(),
        };
        let mut text = column![theme::label(a.name.as_str(), cfg)];
        if !a.description.is_empty() {
            let color = if selected {
                cfg.colors.background
            } else {
                cfg.colors.muted
            };
            text = text.push(
                theme::label(a.description.as_str(), cfg)
                    .size(cfg.font.size * 0.85)
                    .color(color),
            );
        }
        button(row![icon, text].spacing(12).align_y(Alignment::Center))
            .padding([6, 12])
            .width(Length::Fill)
            .height(ROW_HEIGHT)
            .style(theme::tile(cfg, selected))
            .on_press(Message::Activate(Some(index)))
            .into()
    }
}

fn surface(output: Option<&str>, cfg: &Config) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((cfg.launcher.width, cfg.launcher.height)),
        layer: Layer::Overlay,
        // Centered.
        anchor: Anchor::empty(),
        margin: Some((0, 0, 0, 0)),
        exclusive_zone: Some(0),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        events_transparent: false,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}
