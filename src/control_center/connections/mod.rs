//! Connections tab: Wi-Fi and Bluetooth as two pages behind a switch.
//! The page is part of the tab (`Tab::Connections(Page)`), so the bar's
//! network and bluetooth widgets can each open their own page.

mod bluetooth;
mod wifi;

use crate::config::Config;
use crate::services::bluetooth::Bluetooth;
use crate::theme;
use iced::widget::{button, column, row};
use iced::{Element, Length, Subscription, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Wifi,
    Bluetooth,
}

#[derive(Default)]
pub struct Connections {
    wifi: wifi::WifiTab,
    bluetooth: bluetooth::BluetoothPage,
}

#[derive(Debug, Clone)]
pub enum Message {
    Wifi(wifi::Message),
    Bluetooth(bluetooth::Message),
}

impl Connections {
    /// `page` became visible.
    pub fn show(&mut self, page: Page) -> Task<Message> {
        match page {
            Page::Wifi => {
                self.wifi.start();
                Task::none()
            }
            Page::Bluetooth => self.bluetooth.start().map(Message::Bluetooth),
        }
    }

    /// `page` stopped being visible (another page or tab, or the panel
    /// closed). Stops a Bluetooth scan we started, and forgets a
    /// half-typed Wi-Fi password.
    pub fn hide(&mut self, page: Page) -> Task<Message> {
        match page {
            Page::Bluetooth => self.bluetooth.stop().map(Message::Bluetooth),
            Page::Wifi => {
                self.wifi.stop();
                Task::none()
            }
        }
    }

    pub fn subscription(&self, page: Page) -> Subscription<Message> {
        match page {
            Page::Wifi => self.wifi.subscription().map(Message::Wifi),
            // Device state comes from the bar's bluetooth backend; this is
            // just the pairing agent's prompts.
            Page::Bluetooth => self.bluetooth.subscription().map(Message::Bluetooth),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Wifi(m) => self.wifi.update(m).map(Message::Wifi),
            Message::Bluetooth(m) => self.bluetooth.update(m).map(Message::Bluetooth),
        }
    }

    pub fn view<'a>(&'a self, cfg: &'a Config, page: Page, bt: Option<&'a Bluetooth>) -> Element<'a, super::Message> {
        let switch = |p: Page, label: &'static str| {
            button(
                theme::label(label, cfg)
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(theme::choice(cfg, p == page))
            .on_press(super::Message::Select(super::Tab::Connections(p)))
        };
        let body = match page {
            Page::Wifi => self.wifi.view(cfg),
            Page::Bluetooth => self.bluetooth.view(cfg, bt),
        };
        column![
            row![switch(Page::Wifi, "Wi-Fi"), switch(Page::Bluetooth, "Bluetooth")].spacing(6),
            body
        ]
        .spacing(12)
        .into()
    }
}
