//! Top-level state: owns the config, the widgets and one bar surface per output.

use crate::bar;
use crate::config::{self, Config};
use crate::ipc::{self, Command};
use crate::osd::{self, Osd};
use crate::services::{brightness, sound as sound_service};
use crate::services::umbriel;
use crate::theme;
use crate::widgets::{Kind, battery, bluetooth, clock, network, performance, sound, workspaces};
use iced::window::Id;
use iced::{Element, Subscription, Task, Theme, window};
use iced_layershell::to_layer_message;
use std::collections::{HashMap, HashSet};

pub struct App {
    pub config: Config,
    /// Last reload error, shown in the bar until a good config loads.
    pub config_error: Option<String>,
    /// Bar surface for each output, by window id.
    bars: HashMap<Id, String>,
    pub clock: clock::Clock,
    pub workspaces: workspaces::Workspaces,
    pub battery: battery::BatteryWidget,
    pub sound: sound::SoundWidget,
    pub network: network::NetworkWidget,
    pub bluetooth: bluetooth::BluetoothWidget,
    pub performance: performance::Performance,
    osd: Osd,
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    Config(config::watch::Event),
    Umbriel(umbriel::Event),
    WindowClosed(Id),
    Clock(clock::Message),
    Workspaces(workspaces::Message),
    Battery(battery::Message),
    Sound(sound::Message),
    Network(network::Message),
    Bluetooth(bluetooth::Message),
    Performance(performance::Message),
    Command(Command),
    BrightnessChanged(Result<u8, String>),
    Osd(osd::Message),
}

impl App {
    pub fn new(config: Config, config_error: Option<String>) -> (Self, Task<Message>) {
        let app = Self {
            config,
            config_error,
            bars: HashMap::new(),
            clock: clock::Clock::new(),
            workspaces: workspaces::Workspaces::new(),
            battery: battery::BatteryWidget::new(),
            sound: sound::SoundWidget::new(),
            network: network::NetworkWidget::new(),
            bluetooth: bluetooth::BluetoothWidget::new(),
            performance: performance::Performance::new(),
            osd: Osd::default(),
        };
        (app, Task::none())
    }

    pub fn namespace() -> String {
        "ariel".into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            Subscription::run(config::watch::events).map(Message::Config),
            Subscription::run(umbriel::events).map(Message::Umbriel),
            window::close_events().map(Message::WindowClosed),
            Subscription::run(ipc::server::events).map(Message::Command),
            // Always on: volume keys and the OSD need it even without the widget.
            self.sound.subscription().map(Message::Sound),
        ];
        // Only run the backends for widgets that are actually in the bar.
        let bar = &self.config.bar;
        let wanted = [
            (Kind::Clock, self.clock.subscription().map(Message::Clock)),
            (Kind::Battery, self.battery.subscription().map(Message::Battery)),
            (Kind::Network, self.network.subscription().map(Message::Network)),
            (Kind::Bluetooth, self.bluetooth.subscription().map(Message::Bluetooth)),
            (
                Kind::Performance,
                self.performance.subscription(&self.config).map(Message::Performance),
            ),
        ];
        subs.extend(wanted.into_iter().filter(|(kind, _)| bar.uses(*kind)).map(|(_, sub)| sub));
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Config(config::watch::Event::Loaded(cfg)) => self.apply_config(*cfg),
            Message::Config(config::watch::Event::Failed(e)) => {
                eprintln!("ariel: config not reloaded: {e}");
                self.config_error = Some(e);
                Task::none()
            }
            Message::Umbriel(umbriel::Event::Outputs(outputs)) => self.sync_bars(&outputs),
            Message::Umbriel(umbriel::Event::Workspaces(list)) => {
                self.update(Message::Workspaces(workspaces::Message::Updated(list)))
            }
            Message::Umbriel(umbriel::Event::Disconnected) => {
                self.update(Message::Workspaces(workspaces::Message::Disconnected))
            }
            Message::WindowClosed(id) => {
                self.bars.remove(&id);
                self.osd.closed(id);
                Task::none()
            }
            Message::Clock(msg) => {
                self.clock.update(msg);
                Task::none()
            }
            Message::Workspaces(msg) => self.workspaces.update(msg).map(Message::Workspaces),
            Message::Battery(msg) => {
                self.battery.update(msg);
                Task::none()
            }
            Message::Sound(msg) => {
                let before = self.sound.sink().cloned();
                self.sound.update(msg, &self.config);
                // Any change after the first snapshot, from keys, the bar or
                // another app, pops the OSD.
                match (before, self.sound.sink()) {
                    (Some(old), Some(new)) if old != *new => self.show_volume(),
                    _ => Task::none(),
                }
            }
            Message::Network(msg) => {
                self.network.update(msg);
                Task::none()
            }
            Message::Bluetooth(msg) => self.bluetooth.update(msg).map(Message::Bluetooth),
            Message::Performance(msg) => {
                self.performance.update(msg, &self.config);
                Task::none()
            }
            Message::Command(cmd) => self.command(cmd),
            Message::BrightnessChanged(Ok(percent)) => {
                let output = self.workspaces.focused_output();
                self.osd.show(osd::Content::Brightness { percent }, output, &self.config)
            }
            Message::BrightnessChanged(Err(e)) => {
                eprintln!("ariel: brightness: {e}");
                Task::none()
            }
            Message::Osd(msg) => self.osd.update(msg),
            // Layer-shell control messages generated by `to_layer_message`;
            // iced_layershell handles them before they reach us.
            _ => Task::none(),
        }
    }

    fn command(&mut self, cmd: Command) -> Task<Message> {
        let sound = &self.config.sound;
        let step = i32::from(sound.step);
        let brightness = |delta: i32| {
            Task::perform(
                brightness::adjust(delta, self.config.brightness.device.clone()),
                Message::BrightnessChanged,
            )
        };
        match cmd {
            Command::VolumeUp => sound_service::adjust_volume(step, u32::from(sound.max)),
            Command::VolumeDown => sound_service::adjust_volume(-step, u32::from(sound.max)),
            Command::VolumeMute => sound_service::toggle_mute(),
            Command::BrightnessUp => return brightness(i32::from(self.config.brightness.step)),
            Command::BrightnessDown => return brightness(-i32::from(self.config.brightness.step)),
        }
        // Show the current level right away, even if it can't change (already
        // at max); the sink update that follows refreshes it.
        self.show_volume()
    }

    fn show_volume(&mut self) -> Task<Message> {
        let Some(sink) = self.sound.sink() else {
            return Task::none();
        };
        let content = osd::Content::Volume {
            percent: sink.volume,
            muted: sink.muted,
        };
        let output = self.workspaces.focused_output();
        self.osd.show(content, output, &self.config)
    }

    /// Swap in a new config. Colours, fonts and layout apply on the next
    /// redraw; surface geometry changes have to be sent to each bar.
    fn apply_config(&mut self, new: Config) -> Task<Message> {
        let old = std::mem::replace(&mut self.config, new);
        self.config_error = None;

        let bar = &self.config.bar;
        if (old.bar.position, old.bar.height) == (bar.position, bar.height) {
            return Task::none();
        }
        Task::batch(self.bars.keys().flat_map(|&id| {
            [
                Task::done(Message::AnchorSizeChange {
                    id,
                    anchor: bar::anchor(bar.position),
                    size: (0, bar.height),
                }),
                Task::done(Message::ExclusiveZoneChange {
                    id,
                    zone_size: bar.height as i32,
                }),
            ]
        }))
    }

    /// Open a bar on each enabled output that lacks one; close bars whose
    /// output went away or was disabled.
    fn sync_bars(&mut self, outputs: &[umbriel::Output]) -> Task<Message> {
        let wanted: HashSet<&str> = outputs
            .iter()
            .filter(|o| o.enabled)
            .map(|o| o.name.as_str())
            .collect();
        let have: HashSet<String> = self.bars.values().cloned().collect();

        let mut tasks = Vec::new();

        let stale: Vec<Id> = self
            .bars
            .iter()
            .filter(|(_, out)| !wanted.contains(out.as_str()))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.bars.remove(&id);
            tasks.push(window::close(id));
        }

        for output in wanted.into_iter().filter(|o| !have.contains(*o)) {
            let id = Id::unique();
            self.bars.insert(id, output.to_owned());
            tasks.push(Task::done(Message::NewLayerShell {
                settings: bar::surface(output, &self.config),
                id,
            }));
        }

        Task::batch(tasks)
    }

    pub fn view(&self, id: Id) -> Element<'_, Message> {
        if self.osd.window() == Some(id) {
            return self.osd.view(&self.config);
        }
        match self.bars.get(&id) {
            Some(output) => bar::view(self, output),
            None => iced::widget::row![].into(),
        }
    }

    pub fn theme(&self, _id: Id) -> Theme {
        theme::iced_theme(&self.config)
    }

    pub fn style(&self, _theme: &Theme) -> iced::theme::Style {
        iced::theme::Style {
            // Each surface paints its own background (see bar::view).
            background_color: iced::Color::TRANSPARENT,
            text_color: self.config.colors.foreground,
        }
    }
}
