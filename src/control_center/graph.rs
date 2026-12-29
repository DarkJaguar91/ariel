//! A history as a filled line, newest on the right. Until there's enough of
//! it, it starts partway in.

use iced::advanced::graphics::mesh::{Indexed, Mesh, Renderer as _, SolidVertex2D};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, Widget, mouse, renderer};
use iced::{Color, Element, Length, Point, Rectangle, Size, Theme, Transformation};

/// Half the line's width, and the soft edge that smooths it.
const LINE: f32 = 0.8;
const SOFT: f32 = 0.8;

pub struct Graph {
    /// 0–1, oldest first.
    values: Vec<f32>,
    /// Values that fit in the width.
    room: usize,
    height: f32,
    color: Color,
}

impl Graph {
    pub fn new(values: Vec<f32>, room: usize, height: f32, color: Color) -> Self {
        Self {
            values,
            room,
            height,
            color,
        }
    }
}

/// The scale that makes `values` (in percent) readable: a quarter, half or
/// all of 100%.
pub fn scale(values: impl Iterator<Item = f64>) -> f64 {
    let peak = values.fold(0.0, f64::max);
    [25.0, 50.0].into_iter().find(|top| peak <= *top).unwrap_or(100.0)
}

fn points(values: &[f32], room: usize, bounds: Rectangle) -> Vec<Point> {
    let step = bounds.width / room.saturating_sub(1).max(1) as f32;
    let right = bounds.x + bounds.width;
    // Room for the line itself at the very top and bottom.
    let (pad, tall) = (LINE + SOFT, bounds.height - 2.0 * (LINE + SOFT));
    let last = values.len().saturating_sub(1);
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            Point::new(
                right - (last - i) as f32 * step,
                bounds.y + pad + (1.0 - v.clamp(0.0, 1.0)) * tall,
            )
        })
        .collect()
}

/// Strips of triangles, each `rows` heights (offset from the line, or the
/// bottom) with a colour, between neighbouring points.
fn strips(points: &[Point], bottom: f32, color: Color) -> Indexed<SolidVertex2D> {
    use iced::advanced::graphics::color::pack;
    let with = |a: f32| Color {
        a: color.a * a,
        ..color
    };
    let mut mesh = Indexed {
        vertices: Vec::new(),
        indices: Vec::new(),
    };
    let mut strip = |rows: &dyn Fn(Point) -> Vec<(f32, Color)>| {
        let start = mesh.vertices.len() as u32;
        let count = rows(Point::ORIGIN).len() as u32;
        for p in points {
            for (y, c) in rows(*p) {
                mesh.vertices.push(SolidVertex2D {
                    position: [p.x, y],
                    color: pack(c),
                });
            }
        }
        for i in 0..points.len().saturating_sub(1) as u32 {
            for r in 0..count - 1 {
                let a = start + i * count + r;
                let b = a + count;
                mesh.indices.extend([a, b, b + 1, a, b + 1, a + 1]);
            }
        }
    };
    strip(&|p| vec![(p.y, with(0.32)), (bottom, with(0.06))]);
    strip(&|p| {
        vec![
            (p.y - LINE - SOFT, with(0.0)),
            (p.y - LINE, with(1.0)),
            (p.y + LINE, with(1.0)),
            (p.y + LINE + SOFT, with(0.0)),
        ]
    });
    mesh
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Graph {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, self.height)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let points = points(&self.values, self.room, bounds);
        if points.len() < 2 {
            return;
        }
        let buffers = strips(&points, bounds.y + bounds.height, self.color);
        renderer.with_layer(clip, |r| {
            r.draw_mesh(Mesh::Solid {
                buffers,
                transformation: Transformation::IDENTITY,
                clip_bounds: clip,
            });
        });
    }
}

impl<'a, Message: 'a> From<Graph> for Element<'a, Message> {
    fn from(g: Graph) -> Self {
        Element::new(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_to_the_peak() {
        assert_eq!(scale([3.0, 9.0].into_iter()), 25.0);
        assert_eq!(scale([3.0, 26.0].into_iter()), 50.0);
        assert_eq!(scale([99.0].into_iter()), 100.0);
        assert_eq!(scale(std::iter::empty()), 25.0);
    }

    #[test]
    fn newest_is_at_the_right() {
        let bounds = Rectangle::new(Point::new(10.0, 0.0), Size::new(90.0, 40.0));
        let p = points(&[0.0, 1.0], 10, bounds);
        assert_eq!((p[0].x, p[1].x), (90.0, 100.0));
        assert!(p[1].y < p[0].y && p[1].y >= 0.0 && p[0].y <= 40.0);
        let mesh = strips(&p, 40.0, Color::WHITE);
        assert!(mesh.indices.iter().all(|i| (*i as usize) < mesh.vertices.len()));
        assert!(points(&[], 10, bounds).is_empty());
    }
}
