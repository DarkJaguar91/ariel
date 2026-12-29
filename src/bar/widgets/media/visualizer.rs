//! Bars that follow the music, drawn faintly so text over them stays easy
//! to read. A widget of its own so that animating it only redraws the bar.

use crate::services::spectrum;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse, renderer};
use iced::{Background, Border, Color, Element, Event, Length, Rectangle, Size, window};
use std::time::Duration;

pub const RADIUS: f32 = 8.0;
/// As often as the levels change.
const FRAME: Duration = Duration::from_millis(33);
/// Faint enough that text keeps its contrast on the tallest bars.
const OPACITY: f32 = 0.18;
/// Keeps the bars off the rounded corners.
const INSET: f32 = 5.0;
const GAP: f32 = 1.5;
/// Narrowest bar; fewer are drawn when there isn't room.
const MIN_BAR: f32 = 2.5;

pub struct Visualizer {
    pub color: Color,
    pub running: bool,
}

/// Merge the bands into at most `count`, keeping each group's loudest.
fn merge(levels: &[f32], count: usize) -> Vec<f32> {
    let count = count.clamp(1, levels.len());
    (0..count)
        .map(|i| {
            let (from, to) = (i * levels.len() / count, (i + 1) * levels.len() / count);
            levels[from..to].iter().copied().fold(0.0, f32::max)
        })
        .collect()
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Visualizer {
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
            && self.running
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
        if !self.running {
            return;
        }
        let bounds = layout.bounds();
        let width = bounds.width - 2.0 * INSET;
        if width < MIN_BAR {
            return;
        }
        let levels = merge(&spectrum::levels(), ((width + GAP) / (MIN_BAR + GAP)) as usize);
        let step = (width + GAP) / levels.len() as f32;
        for (i, level) in levels.iter().enumerate() {
            let height = level * (bounds.height - 2.0);
            if height < 0.5 {
                continue;
            }
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: bounds.x + INSET + i as f32 * step,
                        y: bounds.y + bounds.height - height,
                        width: step - GAP,
                        height,
                    },
                    border: Border::default().rounded(iced::border::top(1.5)),
                    ..renderer::Quad::default()
                },
                Background::Color(self.color.scale_alpha(OPACITY)),
            );
        }
    }
}

impl<'a, Message: 'a> From<Visualizer> for Element<'a, Message> {
    fn from(v: Visualizer) -> Self {
        Element::new(v)
    }
}

#[cfg(test)]
mod tests {
    use super::merge;

    #[test]
    fn merges_bands() {
        let levels = [0.1, 0.4, 0.2, 0.9];
        assert_eq!(merge(&levels, 2), [0.4, 0.9]);
        assert_eq!(merge(&levels, 99), levels);
        assert_eq!(merge(&levels, 0), [0.9]);
        assert_eq!(merge(&levels, 3), [0.1, 0.4, 0.9]);
    }
}
