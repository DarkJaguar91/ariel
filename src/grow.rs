//! How ariel's popups come and go: the frame grows out of the bar, a screen
//! edge or its own middle, and shrinks back the same way. The content is
//! laid out at full size all along and (un)covered, so nothing reflows, and
//! the surface needn't be resized for every frame.
//!
//! A widget of its own so that animating it only redraws its surface; a
//! message per frame would rebuild every ariel surface.

use crate::config::Position;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse, overlay, renderer};
use iced::widget::container;
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, Theme, Vector, window};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const OPENING: Duration = Duration::from_millis(240);
const CLOSING: Duration = Duration::from_millis(180);
/// Keeps half-uncovered content off the frame's border and out of its round
/// corners. Less than the content's own padding, so it ends unnoticed.
const INSET: f32 = 5.0;

/// Done when anything closing should long be gone, frames drawn or not.
pub async fn closed() {
    tokio::time::sleep(CLOSING * 3).await;
}

/// A horizontal stretch of the popup, from its left edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub x: f32,
    pub width: f32,
}

/// Where it grows from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    /// This edge of it, starting as wide as the span; `None` for the full
    /// width.
    Edge(Position, Option<Span>),
    /// Its middle, in every direction.
    Center,
}

impl Origin {
    /// What's there at the very start.
    fn start(self, full: Rectangle) -> Rectangle {
        match self {
            Origin::Edge(edge, span) => {
                let span = span.unwrap_or(Span {
                    x: 0.0,
                    width: full.width,
                });
                let left = span.x.clamp(0.0, full.width);
                let right = (span.x + span.width).clamp(left, full.width);
                Rectangle {
                    x: full.x + left,
                    y: match edge {
                        Position::Top => full.y,
                        Position::Bottom => full.y + full.height,
                    },
                    width: right - left,
                    height: 0.0,
                }
            }
            Origin::Center => Rectangle::new(full.center(), Size::ZERO),
        }
    }
}

pub struct Grow<'a, Message> {
    content: Element<'a, Message>,
    origin: Origin,
    style: container::Style,
    /// Set to shrink; sent once it's gone.
    closing: Option<Message>,
    /// One of a stack: takes only as much height as is showing, plus this
    /// gap on the side away from its edge.
    stacked: Option<f32>,
    /// `None` keeps it in the widget tree.
    motion: Option<Motion>,
}

/// How far along it is, for owners that keep it themselves. iced matches
/// widgets in a list to the last frame's by guessing, and guesses wrong for
/// some changes; the movement would go on in another one.
#[derive(Clone, Default)]
pub struct Motion(Rc<RefCell<State>>);

impl<'a, Message> Grow<'a, Message> {
    /// `style` is the frame's; `content` shouldn't draw one.
    pub fn new(content: impl Into<Element<'a, Message>>, origin: Origin, style: container::Style) -> Self {
        Self {
            content: content.into(),
            origin,
            style,
            closing: None,
            stacked: None,
            motion: None,
        }
    }

    /// Shrink back, and send `on_gone` when that's done.
    pub fn closing(mut self, on_gone: Option<Message>) -> Self {
        self.closing = on_gone;
        self
    }

    /// Make room in a stack bit by bit, with `gap` to the next one. The
    /// content needs a height of its own.
    pub fn stacked(mut self, gap: f32, motion: Motion) -> Self {
        self.stacked = Some(gap);
        self.motion = Some(motion);
        self
    }
}

#[derive(Default)]
struct State {
    /// 0–1.
    progress: f32,
    /// Last frame of a movement still going on.
    last_step: Option<Instant>,
    /// Shrunk away, and said so.
    gone: bool,
}

impl State {
    /// `true` when it has just shrunk away.
    fn step(&mut self, now: Instant, closing: bool) -> bool {
        let (end, by) = if closing { (0.0, -1.0) } else { (1.0, 1.0) };
        // The first frame of a new surface can take a while, and a late one
        // shouldn't skip half of the movement.
        let dt = self
            .last_step
            .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32())
            .min(1.0 / 30.0);
        let duration = if closing { CLOSING } else { OPENING };
        self.progress = (self.progress + by * dt / duration.as_secs_f32()).clamp(0.0, 1.0);
        self.gone &= closing;
        self.last_step = (self.progress != end).then_some(now);
        closing && self.progress == 0.0 && !std::mem::replace(&mut self.gone, true)
    }
}

/// Fast at first, settling at the end.
fn ease(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}

/// The part of `full` that's there at `progress`.
fn frame(full: Rectangle, origin: Origin, progress: f32) -> Rectangle {
    let p = ease(progress);
    let start = origin.start(full);
    let between = |a: f32, b: f32| a + (b - a) * p;
    Rectangle {
        x: between(start.x, full.x),
        y: between(start.y, full.y),
        width: between(start.width, full.width),
        height: between(start.height, full.height),
    }
}

/// Where content may be drawn in `frame`: clear of the sides that move.
fn inside(frame: Rectangle, full: Rectangle) -> Rectangle {
    let inset = |moved: f32| if moved.abs() > 0.01 { INSET } else { 0.0 };
    let left = inset(frame.x - full.x);
    let top = inset(frame.y - full.y);
    let right = inset(frame.x + frame.width - full.x - full.width);
    let bottom = inset(frame.y + frame.height - full.y - full.height);
    Rectangle {
        x: frame.x + left,
        y: frame.y + top,
        width: (frame.width - left - right).max(0.0),
        height: (frame.height - top - bottom).max(0.0),
    }
}

/// The content's own layout, which `layout` wraps.
fn inner(layout: Layout<'_>) -> Layout<'_> {
    layout.children().next().expect("always has one child")
}

impl<Message> Grow<'_, Message> {
    fn motion<'t>(&'t self, tree: &'t Tree) -> &'t Motion {
        self.motion.as_ref().unwrap_or_else(|| tree.state.downcast_ref())
    }

    /// What's showing now.
    fn shown(&self, tree: &Tree, layout: Layout<'_>) -> Rectangle {
        let progress = self.motion(tree).0.borrow().progress;
        frame(inner(layout).bounds(), self.origin, progress)
    }

    /// Parts that are still covered can't be pointed at.
    fn cursor(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor) -> mouse::Cursor {
        let moving = self.motion(tree).0.borrow().progress < 1.0;
        if moving && !cursor.is_over(self.shown(tree, layout)) {
            mouse::Cursor::Unavailable
        } else {
            cursor
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for Grow<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Motion>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Motion::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        let size = self.content.as_widget().size();
        match self.stacked {
            Some(_) => Size::new(size.width, Length::Shrink),
            None => size,
        }
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let progress = self.motion(tree).0.borrow().progress;
        // The surface may not have grown for it yet.
        let own = match self.stacked {
            Some(_) => layout::Limits::new(Size::ZERO, Size::new(limits.max().width, f32::INFINITY)),
            None => *limits,
        };
        let content = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &own);
        let size = content.size();
        let Some(gap) = self.stacked else {
            return layout::Node::with_children(size, vec![content]);
        };
        let height = (size.height + gap) * ease(progress);
        let y = match self.origin {
            Origin::Edge(Position::Bottom, _) => height - size.height,
            _ => 0.0,
        };
        layout::Node::with_children(Size::new(size.width, height), vec![content.move_to(Point::new(0.0, y))])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], inner(layout), renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let mut state = self.motion(tree).0.borrow_mut();
            let before = state.progress;
            if state.step(*now, self.closing.is_some())
                && let Some(message) = self.closing.clone()
            {
                shell.publish(message);
            }
            if state.last_step.is_some() {
                shell.request_redraw();
            }
            if self.stacked.is_some() && state.progress != before {
                shell.invalidate_layout();
            }
        } else if self.closing.is_some() {
            // On its way out: no more clicks or keys.
            return;
        }
        let cursor = self.cursor(tree, layout, cursor);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            inner(layout),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let cursor = self.cursor(tree, layout, cursor);
        self.content
            .as_widget()
            .mouse_interaction(&tree.children[0], inner(layout), cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let progress = self.motion(tree).0.borrow().progress;
        let layout = inner(layout);
        let area = frame(layout.bounds(), self.origin, progress);
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        renderer.fill_quad(
            renderer::Quad {
                bounds: area,
                border: self.style.border,
                shadow: self.style.shadow,
                snap: self.style.snap,
            },
            self.style.background.unwrap_or(Color::TRANSPARENT.into()),
        );
        let content = |renderer: &mut iced::Renderer, viewport: &Rectangle| {
            self.content
                .as_widget()
                .draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        };
        if progress >= 1.0 {
            content(renderer, viewport);
        } else if let Some(visible) = inside(area, layout.bounds()).intersection(viewport) {
            renderer.with_layer(visible, |r| content(r, &visible));
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(&mut tree.children[0], inner(layout), renderer, viewport, translation)
    }
}

impl<'a, Message: Clone + 'a> From<Grow<'a, Message>> for Element<'a, Message> {
    fn from(g: Grow<'a, Message>) -> Self {
        Element::new(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Rectangle = Rectangle {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 500.0,
    };

    #[test]
    fn grows_from_the_widget_at_the_bar() {
        let from = Some(Span { x: 200.0, width: 40.0 });
        let start = frame(FULL, Origin::Edge(Position::Top, from), 0.0);
        assert_eq!((start.x, start.y, start.width, start.height), (200.0, 0.0, 40.0, 0.0));
        assert_eq!(frame(FULL, Origin::Edge(Position::Top, from), 1.0), FULL);
        // Under a bar at the bottom, the bottom edge stays put.
        let half = frame(FULL, Origin::Edge(Position::Bottom, from), 0.5);
        assert!(half.height < 500.0);
        assert!((half.y + half.height - 500.0).abs() < 0.01);
        assert_eq!(frame(FULL, Origin::Edge(Position::Bottom, from), 1.0), FULL);
    }

    #[test]
    fn stays_inside_the_panel() {
        // Wider than the panel, or partly beside it.
        for (x, width) in [(-50.0, 600.0), (420.0, 60.0), (-30.0, 50.0)] {
            for p in [0.0, 0.3, 1.0] {
                let r = frame(FULL, Origin::Edge(Position::Top, Some(Span { x, width })), p);
                assert!(r.x >= 0.0 && r.width >= 0.0 && r.x + r.width <= 440.01, "{r:?}");
            }
        }
        // Without a widget it's as wide as the panel at once.
        assert_eq!(frame(FULL, Origin::Edge(Position::Top, None), 0.2).width, 440.0);
    }

    #[test]
    fn grows_from_the_middle() {
        let half = frame(FULL, Origin::Center, 0.5);
        assert!(half.width > 0.0 && half.width < 440.0);
        assert_eq!(half.center(), FULL.center());
        assert_eq!(frame(FULL, Origin::Center, 1.0), FULL);
    }

    #[test]
    fn content_keeps_off_moving_sides() {
        let edge = Origin::Edge(Position::Top, None);
        let area = frame(FULL, edge, 0.5);
        let clip = inside(area, FULL);
        // Only the bottom moves.
        assert_eq!((clip.x, clip.y, clip.width), (0.0, 0.0, 440.0));
        assert_eq!(clip.height, area.height - INSET);
        assert_eq!(inside(FULL, FULL), FULL);
    }

    #[test]
    fn late_frames_dont_skip_it() {
        let (mut s, start) = (State::default(), Instant::now());
        s.step(start, false);
        assert_eq!(s.progress, 0.0);
        s.step(start + Duration::from_secs(1), false);
        assert!(s.progress < 0.2);
        for i in 0..20 {
            s.step(start + Duration::from_millis(1000 + i * 16), false);
        }
        assert_eq!(s.progress, 1.0);
        assert!(s.last_step.is_none());
    }

    #[test]
    fn shrinks_away_once() {
        let start = Instant::now();
        let at = |i: u64| start + Duration::from_millis(i * 16);
        // From fully open, and from halfway.
        for progress in [1.0, 0.5] {
            let mut s = State {
                progress,
                ..State::default()
            };
            assert!(!s.step(at(0), true));
            assert_eq!(s.progress, progress);
            assert_eq!((1..30).filter(|i| s.step(at(*i), true)).count(), 1);
            assert_eq!((s.progress, s.last_step), (0.0, None));
        }
        // Closed before it showed at all.
        let mut s = State::default();
        assert!(s.step(at(0), true));
        // Shown again after all: it says so again the next time.
        s.step(at(1), false);
        s.step(at(2), false);
        assert!(s.progress > 0.0);
        assert_eq!((3..30).filter(|i| s.step(at(*i), true)).count(), 1);
    }
}
