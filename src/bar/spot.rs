//! Tells the app where in the bar a press landed, so what the press opens
//! can appear next to the widget. Wraps a widget and changes nothing else
//! about it.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Size, Theme, Vector, touch};

/// Where a widget sits in its bar, in logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub output: String,
    pub x: f32,
    pub width: f32,
    /// Width of the whole bar, so of the output.
    pub bar_width: f32,
}

pub struct Spotted<'a, Message> {
    content: Element<'a, Message>,
    output: &'a str,
    on_press: fn(Spot) -> Message,
}

/// Sends `on_press` for any press on `content`, before `content` sees it.
pub fn spotted<'a, Message>(
    content: Element<'a, Message>,
    output: &'a str,
    on_press: fn(Spot) -> Message,
) -> Spotted<'a, Message> {
    Spotted {
        content,
        output,
        on_press,
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Spotted<'_, Message> {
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
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        let bounds = layout.bounds();
        if pressed && cursor.is_over(bounds) {
            shell.publish((self.on_press)(Spot {
                output: self.output.to_owned(),
                x: bounds.x,
                width: bounds.width,
                bar_width: viewport.width,
            }));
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

impl<'a, Message: 'a> From<Spotted<'a, Message>> for Element<'a, Message> {
    fn from(s: Spotted<'a, Message>) -> Self {
        Element::new(s)
    }
}
