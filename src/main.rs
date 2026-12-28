mod umbriel;

use chrono::{DateTime, Local};
use iced::alignment::Horizontal;
use iced::widget::{button, container, row, text};
use iced::{Alignment, Color, Element, Length, Subscription, Task, Theme, time};
use iced_layershell::application;
use iced_layershell::reexport::Anchor;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};
use iced_layershell::to_layer_message;
use std::time::Duration;

const BAR_HEIGHT: u32 = 32;

fn main() -> Result<(), iced_layershell::Error> {
    application(Ariel::new, namespace, Ariel::update, Ariel::view)
        .style(Ariel::style)
        .subscription(Ariel::subscription)
        .settings(Settings {
            layer_settings: LayerShellSettings {
                size: Some((0, BAR_HEIGHT)),
                exclusive_zone: BAR_HEIGHT as i32,
                anchor: Anchor::Top | Anchor::Left | Anchor::Right,
                start_mode: StartMode::Active,
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

fn namespace() -> String {
    "ariel-bar".into()
}

struct Ariel {
    workspaces: Vec<umbriel::Workspace>,
    connected: bool,
    now: DateTime<Local>,
}

#[to_layer_message]
#[derive(Debug, Clone)]
enum Message {
    Umbriel(umbriel::Event),
    Tick,
    SwitchWorkspace(u32, String),
    ActionDone(Result<(), String>),
}

impl Ariel {
    fn new() -> Self {
        Self {
            workspaces: Vec::new(),
            connected: false,
            now: Local::now(),
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run(umbriel::events).map(Message::Umbriel),
            time::every(Duration::from_secs(1)).map(|_| Message::Tick),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Umbriel(umbriel::Event::Workspaces(mut ws)) => {
                ws.sort_by(|a, b| a.output.cmp(&b.output).then(a.index.cmp(&b.index)));
                self.workspaces = ws;
                self.connected = true;
            }
            Message::Umbriel(umbriel::Event::Disconnected) => self.connected = false,
            Message::Tick => self.now = Local::now(),
            Message::SwitchWorkspace(index, output) => {
                return Task::perform(
                    umbriel::switch_workspace(index, output),
                    Message::ActionDone,
                );
            }
            Message::ActionDone(Err(e)) => eprintln!("ariel: umbriel action failed: {e}"),
            Message::ActionDone(Ok(())) => {}
            _ => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let workspaces = row(self.workspaces.iter().map(|ws| {
            let style = if ws.focused {
                button::primary
            } else if ws.urgent {
                button::danger
            } else if ws.occupied || ws.active {
                button::secondary
            } else {
                button::text
            };
            button(text(ws.name.clone()).size(13))
                .padding([2, 10])
                .style(style)
                .on_press(Message::SwitchWorkspace(ws.index, ws.output.clone()))
                .into()
        }))
        .spacing(4)
        .align_y(Alignment::Center);

        let left: Element<_> = if self.connected {
            workspaces.into()
        } else {
            text("umbriel: disconnected").size(13).into()
        };

        let clock = text(self.now.format("%a %b %-d  %H:%M").to_string()).size(14);

        row![
            container(left).width(Length::Fill),
            clock,
            container(text("")).width(Length::Fill).align_x(Horizontal::Right),
        ]
        .padding([0, 8])
        .align_y(Alignment::Center)
        .height(Length::Fill)
        .into()
    }

    fn style(&self, theme: &Theme) -> iced::theme::Style {
        iced::theme::Style {
            background_color: Color::from_rgba8(0x1a, 0x1b, 0x26, 0.92),
            text_color: theme.palette().text,
        }
    }
}
