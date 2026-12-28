use crate::services::umbriel::{self, Workspace};
use iced::widget::{button, row, text};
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

    pub fn view(&self, output: &str) -> Element<'_, Message> {
        if !self.connected {
            return text("umbriel: disconnected").size(13).into();
        }

        row(self.list.iter().filter(|ws| ws.output == output).map(|ws| {
            let style = if ws.focused {
                button::primary
            } else if ws.urgent {
                button::danger
            } else if ws.occupied || ws.active {
                button::secondary
            } else {
                button::text
            };
            button(text(ws.name.as_str()).size(13))
                .padding([2, 10])
                .style(style)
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
