//! How long a popup has left, shown as a glint on its top border: light
//! that fills the edge and draws back to the left as time runs out. Meant
//! to read as part of the border, not as a progress bar.
//!
//! A widget of its own so that animating it only redraws the popups'
//! surface; a message per frame would rebuild every ariel surface.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse, renderer};
use iced::gradient::Linear;
use iced::{Background, Color, Element, Event, Length, Radians, Rectangle, Size, window};
use std::f32::consts::FRAC_PI_2;
use std::time::{Duration, Instant};

/// Movement is about a pixel per frame, so 30 a second is smooth enough.
const FRAME: Duration = Duration::from_millis(33);
/// Length of the bright spot at the moving end.
const SPARK: f32 = 28.0;

#[derive(Debug, Clone, Copy)]
pub struct Countdown {
    pub total: Duration,
    /// Time left at `since`.
    pub left: Duration,
    pub since: Instant,
    /// The pointer is on the popups: time stands still.
    pub held: bool,
}

impl Countdown {
    /// 1 at the start, 0 when it's over.
    fn fraction(&self, now: Instant) -> f32 {
        let passed = if self.held {
            Duration::ZERO
        } else {
            now.saturating_duration_since(self.since)
        };
        let left = self.left.saturating_sub(passed).as_secs_f32();
        (left / self.total.as_secs_f32().max(0.001)).clamp(0.0, 1.0)
    }
}

pub struct Glint {
    pub countdown: Countdown,
    pub color: Color,
    /// The bright spot.
    pub spark: Color,
    /// Border corner radius: the glint keeps to the straight part.
    pub radius: f32,
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Glint {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && !self.countdown.held
            && self.countdown.fraction(*now) > 0.0
        {
            shell.request_redraw_at(*now + FRAME);
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let track = bounds.width - 2.0 * self.radius;
        let length = track * self.countdown.fraction(Instant::now());
        if length < 1.0 {
            return;
        }
        // Clear at both ends, so it melts into the border, and brightest
        // just behind the moving end.
        let spark = (SPARK / length).min(0.5);
        let light = Linear::new(Radians(FRAC_PI_2))
            .add_stop(0.0, self.color.scale_alpha(0.0))
            .add_stop(1.0 - 2.0 * spark.min(0.45), self.color.scale_alpha(0.7))
            .add_stop(1.0 - spark * 0.5, self.spark)
            .add_stop(1.0, self.spark.scale_alpha(0.0));
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + self.radius,
                    y: bounds.y,
                    width: length,
                    height: 1.0,
                },
                ..renderer::Quad::default()
            },
            Background::Gradient(light.into()),
        );
    }
}

impl<'a, Message: 'a> From<Glint> for Element<'a, Message> {
    fn from(glint: Glint) -> Self {
        Element::new(glint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_runs_down_and_holds() {
        let since = Instant::now();
        let secs = Duration::from_secs;
        let mut c = Countdown {
            total: secs(6),
            left: secs(3),
            since,
            held: false,
        };
        assert!((c.fraction(since) - 0.5).abs() < 0.001);
        assert!((c.fraction(since + secs(2)) - 1.0 / 6.0).abs() < 0.001);
        assert_eq!(c.fraction(since + secs(9)), 0.0);
        c.held = true;
        assert!((c.fraction(since + secs(9)) - 0.5).abs() < 0.001);
    }
}
