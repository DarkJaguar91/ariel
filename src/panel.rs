//! The surfaces of a panel that takes the keyboard (control center,
//! launcher, clipboard): the panel itself, the backdrop under it that
//! catches outside clicks, and the panel's way out.
//!
//! Closing takes a moment, while the panel shrinks (`grow.rs`). It counts
//! as closed from the start: the backdrop and the keyboard go at once, and
//! only the shrinking surface is left.

use crate::app::Message;
use crate::grow;
use iced::Task;
use iced::window::{self, Id};
use iced_layershell::reexport::{KeyboardInteractivity, NewLayerShellSettings};

#[derive(Default)]
pub struct Panel {
    window: Option<Id>,
    backdrop: Option<Id>,
    /// On its way out.
    closing: Option<Id>,
}

impl Panel {
    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// The panel, unless it's closing.
    pub fn window(&self) -> Option<Id> {
        self.window
    }

    pub fn backdrop(&self) -> Option<Id> {
        self.backdrop
    }

    pub fn is_closing(&self, id: Id) -> bool {
        self.closing == Some(id)
    }

    /// Whether `id` is the panel, open or closing.
    pub fn owns(&self, id: Id) -> bool {
        self.window == Some(id) || self.is_closing(id)
    }

    /// Call `remove` first, in case the last one is still closing.
    pub fn open(&mut self, backdrop: NewLayerShellSettings, panel: NewLayerShellSettings) -> Task<Message> {
        let ids = (Id::unique(), Id::unique());
        self.backdrop = Some(ids.0);
        self.window = Some(ids.1);
        // Backdrop first: on the same layer, later surfaces stack on top.
        Task::batch([
            Task::done(Message::NewLayerShell {
                settings: backdrop,
                id: ids.0,
            }),
            Task::done(Message::NewLayerShell {
                settings: panel,
                id: ids.1,
            }),
        ])
    }

    /// Start closing (whatever is still open). `gone` is sent when the
    /// panel has had its time to shrink; its view should send it earlier.
    pub fn close(&mut self, gone: fn(Id) -> Message) -> Task<Message> {
        let backdrop = self.backdrop.take().map_or_else(Task::none, window::close);
        let Some(id) = self.window.take() else { return backdrop };
        self.closing = Some(id);
        Task::batch([
            backdrop,
            // The keyboard goes back to the window now, not when it's gone.
            Task::done(Message::KeyboardInteractivityChange {
                id,
                keyboard_interactivity: KeyboardInteractivity::None,
            }),
            // In case no frames are drawn, with the screen off, say.
            Task::perform(grow::closed(), move |()| gone(id)),
        ])
    }

    /// Remove the closing panel, if there is one.
    pub fn remove(&mut self) -> Option<Task<Message>> {
        self.closing.take().map(window::close)
    }

    /// A surface went away by itself (say, with its output). `true` if it
    /// was one of ours; `close` then sees to the other.
    pub fn closed(&mut self, id: Id) -> bool {
        [&mut self.window, &mut self.backdrop, &mut self.closing]
            .into_iter()
            .any(|w| w.take_if(|w| *w == id).is_some())
    }
}
