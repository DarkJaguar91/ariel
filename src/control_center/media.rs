//! Media tab: every player, with its cover, progress (drag to jump) and
//! controls. Covers are loaded only while the tab is open.

use super::overview::{MUSIC, NEXT, PAUSE, PLAY, PREVIOUS};
use super::ui::{self, card, icon};
use crate::config::Config;
use crate::services::artwork;
use crate::services::mpris::{self, Action, Player};
use crate::services::thumbnail::Pixels;
use crate::theme;
use iced::widget::{Column, button, column, container, image, row, scrollable, slider, text};
use iced::{Alignment, Background, Border, ContentFit, Element, Length, Padding, Task};
use std::collections::HashMap;
use std::time::Duration;

/// Cover size on screen, and in pixels (for up to 2× scale).
const COVER: f32 = 112.0;
const COVER_PIXELS: u32 = 224;

#[derive(Default)]
pub struct MediaTab {
    /// Covers by address; `None` while loading or if it can't be.
    covers: HashMap<String, Option<image::Handle>>,
    /// Positions read since the players last changed, by bus name.
    positions: HashMap<String, Duration>,
    /// Slider being dragged: bus name and seconds.
    drag: Option<(String, f32)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Once a second: positions move without being announced.
    Tick,
    Position(String, Option<Duration>),
    Cover(String, Option<Pixels>),
    Act(String, Action),
    Drag(String, f32),
    Release,
    Sought(String, Result<(), String>),
    Done(Result<(), String>),
}

impl MediaTab {
    /// The tab opened, or the players changed while it's open.
    pub fn show(&mut self, players: &[Player]) -> Task<Message> {
        self.positions.clear();
        self.covers.retain(|url, _| players.iter().any(|p| p.art_url == *url));
        let mut tasks = Vec::new();
        for url in players.iter().map(|p| &p.art_url).filter(|u| !u.is_empty()) {
            if !self.covers.contains_key(url) {
                self.covers.insert(url.clone(), None);
                let key = url.clone();
                tasks.push(Task::perform(artwork::load(url.clone(), COVER_PIXELS), move |p| {
                    Message::Cover(key.clone(), p)
                }));
            }
        }
        Task::batch(tasks)
    }

    pub fn hide(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, message: Message, players: &[Player]) -> Task<Message> {
        match message {
            Message::Tick => {
                let playing = players.iter().filter(|p| p.playing() && p.length.is_some());
                return Task::batch(playing.map(|p| read_position(p.bus.clone())));
            }
            Message::Position(bus, Some(position)) => {
                self.positions.insert(bus, position);
            }
            Message::Position(_, None) => {}
            Message::Cover(url, pixels) => {
                // Only if it's still wanted.
                if let Some(cover) = self.covers.get_mut(&url) {
                    *cover = pixels.map(|p| image::Handle::from_rgba(p.width, p.height, p.data));
                }
            }
            Message::Act(bus, action) => return Task::perform(mpris::act(bus, action), Message::Done),
            Message::Drag(bus, seconds) => self.drag = Some((bus, seconds)),
            Message::Release => {
                if let Some((bus, seconds)) = self.drag.take()
                    && let Some(p) = players.iter().find(|p| p.bus == bus)
                {
                    let to = Duration::from_secs_f32(seconds.max(0.0));
                    // Shown there right away, before the player confirms.
                    self.positions.insert(bus.clone(), to);
                    return Task::perform(mpris::seek(p.clone(), to), move |r| Message::Sought(bus.clone(), r));
                }
            }
            Message::Sought(bus, result) => {
                if let Err(e) = result {
                    eprintln!("ariel: media: {e}");
                }
                return read_position(bus);
            }
            Message::Done(Err(e)) => eprintln!("ariel: media: {e}"),
            Message::Done(Ok(())) => {}
        }
        Task::none()
    }

    pub fn view<'a>(&'a self, cfg: &'a Config, players: &'a [Player]) -> Element<'a, super::Message> {
        if players.is_empty() {
            return container(theme::label("Nothing playing", cfg).color(cfg.colors.muted))
                .center(Length::Fill)
                .into();
        }
        let cards = players
            .iter()
            .map(|p| card(cfg, self.player(cfg, p).map(super::Message::Media)));
        scrollable(
            Column::with_children(cards)
                .spacing(10)
                .padding(Padding::ZERO.right(12)),
        )
        .height(Length::Fill)
        .into()
    }

    fn player<'a>(&'a self, cfg: &'a Config, p: &'a Player) -> Element<'a, Message> {
        let muted = cfg.colors.muted;
        let small = cfg.font.size * 0.85;
        let title = if p.title.is_empty() { "Unknown title" } else { &p.title };
        let mut about = column![
            theme::label(ui::truncate(&p.app, 30), cfg).size(small).color(muted),
            theme::label(ui::truncate(title, 60), cfg)
                .size(cfg.font.size * 1.1)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(4)
        .width(Length::Fill);
        if !p.artist.is_empty() {
            about = about.push(theme::label(ui::truncate(&p.artist, 34), cfg));
        }
        // Singles often name the album after the song.
        if !p.album.is_empty() && p.album != p.title {
            about = about.push(theme::label(ui::truncate(&p.album, 34), cfg).size(small).color(muted));
        }

        let control = |glyph, action, enabled: bool| {
            button(icon(cfg, glyph))
                .padding([4, 10])
                .style(theme::icon_button(cfg))
                .on_press_maybe(enabled.then(|| Message::Act(p.bus.clone(), action)))
        };
        let controls = row![
            control(PREVIOUS, Action::Previous, p.can_previous),
            control(if p.playing() { PAUSE } else { PLAY }, Action::PlayPause, true),
            control(NEXT, Action::Next, p.can_next),
        ]
        .spacing(8);

        let top = row![self.cover(cfg, p), about].spacing(14);
        column![top]
            .push(p.length.map(|length| self.progress(cfg, p, length)))
            .push(container(controls).center_x(Length::Fill))
            .spacing(10)
            .into()
    }

    fn cover<'a>(&self, cfg: &'a Config, p: &Player) -> Element<'a, Message> {
        if let Some(Some(handle)) = self.covers.get(&p.art_url) {
            return image(handle.clone())
                .content_fit(ContentFit::Cover)
                .width(COVER)
                .height(COVER)
                .border_radius(10)
                .into();
        }
        let surface = cfg.colors.surface;
        container(icon(cfg, MUSIC).size(COVER * 0.4).color(cfg.colors.muted))
            .center(COVER)
            .style(move |_| container::Style {
                background: Some(Background::Color(surface)),
                border: Border::default().rounded(10),
                ..container::Style::default()
            })
            .into()
    }

    fn progress<'a>(&'a self, cfg: &'a Config, p: &'a Player, length: Duration) -> Element<'a, Message> {
        let total = length.as_secs_f32();
        let position = match &self.drag {
            Some((bus, seconds)) if *bus == p.bus => *seconds,
            _ => self.positions.get(&p.bus).unwrap_or(&p.position).as_secs_f32(),
        }
        .min(total);
        let time = |seconds: f32| {
            theme::label(clock(seconds as u64), cfg)
                .size(cfg.font.size * 0.85)
                .color(cfg.colors.muted)
        };
        let bar: Element<'_, Message> = if p.can_seek {
            slider(0.0..=total, position, |s| Message::Drag(p.bus.clone(), s))
                .step(1.0_f32)
                .on_release(Message::Release)
                .style(theme::slider(cfg))
                .into()
        } else {
            ui::meter(cfg, 100.0 * position / total, false)
        };
        row![time(position), bar, time(total)]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
    }
}

fn read_position(bus: String) -> Task<Message> {
    Task::perform(mpris::position(bus.clone()), move |p| Message::Position(bus.clone(), p))
}

/// "3:07", "1:02:03".
fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!(clock(7), "0:07");
        assert_eq!(clock(187), "3:07");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[test]
    fn dragging_and_positions() {
        let players = [Player::test("Song", "")];
        let bus = players[0].bus.clone();
        let mut tab = MediaTab::default();
        let _ = tab.update(Message::Drag(bus.clone(), 30.0), &players);
        // Reads that arrive mid-drag don't end it.
        let _ = tab.update(Message::Position(bus.clone(), Some(Duration::from_secs(5))), &players);
        assert_eq!(tab.drag, Some((bus.clone(), 30.0)));
        let _ = tab.update(Message::Release, &players);
        assert!(tab.drag.is_none());
        assert_eq!(tab.positions[&bus], Duration::from_secs(30));
        // A new track starts from its own position.
        let _ = tab.show(&players);
        assert!(tab.positions.is_empty());
    }
}
