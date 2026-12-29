//! Control center: a tabbed panel that drops down from the bar's edge.
//! Tabs: overview, notifications, media, connections (Wi-Fi and Bluetooth pages), sound,
//! performance, battery. Each tab lives in its own file or folder; `ui.rs`
//! has the shared pieces.
//!
//! The surface exists only while open, and resizes to each tab's height.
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
mod connections;
mod media;
mod notifications;
mod overview;
mod performance;
mod sound_tab;
mod ui;

pub use connections::Page;

use crate::app;
use crate::config::{Config, PanelPosition, Position};
use crate::notifications::{Message as Notify, Notifications};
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
/// Width of the tab rail on the left, added to `control_center.width`.
const RAIL: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Overview,
    Notifications,
    Media,
    Connections(Page),
    Sound,
    Performance,
    Battery,
}

impl Tab {
    /// Tabs in rail order.
    const ALL: [Tab; 7] = [
        Tab::Overview,
        Tab::Notifications,
        Tab::Media,
        Tab::Connections(Page::Wifi),
        Tab::Sound,
        Tab::Performance,
        Tab::Battery,
    ];
    /// Everything `ariel msg control-center <name>` can open.
    const NAMED: [Tab; 8] = [
        Tab::Overview,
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
        if name == "connections" {
            return Some(Tab::Connections(Page::Wifi));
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
            Tab::Notifications => "\u{f009a}",
            Tab::Media => "\u{f075a}",
            Tab::Connections(_) => "\u{f05a9}",
            Tab::Sound => "\u{f057e}",
            Tab::Performance => "\u{f0ee0}",
            Tab::Battery => "\u{f0079}",
        }
    }

    /// Panel height for this tab. Layer surfaces need a size up front.
    fn height(self) -> u32 {
        match self {
            Tab::Overview => 320,
            Tab::Notifications => 560,
            Tab::Media => 500,
            Tab::Connections(_) => 560,
            Tab::Sound => 560,
            Tab::Performance => 450,
            Tab::Battery => 480,
        }
    }
}

#[derive(Default)]
pub struct ControlCenter {
    window: Option<Id>,
    /// Full-screen click catcher under the panel (see the module docs).
    backdrop: Option<Id>,
    tab: Tab,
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
    /// Open on `tab`; if already showing that tab, close.
    Open(Tab),
    /// Open on the overview, or close if open.
    Toggle,
    Select(Tab),
    /// Clicked outside, lost focus, or Esc.
    Dismiss,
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
        self.window.is_some()
    }

    /// Whether `tab` is on screen.
    pub fn shows(&self, tab: Tab) -> bool {
        self.is_open() && self.tab == tab
    }

    pub fn window(&self) -> Option<Id> {
        self.window
    }

    pub fn backdrop(&self) -> Option<Id> {
        self.backdrop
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
        if self.window == Some(id) {
            self.window = None;
            return self.close();
        }
        if self.backdrop == Some(id) {
            self.backdrop = None;
            return self.close();
        }
        Task::none()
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
                Tab::Overview | Tab::Notifications | Tab::Sound => {}
            }
        }
        Subscription::batch(subs)
    }

    /// `output` is where to open (the focused output), if known.
    pub fn update(
        &mut self,
        message: Message,
        cfg: &Config,
        output: Option<&str>,
        players: &[Player],
    ) -> Task<app::Message> {
        let done = |task: Task<Message>| task.map(app::Message::ControlCenter);
        match message {
            Message::Toggle if self.is_open() => return self.close(),
            Message::Toggle => return self.open(Tab::Overview, cfg, output, players),
            Message::Open(tab) if self.is_open() && self.tab == tab => return self.close(),
            Message::Open(tab) if self.is_open() => return self.select(tab, cfg, players),
            Message::Open(tab) => return self.open(tab, cfg, output, players),
            Message::Select(tab) => return self.select(tab, cfg, players),
            Message::Dismiss => return self.close(),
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
            Message::Done(Err(e)) => eprintln!("ariel: control center: {e}"),
            Message::Done(Ok(())) | Message::Notifications(_) => {}
            Message::Performance(msg) => self.performance.update(msg),
            Message::Sound(msg) => self.sound.update(msg),
            Message::Connections(msg) => return done(self.connections.update(msg).map(Message::Connections)),
            Message::Battery(msg) => return done(self.battery.update(msg).map(Message::Battery)),
        }
        Task::none()
    }

    fn open(&mut self, tab: Tab, cfg: &Config, output: Option<&str>, players: &[Player]) -> Task<app::Message> {
        let (panel, backdrop) = (Id::unique(), Id::unique());
        self.window = Some(panel);
        self.backdrop = Some(backdrop);
        self.has_battery = crate::services::battery::present();
        self.brightness = brightness::get(cfg.brightness.device.as_deref()).ok();
        let tab = self.available(tab);
        self.tab = tab;
        // Backdrop first: on the same layer, later surfaces stack on top.
        Task::batch([
            Task::done(app::Message::NewLayerShell {
                settings: crate::backdrop::surface(output, BACKDROP_NAMESPACE),
                id: backdrop,
            }),
            Task::done(app::Message::NewLayerShell {
                settings: surface(output, cfg, tab),
                id: panel,
            }),
            self.enter(tab, players),
        ])
    }

    /// Close the panel and backdrop (whichever are still open).
    fn close(&mut self) -> Task<app::Message> {
        self.volume_drag = None;
        let leave = self.leave(self.tab);
        let windows = [self.window.take(), self.backdrop.take()];
        Task::batch(windows.into_iter().flatten().map(window::close).chain([leave]))
    }

    fn select(&mut self, tab: Tab, cfg: &Config, players: &[Player]) -> Task<app::Message> {
        let tab = self.available(tab);
        let Some(id) = self.window else { return Task::none() };
        if tab == self.tab {
            return Task::none();
        }
        let leave = self.leave(self.tab);
        self.tab = tab;
        Task::batch([
            leave,
            Task::done(app::Message::SizeChange {
                id,
                size: size(cfg, tab),
            }),
            self.enter(tab, players),
        ])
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
    fn enter(&mut self, tab: Tab, players: &[Player]) -> Task<app::Message> {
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

    pub fn view<'a>(&'a self, ctx: Context<'a>) -> Element<'a, Message> {
        let cfg = ctx.cfg;
        let tabs = Tab::ALL.into_iter().filter(|t| *t != Tab::Battery || self.has_battery);
        let rail = Column::with_children(tabs.map(|tab| {
            let kind = if tab.same(self.tab) { Pill::Focused } else { Pill::Empty };
            // The Connections button goes back to the page last shown.
            let tab = match tab {
                Tab::Connections(_) => Tab::Connections(self.last_page),
                t => t,
            };
            let b = button(ui::icon(cfg, tab.icon()).size(cfg.font.size * 1.4))
                .padding([6, 10])
                .style(theme::pill(cfg, kind))
                .on_press(Message::Select(tab));
            tooltip(
                b,
                container(theme::label(tab.title(), cfg))
                    .padding([4, 8])
                    .style(theme::panel(cfg)),
                tooltip::Position::Right,
            )
            .into()
        }))
        .spacing(6);

        let content: Element<'_, Message> = match self.tab {
            Tab::Overview => overview::view(self, &ctx),
            Tab::Notifications => notifications::view(&ctx),
            Tab::Media => self.media.view(cfg, ctx.players),
            Tab::Sound => self.sound.view(cfg, ctx.audio),
            Tab::Connections(page) => self.connections.view(cfg, page, ctx.bt),
            Tab::Performance => self.performance.view(cfg),
            Tab::Battery => self.battery.view(cfg, self.profiles.as_ref()),
        };

        container(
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
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::panel(cfg))
        .into()
    }
}

/// The backdrop: invisible, closes the panel on any button.
pub fn backdrop_view<'a>() -> Element<'a, Message> {
    crate::backdrop::view(Message::Dismiss)
}

fn size(cfg: &Config, tab: Tab) -> (u32, u32) {
    (cfg.control_center.width + RAIL, tab.height())
}

fn surface(output: Option<&str>, cfg: &Config, tab: Tab) -> NewLayerShellSettings {
    let vertical = match cfg.bar.position {
        Position::Top => Anchor::Top,
        Position::Bottom => Anchor::Bottom,
    };
    let horizontal = match cfg.control_center.position {
        PanelPosition::Left => Anchor::Left,
        PanelPosition::Right => Anchor::Right,
        PanelPosition::Center => Anchor::empty(),
    };
    NewLayerShellSettings {
        size: Some(size(cfg, tab)),
        layer: Layer::Overlay,
        anchor: vertical | horizontal,
        margin: Some((GAP, GAP, GAP, GAP)),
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
    use super::Tab;

    #[test]
    fn tab_names_round_trip() {
        for tab in Tab::NAMED {
            assert_eq!(Tab::from_name(tab.name()), Some(tab));
        }
        assert_eq!(Tab::from_name("nope"), None);
        assert_eq!(Tab::from_name("connections"), Tab::from_name("wifi"));
    }
}
