use crate::config::Config;
use crate::services::umbriel::{self, Workspace};
use crate::theme::{self, Pill};
use iced::widget::{button, row};
use iced::{Alignment, Element, Task};

/// Umbriel workspaces. Holds every output's workspaces; each bar shows its own.
pub struct Workspaces {
    list: Vec<Workspace>,
    connected: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Vec<Workspace>),
    Disconnected,
    Switch { index: u32, output: String },
    Switched(Result<(), String>),
}

impl Workspaces {
    pub fn new() -> Self {
        Self {
            list: Vec::new(),
            connected: false,
        }
    }

    /// Output holding the focused workspace, for placing popups.
    pub fn focused_output(&self) -> Option<&str> {
        self.list.iter().find(|ws| ws.focused).map(|ws| ws.output.as_str())
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Updated(mut list) => {
                list.sort_by_key(|ws| ws.index);
                self.list = list;
                self.connected = true;
            }
            Message::Disconnected => self.connected = false,
            Message::Switch { index, output } => {
                return Task::perform(umbriel::switch_workspace(index, output), Message::Switched);
            }
            Message::Switched(Err(e)) => eprintln!("ariel: workspace switch failed: {e}"),
            Message::Switched(Ok(())) => {}
        }
        Task::none()
    }

    pub fn view<'a>(&'a self, output: &str, cfg: &Config) -> Element<'a, Message> {
        if !self.connected {
            return theme::label("umbriel: disconnected", cfg)
                .color(cfg.colors.muted)
                .into();
        }

        row(self.list.iter().filter(|ws| ws.output == output).map(|ws| {
            let kind = if ws.focused {
                Pill::Focused
            } else if ws.urgent {
                Pill::Urgent
            } else if ws.occupied || ws.active {
                Pill::Occupied
            } else {
                Pill::Empty
            };
            button(theme::label(ws.name.as_str(), cfg))
                .padding([2, 10])
                .style(theme::pill(cfg, kind))
                .on_press(Message::Switch {
                    index: ws.index,
                    output: ws.output.clone(),
                })
                .into()
        }))
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    }
}
