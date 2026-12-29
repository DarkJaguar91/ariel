//! Top-level state: owns the config, the widgets and one bar surface per output.

use crate::bar;
use crate::bar::spot::Spot;
use crate::bar::widgets::{
    Kind, battery, bluetooth, clock, control_center as cc_button, launcher_button, media, network,
    notifications as notifications_widget, performance, recording as recording_widget, sound, workspaces,
};
use crate::capture::{
    recording::{self, Recorder},
    screenshot::{self, Screenshot},
};
use crate::clipboard::{self, Clipboard};
use crate::config::{self, Config};
use crate::control_center::{self, ControlCenter};
use crate::idle;
use crate::ipc::{self, Command};
use crate::launcher::{self, Launcher};
use crate::notifications::{self, Notifications};
use crate::osd::{self, Osd};
use crate::palette::{self, Palette};
use crate::services::umbriel;
use crate::services::{brightness, mpris, sound as sound_service};
use crate::theme;
use crate::wallpaper::{
    self, Wallpaper,
    selector::{self as wallpaper_selector, Selector},
};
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
    /// Bar widget last pressed. What it opens takes it, to appear there.
    pressed: Option<Spot>,
    pub clock: clock::Clock,
    pub workspaces: workspaces::Workspaces,
    pub battery: battery::BatteryWidget,
    pub sound: sound::SoundWidget,
    pub network: network::NetworkWidget,
    pub bluetooth: bluetooth::BluetoothWidget,
    pub performance: performance::Performance,
    pub media: media::MediaWidget,
    osd: Osd,
    pub control_center_button: cc_button::ControlCenterButton,
    control_center: ControlCenter,
    pub launcher_button: launcher_button::LauncherButton,
    launcher: Launcher,
    clipboard: Clipboard,
    wallpaper: Wallpaper,
    palette: Palette,
    wallpaper_selector: Selector,
    screenshot: Screenshot,
    pub recorder: Recorder,
    pub recording: recording_widget::RecordingWidget,
    idle: idle::Idle,
    pub notifications: Notifications,
    pub notifications_widget: notifications_widget::NotificationsWidget,
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    Config(config::watch::Event),
    Umbriel(umbriel::Event),
    WindowClosed(Id),
    /// A press on a bar widget, sent ahead of the widget's own message.
    BarPressed(Spot),
    Clock(clock::Message),
    Workspaces(workspaces::Message),
    Battery(battery::Message),
    Sound(sound::Message),
    Network(network::Message),
    Bluetooth(bluetooth::Message),
    Performance(performance::Message),
    Media(media::Message),
    Command(Command),
    BrightnessChanged(Result<u8, String>),
    Osd(osd::Message),
    ControlCenterButton(cc_button::Message),
    ControlCenter(control_center::Message),
    LauncherButton(launcher_button::Message),
    Launcher(launcher::Message),
    Clipboard(clipboard::Message),
    Wallpaper(wallpaper::Message),
    Palette(palette::Message),
    WallpaperSelector(wallpaper_selector::Message),
    Screenshot(screenshot::Message),
    Recorder(recording::Message),
    Recording(recording_widget::Message),
    /// Show a short message in the OSD.
    Notice(osd::Content),
    Idle(idle::Message),
    Notifications(notifications::Message),
    NotificationsWidget(notifications_widget::Message),
}

impl App {
    pub fn new(mut config: Config, config_error: Option<String>) -> (Self, Task<Message>) {
        let palette = Palette::new(&config);
        config.resolve_colors(palette.scheme(&config));
        let app = Self {
            config,
            config_error,
            bars: HashMap::new(),
            pressed: None,
            clock: clock::Clock::new(),
            workspaces: workspaces::Workspaces::new(),
            battery: battery::BatteryWidget::new(),
            sound: sound::SoundWidget::new(),
            network: network::NetworkWidget::new(),
            bluetooth: bluetooth::BluetoothWidget::new(),
            performance: performance::Performance::new(),
            media: media::MediaWidget::default(),
            osd: Osd::default(),
            control_center_button: cc_button::ControlCenterButton,
            control_center: ControlCenter::default(),
            launcher_button: launcher_button::LauncherButton,
            launcher: Launcher::default(),
            clipboard: Clipboard::default(),
            wallpaper: Wallpaper::default(),
            palette,
            wallpaper_selector: Selector::default(),
            screenshot: Screenshot::default(),
            recorder: Recorder::default(),
            recording: recording_widget::RecordingWidget,
            idle: idle::Idle::default(),
            notifications: Notifications::default(),
            notifications_widget: notifications_widget::NotificationsWidget,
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
            // Always on too: the media keys.
            self.media
                .subscription(
                    &self.config,
                    self.sound.output().map(|o| o.name.as_str()),
                    self.config.bar.uses(Kind::Media),
                )
                .map(Message::Media),
            // Power profiles, for the panel.
            self.control_center.subscription().map(Message::ControlCenter),
            self.launcher.subscription().map(Message::Launcher),
            self.clipboard.subscription(&self.config).map(Message::Clipboard),
            self.wallpaper.subscription(&self.config).map(Message::Wallpaper),
            self.wallpaper_selector.subscription().map(Message::WallpaperSelector),
            self.screenshot.subscription().map(Message::Screenshot),
            self.idle.subscription(&self.config).map(Message::Idle),
            self.notifications
                .subscription(&self.config)
                .map(Message::Notifications),
        ];
        // Only run the backends for widgets that are actually in the bar.
        // The control center shows wifi and bluetooth, so it counts as using them.
        let bar = &self.config.bar;
        let panel = bar.uses(Kind::ControlCenter) || self.control_center.is_open();
        let uses = |kind: Kind| bar.uses(kind) || (panel && matches!(kind, Kind::Network | Kind::Bluetooth));
        let wanted = [
            (Kind::Clock, self.clock.subscription().map(Message::Clock)),
            (
                Kind::Recording,
                self.recording
                    .subscription(self.recorder.since().is_some())
                    .map(Message::Recording),
            ),
            (Kind::Battery, self.battery.subscription().map(Message::Battery)),
            (Kind::Network, self.network.subscription().map(Message::Network)),
            (Kind::Bluetooth, self.bluetooth.subscription().map(Message::Bluetooth)),
            (
                Kind::Performance,
                self.performance.subscription(&self.config).map(Message::Performance),
            ),
        ];
        subs.extend(wanted.into_iter().filter(|(kind, _)| uses(*kind)).map(|(_, sub)| sub));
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
            Message::Umbriel(umbriel::Event::Outputs(outputs)) => {
                let tasks = Task::batch([
                    self.sync_bars(&outputs),
                    self.wallpaper.set_outputs(&outputs, &self.config),
                    self.notifications
                        .set_outputs(&outputs, &self.config, self.workspaces.focused_output()),
                ]);
                Task::batch([tasks, self.follow_wallpaper()])
            }
            Message::Umbriel(umbriel::Event::Workspaces(list)) => {
                self.update(Message::Workspaces(workspaces::Message::Updated(list)))
            }
            Message::Umbriel(umbriel::Event::Disconnected) => {
                self.palette.umbriel_gone();
                self.update(Message::Workspaces(workspaces::Message::Disconnected))
            }
            Message::WindowClosed(id) => {
                self.bars.remove(&id);
                self.osd.closed(id);
                self.screenshot.closed(id);
                self.wallpaper.closed(id);
                self.idle.closed(id);
                self.notifications.closed(id);
                Task::batch([
                    self.control_center.closed(id),
                    self.launcher.closed(id),
                    self.clipboard.closed(id),
                    self.wallpaper_selector.closed(id),
                ])
            }
            Message::BarPressed(spot) => {
                self.pressed = Some(spot);
                Task::none()
            }
            Message::Clock(clock::Message::Clicked) => self.open_from_bar(control_center::Tab::Calendar),
            Message::Clock(msg) => {
                self.clock.update(msg);
                Task::none()
            }
            Message::Workspaces(msg) => self.workspaces.update(msg).map(Message::Workspaces),
            Message::Battery(battery::Message::Clicked) => self.open_from_bar(control_center::Tab::Battery),
            Message::Battery(msg) => {
                self.battery.update(msg);
                Task::none()
            }
            Message::Sound(sound::Message::OpenTab) => self.open_from_bar(control_center::Tab::Sound),
            Message::Sound(msg) => {
                let before = self.sound.output().cloned();
                self.sound.update(msg, &self.config);
                // Any change after the first snapshot, from keys, the bar or
                // another app, pops the OSD.
                // The control center's own slider is feedback enough.
                match (before, self.sound.output()) {
                    (Some(old), Some(new)) if old != *new && !self.control_center.is_open() => self.show_volume(),
                    _ => Task::none(),
                }
            }
            Message::Network(network::Message::Clicked) => {
                self.open_from_bar(control_center::Tab::Connections(control_center::Page::Wifi))
            }
            Message::Network(msg) => {
                self.network.update(msg);
                Task::none()
            }
            Message::Bluetooth(bluetooth::Message::Clicked) => {
                self.open_from_bar(control_center::Tab::Connections(control_center::Page::Bluetooth))
            }
            Message::Bluetooth(msg) => {
                self.bluetooth.update(msg);
                Task::none()
            }
            Message::Performance(performance::Message::Clicked) => self.open_from_bar(control_center::Tab::Performance),
            Message::Performance(msg) => {
                self.performance.update(msg, &self.config);
                if let Some(cpu) = self.performance.cpu() {
                    let seconds = self.config.performance.interval.max(1) as usize;
                    self.control_center.cpu_sampled(cpu, seconds);
                }
                Task::none()
            }
            Message::Media(media::Message::Clicked) => self.open_from_bar(control_center::Tab::Media),
            Message::Media(msg) => {
                let changed = matches!(msg, media::Message::Updated(_));
                let task = self.media.update(msg).map(Message::Media);
                if !changed {
                    return task;
                }
                Task::batch([task, self.control_center.players_changed(self.media.players())])
            }
            Message::Command(cmd) => self.command(cmd),
            Message::BrightnessChanged(Ok(percent)) => {
                self.control_center.brightness_changed(percent);
                if self.control_center.is_open() {
                    return Task::none();
                }
                let output = self.workspaces.focused_output();
                self.osd
                    .show(osd::Content::Brightness { percent }, output, &self.config)
            }
            Message::BrightnessChanged(Err(e)) => {
                eprintln!("ariel: brightness: {e}");
                Task::none()
            }
            Message::Osd(msg) => self.osd.update(msg),
            Message::ControlCenterButton(cc_button::Message::Toggle) => {
                let spot = self.pressed.take();
                self.update(Message::ControlCenter(control_center::Message::Toggle(spot)))
            }
            Message::LauncherButton(launcher_button::Message::Toggle) => {
                self.update(Message::Launcher(launcher::Message::Toggle))
            }
            Message::Wallpaper(msg) => {
                let task = self.wallpaper.update(msg, &self.config);
                Task::batch([task, self.follow_wallpaper()])
            }
            Message::Palette(msg) => {
                let task = self.palette.update(msg, &self.config);
                self.config.resolve_colors(self.palette.scheme(&self.config));
                task
            }
            Message::Screenshot(msg) => self.screenshot.update(msg, &self.config),
            Message::Recorder(msg) => self.recorder.update(msg, &self.config),
            Message::Recording(recording_widget::Message::Stop) => self.command(Command::Record(None)),
            Message::Recording(recording_widget::Message::Tick) => Task::none(),
            Message::Notice(content) => {
                let output = self.workspaces.focused_output();
                self.osd.show(content, output, &self.config)
            }
            Message::WallpaperSelector(msg) => {
                let output = self.workspaces.focused_output();
                let opening = wallpaper_selector::Opening {
                    output,
                    size: output.and_then(|o| self.wallpaper.output_size(o)),
                    current: self.wallpaper.current(output),
                    multiple_outputs: self.wallpaper.multiple_outputs(),
                };
                self.wallpaper_selector.update(msg, &self.config, opening)
            }
            Message::Idle(msg) => {
                let outputs: Vec<String> = self.bars.values().cloned().collect();
                let wallpaper = self.wallpaper.current(self.workspaces.focused_output());
                self.idle.update(msg, &self.config, &outputs, wallpaper)
            }
            Message::Launcher(msg) => {
                let output = self.workspaces.focused_output();
                self.launcher.update(msg, &self.config, output)
            }
            Message::Clipboard(msg) => {
                let output = self.workspaces.focused_output();
                self.clipboard.update(msg, &self.config, output)
            }
            Message::ControlCenter(control_center::Message::Notifications(msg)) => {
                self.update(Message::Notifications(msg))
            }
            Message::ControlCenter(msg) => {
                let output = self.workspaces.focused_output();
                let task = self
                    .control_center
                    .update(msg, &self.config, output, self.media.players());
                if !self.control_center.shows(control_center::Tab::Notifications) {
                    return task;
                }
                Task::batch([task, self.notifications.seen(&self.config, output)])
            }
            Message::Notifications(msg) => {
                let output = self.workspaces.focused_output();
                let tab_open = self.control_center.shows(control_center::Tab::Notifications);
                self.notifications.update(msg, &self.config, output, tab_open)
            }
            Message::NotificationsWidget(notifications_widget::Message::Clicked) => {
                self.open_from_bar(control_center::Tab::Notifications)
            }
            Message::NotificationsWidget(notifications_widget::Message::ToggleDnd) => {
                self.update(Message::Notifications(notifications::Message::ToggleDnd))
            }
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
            Command::VolumeMute => sound_service::toggle_mute(sound_service::Target::DefaultOutput),
            Command::BrightnessUp => return brightness(i32::from(self.config.brightness.step)),
            Command::BrightnessDown => return brightness(-i32::from(self.config.brightness.step)),
            Command::ControlCenter => {
                return self.update(Message::ControlCenter(control_center::Message::Toggle(None)));
            }
            Command::OpenControlCenter(tab) => return self.open_tab(tab),
            // Both take the keyboard, so only one is open at a time.
            Command::Launcher => {
                return Task::batch([
                    self.update(Message::Clipboard(clipboard::Message::Dismiss)),
                    self.update(Message::Launcher(launcher::Message::Toggle)),
                ]);
            }
            Command::Clipboard => {
                return Task::batch([
                    self.update(Message::Launcher(launcher::Message::Dismiss)),
                    self.update(Message::Clipboard(clipboard::Message::Toggle)),
                ]);
            }
            Command::ClipboardClear => return self.update(Message::Clipboard(clipboard::Message::Clear)),
            Command::Lock => return self.update(Message::Idle(idle::Message::Lock)),
            Command::DndToggle => {
                let toggle = self.update(Message::Notifications(notifications::Message::ToggleDnd));
                let (icon, text) = if self.notifications.dnd() {
                    ("\u{f009b}", "Do not disturb on")
                } else {
                    ("\u{f009a}", "Do not disturb off")
                };
                let notice = self.update(Message::Notice(osd::Content::Notice { icon, text }));
                return Task::batch([toggle, notice]);
            }
            Command::NotificationsHide => {
                return self.update(Message::Notifications(notifications::Message::HidePopups));
            }
            Command::NotificationsClear => {
                return self.update(Message::Notifications(notifications::Message::Clear));
            }
            Command::WallpaperNext => return self.update(Message::Wallpaper(wallpaper::Message::Next)),
            Command::Screenshot(mode) => {
                let output = self.workspaces.focused_output();
                return self.screenshot.take(mode, output);
            }
            Command::ScreenshotReady(dir) => {
                let output = self.workspaces.focused_output();
                return self.screenshot.ready(dir, output);
            }
            Command::Record(mode) => {
                let output = self.workspaces.focused_output();
                return self.recorder.toggle(mode, &self.config, output);
            }
            Command::WallpaperSelector => {
                return self.update(Message::WallpaperSelector(wallpaper_selector::Message::Toggle));
            }
            Command::MediaToggle => return self.media(mpris::Action::PlayPause),
            Command::MediaNext => return self.media(mpris::Action::Next),
            Command::MediaPrevious => return self.media(mpris::Action::Previous),
        }
        // Show the current level right away, even if it can't change (already
        // at max); the sink update that follows refreshes it.
        self.show_volume()
    }

    /// Open the control center where it goes by default.
    fn open_tab(&mut self, tab: control_center::Tab) -> Task<Message> {
        self.update(Message::ControlCenter(control_center::Message::Open(tab, None)))
    }

    /// Open the control center at the bar widget that was just pressed.
    fn open_from_bar(&mut self, tab: control_center::Tab) -> Task<Message> {
        let spot = self.pressed.take();
        self.update(Message::ControlCenter(control_center::Message::Open(tab, spot)))
    }

    fn media(&self, action: mpris::Action) -> Task<Message> {
        self.media.act(action).map(Message::Media)
    }

    fn show_volume(&mut self) -> Task<Message> {
        let Some(sink) = self.sound.output() else {
            return Task::none();
        };
        let content = osd::Content::Volume {
            percent: sink.volume,
            muted: sink.muted,
        };
        let output = self.workspaces.focused_output();
        self.osd.show(content, output, &self.config)
    }

    /// Have the colours match the focused output's wallpaper. Only called
    /// when a wallpaper changes, so moving focus doesn't recolour things.
    fn follow_wallpaper(&mut self) -> Task<Message> {
        let wallpaper = self.wallpaper.current(self.workspaces.focused_output());
        self.palette.follow(wallpaper, &self.config)
    }

    /// Swap in a new config. Colours, fonts and layout apply on the next
    /// redraw; surface geometry changes have to be sent to each bar.
    fn apply_config(&mut self, new: Config) -> Task<Message> {
        let old = std::mem::replace(&mut self.config, new);
        self.config_error = None;
        let wallpaper = self.wallpaper.sync(&self.config, false);
        let palette = self.follow_wallpaper();
        self.config.resolve_colors(self.palette.scheme(&self.config));
        self.clipboard.config_changed(&self.config);
        let output = self.workspaces.focused_output();
        let notifications = self.notifications.config_changed(&self.config, output);
        let surfaces = Task::batch([wallpaper, palette, notifications]);

        let bar = &self.config.bar;
        if (old.bar.position, old.bar.height) == (bar.position, bar.height) {
            return surfaces;
        }
        let geometry = self.bars.keys().flat_map(|&id| {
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
        });
        Task::batch(geometry.chain([surfaces]))
    }

    /// Open a bar on each enabled output that lacks one; close bars whose
    /// output went away or was disabled.
    fn sync_bars(&mut self, outputs: &[umbriel::Output]) -> Task<Message> {
        let wanted: HashSet<&str> = outputs.iter().filter(|o| o.enabled).map(|o| o.name.as_str()).collect();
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
        if self.notifications.window() == Some(id) {
            return self.notifications.view(&self.config).map(Message::Notifications);
        }
        if self.idle.owns(id) {
            return self.idle.view(&self.config);
        }
        if self.wallpaper.owns(id) {
            return self.wallpaper.view(id).map(Message::Wallpaper);
        }
        if self.screenshot.window() == Some(id) {
            return self.screenshot.view(&self.config).map(Message::Screenshot);
        }
        if self.wallpaper_selector.background() == Some(id) {
            return self
                .wallpaper_selector
                .background_view()
                .map(Message::WallpaperSelector);
        }
        if self.wallpaper_selector.window() == Some(id) {
            return self
                .wallpaper_selector
                .view(&self.config)
                .map(Message::WallpaperSelector);
        }
        if self.launcher.backdrop() == Some(id) {
            return crate::backdrop::view(Message::Launcher(launcher::Message::Dismiss));
        }
        if self.launcher.owns(id) {
            return self.launcher.view(id, &self.config).map(Message::Launcher);
        }
        if self.clipboard.backdrop() == Some(id) {
            return crate::backdrop::view(Message::Clipboard(clipboard::Message::Dismiss));
        }
        if self.clipboard.owns(id) {
            return self.clipboard.view(id, &self.config).map(Message::Clipboard);
        }
        if self.control_center.backdrop() == Some(id) {
            return control_center::backdrop_view().map(Message::ControlCenter);
        }
        if self.control_center.owns(id) {
            return self
                .control_center
                .view(
                    id,
                    control_center::Context {
                        cfg: &self.config,
                        audio: self.sound.audio(),
                        net: self.network.status(),
                        bt: self.bluetooth.state(),
                        notifications: &self.notifications,
                        players: self.media.players(),
                    },
                )
                .map(Message::ControlCenter);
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
