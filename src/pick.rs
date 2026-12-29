//! A list row that's selected by pointing at it, so there's only ever one
//! highlighted row, and Enter and a click do the same.
//!
//! Only a pointer that really moves (or scrolls the list) counts. One that
//! just happens to be there, when the list opens or the arrow keys scroll a
//! row under it, leaves the selection alone.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector, window};

pub struct Pick<'a, Message> {
    content: Element<'a, Message>,
    /// `None` for the row that's selected already.
    on_point: Option<Message>,
}

pub fn pick<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    selected: bool,
    on_point: Message,
) -> Pick<'a, Message> {
    Pick {
        content: content.into(),
        on_point: (!selected).then_some(on_point),
    }
}

#[derive(Default)]
struct State {
    /// The pointer in the window, not in the scrolled list.
    pointer: Option<Point>,
    /// The wheel turned; the next frame shows what's under the pointer.
    scrolled: bool,
}

impl State {
    /// Whether `event` means someone is pointing.
    fn pointing(&mut self, event: &Event) -> bool {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.pointer.replace(*position).is_some_and(|last| last != *position)
            }
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                self.scrolled = true;
                false
            }
            Event::Window(window::Event::RedrawRequested(_)) => std::mem::take(&mut self.scrolled),
            _ => false,
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for Pick<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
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
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        if tree.state.downcast_mut::<State>().pointing(event)
            && cursor.is_over(layout.bounds())
            && let Some(message) = &self.on_point
        {
            shell.publish(message.clone());
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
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
        self.content
            .as_widget()
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        self.content
            .as_widget()
            .draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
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
            .overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

impl<'a, Message: Clone + 'a> From<Pick<'a, Message>> for Element<'a, Message> {
    fn from(p: Pick<'a, Message>) -> Self {
        Element::new(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn only_a_moving_pointer_points() {
        let moved = |x| {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, 5.0),
            })
        };
        let frame = Event::Window(window::Event::RedrawRequested(Instant::now()));
        let mut s = State::default();
        // It was there when the list opened.
        assert!(!s.pointing(&moved(1.0)));
        assert!(!s.pointing(&moved(1.0)));
        assert!(!s.pointing(&frame));
        assert!(s.pointing(&moved(2.0)));
        // Scrolling moves the rows instead; seen on the next frame, once.
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        });
        assert!(!s.pointing(&wheel));
        assert!(s.pointing(&frame));
        assert!(!s.pointing(&frame));
    }
}
