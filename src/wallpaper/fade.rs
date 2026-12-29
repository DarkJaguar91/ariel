//! Shows a picture made of tiles, and changes to another without a gap.
//!
//! iced loads images in the background and draws nothing for one that
//! isn't there yet, so swapping pictures directly showed an empty screen
//! for a moment. This keeps the old picture up until every tile of the new
//! one is loaded, then fades over. It can also appear and disappear as a
//! whole, over whatever surfaces are below.

use super::tiles::Prepared;
use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, image as core_image, mouse, renderer};
use iced::widget::image::{FilterMethod, Handle};
use iced::{Element, Event, Length, Radians, Rectangle, Size, window};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// While tiles load, look this often.
const POLL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone)]
struct Tile {
    handle: Handle,
    /// Share of the picture: left, top, right, bottom, 0–1.
    area: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct Picture {
    /// Tells pictures apart.
    key: PathBuf,
    tiles: Vec<Tile>,
}

impl Picture {
    pub fn tiled(p: &Prepared) -> Self {
        let height: u32 = p.rows.iter().filter_map(|r| r.first()).map(|t| t.height).sum();
        let mut tiles = Vec::new();
        let mut y = 0;
        for row in &p.rows {
            let width: u32 = row.iter().map(|t| t.width).sum();
            let bottom = y + row.first().map_or(0, |t| t.height);
            let mut x = 0;
            for t in row {
                let share = |v: u32, of: u32| v as f32 / of.max(1) as f32;
                tiles.push(Tile {
                    handle: Handle::from_path(&t.path),
                    area: [
                        share(x, width),
                        share(y, height),
                        share(x + t.width, width),
                        share(bottom, height),
                    ],
                });
                x += t.width;
            }
            y = bottom;
        }
        let first = p.rows.first().and_then(|r| r.first());
        Self {
            key: first.map(|t| t.path.clone()).unwrap_or_default(),
            tiles,
        }
    }

    /// One image, stretched to fill.
    pub fn single(key: PathBuf, handle: Handle) -> Self {
        Self {
            key,
            tiles: vec![Tile {
                handle,
                area: [0.0, 0.0, 1.0, 1.0],
            }],
        }
    }

    /// Whether every tile can be drawn now. Asking also starts loading,
    /// and keeps loaded tiles from being dropped as unused.
    fn loaded(&self, renderer: &iced::Renderer) -> bool {
        // Not `all`, which would stop at the first missing one.
        self.tiles
            .iter()
            .filter(|t| renderer.measure_image(&t.handle).is_none())
            .count()
            == 0
    }

    fn draw(&self, renderer: &mut iced::Renderer, bounds: Rectangle, opacity: f32) {
        for tile in &self.tiles {
            let [left, top, right, bottom] = tile.area;
            let area = Rectangle {
                x: bounds.x + left * bounds.width,
                y: bounds.y + top * bounds.height,
                width: (right - left) * bounds.width,
                height: (bottom - top) * bounds.height,
            };
            let image = core_image::Image {
                handle: tile.handle.clone(),
                filter_method: FilterMethod::default(),
                rotation: Radians(0.0),
                border_radius: 0.0.into(),
                opacity,
                snap: true,
            };
            renderer.draw_image(image, area, bounds);
        }
    }
}

pub struct Fade<Message> {
    /// `None` leaves whatever is shown.
    picture: Option<Picture>,
    duration: Duration,
    on_shown: Option<Message>,
    /// Appearing and disappearing as a whole; `None` for at once, always.
    reveal: Option<Reveal<Message>>,
}

struct Reveal<Message> {
    visible: bool,
    duration: Duration,
    on_hidden: Message,
}

impl<Message> Fade<Message> {
    pub fn new(picture: Option<Picture>, duration: Duration) -> Self {
        Self {
            picture,
            duration,
            on_shown: None,
            reveal: None,
        }
    }

    /// Fade in from nothing once the first picture is loaded, and out again
    /// when `visible` turns false; `on_hidden` is sent when it's gone.
    pub fn reveal(mut self, visible: bool, duration: Duration, on_hidden: Message) -> Self {
        self.reveal = Some(Reveal {
            visible,
            duration,
            on_hidden,
        });
        self
    }

    /// Sent once `picture` is completely shown.
    pub fn on_shown(mut self, message: Message) -> Self {
        self.on_shown = Some(message);
        self
    }
}

#[derive(Default)]
struct State {
    shown: Option<Picture>,
    next: Option<Next>,
    /// How far revealed, 0–1, if the widget does that.
    presence: f32,
    last_step: Option<Instant>,
    /// `on_hidden` went out.
    hidden: bool,
}

struct Next {
    picture: Picture,
    /// When it was loaded and the fade began.
    since: Option<Instant>,
    /// 0–1.
    progress: f32,
}

impl State {
    /// Aim for `picture`, if that isn't where things are going already.
    fn target(&mut self, picture: Option<&Picture>) {
        let Some(picture) = picture else { return };
        let current = self.next.as_ref().map(|n| &n.picture).or(self.shown.as_ref());
        if current.is_some_and(|c| c.key == picture.key) {
            return;
        }
        // Changed mind mid-fade: go on from the one that's mostly there.
        if let Some(next) = self.next.take()
            && next.progress > 0.5
        {
            self.shown = Some(next.picture);
        }
        // Back to the one still up.
        if self.shown.as_ref().is_some_and(|s| s.key == picture.key) {
            return;
        }
        self.next = Some(Next {
            picture: picture.clone(),
            since: None,
            progress: 0.0,
        });
    }

    /// Move the reveal on; `true` when it's just been hidden completely.
    fn step_reveal(&mut self, now: Instant, visible: bool, duration: Duration) -> bool {
        let dt = self
            .last_step
            .map_or(1.0 / 60.0, |t| now.saturating_duration_since(t).as_secs_f32())
            // A late frame shouldn't skip half of it.
            .min(1.0 / 20.0);
        let by = dt / duration.as_secs_f32().max(0.001);
        if visible {
            self.hidden = false;
            // Nothing to show yet.
            if self.shown.is_some() {
                self.presence = (self.presence + by).min(1.0);
            }
        } else {
            // Leave with one picture: the one mostly up.
            if let Some(next) = self.next.take()
                && next.progress > 0.5
            {
                self.shown = Some(next.picture);
            }
            self.presence = if self.shown.is_some() {
                (self.presence - by).max(0.0)
            } else {
                0.0
            };
        }
        let moving = if visible {
            self.shown.is_some() && self.presence < 1.0
        } else {
            self.presence > 0.0
        };
        self.last_step = moving.then_some(now);
        !visible && self.presence == 0.0 && !std::mem::replace(&mut self.hidden, true)
    }

    /// Move the fade on; `true` when it just finished.
    fn step(&mut self, now: Instant, duration: Duration, loaded: impl Fn(&Picture) -> bool) -> bool {
        let Some(next) = &mut self.next else { return false };
        if next.since.is_none() && loaded(&next.picture) {
            next.since = Some(now);
        }
        let Some(since) = next.since else { return false };
        let passed = now.saturating_duration_since(since).as_secs_f32();
        // Appearing from nothing is up to `reveal`.
        next.progress = if duration.is_zero() || self.shown.is_none() {
            1.0
        } else {
            (passed / duration.as_secs_f32()).min(1.0)
        };
        if next.progress < 1.0 {
            return false;
        }
        self.shown = self.next.take().map(|n| n.picture);
        true
    }
}

impl<Message: Clone> Widget<Message, iced::Theme, iced::Renderer> for Fade<Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        let mut revealing = false;
        match &self.reveal {
            Some(r) => {
                if r.visible {
                    state.target(self.picture.as_ref());
                }
                if state.step_reveal(*now, r.visible, r.duration) {
                    shell.publish(r.on_hidden.clone());
                }
                revealing = state.last_step.is_some();
            }
            None => {
                state.target(self.picture.as_ref());
                state.presence = 1.0;
            }
        }
        if revealing {
            shell.request_redraw();
            // One fade at a time. Asking keeps the next one loading.
            if let Some(next) = &state.next {
                next.picture.loaded(renderer);
            }
        } else if state.step(*now, self.duration, |p| p.loaded(renderer))
            && let Some(message) = &self.on_shown
        {
            shell.publish(message.clone());
        }
        // The first picture just landed: start revealing it.
        if self.reveal.as_ref().is_some_and(|r| r.visible) && state.shown.is_some() && state.presence < 1.0 {
            shell.request_redraw();
        }
        match &state.next {
            Some(Next { since: Some(_), .. }) => shell.request_redraw(),
            Some(_) => {
                // Keep it from being dropped while it loads bit by bit.
                shell.request_redraw_at(*now + POLL);
            }
            None => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        if state.presence < 1.0 {
            if let Some(shown) = &state.shown {
                shown.draw(renderer, bounds, ease(state.presence));
            }
            return;
        }
        if let Some(shown) = &state.shown {
            shown.draw(renderer, bounds, 1.0);
        }
        if let Some(next) = state.next.as_ref().filter(|n| n.since.is_some()) {
            let opacity = ease(next.progress);
            renderer.with_layer(bounds, |r| next.picture.draw(r, bounds, opacity));
        }
    }
}

/// Slow at both ends.
fn ease(p: f32) -> f32 {
    p * p * (3.0 - 2.0 * p)
}

impl<'a, Message: Clone + 'a> From<Fade<Message>> for Element<'a, Message> {
    fn from(f: Fade<Message>) -> Self {
        Element::new(f)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tiles;
    use super::*;

    fn picture(key: &str) -> Picture {
        Picture::single(key.into(), Handle::from_path(key))
    }

    fn keys(s: &State) -> (Option<&str>, Option<&str>) {
        let key = |p: &Picture| p.key.to_str().unwrap().to_owned().leak() as &str;
        (s.shown.as_ref().map(key), s.next.as_ref().map(|n| key(&n.picture)))
    }

    #[test]
    fn waits_until_loaded_then_fades() {
        let (mut s, start) = (State::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        let fade = Duration::from_millis(200);
        s.target(Some(&picture("a")));
        assert!(!s.step(at(0), fade, |_| false));
        // The first one appears at once.
        assert!(s.step(at(500), fade, |_| true));
        assert_eq!(keys(&s), (Some("a"), None));

        // The old one stays while the new one loads.
        s.target(Some(&picture("b")));
        assert!(!s.step(at(800), fade, |_| false));
        assert_eq!(keys(&s), (Some("a"), Some("b")));
        s.target(None);
        assert!(!s.step(at(900), fade, |_| true));
        assert!(!s.step(at(1000), fade, |_| true));
        assert!(s.step(at(1100), fade, |_| true));
        assert_eq!(keys(&s), (Some("b"), None));
        // Finished is reported once.
        assert!(!s.step(at(1101), fade, |_| true));
    }

    #[test]
    fn changes_of_mind() {
        let (mut s, start) = (State::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        let fade = Duration::from_millis(100);
        s.target(Some(&picture("a")));
        s.step(at(0), Duration::ZERO, |_| true);
        s.target(Some(&picture("b")));
        s.step(at(0), fade, |_| true);
        s.step(at(30), fade, |_| true);
        // Barely begun: back to the first without a fade.
        s.target(Some(&picture("a")));
        assert_eq!(keys(&s), (Some("a"), None));
        // Nearly there: goes on from it.
        s.target(Some(&picture("b")));
        s.step(at(100), fade, |_| true);
        s.step(at(180), fade, |_| true);
        s.target(Some(&picture("c")));
        assert_eq!(keys(&s), (Some("b"), Some("c")));
    }

    #[test]
    fn reveals_and_hides() {
        let (mut s, start) = (State::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        let d = Duration::from_millis(100);
        // Waits for a picture.
        assert!(!s.step_reveal(at(0), true, d));
        assert_eq!(s.presence, 0.0);
        s.target(Some(&picture("a")));
        s.step(at(1), Duration::ZERO, |_| true);
        for i in 0..10 {
            assert!(!s.step_reveal(at(10 + i * 16), true, d));
        }
        assert_eq!(s.presence, 1.0);
        assert!(s.last_step.is_none());
        // Out again, reported once.
        let gone = (0..20).filter(|i| s.step_reveal(at(500 + i * 16), false, d)).count();
        assert_eq!((gone, s.presence), (1, 0.0));
        // Hiding before anything was shown is over at once.
        let mut s = State::default();
        assert!(s.step_reveal(at(0), false, d));
        assert!(!s.step_reveal(at(16), false, d));
    }

    #[test]
    fn tiles_meet() {
        let tile = |n: &str, width, height| tiles::Tile {
            path: n.into(),
            width,
            height,
        };
        let p = Picture::tiled(&Prepared {
            rows: vec![
                vec![tile("0", 1024, 1000), tile("1", 976, 1000)],
                vec![tile("2", 1024, 250), tile("3", 976, 250)],
            ],
        });
        let areas: Vec<_> = p.tiles.iter().map(|t| t.area).collect();
        assert_eq!(areas[0], [0.0, 0.0, 0.512, 0.8]);
        assert_eq!(areas[3], [0.512, 0.8, 1.0, 1.0]);
    }
}
