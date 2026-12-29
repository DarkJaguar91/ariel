//! Bluetooth page: power, scanning, and devices: connected ones (with
//! battery), paired ones to reconnect or forget, and new ones found by a
//! scan to pair. Device state comes from the bar's bluetooth backend.

use crate::config::Config;
use crate::control_center::ui::{self, card, heading};
use crate::services::bluetooth::{self, Bluetooth, Device, Kind};
use crate::services::bluetooth_agent::{self as agent, Answer, Prompt};
use crate::theme;
use iced::widget::{Column, button, column, row, text_input};
use iced::{Alignment, Element, Length, Subscription, Task};
use std::collections::HashMap;
use std::time::Duration;

const BT_ON: &str = "\u{f00af}";
const BT_OFF: &str = "\u{f00b2}";
const STOP: &str = "\u{f04db}";
const SEARCH: &str = "\u{f0349}";
const BATTERY: &str = "\u{f0079}";

/// Scans stop by themselves after this long; they drain batteries and
/// flood the bus with signal-strength updates.
const SCAN_LENGTH: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct BluetoothPage {
    /// Adapter we started a scan on, so leaving the page can stop it.
    scanning: Option<String>,
    /// Bumped per scan, so an old scan's timer doesn't stop a newer one.
    scan_generation: u64,
    /// Device path → what's happening to it ("Connecting…").
    busy: HashMap<String, &'static str>,
    error: Option<String>,
    /// Device whose "Forget" was pressed, until that's confirmed.
    forgetting: Option<String>,
    /// Question from the pairing agent, and what's typed for it.
    prompt: Option<Prompt>,
    prompt_input: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    SetPowered {
        adapter: String,
        on: bool,
    },
    Scan(String),
    StopScan,
    ScanTimeout(u64),
    ScanStarted(Result<(), String>),
    Connect {
        device: String,
        paired: bool,
    },
    Disconnect(String),
    /// Ask before forgetting this device; `None` to keep it after all.
    AskForget(Option<String>),
    Forget {
        adapter: String,
        device: String,
    },
    /// An action on a device (or `None` for the adapter) finished.
    Done(Option<String>, Result<(), String>),
    Prompt(Option<Prompt>),
    PromptInput(String),
    /// Accept (with what's typed, if the prompt asked for it) or reject.
    Answer(bool),
}

impl BluetoothPage {
    pub(super) fn start(&mut self) -> Task<Message> {
        self.error = None;
        // Register now, not only on Pair, so a device that starts pairing
        // itself can be answered while the page is open.
        Task::perform(agent::register(), |r| Message::Done(None, r))
    }

    pub(super) fn subscription(&self) -> Subscription<Message> {
        Subscription::run(agent::prompts).map(Message::Prompt)
    }

    /// Stop our scan, if any (page hidden or panel closed).
    pub(super) fn stop(&mut self) -> Task<Message> {
        self.forgetting = None;
        match self.scanning.take() {
            Some(adapter) => Task::perform(bluetooth::stop_scan(adapter), |r| Message::Done(None, r)),
            None => Task::none(),
        }
    }

    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SetPowered { adapter, on } => {
                self.error = None;
                if !on {
                    self.scanning = None;
                }
                return Task::perform(bluetooth::set_powered(adapter, on), |r| Message::Done(None, r));
            }
            Message::Scan(adapter) => {
                self.error = None;
                self.scanning = Some(adapter.clone());
                self.scan_generation += 1;
                let generation = self.scan_generation;
                return Task::batch([
                    Task::perform(bluetooth::start_scan(adapter), Message::ScanStarted),
                    Task::perform(tokio::time::sleep(SCAN_LENGTH), move |_| {
                        Message::ScanTimeout(generation)
                    }),
                ]);
            }
            Message::StopScan => return self.stop(),
            Message::ScanTimeout(generation) if generation == self.scan_generation => return self.stop(),
            Message::ScanTimeout(_) => {}
            Message::ScanStarted(Ok(())) => {}
            Message::ScanStarted(Err(e)) => {
                // Not ours to stop after all.
                self.scanning = None;
                self.error = Some(e);
            }
            Message::Connect { device, paired } => {
                self.error = None;
                self.busy
                    .insert(device.clone(), if paired { "Connecting…" } else { "Pairing…" });
                let path = device.clone();
                return Task::perform(bluetooth::connect(device, paired), move |r| {
                    Message::Done(Some(path.clone()), r)
                });
            }
            Message::Disconnect(device) => {
                self.busy.insert(device.clone(), "Disconnecting…");
                let path = device.clone();
                return Task::perform(bluetooth::disconnect(device), move |r| {
                    Message::Done(Some(path.clone()), r)
                });
            }
            Message::AskForget(device) => self.forgetting = device,
            Message::Forget { adapter, device } => {
                self.forgetting = None;
                self.busy.insert(device.clone(), "Removing…");
                let path = device.clone();
                return Task::perform(bluetooth::forget(adapter, device), move |r| {
                    Message::Done(Some(path.clone()), r)
                });
            }
            Message::Prompt(p) => {
                self.prompt = p;
                self.prompt_input.clear();
            }
            Message::PromptInput(t) => self.prompt_input = t,
            Message::Answer(yes) => {
                let a = match (&self.prompt, yes) {
                    (_, false) => Answer::Reject,
                    (Some(Prompt::Enter { .. }), true) => Answer::Text(std::mem::take(&mut self.prompt_input)),
                    (_, true) => Answer::Accept,
                };
                agent::answer(a);
            }
            Message::Done(device, result) => {
                if let Some(d) = &device {
                    self.busy.remove(d);
                }
                if let Err(e) = result {
                    self.error = Some(e);
                }
            }
        }
        Task::none()
    }

    pub(super) fn view<'a>(
        &'a self,
        cfg: &'a Config,
        bt: Option<&'a Bluetooth>,
    ) -> Element<'a, crate::control_center::Message> {
        let Some(bt) = bt else {
            return theme::label("No Bluetooth adapter", cfg).color(cfg.colors.muted).into();
        };

        let power = button(
            row![
                ui::icon(cfg, if bt.powered { BT_ON } else { BT_OFF }),
                theme::label(if bt.powered { "Bluetooth on" } else { "Bluetooth off" }, cfg),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(theme::tile(cfg, bt.powered))
        .on_press(wrap(Message::SetPowered {
            adapter: bt.adapter.clone(),
            on: !bt.powered,
        }));
        // Only a scan we started can be stopped (BlueZ ties a scan to the
        // client that asked for it). Another program's scan shows "Scan",
        // which joins it, so leaving the page stops our share of it.
        let ours = bt.discovering && self.scanning.is_some();
        let scan_press = if ours {
            Message::StopScan
        } else {
            Message::Scan(bt.adapter.clone())
        };
        let scan = button(
            row![
                ui::icon(cfg, if ours { STOP } else { SEARCH }),
                theme::label(if ours { "Stop" } else { "Scan" }, cfg)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        // Not solid like the switch beside it, though it's going on.
        .style(theme::choice(cfg, ours))
        .on_press_maybe(bt.powered.then(|| wrap(scan_press)));

        let mut content = column![row![power, scan].spacing(8)].spacing(10);
        if let Some(p) = &self.prompt {
            content = content.push(self.prompt_view(cfg, p));
        }
        if let Some(e) = &self.error {
            content = content.push(theme::label(e.as_str(), cfg).color(cfg.colors.urgent));
        }
        if !bt.powered {
            return content.into();
        }

        let section =
            |title: &'a str, devices: Vec<&'a Device>, empty: &'a str| -> Element<'a, crate::control_center::Message> {
                let body: Element<'_, _> = if devices.is_empty() {
                    theme::label(empty, cfg).color(cfg.colors.muted).into()
                } else {
                    Column::with_children(devices.into_iter().map(|d| self.device_row(cfg, bt, d)))
                        .spacing(6)
                        .into()
                };
                card(cfg, column![heading(cfg, title), body].spacing(8))
            };
        let connected: Vec<&Device> = bt.devices.iter().filter(|d| d.connected).collect();
        let paired: Vec<&Device> = bt.devices.iter().filter(|d| d.paired && !d.connected).collect();
        let nearby: Vec<&Device> = bt.devices.iter().filter(|d| !d.paired && !d.connected).collect();

        let mut lists = Column::new().spacing(10);
        if !connected.is_empty() {
            lists = lists.push(section("Connected", connected, ""));
        }
        if !paired.is_empty() || bt.devices.iter().all(|d| !d.connected) {
            lists = lists.push(section("My devices", paired, "No paired devices"));
        }
        if bt.discovering || !nearby.is_empty() {
            let title = if bt.discovering {
                "Nearby · scanning…"
            } else {
                "Nearby"
            };
            lists = lists.push(section(title, nearby, "Looking for devices…"));
        }
        content.push(theme::scroll(cfg, lists)).into()
    }

    /// The pairing agent's question, with its answer buttons.
    fn prompt_view<'a>(&'a self, cfg: &'a Config, p: &'a Prompt) -> Element<'a, crate::control_center::Message> {
        let yes_no = |yes: &'a str, no: &'a str| {
            row![
                small_button(cfg, yes, Some(wrap(Message::Answer(true)))),
                small_button(cfg, no, Some(wrap(Message::Answer(false)))),
            ]
            .spacing(6)
        };
        let big = |s: String| theme::label(s, cfg).size(cfg.font.size * 1.8);
        let body: Element<'_, _> = match p {
            Prompt::Confirm { name, passkey } => column![
                theme::label(format!("Pair with {name}? Check it shows this code:"), cfg),
                big(format!("{passkey:06}")),
                yes_no("Pair", "Cancel"),
            ]
            .spacing(8)
            .into(),
            Prompt::Authorize { name } => column![
                theme::label(format!("{name} wants to pair."), cfg),
                yes_no("Allow", "Deny"),
            ]
            .spacing(8)
            .into(),
            Prompt::Enter { name, numeric } => {
                let hint = if *numeric { "Passkey" } else { "PIN" };
                column![
                    theme::label(format!("Enter the {} for {name}", hint.to_lowercase()), cfg),
                    row![
                        text_input(hint, &self.prompt_input)
                            .on_input(|t| wrap(Message::PromptInput(t)))
                            .on_submit(wrap(Message::Answer(true)))
                            .padding([6, 10])
                            .font(cfg.font())
                            .size(cfg.font.size)
                            .style(theme::field(cfg)),
                        small_button(cfg, "Pair", Some(wrap(Message::Answer(true)))),
                        small_button(cfg, "Cancel", Some(wrap(Message::Answer(false)))),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .into()
            }
            Prompt::Show { name, code } => column![
                theme::label(format!("Type this on {name}, then press Enter on it:"), cfg),
                big(code.clone()),
            ]
            .spacing(8)
            .into(),
        };
        card(cfg, column![heading(cfg, "Pairing"), body].spacing(8))
    }

    fn device_row<'a>(
        &'a self,
        cfg: &'a Config,
        bt: &'a Bluetooth,
        d: &'a Device,
    ) -> Element<'a, crate::control_center::Message> {
        let busy = self.busy.get(&d.path).copied();
        let status = busy.unwrap_or(match (d.connected, d.paired) {
            (true, _) => "Connected",
            (false, true) => "Paired · click to connect",
            (false, false) => "Click to pair",
        });
        let name = if d.name.is_empty() {
            d.address.as_str()
        } else {
            d.name.as_str()
        };
        let battery: Element<'_, _> = match d.battery {
            Some(b) => row![
                ui::icon(cfg, BATTERY).size(cfg.font.size),
                theme::label(format!("{b}%"), cfg)
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into(),
            None => row![].into(),
        };
        let main = button(
            row![
                ui::icon(cfg, glyph(d.kind)),
                column![
                    theme::label(ui::truncate(name, 26), cfg),
                    theme::label(status, cfg).size(cfg.font.size * 0.85),
                ]
                .width(Length::Fill),
                battery,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(theme::choice(cfg, d.connected))
        .on_press_maybe((!d.connected && busy.is_none()).then(|| {
            wrap(Message::Connect {
                device: d.path.clone(),
                paired: d.paired,
            })
        }));

        let mut actions = row![].spacing(6);
        if d.connected {
            actions = actions.push(small_button(
                cfg,
                "Disconnect",
                busy.is_none().then(|| wrap(Message::Disconnect(d.path.clone()))),
            ));
        }
        if d.paired {
            let forget = Message::AskForget(Some(d.path.clone()));
            actions = actions.push(small_button(cfg, "Forget", busy.is_none().then(|| wrap(forget))));
        }
        if self.forgetting.as_ref() == Some(&d.path) {
            let forget = Message::Forget {
                adapter: bt.adapter.clone(),
                device: d.path.clone(),
            };
            let ask = ui::confirm_forget(cfg, wrap(forget), wrap(Message::AskForget(None)));
            return column![main, ask].spacing(6).into();
        }
        // Even an empty row of them would leave a gap.
        let actions = (d.connected || d.paired).then_some(actions);
        column![main].push(actions).spacing(6).into()
    }
}

fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Headphones => "\u{f02cb}",
        Kind::Speaker => "\u{f04c3}",
        Kind::Mouse => "\u{f037d}",
        Kind::Keyboard => "\u{f030c}",
        Kind::Gamepad => "\u{f0eb5}",
        Kind::Phone => "\u{f011c}",
        Kind::Computer => "\u{f0379}",
        Kind::Other => BT_ON,
    }
}

fn small_button<'a>(
    cfg: &Config,
    label: &'a str,
    press: Option<crate::control_center::Message>,
) -> Element<'a, crate::control_center::Message> {
    button(theme::label(label, cfg).size(cfg.font.size * 0.9))
        .padding([5, 10])
        .style(theme::tile(cfg, false))
        .on_press_maybe(press)
        .into()
}

fn wrap(m: Message) -> crate::control_center::Message {
    crate::control_center::Message::Connections(super::Message::Bluetooth(m))
}
