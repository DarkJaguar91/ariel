//! Wi-Fi page: turn wifi on/off, see nearby networks, connect (asking for a
//! password when a network is new and secured), disconnect, forget.
//! Network state comes from `services::wifi`, which only runs while this
//! page is showing.

use crate::config::Config;
use crate::control_center::ui::{self, card, heading};
use crate::services::wifi::{self, Network, Security, Wifi};
use crate::theme;
use iced::widget::{Column, Id, button, column, operation, row, text_input};
use iced::{Alignment, Element, Length, Subscription, Task};
use std::time::{Duration, Instant};

/// Stop showing "scanning…" after this long, even without results.
const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

const SIGNAL: &[&str] = &["\u{f092f}", "\u{f091f}", "\u{f0922}", "\u{f0925}", "\u{f0928}"];
const WIFI_ON: &str = "\u{f05a9}";
const WIFI_OFF: &str = "\u{f05aa}";
const LOCK: &str = "\u{f033e}";
const REFRESH: &str = "\u{f0450}";

/// The same with and without a second line, so the list reads evenly.
const ROW_HEIGHT: f32 = 44.0;

fn password_id() -> Id {
    Id::new("wifi-password")
}

#[derive(Default)]
pub struct WifiTab {
    wifi: Option<Wifi>,
    loaded: bool,
    /// NM's `last_scan` when we asked for a scan, and when we asked: it's
    /// done once `last_scan` moves (scans take 10–20 s with 6 GHz bands).
    scan_from: Option<(i64, Instant)>,
    /// The scan that goes with opening the page has been asked for. Its
    /// own flag: `scan_from` is cleared when NM refuses a scan, and using
    /// it for this asked again after every snapshot.
    scanned_on_open: bool,
    /// Secured network waiting for a password.
    asking: Option<String>,
    password: String,
    /// Network whose "Forget" was pressed, until that's confirmed.
    forgetting: Option<String>,
    /// SSID being connected to.
    connecting: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Box<Option<Wifi>>),
    Scan,
    ScanRequested(Result<(), String>),
    SetEnabled(bool),
    /// Clicked a network in the list.
    Pick(String),
    Password(String),
    Submit,
    Cancel,
    Connected(String, Result<(), String>),
    Disconnect,
    /// Ask before forgetting this network; `None` to keep it after all.
    AskForget(Option<String>),
    Forget(String),
    Done(Result<(), String>),
}

impl WifiTab {
    pub(super) fn start(&mut self) {
        self.scan_from = None;
        self.scanned_on_open = false;
        self.error = None;
    }

    /// The page was hidden or the panel closed: drop a half-typed password
    /// rather than keep it around (and on screen next time).
    pub(super) fn stop(&mut self) {
        self.asking = None;
        self.password.clear();
        self.forgetting = None;
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(wifi::events).map(|w| Message::Updated(Box::new(w)))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Updated(w) => {
                self.wifi = *w;
                self.loaded = true;
                // First snapshot since opening (or since wifi came on):
                // kick off one scan so the list is fresh.
                if !self.scanned_on_open && self.wifi.as_ref().is_some_and(|w| w.enabled) {
                    self.scanned_on_open = true;
                    return self.scan();
                }
            }
            Message::Scan => return self.scan(),
            // Refused usually means one ran moments ago; nothing to wait for.
            Message::ScanRequested(Err(_)) => self.scan_from = None,
            Message::ScanRequested(Ok(())) => {}
            Message::SetEnabled(on) => {
                self.error = None;
                return Task::perform(crate::services::network::set_wifi(on), Message::Done);
            }
            Message::Pick(ssid) => {
                let Some(net) = self.network(&ssid).cloned() else {
                    return Task::none();
                };
                self.error = None;
                if net.active {
                    return Task::none();
                }
                let needs_password =
                    net.saved.is_none() && matches!(net.security, Security::Psk | Security::Sae | Security::Wep);
                if net.security == Security::Enterprise && net.saved.is_none() {
                    self.error = Some(format!("{ssid} uses enterprise login, which isn't supported here yet"));
                } else if needs_password {
                    self.asking = Some(ssid);
                    self.password.clear();
                    return operation::focus(password_id());
                } else {
                    return self.connect(net, None);
                }
            }
            Message::Password(p) => self.password = p,
            Message::Submit => {
                let Some(ssid) = self.asking.clone() else {
                    return Task::none();
                };
                let Some(net) = self.network(&ssid).cloned() else {
                    return Task::none();
                };
                // WPA needs at least 8 characters; save a round trip. WEP
                // keys are shorter (5 or 13 characters).
                if let Err(e) = check_password(net.security, &self.password) {
                    self.error = Some(e.into());
                    return Task::none();
                }
                let password = std::mem::take(&mut self.password);
                self.asking = None;
                return self.connect(net, Some(password));
            }
            Message::Cancel => {
                self.asking = None;
                self.password.clear();
                self.error = None;
            }
            Message::Connected(ssid, result) => {
                if self.connecting.as_deref() == Some(ssid.as_str()) {
                    self.connecting = None;
                }
                if let Err(e) = result {
                    self.error = Some(format!("{ssid}: {e}"));
                }
            }
            Message::Disconnect => {
                if let Some(w) = &self.wifi {
                    return Task::perform(wifi::disconnect(w.device.clone()), Message::Done);
                }
            }
            Message::AskForget(ssid) => self.forgetting = ssid,
            Message::Forget(saved) => {
                self.forgetting = None;
                return Task::perform(wifi::forget(saved), Message::Done);
            }
            Message::Done(Err(e)) => self.error = Some(e),
            Message::Done(Ok(())) => {}
        }
        Task::none()
    }

    fn scan(&mut self) -> Task<Message> {
        let Some(w) = &self.wifi else { return Task::none() };
        self.scan_from = Some((w.last_scan, Instant::now()));
        Task::perform(wifi::scan(w.device.clone()), Message::ScanRequested)
    }

    fn scanning(&self) -> bool {
        match (&self.wifi, self.scan_from) {
            (Some(w), Some((from, at))) => w.last_scan <= from && at.elapsed() < SCAN_TIMEOUT,
            _ => false,
        }
    }

    fn network(&self, ssid: &str) -> Option<&Network> {
        self.wifi.as_ref()?.networks.iter().find(|n| n.ssid == ssid)
    }

    fn connect(&mut self, net: Network, password: Option<String>) -> Task<Message> {
        let Some(w) = &self.wifi else { return Task::none() };
        self.connecting = Some(net.ssid.clone());
        let ssid = net.ssid.clone();
        Task::perform(wifi::connect(w.device.clone(), net, password), move |r| {
            Message::Connected(ssid.clone(), r)
        })
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, crate::control_center::Message> {
        let Some(w) = &self.wifi else {
            let msg = if self.loaded { "No wifi device" } else { "Loading…" };
            return theme::label(msg, cfg).color(cfg.colors.muted).into();
        };

        let toggle = button(
            row![
                ui::icon(cfg, if w.enabled { WIFI_ON } else { WIFI_OFF }),
                theme::label(if w.enabled { "Wi-Fi on" } else { "Wi-Fi off" }, cfg),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(theme::tile(cfg, w.enabled))
        .on_press(wrap(Message::SetEnabled(!w.enabled)));
        let scanning = self.scanning();
        let rescan = button(ui::icon(cfg, REFRESH))
            .padding([8, 12])
            .style(theme::tile(cfg, false))
            .on_press_maybe((w.enabled && !scanning).then_some(wrap(Message::Scan)));

        let mut content = column![row![toggle, rescan].spacing(8)].spacing(10);

        if let Some(ssid) = &self.connecting {
            content = content.push(theme::label(format!("Connecting to {ssid}…"), cfg).color(cfg.colors.muted));
        }
        if let Some(e) = &self.error {
            content = content.push(theme::label(e.as_str(), cfg).color(cfg.colors.urgent));
        }

        if !w.enabled {
            return content.into();
        }

        let list = Column::with_children(w.networks.iter().map(|n| self.network_row(cfg, n))).spacing(6);
        let title = if scanning {
            "Networks · scanning…"
        } else {
            "Networks"
        };
        let networks: Element<'_, crate::control_center::Message> = if w.networks.is_empty() {
            theme::label("No networks found", cfg).color(cfg.colors.muted).into()
        } else {
            list.into()
        };
        content
            .push(theme::scroll(
                cfg,
                card(cfg, column![heading(cfg, title), networks].spacing(8)),
            ))
            .into()
    }

    fn network_row<'a>(&'a self, cfg: &'a Config, n: &'a Network) -> Element<'a, crate::control_center::Message> {
        let status = match (n.active, &n.saved, n.security) {
            (true, _, _) => "Connected",
            (_, Some(_), _) => "Saved",
            (_, None, Security::Open) => "Open",
            (_, None, Security::Enterprise) => "Enterprise",
            // The lock says so.
            (_, None, _) => "",
        };
        let connecting = self.connecting.as_deref() == Some(n.ssid.as_str());
        let status = if connecting { "Connecting…" } else { status };
        let lock = if n.security == Security::Open { "" } else { LOCK };
        let main = button(
            row![
                ui::icon(cfg, crate::format::level_icon(SIGNAL, f64::from(n.strength))),
                column![theme::label(ui::truncate(&n.ssid, 28), cfg)]
                    .push((!status.is_empty()).then(|| theme::label(status, cfg).size(cfg.font.size * 0.85)))
                    .width(Length::Fill),
                ui::icon(cfg, lock).size(cfg.font.size),
            ]
            .spacing(10)
            .height(Length::Fill)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .style(theme::choice(cfg, n.active))
        .on_press_maybe((!n.active && !connecting).then(|| wrap(Message::Pick(n.ssid.clone()))));

        let mut item = column![main].spacing(6);

        if let Some(saved) = n
            .saved
            .as_ref()
            .filter(|_| self.forgetting.as_deref() == Some(n.ssid.as_str()))
        {
            item = item.push(ui::confirm_forget(
                cfg,
                wrap(Message::Forget(saved.clone())),
                wrap(Message::AskForget(None)),
            ));
        } else if n.active {
            let mut actions = row![small_button(cfg, "Disconnect", wrap(Message::Disconnect))].spacing(6);
            if n.saved.is_some() {
                actions = actions.push(small_button(
                    cfg,
                    "Forget",
                    wrap(Message::AskForget(Some(n.ssid.clone()))),
                ));
            }
            item = item.push(actions);
        } else if self.asking.as_deref() == Some(n.ssid.as_str()) {
            item = item.push(
                row![
                    text_input("Password", &self.password)
                        .id(password_id())
                        .secure(true)
                        .on_input(|p| wrap(Message::Password(p)))
                        .on_submit(wrap(Message::Submit))
                        .padding([6, 10])
                        .font(cfg.font())
                        .size(cfg.font.size)
                        .style(theme::field(cfg)),
                    small_button(cfg, "Connect", wrap(Message::Submit)),
                    small_button(cfg, "Cancel", wrap(Message::Cancel)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else if n.saved.is_some() {
            item = item.push(row![small_button(
                cfg,
                "Forget",
                wrap(Message::AskForget(Some(n.ssid.clone())))
            )]);
        }
        item.into()
    }
}

fn small_button<'a>(
    cfg: &Config,
    label: &'a str,
    press: crate::control_center::Message,
) -> Element<'a, crate::control_center::Message> {
    button(theme::label(label, cfg).size(cfg.font.size * 0.9))
        .padding([5, 10])
        .style(theme::tile(cfg, false))
        .on_press(press)
        .into()
}

/// Whether `password` could be right for `security`, before asking NM.
fn check_password(security: Security, password: &str) -> Result<(), &'static str> {
    let len = password.chars().count();
    match security {
        Security::Psk | Security::Sae if len < 8 => Err("Passwords are at least 8 characters"),
        Security::Wep if len == 0 => Err("Enter the network's key"),
        _ => Ok(()),
    }
}

fn wrap(m: Message) -> crate::control_center::Message {
    crate::control_center::Message::Connections(super::Message::Wifi(m))
}
