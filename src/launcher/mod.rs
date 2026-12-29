//! App launcher: a centered search box over every installed app. Type to
//! filter (ranking in `matching.rs`), arrows to move, Enter or click to launch, Esc or click
//! outside to close. Opened with `ariel msg launcher` or the bar button.
//!
//! The app list is re-read on every open (a few ms), so new installs show up
//! without a restart. Like the control center, the surface only exists while
//! open, with a backdrop under it to catch outside clicks. It takes the
//! keyboard exclusively, since typing is the whole point.

mod history;
mod matching;

use crate::app;
use crate::config::{Config, Position};
use crate::fit::Fit;
use crate::grow::{Grow, Origin};
use crate::panel::Panel;
use crate::pick::pick;
use crate::services::apps::{self, App};
use crate::theme;
use history::History;
use iced::keyboard::{self, key};
use iced::widget::{Column, Id, button, column, container, image, operation, row, scrollable, svg, text_input};
use iced::window;
use iced::{Alignment, Element, Event, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use matching::Target;

pub const NAMESPACE: &str = "ariel-launcher";
const BACKDROP_NAMESPACE: &str = "ariel-launcher-backdrop";
/// Results drawn at most; more than a screenful is never useful.
const MAX_RESULTS: usize = 60;
/// Most points an app's use adds to its match (0–100).
const MAX_USED: f64 = 18.0;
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
    panel: Panel,
    apps: Vec<App>,
    /// For matching, same order as `apps`.
    targets: Vec<Target>,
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
    /// The panel has shrunk away; its surface can go.
    Gone(window::Id),
    Opened(window::Id),
    Loaded(Vec<App>),
    Query(String),
    Move(i32),
    /// The pointer moved to this result.
    Point(usize),
    /// Launch the selected result, or the one at this index.
    Activate(Option<usize>),
    Scrolled(f32, f32),
    Launched(Result<(), String>),
}

impl Launcher {
    /// Whether `id` is the panel, open or on its way out.
    pub fn owns(&self, id: window::Id) -> bool {
        self.panel.owns(id)
    }

    pub fn backdrop(&self) -> Option<window::Id> {
        self.panel.backdrop()
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    pub fn closed(&mut self, id: window::Id) -> Task<app::Message> {
        if self.panel.closed(id) {
            self.close()
        } else {
            Task::none()
        }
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
            Message::Gone(id) if self.panel.is_closing(id) => return self.panel.remove().unwrap_or_else(Task::none),
            Message::Gone(_) => {}
            // Focus the search box once the surface exists.
            Message::Opened(id) if Some(id) == self.panel.window() => return operation::focus(input_id()),
            Message::Opened(_) => {}
            Message::Loaded(apps) => {
                self.targets = apps.iter().map(|a| Target::new(&a.name, &a.search)).collect();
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
            Message::Point(index) if index < self.results.len() => self.selected = index,
            Message::Point(_) => {}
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
        // Reopened before the last one was gone.
        let last = self.panel.remove().unwrap_or_else(Task::none);
        self.query.clear();
        self.selected = 0;
        self.scroll = (0.0, 0.0);
        if self.history.is_none() {
            self.history = Some(History::load());
        }
        // Show the previous list right away; the fresh scan replaces it.
        self.search();
        let surfaces = self.panel.open(
            crate::backdrop::surface(output, BACKDROP_NAMESPACE),
            surface(output, cfg),
        );
        Task::batch([
            last,
            surfaces,
            Task::perform(apps::load(), |a| app::Message::Launcher(Message::Loaded(a))),
        ])
    }

    fn close(&mut self) -> Task<app::Message> {
        self.panel.close(|id| app::Message::Launcher(Message::Gone(id)))
    }

    /// Rank apps against the query (or by frecency when it's empty).
    fn search(&mut self) {
        let history = self.history.as_ref();
        let frecency = |a: &App| history.map_or(0.0, |h| h.score(&a.id));
        let query = self.query.trim();

        let mut scored: Vec<(f64, usize)> = if query.is_empty() {
            self.apps.iter().enumerate().map(|(i, a)| (frecency(a), i)).collect()
        } else {
            self.targets
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    // Use settles close calls; a clearly better match wins.
                    let used = frecency(&self.apps[i]).min(MAX_USED);
                    Some((t.score(query)? + used, i))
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

    pub fn view<'a>(&'a self, id: window::Id, cfg: &'a Config) -> Element<'a, Message> {
        let search = text_input("Search apps", &self.query)
            .id(input_id())
            .on_input(Message::Query)
            .on_submit(Message::Activate(None))
            .padding([10, 14])
            .font(cfg.font())
            .size(cfg.font.size * 1.3)
            .style(theme::field(cfg));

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
            theme::scroll(
                cfg,
                Column::with_children(
                    self.results
                        .iter()
                        .enumerate()
                        .map(|(i, &a)| self.row(cfg, &self.apps[a], i == self.selected, i)),
                )
                .spacing(ROW_SPACING),
            )
            .id(list_id())
            .on_scroll(|v| Message::Scrolled(v.absolute_offset().y, v.bounds().height))
            .into()
        };

        let content = container(column![search, list].spacing(12))
            .padding(14)
            .width(Length::Fill);
        let style = theme::panel(cfg)(&theme::iced_theme(cfg));
        let panel =
            Grow::new(content, Origin::Center, style).closing(self.panel.is_closing(id).then_some(Message::Gone(id)));
        // From the top, so the search box stays put as results come and go.
        Fit::new(panel, Position::Top, cfg.launcher.height as f32)
            .on_outside(Message::Dismiss)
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
                theme::on_accent(&cfg.colors)
            } else {
                cfg.colors.muted
            };
            text = text.push(
                theme::label(a.description.as_str(), cfg)
                    .size(cfg.font.size * 0.85)
                    .color(color),
            );
        }
        let row = button(
            row![icon, text]
                .spacing(12)
                .height(Length::Fill)
                .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .style(theme::list_row(cfg, selected))
        .on_press(Message::Activate(Some(index)));
        pick(row, selected, Message::Point(index)).into()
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
