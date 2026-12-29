//! What's playing, over a faint visualizer of its sound. Hidden when
//! nothing plays. Click opens the control center's Media tab, middle-click
//! pauses.

mod visualizer;

use crate::config::Config;
use crate::services::mpris::{self, Action, Player};
use crate::services::spectrum;
use crate::theme;
use iced::widget::{container, mouse_area, stack, text};
use iced::{Background, Border, Element, Length, Subscription, Task};
use visualizer::Visualizer;

/// Nerd Font music note.
const ICON: &str = "\u{f075a}";

/// Holds every media player, for the control center and media keys too.
#[derive(Default)]
pub struct MediaWidget {
    players: Vec<Player>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Updated(Vec<Player>),
    /// Clicked; the app opens the Media tab.
    Clicked,
    Toggle,
    Done(Result<(), String>),
    /// The visualizer's subscription never sends anything.
    Never,
}

impl MediaWidget {
    /// Every player, the current one first.
    pub fn players(&self) -> &[Player] {
        &self.players
    }

    /// What the widget shows: the current player, while it plays (or is
    /// paused, if the config wants that).
    fn shown(&self, cfg: &Config) -> Option<&Player> {
        self.players.first().filter(|p| {
            let wanted = p.playing() || (cfg.media.show_paused && p.status == mpris::Status::Paused);
            // Browsers list a player for every silent little video.
            wanted && !(p.title.is_empty() && p.artist.is_empty())
        })
    }

    /// `sink` is the output to listen to, `in_bar` whether the widget is
    /// in the layout. The players are followed either way.
    pub fn subscription(&self, cfg: &Config, sink: Option<&str>, in_bar: bool) -> Subscription<Message> {
        let players = Subscription::run(mpris::events).map(Message::Updated);
        let playing = self.shown(cfg).is_some_and(Player::playing);
        match sink {
            Some(sink) if in_bar && playing && cfg.media.visualizer => Subscription::batch([
                players,
                Subscription::run_with(sink.to_owned(), spectrum::run).map(|()| Message::Never),
            ]),
            _ => players,
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Updated(players) => self.players = players,
            Message::Toggle => return self.act(Action::PlayPause),
            Message::Done(Err(e)) => eprintln!("ariel: media: {e}"),
            Message::Done(Ok(())) | Message::Clicked | Message::Never => {}
        }
        Task::none()
    }

    /// Send `action` to the current player (also used by the media keys).
    pub fn act(&self, action: Action) -> Task<Message> {
        match self.players.first() {
            Some(p) => Task::perform(mpris::act(p.bus.clone(), action), Message::Done),
            None => Task::none(),
        }
    }

    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let player = self.shown(cfg)?;
        let c = &cfg.colors;
        let color = if player.playing() { c.foreground } else { c.muted };
        let name = format!("{ICON}  {}", name(player, cfg.media.max_length));
        let label = theme::label(name, cfg).color(color).wrapping(text::Wrapping::None);
        let height = cfg.bar.height.saturating_sub(6) as f32;
        let content = container(label).padding([0, 10]).height(height).center_y(height);
        let surface = c.surface;
        let backdrop = container(Visualizer {
            color: c.accent,
            running: player.playing() && cfg.media.visualizer,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface)),
            border: Border::default().rounded(visualizer::RADIUS),
            ..container::Style::default()
        });
        Some(
            mouse_area(stack![content].push_under(backdrop))
                .on_press(Message::Clicked)
                .on_middle_press(Message::Toggle)
                .into(),
        )
    }
}

/// "Title – Artist", cut to `max` characters. The title matters most, so
/// the artist is only there if some of it fits.
fn name(p: &Player, max: usize) -> String {
    let full = match (p.title.trim(), p.artist.trim()) {
        (title, "") => title.to_owned(),
        ("", artist) => artist.to_owned(),
        (title, artist) => format!("{title} – {artist}"),
    };
    match full.char_indices().nth(max.max(1)) {
        Some((i, _)) => format!("{}…", full[..i].trim_end_matches([' ', '–'])),
        None => full,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let name = |title: &str, artist: &str, max| super::name(&Player::test(title, artist), max);
        assert_eq!(name("Song", "Band", 40), "Song – Band");
        assert_eq!(name("Song", "", 40), "Song");
        assert_eq!(name("", "Band", 40), "Band");
        assert_eq!(name("Söng", "Band", 6), "Söng…");
        assert_eq!(name("A long title", "Band", 6), "A long…");
    }

    #[test]
    fn hidden_unless_playing() {
        let mut cfg = Config::default();
        let mut w = MediaWidget::default();
        assert!(w.view(&cfg).is_none());
        w.players = vec![Player::test("Song", "")];
        assert!(w.view(&cfg).is_some());
        w.players[0].status = mpris::Status::Paused;
        assert!(w.view(&cfg).is_none());
        cfg.media.show_paused = true;
        assert!(w.view(&cfg).is_some());
        w.players[0].status = mpris::Status::Stopped;
        assert!(w.view(&cfg).is_none());
    }
}
