//! Lets a panel be as tall as its content. The content is laid out at its
//! own height, however tall the surface is right now. Then either a change
//! of that height is reported so the surface can follow (`on_change`), or the
//! surface stays, and the part without panel acts as if it weren't there
//! (`on_outside`).
//!
//! The panel's frame is drawn at the content's height from the first frame
//! on, so a surface that's still too tall doesn't show.

use crate::config::Position;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector, touch, window};

type OnHeight<Message> = fn(u32) -> Message;

pub struct Fit<'a, Message> {
    content: Element<'a, Message>,
    /// The content stays at this edge of the surface.
    edge: Position,
    /// Content taller than this has to scroll.
    max: f32,
    /// Height the surface was last given, and what to send for another.
    on_change: Option<(u32, OnHeight<Message>)>,
    /// Sent for a press beside the content.
    on_outside: Option<Message>,
}

impl<'a, Message> Fit<'a, Message> {
    pub fn new(content: impl Into<Element<'a, Message>>, edge: Position, max: f32) -> Self {
        Self {
            content: content.into(),
            edge,
            max,
            on_change: None,
            on_outside: None,
        }
    }

    /// `current` is the height the surface was last given.
    pub fn on_change(mut self, current: u32, message: fn(u32) -> Message) -> Self {
        self.on_change = Some((current, message));
        self
    }

    pub fn on_outside(mut self, message: Message) -> Self {
        self.on_outside = Some(message);
        self
    }
}

fn inner(layout: Layout<'_>) -> Layout<'_> {
    layout.children().next().expect("always has one child")
}

/// Where content this tall starts in the surface.
fn top(edge: Position, surface: f32, content: f32) -> f32 {
    match edge {
        Position::Top => 0.0,
        Position::Bottom => surface - content,
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for Fit<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let surface = limits.max();
        let own = layout::Limits::new(Size::ZERO, Size::new(surface.width, self.max));
        let content = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &own);
        let y = top(self.edge, surface.height, content.size().height);
        layout::Node::with_children(surface, vec![content.move_to(Point::new(0.0, y))])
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
        let content = inner(layout);
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let height = content.bounds().height.ceil() as u32;
            if let Some((current, message)) = self.on_change
                && height > 0
                && height != current
            {
                shell.publish(message(height));
            }
        }
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_)) | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if pressed
            && cursor.position().is_some()
            && !cursor.is_over(content.bounds())
            && let Some(message) = &self.on_outside
        {
            shell.publish(message.clone());
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            content,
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            inner(layout),
            cursor,
            viewport,
        );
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

impl<'a, Message: Clone + 'a> From<Fit<'a, Message>> for Element<'a, Message> {
    fn from(f: Fit<'a, Message>) -> Self {
        Element::new(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_at_the_bar() {
        assert_eq!(top(Position::Top, 560.0, 300.0), 0.0);
        assert_eq!(top(Position::Bottom, 560.0, 300.0), 260.0);
        // The surface hasn't grown yet: the far side is cut off.
        assert_eq!(top(Position::Bottom, 300.0, 560.0), -260.0);
    }
}
