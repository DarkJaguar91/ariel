//! The hand of cards: up to `2 * SIDE + 1` cards on an arc whose pivot is
//! below the screen, so they fan out like cards held in a hand. The middle
//! card is the selected one, raised and enlarged; the outermost ones sit in
//! the bottom corners. Cards further out slide off past the corners, which
//! is what makes turning the hand look like a carousel.
//!
//! The hand's position is animated inside the widget: it eases toward the
//! selected index on every redraw and asks for another frame until it
//! arrives, so the app only ever deals in whole indexes.
//!
//! The hand rises from below the screen when it first appears, the middle
//! card leading, and sinks back out when told to leave.
//!
//! iced can't rotate quads, so card frames and shadows are triangle meshes
//! built here (with a soft fringe for antialiasing), and thumbnails are
//! images drawn with iced's own rotation. Each card gets its own layer,
//! since within a layer iced draws all meshes before all images.

use crate::config::Config;
use iced::advanced::Renderer as _;
use iced::advanced::graphics::color;
use iced::advanced::graphics::mesh::{self, Indexed, Mesh, SolidVertex2D};
use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::Renderer as _;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, renderer, text};
use iced::widget::image;
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Radians, Rectangle, Size, Transformation, Vector, alignment,
    window,
};
use std::time::Instant;

/// Cards shown on each side of the selected one.
pub const SIDE: usize = 4;
/// Corner radius and frame width of a card, in logical pixels.
const RADIUS: f32 = 12.0;
const SEGMENTS: usize = 6;
/// How much bigger the selected card is.
const ZOOM: f32 = 0.3;
/// Cards lean this much more than their place on the arc, for a fuller fan.
const LEAN: f32 = 1.5;
/// Per-second rate the hand closes the distance to its target.
const SPEED: f32 = 14.0;
const HOVER_SPEED: f32 = 18.0;
/// Seconds a card takes to rise and to sink, and how much later each card
/// starts than its neighbour nearer the middle.
const RISE: f32 = 0.42;
const SINK: f32 = 0.28;
const STAGGER: f32 = 0.028;

pub struct Card {
    pub image: Option<image::Handle>,
    pub failed: bool,
    pub video: bool,
}

struct Colors {
    frame: Color,
    accent: Color,
    placeholder: Color,
    failed: Color,
    text: Color,
}

pub struct Fan<'a, Message> {
    cards: Vec<Card>,
    selected: usize,
    title: Option<String>,
    hint: Option<String>,
    /// Sent once the hand has sunk out of sight; set means it's leaving.
    on_gone: Option<Message>,
    on_click: Box<dyn Fn(usize) -> Message + 'a>,
    on_scroll: Box<dyn Fn(i32) -> Message + 'a>,
    colors: Colors,
    font: Font,
    font_size: f32,
}

impl<'a, Message> Fan<'a, Message> {
    pub fn new(
        cards: Vec<Card>,
        selected: usize,
        cfg: &Config,
        on_click: impl Fn(usize) -> Message + 'a,
        on_scroll: impl Fn(i32) -> Message + 'a,
    ) -> Self {
        let c = &cfg.colors;
        Self {
            cards,
            selected,
            title: None,
            hint: None,
            on_gone: None,
            on_click: Box::new(on_click),
            on_scroll: Box::new(on_scroll),
            colors: Colors {
                frame: Color { a: 1.0, ..c.surface },
                accent: Color { a: 1.0, ..c.accent },
                placeholder: Color { a: 1.0, ..c.background },
                failed: Color { a: 0.6, ..c.urgent },
                text: Color::WHITE,
            },
            font: cfg.font(),
            font_size: cfg.font.size,
        }
    }

    /// Shown above the selected card.
    pub fn title(mut self, title: Option<String>) -> Self {
        self.title = title;
        self
    }

    /// Muted line at the top of the screen.
    pub fn hint(mut self, hint: String) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Sink out of the screen, then send `on_gone`. Input is ignored.
    pub fn leave(mut self, on_gone: Message) -> Self {
        self.on_gone = Some(on_gone);
        self
    }
}

struct State {
    /// Where the hand is: a fractional card index, `0..n`.
    position: f32,
    /// Card count the position belongs to; a new list starts over.
    count: usize,
    /// Each card's hover lift, 0–1.
    hover: Vec<f32>,
    /// Back-to-front drawing order, kept from frame to frame (see `restack`).
    order: Vec<usize>,
    hovered: Option<usize>,
    last_frame: Option<Instant>,
    /// Touchpad scrolling, in pixels not yet turned into a step.
    scroll: f32,
    /// Seconds since the hand began to rise, or to sink.
    clock: f32,
    leaving: bool,
    gone: bool,
}

impl State {
    fn new(selected: usize, count: usize) -> Self {
        Self {
            position: selected as f32,
            count,
            hover: vec![0.0; count],
            order: {
                let mut order = Vec::new();
                restack(&mut order, selected as f32, count);
                order
            },
            hovered: None,
            last_frame: None,
            scroll: 0.0,
            clock: 0.0,
            leaving: false,
            gone: false,
        }
    }

    /// How far below its place something `steps` cards from the middle is:
    /// 0 there, 1 out of sight.
    fn below(&self, steps: f32) -> f32 {
        let late = steps.min(SIDE as f32 + 1.0) * STAGGER;
        if self.leaving {
            // The outermost go first, and everything speeds up.
            let late = (SIDE as f32 + 1.0) * STAGGER - late;
            ((self.clock - late) / SINK).clamp(0.0, 1.0).powi(2)
        } else {
            // Fast at first, settling gently.
            (1.0 - (self.clock - late) / RISE).clamp(0.0, 1.0).powi(3)
        }
    }

    /// Whether the hand is still on its way in or out.
    fn travelling(&self) -> bool {
        self.clock < STAGGER * (SIDE as f32 + 1.0) + if self.leaving { SINK } else { RISE }
    }
}

/// A card's place on screen.
#[derive(Debug, Clone, Copy)]
struct Placed {
    center: Point,
    angle: f32,
    width: f32,
    height: f32,
    opacity: f32,
    /// 1 for the selected card in place, 0 for the rest.
    focus: f32,
}

/// The arc, from the screen size and how many cards a side it holds.
struct Arc {
    width: f32,
    height: f32,
    side: f32,
    pivot: Point,
    radius: f32,
    /// Angle at the outermost card.
    spread: f32,
    lift: f32,
}

impl Arc {
    fn new(bounds: Rectangle, count: usize) -> Self {
        let (w, h) = (bounds.width, bounds.height);
        let side = if count > 2 * SIDE + 1 { SIDE } else { (count / 2).max(1) } as f32;
        // Cards have the screen's shape.
        let (cw, ch) = (w * 0.24, h * 0.24);
        // Middle of the arc (before the selected card's lift), and where the
        // outermost cards' centres go: in the bottom corners.
        let top = h - ch * 0.9;
        let corner = Point::new(cw * 0.5 + w * 0.01, h - ch * 0.45);
        let across = w / 2.0 - corner.x;
        let drop = (corner.y - top).max(1.0);
        // The circle through the middle point and both corner points.
        let radius = (across * across + drop * drop) / (2.0 * drop);
        Self {
            width: cw,
            height: ch,
            side,
            pivot: Point::new(bounds.x + w / 2.0, bounds.y + top + radius),
            radius,
            spread: (across / radius).clamp(-1.0, 1.0).asin(),
            lift: ch * 0.35,
        }
    }

    /// Card `offset` places from the middle (fractional while turning),
    /// raised by `hover` (0–1).
    fn place(&self, offset: f32, hover: f32) -> Placed {
        let theta = offset / self.side * self.spread;
        let focus = smoothstep(1.0 - offset.abs());
        let angle = theta * LEAN * (1.0 - focus);
        let mut center = Point::new(
            self.pivot.x + self.radius * theta.sin(),
            self.pivot.y - self.radius * theta.cos() - self.lift * focus,
        );
        // Hovered cards rise along their own lean.
        let rise = hover * self.height * 0.12;
        center.x += angle.sin() * rise;
        center.y -= angle.cos() * rise;
        let scale = 1.0 + ZOOM * focus;
        Placed {
            center,
            angle,
            width: self.width * scale,
            height: self.height * scale,
            // Fade out past the corners.
            opacity: (1.0 - (offset.abs() - self.side)).clamp(0.0, 1.0),
            focus,
        }
    }

    /// How far down puts every card out of sight, shadows too.
    fn drop(&self, bounds: Rectangle) -> f32 {
        bounds.y + bounds.height - self.selected_top() + self.height * 0.2
    }

    /// Top of the selected card, once in place.
    fn selected_top(&self) -> f32 {
        self.pivot.y - self.radius - self.lift - self.height * (1.0 + ZOOM) / 2.0
    }
}

fn restack(order: &mut Vec<usize>, position: f32, n: usize) {
    if order.len() != n {
        *order = (0..n).collect();
    }
    // Thousandths, so a hand at rest gives exact ties.
    order.sort_by_key(|&i| std::cmp::Reverse((offset(i, position, n).abs() * 1000.0).round() as i64));
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// `index`'s offset from `position` on a ring of `n`, in `-n/2..n/2`.
fn offset(index: usize, position: f32, n: usize) -> f32 {
    let n = n as f32;
    let d = (index as f32 - position).rem_euclid(n);
    if d >= n / 2.0 { d - n } else { d }
}

impl Placed {
    fn contains(&self, p: Point) -> bool {
        let (dx, dy) = (p.x - self.center.x, p.y - self.center.y);
        let (sin, cos) = (-self.angle).sin_cos();
        let (x, y) = (dx * cos - dy * sin, dx * sin + dy * cos);
        x.abs() <= self.width / 2.0 && y.abs() <= self.height / 2.0
    }
}

impl<Message> Fan<'_, Message> {
    /// Cards worth drawing, back to front.
    fn visible(&self, state: &State, arc: &Arc, bounds: Rectangle) -> Vec<(usize, Placed)> {
        let n = self.cards.len();
        state
            .order
            .iter()
            .map(|&i| (i, offset(i, state.position, n)))
            .filter(|(_, d)| d.abs() < arc.side + 1.0)
            .map(|(i, d)| {
                let mut placed = arc.place(d, state.hover.get(i).copied().unwrap_or(0.0));
                placed.center.y += state.below(d.abs()) * arc.drop(bounds);
                (i, placed)
            })
            .collect()
    }

    /// Re-sort the drawing order: nearest the middle on top. The sort is
    /// stable and starts from last frame's order, so cards at the same
    /// distance keep whichever was on top while the hand moved. (Breaking
    /// ties any fixed way made one neighbour pop over the other the moment
    /// the hand came to rest, in one direction or the other.)
    fn restack(&self, state: &mut State) {
        restack(&mut state.order, state.position, self.cards.len());
    }

    fn card_at(&self, state: &State, arc: &Arc, bounds: Rectangle, p: Point) -> Option<usize> {
        if self.on_gone.is_some() {
            return None;
        }
        self.visible(state, arc, bounds)
            .into_iter()
            .rev()
            .find(|(_, placed)| placed.opacity > 0.5 && placed.contains(p))
            .map(|(i, _)| i)
    }

    /// Advance the animation; true while anything is still moving.
    fn step(&self, state: &mut State, now: Instant) -> bool {
        let dt = state
            .last_frame
            .map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32())
            .min(1.0 / 20.0);
        let mut moving = false;

        let leaving = self.on_gone.is_some();
        if leaving != state.leaving {
            // From wherever it got to on the way in.
            let below = state.below(0.0);
            state.leaving = leaving;
            state.clock = if leaving { below.sqrt() * SINK } else { 0.0 };
        }
        if state.travelling() {
            state.clock += dt;
            moving = true;
        }

        let n = self.cards.len();
        if n == 0 {
            state.last_frame = moving.then_some(now);
            return moving;
        }
        let to_go = -offset(self.selected, state.position, n);
        if to_go.abs() > 0.001 {
            state.position = (state.position - to_go * (1.0 - (-dt * SPEED).exp())).rem_euclid(n as f32);
            moving = true;
        } else {
            state.position = self.selected as f32;
        }

        for (i, h) in state.hover.iter_mut().enumerate() {
            let target = if state.hovered == Some(i) && i != self.selected {
                1.0
            } else {
                0.0
            };
            let gap = target - *h;
            if gap.abs() > 0.005 {
                *h += gap * (1.0 - (-dt * HOVER_SPEED).exp());
                moving = true;
            } else {
                *h = target;
            }
        }
        state.last_frame = moving.then_some(now);
        moving
    }
}

impl<Message: Clone> Widget<Message, iced::Theme, iced::Renderer> for Fan<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.selected, self.cards.len()))
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.count != self.cards.len() {
            *state = State::new(self.selected, self.cards.len());
        }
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
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let arc = Arc::new(bounds, self.cards.len());
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let moving = self.step(state, *now);
                self.restack(state);
                if moving {
                    shell.request_redraw();
                }
                if let Some(message) = &self.on_gone
                    && !state.travelling()
                    && !std::mem::replace(&mut state.gone, true)
                {
                    shell.publish(message.clone());
                }
            }
            // On its way out: nothing to click.
            Event::Mouse(_) if self.on_gone.is_some() => {}
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.travelling() => {}
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let hovered = cursor.position().and_then(|p| self.card_at(state, &arc, bounds, p));
                if hovered != state.hovered {
                    state.hovered = hovered;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.hovered = None;
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(i) = cursor.position().and_then(|p| self.card_at(state, &arc, bounds, p)) {
                    shell.publish((self.on_click)(i));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                // Down or right turns the hand right. Wheels step per notch;
                // touchpads add up pixels first.
                let steps = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => {
                        let v = if x.abs() > y.abs() { -x } else { -y };
                        if v == 0.0 { 0 } else { v.signum() as i32 }
                    }
                    mouse::ScrollDelta::Pixels { x, y } => {
                        state.scroll += if x.abs() > y.abs() { -x } else { -y };
                        let steps = (state.scroll / 60.0).trunc();
                        state.scroll -= steps * 60.0;
                        steps as i32
                    }
                };
                if steps != 0 {
                    shell.publish((self.on_scroll)(steps));
                }
                shell.capture_event();
            }
            _ => {}
        }
        // Anything that changed the target (keys, clicks) starts the animation.
        if offset(self.selected, state.position, self.cards.len().max(1)).abs() > 0.001 && state.last_frame.is_none() {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let arc = Arc::new(bounds, self.cards.len());
        match cursor.position().and_then(|p| self.card_at(state, &arc, bounds, p)) {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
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
        let arc = Arc::new(bounds, self.cards.len());

        // Darken the bottom so the hand stands out from any wallpaper.
        renderer.with_layer(bounds, |r| {
            let mut m = Builder::default();
            let top = bounds.y + bounds.height * 0.45;
            let clear = Color::from_rgba(0.0, 0.0, 0.0, 0.0);
            let dark = Color::from_rgba(0.0, 0.0, 0.0, 0.55 * (1.0 - state.below(0.0)));
            let a = m.vertex(Point::new(bounds.x, top), clear);
            let b = m.vertex(Point::new(bounds.x + bounds.width, top), clear);
            let c = m.vertex(Point::new(bounds.x + bounds.width, bounds.y + bounds.height), dark);
            let d = m.vertex(Point::new(bounds.x, bounds.y + bounds.height), dark);
            m.indices.extend([a, b, c, a, c, d]);
            m.draw(r, bounds);
        });

        for (i, p) in self.visible(state, &arc, bounds) {
            if p.opacity <= 0.0 {
                continue;
            }
            let card = &self.cards[i];
            let at = Place::new(p.center, p.angle);
            let (hw, hh) = (p.width / 2.0, p.height / 2.0);
            let border = (p.width * 0.012).max(3.0);
            let fade = |c: Color| Color {
                a: c.a * p.opacity,
                ..c
            };

            renderer.with_layer(bounds, |r| {
                let mut m = Builder::default();
                // Soft shadow, a little below.
                let shadow = Place::new(p.center + Vector::new(0.0, p.height * 0.04), p.angle);
                m.rounded_rect(
                    &shadow,
                    hw,
                    hh,
                    RADIUS,
                    fade(Color::from_rgba(0.0, 0.0, 0.0, 0.45)),
                    p.height * 0.1,
                );
                // The frame: accent on the selected card.
                let frame = mix(self.colors.frame, self.colors.accent, p.focus);
                m.rounded_rect(&at, hw + border, hh + border, RADIUS, fade(frame), 1.0);
                // Under the picture too, which takes a moment to load.
                let fill = if card.failed {
                    self.colors.failed
                } else {
                    self.colors.placeholder
                };
                m.rounded_rect(&at, hw, hh, RADIUS - border, fade(fill), 1.0);
                m.draw(r, bounds);

                if let Some(handle) = &card.image {
                    let image = iced::advanced::image::Image {
                        handle: handle.clone(),
                        filter_method: iced::advanced::image::FilterMethod::Linear,
                        rotation: Radians(p.angle),
                        border_radius: Default::default(),
                        opacity: p.opacity,
                        snap: false,
                    };
                    let rect = Rectangle::new(p.center - Vector::new(hw, hh), Size::new(p.width, p.height));
                    r.draw_image(image, rect, bounds);
                }
            });

            // Video badge over the image, in its top-left corner.
            if card.video {
                renderer.with_layer(bounds, |r| {
                    let mut m = Builder::default();
                    let size = (p.height * 0.09).max(14.0);
                    let corner = at.point(-hw + size * 0.9, -hh + size * 0.9);
                    let badge = Place::new(corner, p.angle);
                    m.rounded_rect(
                        &badge,
                        size / 2.0,
                        size / 2.0,
                        size / 2.0,
                        fade(Color::from_rgba(0.0, 0.0, 0.0, 0.6)),
                        1.0,
                    );
                    // Upright: a tilted play triangle reads as an arrow.
                    let upright = Place::new(corner, 0.0);
                    let s = size * 0.22;
                    let tri = [
                        upright.point(-s * 0.7, -s),
                        upright.point(s * 1.1, 0.0),
                        upright.point(-s * 0.7, s),
                    ];
                    let white = fade(Color::WHITE);
                    let v: Vec<u32> = tri.iter().map(|&pt| m.vertex(pt, white)).collect();
                    m.indices.extend(v);
                    m.draw(r, bounds);
                });
            }
        }

        if let Some(hint) = &self.hint {
            renderer.with_layer(bounds, |r| {
                let size = self.font_size;
                // Only once the hand is nearly up: until then the bar is
                // still fading out behind it, and so is its clock.
                let shown = (1.0 - state.below(0.0) / 0.2).clamp(0.0, 1.0);
                let y = bounds.y + 24.0 + size * 0.65;
                let text = text::Text {
                    content: hint.clone(),
                    bounds: Size::new(bounds.width * 0.9, size * 2.0),
                    size: Pixels(size),
                    line_height: text::LineHeight::default(),
                    font: self.font,
                    align_x: text::Alignment::Center,
                    align_y: alignment::Vertical::Center,
                    shaping: text::Shaping::Advanced,
                    wrapping: text::Wrapping::None,
                };
                let at = Point::new(bounds.center_x(), y);
                let shadow = Color::from_rgba(0.0, 0.0, 0.0, 0.7 * shown);
                r.fill_text(text.clone(), at + Vector::new(1.0, 1.0), shadow, bounds);
                r.fill_text(text, at, Color::from_rgba(1.0, 1.0, 1.0, 0.85 * shown), bounds);
            });
        }

        if let Some(title) = &self.title {
            renderer.with_layer(bounds, |r| {
                let size = self.font_size * 1.4;
                let y = arc.selected_top() - size * 1.4 + state.below(0.0) * arc.drop(bounds);
                let text = text::Text {
                    content: title.clone(),
                    bounds: Size::new(bounds.width * 0.8, size * 2.0),
                    size: Pixels(size),
                    line_height: text::LineHeight::default(),
                    font: self.font,
                    align_x: text::Alignment::Center,
                    align_y: alignment::Vertical::Center,
                    shaping: text::Shaping::Advanced,
                    wrapping: text::Wrapping::None,
                };
                let at = Point::new(bounds.center_x(), y);
                r.fill_text(
                    text.clone(),
                    at + Vector::new(1.0, 1.5),
                    Color::from_rgba(0.0, 0.0, 0.0, 0.75),
                    bounds,
                );
                r.fill_text(text, at, self.colors.text, bounds);
            });
        }
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

/// A centre and a rotation (clockwise, like iced's images), mapping a
/// card's own coordinates to the screen.
struct Place {
    center: Point,
    sin: f32,
    cos: f32,
}

impl Place {
    fn new(center: Point, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self { center, sin, cos }
    }

    fn point(&self, x: f32, y: f32) -> Point {
        Point::new(
            self.center.x + x * self.cos - y * self.sin,
            self.center.y + x * self.sin + y * self.cos,
        )
    }
}

/// Collects triangles for one mesh.
#[derive(Default)]
struct Builder {
    vertices: Vec<SolidVertex2D>,
    indices: Vec<u32>,
}

impl Builder {
    fn vertex(&mut self, p: Point, c: Color) -> u32 {
        self.vertices.push(SolidVertex2D {
            position: [p.x, p.y],
            color: color::pack(c),
        });
        (self.vertices.len() - 1) as u32
    }

    /// A filled rounded rectangle, half-size `hw`×`hh`, plus a `fringe`
    /// that fades to transparent outside it (antialiasing, or a soft
    /// shadow when wide).
    fn rounded_rect(&mut self, at: &Place, hw: f32, hh: f32, radius: f32, color: Color, fringe: f32) {
        let r = radius.clamp(0.0, hw.min(hh));
        let clear = Color { a: 0.0, ..color };
        // Corner centres, clockwise from top-right, with each one's start angle.
        let corners = [
            (hw - r, -(hh - r), -std::f32::consts::FRAC_PI_2),
            (hw - r, hh - r, 0.0),
            (-(hw - r), hh - r, std::f32::consts::FRAC_PI_2),
            (-(hw - r), -(hh - r), std::f32::consts::PI),
        ];
        let center = self.vertex(at.center, color);
        let mut inner = Vec::new();
        let mut outer = Vec::new();
        for (cx, cy, start) in corners {
            for s in 0..=SEGMENTS {
                let a = start + std::f32::consts::FRAC_PI_2 * s as f32 / SEGMENTS as f32;
                let (sin, cos) = a.sin_cos();
                inner.push(self.vertex(at.point(cx + r * cos, cy + r * sin), color));
                outer.push(self.vertex(at.point(cx + (r + fringe) * cos, cy + (r + fringe) * sin), clear));
            }
        }
        let n = inner.len();
        for i in 0..n {
            let j = (i + 1) % n;
            self.indices.extend([center, inner[i], inner[j]]);
            self.indices
                .extend([inner[i], outer[i], outer[j], inner[i], outer[j], inner[j]]);
        }
    }

    fn draw(self, renderer: &mut iced::Renderer, clip: Rectangle) {
        if self.indices.is_empty() {
            return;
        }
        use mesh::Renderer as _;
        renderer.draw_mesh(Mesh::Solid {
            buffers: Indexed {
                vertices: self.vertices,
                indices: self.indices,
            },
            transformation: Transformation::IDENTITY,
            clip_bounds: clip,
        });
    }
}

impl<'a, Message: Clone + 'a> From<Fan<'a, Message>> for Element<'a, Message> {
    fn from(fan: Fan<'a, Message>) -> Self {
        Element::new(fan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_and_sinks() {
        let mut s = State::new(0, 9);
        assert_eq!(s.below(0.0), 1.0);
        s.clock = 0.1;
        // The middle leads on the way in…
        assert!(s.below(0.0) < s.below(3.0));
        s.clock = 1.0;
        assert_eq!(s.below(4.0), 0.0);
        assert!(!s.travelling());
        // …and is last on the way out.
        (s.leaving, s.clock) = (true, 0.2);
        assert!(s.below(0.0) < s.below(3.0));
        s.clock = 1.0;
        assert_eq!((s.below(0.0), s.below(4.0)), (1.0, 1.0));

        let bounds = Rectangle::new(Point::ORIGIN, Size::new(1600.0, 1000.0));
        let arc = Arc::new(bounds, 30);
        let middle = arc.place(0.0, 0.0);
        assert!(middle.center.y - middle.height / 2.0 + arc.drop(bounds) >= bounds.height);
    }

    #[test]
    fn offsets_wrap() {
        assert_eq!(offset(0, 9.0, 10), 1.0);
        assert_eq!(offset(9, 0.0, 10), -1.0);
        assert_eq!(offset(3, 3.0, 10), 0.0);
        assert!((offset(1, 0.5, 10) - 0.5).abs() < 1e-6);
    }

    /// Turning right: the old middle card (going to -1) is nearer the
    /// middle than the one coming in from +2 all the way, so it's on top;
    /// it must stay on top once they're both at rest.
    #[test]
    fn stacking_holds_when_the_hand_stops() {
        let n = 20;
        let mut order = Vec::new();
        restack(&mut order, 5.0, n);
        let above = |order: &[usize], a: usize, b: usize| {
            order.iter().position(|&i| i == a) > order.iter().position(|&i| i == b)
        };
        for step in 1..=10 {
            restack(&mut order, 5.0 + step as f32 / 10.0, n);
            assert!(above(&order, 5, 7), "step {step}: {order:?}");
        }
        assert_eq!(*order.last().unwrap(), 6);
        // And the same turning left.
        restack(&mut order, 5.0, n);
        for step in 1..=10 {
            restack(&mut order, 5.0 - step as f32 / 10.0, n);
        }
        assert!(above(&order, 5, 3) && *order.last().unwrap() == 4);
    }

    #[test]
    fn corners_and_middle() {
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(1600.0, 1000.0));
        let arc = Arc::new(bounds, 30);
        let middle = arc.place(0.0, 0.0);
        let left = arc.place(-(SIDE as f32), 0.0);
        let right = arc.place(SIDE as f32, 0.0);
        assert!((middle.center.x - 800.0).abs() < 0.01);
        assert!(middle.center.y < left.center.y);
        assert!((left.center.x - arc.width / 2.0 - 16.0).abs() < 0.5, "{left:?}");
        assert!((left.center.x + right.center.x - 1600.0).abs() < 0.01);
        assert!(left.angle < 0.0 && right.angle > 0.0);
        assert!(left.contains(left.center) && !left.contains(middle.center));
    }
}
