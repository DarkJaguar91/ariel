//! An image that's on screen in the very first frame.
//!
//! iced 0.14 decodes and uploads images on a background worker, so a plain
//! `image` draws nothing for its first frames. On the lock screen that made
//! the clock and password box appear before the wallpaper. This wrapper
//! loads the image synchronously (`Renderer::load_image`) during layout,
//! which runs before the first draw, on each output's own renderer, and
//! keeps the allocation alive in the widget tree.

use iced::advanced::image::{Allocation, Handle, Renderer as ImageRenderer};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::widget::Image;
use iced::{Element, Length, Rectangle, Size, mouse};

pub struct Preloaded {
    handle: Handle,
    inner: Image<Handle>,
}

impl Preloaded {
    pub fn new(handle: Handle, inner: Image<Handle>) -> Self {
        Self { handle, inner }
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Preloaded
where
    Renderer: ImageRenderer<Handle = Handle>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Option<Allocation>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(None::<Allocation>)
    }

    fn size(&self) -> Size<Length> {
        Widget::<Message, Theme, Renderer>::size(&self.inner)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let loaded = tree.state.downcast_mut::<Option<Allocation>>();
        if loaded.is_none() {
            match renderer.load_image(&self.handle) {
                Ok(allocation) => *loaded = Some(allocation),
                Err(e) => eprintln!("ariel lock: background: {e:?}"),
            }
        }
        Widget::<Message, Theme, Renderer>::layout(&mut self.inner, tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        Widget::<Message, Theme, Renderer>::draw(&self.inner, tree, renderer, theme, style, layout, cursor, viewport);
    }
}

impl<'a, Message, Theme, Renderer> From<Preloaded> for Element<'a, Message, Theme, Renderer>
where
    Renderer: ImageRenderer<Handle = Handle> + 'a,
{
    fn from(p: Preloaded) -> Self {
        Element::new(p)
    }
}
