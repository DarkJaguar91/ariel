//! Control center: a tabbed panel that drops down from the bar's edge.
//! Tabs: overview, calendar (with the weather), notifications, media, connections (Wi-Fi and Bluetooth pages), sound,
//! performance, battery. Each tab lives in its own file or folder; `ui.rs`
//! has the shared pieces.
//!
//! Opened from a bar widget it appears at that widget, otherwise where
//! `control_center.position` says. Either way it grows out of the bar, and
//! shrinks back into it on close (`crate::grow`). While shrinking it counts as
//! closed; only its surface is still there.
//!
//! The surface exists only while open, and is as tall as the tab (`crate::fit`).
//! Any click outside it closes it. Two things make that work:
//! - A transparent, full-screen *backdrop* surface sits just under the
//!   panel (both on the overlay layer, so they cover the bar and fullscreen
//!   apps too). Any press on it closes the panel.
//! - The panel is `on_demand`, so umbriel focuses it on map; losing focus
//!   (a keybind focusing a window, say) or Esc closes it too. iced_layershell
//!   may report that focus loss under another of our surfaces' ids, so any
//!   `Unfocused` counts. This relies on no other ariel surface ever taking
//!   keyboard focus.

mod battery;
mod calendar;
mod connections;
mod graph;
mod media;
mod notifications;
mod overview;
mod performance;
mod sound_tab;
mod ui;

pub use connections::Page;

use crate::app;
use crate::bar::spot::Spot;
use crate::config::{Config, PanelPosition, Position};
use crate::fit::Fit;
use crate::grow::{Grow, Origin, Span};
use crate::notifications::{Message as Notify, Notifications};
use crate::panel::Panel;
use crate::services::bluetooth::Bluetooth;
use crate::services::mpris::Player;
use crate::services::network::{self, Status};
use crate::services::power_profile::{self, Profiles};
use crate::services::sound::{self, Audio, Target};
use crate::services::{bluetooth, brightness};
use crate::theme::{self, Pill};
use iced::keyboard::{self, key};
use iced::widget::{Column, button, container, row, tooltip};
use iced::window::{self, Id};
use iced::{Element, Event, Length, Subscription, Task, time};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use std::time::Duration;

pub const NAMESPACE: &str = "ariel-control-center";
pub const BACKDROP_NAMESPACE: &str = "ariel-control-center-backdrop";

const GAP: i32 = 8;
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);
/// Taller content scrolls.
const MAX_HEIGHT: f32 = 640.0;
/// Width of the tab rail on the left, added to `control_center.width`.
const RAIL: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Overview,
    Calendar,
    Notifications,
    Media,
    Connections(Page),
    Sound,
    Performance,
    Battery,
}

impl Tab {
    /// Tabs in rail order.
    const ALL: [Tab; 8] = [
        Tab::Overview,
        Tab::Calendar,
        Tab::Notifications,
        Tab::Media,
        Tab::Connections(Page::Wifi),
        Tab::Sound,
        Tab::Performance,
        Tab::Battery,
    ];
    /// Everything `ariel msg control-center <name>` can open.
    const NAMED: [Tab; 9] = [
        Tab::Overview,
        Tab::Calendar,
        Tab::Notifications,
        Tab::Media,
        Tab::Connections(Page::Wifi),
        Tab::Connections(Page::Bluetooth),
        Tab::Sound,
        Tab::Performance,
        Tab::Battery,
    ];

    /// Name used by `ariel msg control-center <tab>`.
    pub fn name(self) -> &'static str {
        match self {
            Tab::Overview => "overview",
            Tab::Calendar => "calendar",
            Tab::Notifications => "notifications",
            Tab::Media => "media",
            Tab::Connections(Page::Wifi) => "wifi",
            Tab::Connections(Page::Bluetooth) => "bluetooth",
            Tab::Sound => "sound",
            Tab::Performance => "performance",
            Tab::Battery => "battery",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "connections" => return Some(Tab::Connections(Page::Wifi)),
            "weather" => return Some(Tab::Calendar),
            _ => {}
        }
        Self::NAMED.into_iter().find(|t| t.name() == name)
    }

    /// Same tab, ignoring the Connections page.
    fn same(self, other: Tab) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Calendar => "Calendar",
            Tab::Notifications => "Notifications",
            Tab::Media => "Media",
            Tab::Connections(_) => "Connections",
            Tab::Sound => "Sound",
            Tab::Performance => "Performance",
            Tab::Battery => "Battery",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::Overview => "\u{f062e}",
            Tab::Calendar => "\u{f00ed}",
            Tab::Notifications => "\u{f009a}",
            Tab::Media => "\u{f075a}",
            Tab::Connections(_) => "\u{f05a9}",
            Tab::Sound => "\u{f057e}",
            Tab::Performance => "\u{f0ee0}",
            Tab::Battery => "\u{f0079}",
        }
    }

    /// A guess at the panel's height for this tab, for the first time it's
    /// shown: layer surfaces need a size up front. `Fit` then finds the
    /// real one.
    fn height(self, cfg: &Config) -> u32 {
        match self {
            Tab::Overview => 370,
            Tab::Calendar if cfg.weather.enabled => calendar::HEIGHT,
            Tab::Calendar => calendar::HEIGHT_CALENDAR,
            Tab::Notifications | Tab::Media => 370,
            Tab::Connections(_) => 560,
            Tab::Sound => 560,
            Tab::Performance => 450,
            Tab::Battery => 480,
        }
    }
}

#[derive(Default)]
pub struct ControlCenter {
    panel: Panel,
    /// The bar widget it grows from, if one opened it.
    from: Option<Span>,
    tab: Tab,
    /// Height the surface was last given.
    height: u32,
    /// How tall each tab was when last shown.
    heights: Vec<(Tab, u32)>,
    /// Last Connections page shown, for the rail button.
    last_page: Page,
    /// Whether this machine has a battery; checked on open.
    has_battery: bool,
    /// Read on open; brightness has no change events.
    brightness: Option<u8>,
    /// Slider position while dragging, so sink updates arriving mid-drag
    /// don't make the handle jump.
    volume_drag: Option<f32>,
    profiles: Option<Profiles>,
    media: media::MediaTab,
    calendar: calendar::CalendarTab,
    performance: performance::Performance,
    battery: battery::BatteryTab,
    sound: sound_tab::SoundTab,
    connections: connections::Connections,
}

/// State from bar widgets that the tabs show.
pub struct Context<'a> {
    pub cfg: &'a Config,
    pub audio: Option<&'a Audio>,
    pub net: Option<&'a Status>,
    pub bt: Option<&'a Bluetooth>,
    pub notifications: &'a Notifications,
    /// The current one first.
    pub players: &'a [Player],
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Open on `tab`, at that bar widget if given; if already showing that
    /// tab, close.
    Open(Tab, Option<Spot>),
    /// Open on the overview, or close if open.
    Toggle(Option<Spot>),
    Select(Tab),
    /// Clicked outside, lost focus, or Esc.
    Dismiss,
    /// The panel has shrunk away; its surface can go.
    Gone(Id),
    /// The tab's content turned out this tall.
    Height(u32),
    Profiles(Option<Profiles>),
    Volume(f32),
    VolumeReleased,
    Brightness(f32),
    BrightnessSet(Result<u8, String>),
    SetWifi(bool),
    SetBluetooth {
        adapter: String,
        on: bool,
    },
    ToggleMute,
    SetProfile(String),
    Media(media::Message),
    Calendar(calendar::Message),
    Done(Result<(), String>),
    Performance(performance::Message),
    Battery(battery::Message),
    Sound(sound_tab::Message),
    Connections(connections::Message),
    /// For `crate::notifications`; the app passes it on.
    Notifications(Notify),
}

impl ControlCenter {
    pub fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    /// Whether `tab` is on screen.
    pub fn shows(&self, tab: Tab) -> bool {
        self.is_open() && self.tab == tab
    }

    /// Whether `id` is the panel, open or on its way out.
    pub fn owns(&self, id: Id) -> bool {
        self.panel.owns(id)
    }

    pub fn backdrop(&self) -> Option<Id> {
        self.panel.backdrop()
    }

    /// The bar measured the CPU's use over the last `seconds`. The
    /// Performance tab does its own while it's showing.
    pub fn cpu_sampled(&mut self, percent: f64, seconds: usize) {
        if !self.shows(Tab::Performance) {
            self.performance.sample(percent, seconds);
        }
    }

    /// Keep the slider in step when brightness changes through `ariel msg`.
    pub fn brightness_changed(&mut self, percent: u8) {
        if self.is_open() {
            self.brightness = Some(percent);
        }
    }

    /// A window closed. If it was the panel or its backdrop (say, the
    /// output went away), close the other half too.
    pub fn closed(&mut self, id: Id) -> Task<app::Message> {
        let ours = self.panel.owns(id);
        if !self.panel.closed(id) {
            return Task::none();
        }
        let leave = if ours { self.leave(self.tab) } else { Task::none() };
        Task::batch([self.close(), leave])
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![Subscription::run(power_profile::events).map(Message::Profiles)];
        if self.is_open() {
            subs.push(iced::event::listen_with(|event, _, _| match event {
                Event::Window(window::Event::Unfocused)
                | Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Escape),
                    ..
                }) => Some(Message::Dismiss),
                _ => None,
            }));
            match self.tab {
                Tab::Performance => subs.push(
                    time::every(Duration::from_secs(1)).map(|_| Message::Performance(performance::Message::Tick)),
                ),
                Tab::Battery => {
                    subs.push(time::every(Duration::from_secs(5)).map(|_| Message::Battery(battery::Message::Refresh)))
                }
                Tab::Media => {
                    subs.push(time::every(Duration::from_secs(1)).map(|_| Message::Media(media::Message::Tick)))
                }
                Tab::Connections(page) => subs.push(self.connections.subscription(page).map(Message::Connections)),
                Tab::Calendar => {
                    subs.push(time::every(Duration::from_secs(60)).map(|_| Message::Calendar(calendar::Message::Tick)))
                }
                Tab::Overview | Tab::Notifications | Tab::Sound => {}
            }
        }
        Subscription::batch(subs)
    }

    /// `output` is where to open (the focused output), if known; a pressed
    /// bar widget's own output comes first.
    pub fn update(
        &mut self,
        message: Message,
        cfg: &Config,
        output: Option<&str>,
        players: &[Player],
    ) -> Task<app::Message> {
        let done = |task: Task<Message>| task.map(app::Message::ControlCenter);
        match message {
            Message::Toggle(_) if self.is_open() => return self.close(),
            Message::Toggle(spot) => return self.open(Tab::Overview, spot, cfg, output, players),
            Message::Open(tab, _) if self.is_open() && self.tab == tab => return self.close(),
            Message::Open(tab, _) if self.is_open() => return self.select(tab, cfg, players),
            Message::Open(tab, spot) => return self.open(tab, spot, cfg, output, players),
            Message::Select(tab) => return self.select(tab, cfg, players),
            Message::Dismiss => return self.close(),
            Message::Gone(id) if self.panel.is_closing(id) => return self.finish(),
            Message::Gone(_) => {}
            Message::Height(height) => return self.resize(height, cfg),
            Message::Profiles(p) => self.profiles = p,
            Message::Volume(v) => {
                self.volume_drag = Some(v);
                sound::set_volume(Target::DefaultOutput, v.round() as u32);
            }
            Message::VolumeReleased => self.volume_drag = None,
            Message::Brightness(v) => {
                let target = v.round() as u8;
                if self.brightness == Some(target) {
                    return Task::none();
                }
                self.brightness = Some(target);
                let device = cfg.brightness.device.clone();
                return done(Task::perform(brightness::set(target, device), Message::BrightnessSet));
            }
            Message::BrightnessSet(Ok(_)) => {}
            Message::BrightnessSet(Err(e)) => eprintln!("ariel: brightness: {e}"),
            Message::SetWifi(on) => return done(Task::perform(network::set_wifi(on), Message::Done)),
            Message::SetBluetooth { adapter, on } => {
                return done(Task::perform(bluetooth::set_powered(adapter, on), Message::Done));
            }
            Message::ToggleMute => sound::toggle_mute(Target::DefaultOutput),
            Message::SetProfile(p) => return done(Task::perform(power_profile::set(p), Message::Done)),
            Message::Media(msg) => return done(self.media.update(msg, players).map(Message::Media)),
            Message::Calendar(msg) => return done(self.calendar.update(msg, cfg).map(Message::Calendar)),
            Message::Done(Err(e)) => eprintln!("ariel: control center: {e}"),
            Message::Done(Ok(())) | Message::Notifications(_) => {}
            Message::Performance(msg) => self.performance.update(msg),
            Message::Sound(msg) => self.sound.update(msg),
            Message::Connections(msg) => return done(self.connections.update(msg).map(Message::Connections)),
            Message::Battery(msg) => return done(self.battery.update(msg).map(Message::Battery)),
        }
        Task::none()
    }

    fn open(
        &mut self,
        tab: Tab,
        spot: Option<Spot>,
        cfg: &Config,
        output: Option<&str>,
        players: &[Player],
    ) -> Task<app::Message> {
        let output = spot.as_ref().map(|s| s.output.as_str()).or(output);
        let left = spot.as_ref().map(|s| left_at(s, width(cfg)));
        self.from = spot.as_ref().zip(left).map(|(s, left)| Span {
            x: s.x - left as f32,
            width: s.width,
        });
        // Reopened before the last one was gone.
        let finish = self.finish();
        self.has_battery = crate::services::battery::present();
        self.brightness = brightness::get(cfg.brightness.device.as_deref()).ok();
        let tab = self.available(tab);
        self.tab = tab;
        self.height = self.expected_height(tab, cfg);
        let surfaces = self.panel.open(
            crate::backdrop::surface(output, BACKDROP_NAMESPACE),
            surface(output, cfg, self.height, left),
        );
        Task::batch([finish, surfaces, self.enter(tab, cfg, players)])
    }

    fn close(&mut self) -> Task<app::Message> {
        self.volume_drag = None;
        self.panel.close(|id| app::Message::ControlCenter(Message::Gone(id)))
    }

    /// Remove the panel that was closing, if there is one. Its tab stays as
    /// it was until now, so it doesn't empty while still in view.
    fn finish(&mut self) -> Task<app::Message> {
        match self.panel.remove() {
            Some(task) => Task::batch([task, self.leave(self.tab)]),
            None => Task::none(),
        }
    }

    fn select(&mut self, tab: Tab, cfg: &Config, players: &[Player]) -> Task<app::Message> {
        let tab = self.available(tab);
        let Some(id) = self.panel.window() else {
            return Task::none();
        };
        if tab == self.tab {
            return Task::none();
        }
        let leave = self.leave(self.tab);
        self.tab = tab;
        self.height = self.expected_height(tab, cfg);
        Task::batch([
            leave,
            Task::done(app::Message::SizeChange {
                id,
                size: (width(cfg), self.height),
            }),
            self.enter(tab, cfg, players),
        ])
    }

    /// As tall as last time, or a guess.
    fn expected_height(&self, tab: Tab, cfg: &Config) -> u32 {
        let known = self.heights.iter().find(|(t, _)| *t == tab);
        known.map_or_else(|| tab.height(cfg), |(_, h)| *h)
    }

    /// Fit the surface to what the tab shows now.
    fn resize(&mut self, height: u32, cfg: &Config) -> Task<app::Message> {
        let Some(id) = self.panel.window() else {
            return Task::none();
        };
        self.height = height;
        self.heights.retain(|(t, _)| *t != self.tab);
        self.heights.push((self.tab, height));
        Task::done(app::Message::SizeChange {
            id,
            size: (width(cfg), height),
        })
    }

    /// Stop whatever a tab started when it stops being visible.
    fn leave(&mut self, tab: Tab) -> Task<app::Message> {
        match tab {
            Tab::Connections(page) => self
                .connections
                .hide(page)
                .map(|m| app::Message::ControlCenter(Message::Connections(m))),
            Tab::Media => {
                self.media.hide();
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// `tab`, unless this machine can't show it.
    fn available(&self, tab: Tab) -> Tab {
        if tab == Tab::Battery && !self.has_battery {
            Tab::Overview
        } else {
            tab
        }
    }

    /// Start whatever a tab needs when it becomes visible.
    fn enter(&mut self, tab: Tab, cfg: &Config, players: &[Player]) -> Task<app::Message> {
        match tab {
            Tab::Performance => {
                self.performance.start();
                Task::none()
            }
            Tab::Battery => self
                .battery
                .start()
                .map(|m| app::Message::ControlCenter(Message::Battery(m))),
            Tab::Connections(page) => {
                self.last_page = page;
                self.connections
                    .show(page)
                    .map(|m| app::Message::ControlCenter(Message::Connections(m)))
            }
            Tab::Media => self.players_changed(players),
            Tab::Calendar => self
                .calendar
                .show(cfg)
                .map(|m| app::Message::ControlCenter(Message::Calendar(m))),
            Tab::Overview | Tab::Notifications | Tab::Sound => Task::none(),
        }
    }

    /// Players changed: the Media tab needs their covers.
    pub fn players_changed(&mut self, players: &[Player]) -> Task<app::Message> {
        if !self.shows(Tab::Media) {
            return Task::none();
        }
        self.media
            .show(players)
            .map(|m| app::Message::ControlCenter(Message::Media(m)))
    }

    pub fn view<'a>(&'a self, id: Id, ctx: Context<'a>) -> Element<'a, Message> {
        let cfg = ctx.cfg;
        let tabs = Tab::ALL.into_iter().filter(|t| *t != Tab::Battery || self.has_battery);
        let rail = Column::with_children(tabs.map(|tab| {
            let here = tab.same(self.tab);
            let kind = if here { Pill::Here } else { Pill::Empty };
            // The Connections button goes back to the page last shown.
            let tab = match tab {
                Tab::Connections(_) => Tab::Connections(self.last_page),
                t => t,
            };
            // The glyphs differ in width; the highlights shouldn't.
            let b = button(
                ui::icon(cfg, tab.icon())
                    .size(cfg.font.size * 1.4)
                    .center()
                    .width(Length::Fill),
            )
            .width(38)
            .padding([6, 0])
            .style(theme::pill(cfg, kind))
            .on_press(Message::Select(tab));
            if here {
                return b.into();
            }
            // They cover the page, so not while just passing by.
            tooltip(
                b,
                container(theme::label(tab.title(), cfg))
                    .padding([4, 8])
                    .style(theme::panel(cfg)),
                tooltip::Position::Right,
            )
            .delay(TOOLTIP_DELAY)
            .into()
        }))
        .spacing(6);

        let content: Element<'_, Message> = match self.tab {
            Tab::Overview => overview::view(self, &ctx),
            Tab::Notifications => notifications::view(&ctx),
            Tab::Media => self.media.view(cfg, ctx.players),
            Tab::Calendar => self.calendar.view(cfg),
            Tab::Sound => self.sound.view(cfg, ctx.audio),
            Tab::Connections(page) => self.connections.view(cfg, page, ctx.bt),
            Tab::Performance => self.performance.view(cfg),
            Tab::Battery => self.battery.view(cfg, self.profiles.as_ref()),
        };

        let content = container(
            row![
                rail,
                Column::new()
                    .push(ui::heading(cfg, self.tab.title()).size(cfg.font.size))
                    .push(content)
                    .spacing(12)
                    .width(Length::Fill),
            ]
            .spacing(14),
        )
        .padding(14)
        .width(Length::Fill);
        let style = theme::panel(cfg)(&theme::iced_theme(cfg));
        let panel = Grow::new(content, Origin::Edge(cfg.bar.position, self.from), style)
            .closing(self.panel.is_closing(id).then_some(Message::Gone(id)));
        Fit::new(panel, cfg.bar.position, MAX_HEIGHT)
            .on_change(self.height, Message::Height)
            .into()
    }
}

/// The backdrop: invisible, closes the panel on any button.
pub fn backdrop_view<'a>() -> Element<'a, Message> {
    crate::backdrop::view(Message::Dismiss)
}

fn width(cfg: &Config) -> u32 {
    cfg.control_center.width + RAIL
}

/// Left margin that centres a panel this wide on `spot`, kept on screen.
fn left_at(spot: &Spot, width: u32) -> i32 {
    let centred = spot.x + (spot.width - width as f32) / 2.0;
    let last = spot.bar_width - width as f32 - GAP as f32;
    centred.min(last).max(GAP as f32).round() as i32
}

/// `left`: distance from the left edge, instead of the configured position.
fn surface(output: Option<&str>, cfg: &Config, height: u32, left: Option<i32>) -> NewLayerShellSettings {
    let vertical = match cfg.bar.position {
        Position::Top => Anchor::Top,
        Position::Bottom => Anchor::Bottom,
    };
    let horizontal = match (left, cfg.control_center.position) {
        (Some(_), _) | (None, PanelPosition::Left) => Anchor::Left,
        (None, PanelPosition::Right) => Anchor::Right,
        (None, PanelPosition::Center) => Anchor::empty(),
    };
    NewLayerShellSettings {
        size: Some((width(cfg), height)),
        layer: Layer::Overlay,
        anchor: vertical | horizontal,
        // Top, right, bottom, left.
        margin: Some((GAP, GAP, GAP, left.unwrap_or(GAP))),
        // 0: stay clear of the bars' exclusive zones without reserving space.
        exclusive_zone: Some(0),
        keyboard_interactivity: KeyboardInteractivity::OnDemand,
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
    use super::{Tab, left_at};
    use crate::bar::spot::Spot;

    #[test]
    fn opens_centred_on_the_widget_but_on_screen() {
        let at = |x, width| {
            let spot = Spot {
                output: "TEST".into(),
                x,
                width,
                bar_width: 1920.0,
            };
            left_at(&spot, 440)
        };
        assert_eq!(at(940.0, 40.0), 740);
        assert_eq!(at(4.0, 30.0), 8);
        assert_eq!(at(1890.0, 20.0), 1920 - 440 - 8);
    }

    #[test]
    fn tab_names_round_trip() {
        for tab in Tab::NAMED {
            assert_eq!(Tab::from_name(tab.name()), Some(tab));
        }
        assert_eq!(Tab::from_name("nope"), None);
        assert_eq!(Tab::from_name("weather"), Some(Tab::Calendar));
        assert_eq!(Tab::from_name("connections"), Tab::from_name("wifi"));
    }
}
