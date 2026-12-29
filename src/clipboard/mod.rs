//! Clipboard history: `ariel msg clipboard` opens a searchable list of
//! what's been copied; Enter or a click pastes an entry into the window that
//! was focused before. Works and looks like the launcher.
//!
//! `services::clipboard` watches and sets the clipboard, `history.rs`
//! keeps the entries.

mod history;

use crate::app;
use crate::config::{Config, Position};
use crate::fit::Fit;
use crate::grow::{Grow, Origin};
use crate::panel::Panel;
use crate::pick::pick;
use crate::services::clipboard::{self as service, Content};
use crate::services::paste::{self, Shortcut};
use crate::services::thumbnail::{self, Pixels};
use crate::services::umbriel::{self, Window};
use crate::theme;
use history::{Entry, History};
use iced::keyboard::{self, key};
use iced::widget::{Column, Id, Space, button, column, container, image, operation, row, scrollable, text, text_input};
use iced::window;
use iced::{Alignment, ContentFit, Element, Event, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};

pub const NAMESPACE: &str = "ariel-clipboard";
const BACKDROP_NAMESPACE: &str = "ariel-clipboard-backdrop";
/// Rows drawn at most; search finds the rest.
const MAX_RESULTS: usize = 100;
const ROW_HEIGHT: f32 = 52.0;
/// Rows of images, which show a picture.
const IMAGE_ROW_HEIGHT: f32 = 88.0;
const ROW_SPACING: f32 = 4.0;
const PADDING: f32 = 14.0;
const SPACING: f32 = 12.0;
/// Longest side of a thumbnail, in pixels.
const THUMBNAIL: u32 = 240;

const FILES: &str = "\u{f0224}";
const IMAGE: &str = "\u{f02e9}";
const CLOSE: &str = "\u{f0156}";

fn input_id() -> Id {
    Id::new("clipboard-search")
}

fn list_id() -> Id {
    Id::new("clipboard-list")
}

#[derive(Default)]
pub struct Clipboard {
    panel: Panel,
    history: History,
    query: String,
    /// Entry ids that match, newest first.
    results: Vec<u64>,
    selected: usize,
    /// List scroll position and visible height, to keep the selection in view.
    scroll: (f32, f32),
    /// Where to paste: the window focused when the picker opened.
    target: Option<Window>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Copied(Content),
    Thumbnail(u64, Option<Pixels>),
    Toggle,
    Dismiss,
    /// The panel has shrunk away; its surface can go.
    Gone(window::Id),
    Target(Option<Window>),
    Pasted(Result<(), String>),
    Opened(window::Id),
    Query(String),
    Move(i32),
    /// The pointer moved to this row.
    Point(usize),
    /// Paste this entry, or the selected one.
    Activate(Option<u64>),
    /// Forget this entry, or the selected one.
    Remove(Option<u64>),
    Clear,
    Scrolled(f32, f32),
}

impl Clipboard {
    /// Whether `id` is the panel, open or on its way out.
    pub fn owns(&self, id: window::Id) -> bool {
        self.panel.owns(id)
    }

    pub fn backdrop(&self) -> Option<window::Id> {
        self.panel.backdrop()
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    pub fn closed(&mut self, id: window::Id) -> Task<app::Message> {
        if self.panel.closed(id) {
            self.close()
        } else {
            Task::none()
        }
    }

    pub fn subscription(&self, cfg: &Config) -> Subscription<Message> {
        let mut subs = Vec::new();
        if cfg.clipboard.enabled {
            subs.push(Subscription::run(service::events).map(Message::Copied));
        }
        if self.is_open() {
            subs.push(iced::event::listen_with(|event, _, id| match event {
                Event::Window(window::Event::Opened { .. }) => Some(Message::Opened(id)),
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key),
                    modifiers,
                    ..
                }) => match key {
                    key::Named::Escape => Some(Message::Dismiss),
                    key::Named::ArrowDown => Some(Message::Move(1)),
                    key::Named::ArrowUp => Some(Message::Move(-1)),
                    key::Named::Tab if modifiers.shift() => Some(Message::Move(-1)),
                    key::Named::Tab => Some(Message::Move(1)),
                    key::Named::PageDown => Some(Message::Move(8)),
                    key::Named::PageUp => Some(Message::Move(-8)),
                    // Plain Delete edits the search text.
                    key::Named::Delete if modifiers.shift() => Some(Message::Remove(None)),
                    _ => None,
                },
                _ => None,
            }));
        }
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        let wrap = |t: Task<Message>| t.map(app::Message::Clipboard);
        match message {
            Message::Copied(content) => return wrap(self.add(content, cfg)),
            Message::Thumbnail(id, Some(pixels)) => self.history.set_thumbnail(id, pixels),
            Message::Thumbnail(_, None) => {}
            Message::Toggle if self.is_open() => return self.close(),
            Message::Toggle => return self.open(cfg, output),
            Message::Dismiss => return self.close(),
            Message::Gone(id) if self.panel.is_closing(id) => return self.panel.remove().unwrap_or_else(Task::none),
            Message::Gone(_) => {}
            Message::Target(window) => self.target = window,
            Message::Pasted(Ok(())) => {}
            Message::Pasted(Err(e)) => eprintln!("ariel: not pasted: {e}"),
            // Focus the search box once the surface exists.
            Message::Opened(id) if Some(id) == self.panel.window() => return operation::focus(input_id()),
            Message::Opened(_) => {}
            Message::Query(q) => {
                self.query = q;
                self.selected = 0;
                self.search();
                return wrap(operation::snap_to(list_id(), scrollable::RelativeOffset::START));
            }
            Message::Move(by) => {
                self.selected = self.selected.saturating_add_signed(by as isize);
                self.keep_selection();
                return wrap(self.scroll_into_view());
            }
            Message::Point(index) => {
                self.selected = index;
                self.keep_selection();
            }
            Message::Scrolled(offset, height) => self.scroll = (offset, height),
            Message::Activate(id) => {
                let Some(entry) = id.or_else(|| self.selected()).and_then(|id| self.history.get(id)) else {
                    return Task::none();
                };
                let id = entry.id;
                let image = matches!(entry.content, Content::Image { .. });
                if let Err(e) = service::copy(entry.content.clone()) {
                    eprintln!("ariel: clipboard: {e}");
                    return self.close();
                }
                self.history.touch(id);
                let paste = match self.target.take().filter(|_| cfg.clipboard.paste) {
                    Some(window) => {
                        let shortcut = Shortcut::for_window(&window, image, &cfg.clipboard.terminals);
                        // Waits for the picker to be gone.
                        wrap(Task::perform(paste::into(window, shortcut), Message::Pasted))
                    }
                    None => Task::none(),
                };
                return Task::batch([self.close(), paste]);
            }
            Message::Remove(id) => {
                if let Some(id) = id.or_else(|| self.selected()) {
                    self.history.remove(id);
                    self.search();
                }
            }
            Message::Clear => {
                self.history.clear();
                self.search();
            }
        }
        Task::none()
    }

    /// The limits may have changed.
    pub fn config_changed(&mut self, cfg: &Config) {
        if cfg.clipboard.enabled {
            self.history.limit(cfg.clipboard.history);
        } else {
            self.history.clear();
        }
        self.search();
    }

    fn add(&mut self, content: Content, cfg: &Config) -> Task<Message> {
        let image = match &content {
            Content::Image { data, .. } => Some(data.clone()),
            _ => None,
        };
        let id = self.history.add(content, cfg.clipboard.history);
        self.search();
        let known = self.history.get(id).is_none_or(|e| e.thumbnail.is_some());
        match image {
            Some(data) if !known => Task::perform(
                async move { thumbnail::of_bytes(&data, THUMBNAIL).await },
                move |pixels| Message::Thumbnail(id, pixels),
            ),
            _ => Task::none(),
        }
    }

    fn selected(&self) -> Option<u64> {
        self.results.get(self.selected).copied()
    }

    fn search(&mut self) {
        self.results = self.history.search(&self.query);
        self.results.truncate(MAX_RESULTS);
        self.keep_selection();
    }

    fn keep_selection(&mut self) {
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
    }

    fn open(&mut self, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        // Reopened before the last one was gone.
        let last = self.panel.remove().unwrap_or_else(Task::none);
        self.query.clear();
        self.selected = 0;
        self.scroll = (0.0, 0.0);
        self.target = None;
        self.search();
        let surfaces = self.panel.open(
            crate::backdrop::surface(output, BACKDROP_NAMESPACE),
            surface(output, cfg),
        );
        Task::batch([
            Task::perform(umbriel::focused_window(), |w| {
                app::Message::Clipboard(Message::Target(w.ok().flatten()))
            }),
            last,
            surfaces,
        ])
    }

    fn close(&mut self) -> Task<app::Message> {
        self.panel.close(|id| app::Message::Clipboard(Message::Gone(id)))
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.results.iter().filter_map(|id| self.history.get(*id))
    }

    fn scroll_into_view(&self) -> Task<Message> {
        let (offset, visible) = self.scroll;
        let above: f32 = self
            .entries()
            .take(self.selected)
            .map(|e| row_height(e) + ROW_SPACING)
            .sum();
        let Some(height) = self.entries().nth(self.selected).map(row_height) else {
            return Task::none();
        };
        let y = if above < offset {
            above
        } else if visible > 0.0 && above + height > offset + visible {
            above + height - visible
        } else {
            return Task::none();
        };
        operation::scroll_to(list_id(), scrollable::AbsoluteOffset { x: 0.0, y })
    }

    pub fn view<'a>(&'a self, id: window::Id, cfg: &'a Config) -> Element<'a, Message> {
        let search = text_input("Search clipboard", &self.query)
            .id(input_id())
            .on_input(Message::Query)
            .on_submit(Message::Activate(None))
            .padding([10, 14])
            .font(cfg.font())
            .size(cfg.font.size * 1.3)
            .style(theme::field(cfg));

        let list: Element<'_, Message> = if self.results.is_empty() {
            let msg = match (cfg.clipboard.enabled, self.history.is_empty()) {
                (false, _) => "Clipboard history is turned off in the config",
                (true, true) => "Nothing copied yet",
                (true, false) => "No matches",
            };
            container(theme::label(msg, cfg).color(cfg.colors.muted))
                .padding(12)
                .into()
        } else {
            let rows = self.entries().enumerate().map(|(i, e)| {
                pick(
                    entry_row(cfg, e, i == self.selected),
                    i == self.selected,
                    Message::Point(i),
                )
                .into()
            });
            let list = theme::scroll(cfg, Column::with_children(rows).spacing(ROW_SPACING))
                .id(list_id())
                .on_scroll(|v| Message::Scrolled(v.absolute_offset().y, v.bounds().height));
            // Leaves room for the line below it.
            container(list)
                .max_height(cfg.clipboard.height as f32 - around_list(cfg.font.size))
                .into()
        };

        let mut page = column![search, list].spacing(SPACING);
        if !self.history.is_empty() {
            let hint = if cfg.clipboard.paste {
                "Enter pastes · Shift+Delete removes"
            } else {
                "Enter copies · Shift+Delete removes"
            };
            let hint = theme::label(hint, cfg)
                .size(cfg.font.size * 0.85)
                .color(cfg.colors.muted);
            let clear = button(theme::label("Clear all", cfg))
                .padding([4, 10])
                .style(theme::icon_button(cfg))
                .on_press(Message::Clear);
            page = page.push(row![hint, Space::new().width(Length::Fill), clear].align_y(Alignment::Center));
        }
        let content = container(page).padding(PADDING).width(Length::Fill);
        let style = theme::panel(cfg)(&theme::iced_theme(cfg));
        let panel =
            Grow::new(content, Origin::Center, style).closing(self.panel.is_closing(id).then_some(Message::Gone(id)));
        // From the top, so the search box stays put as entries come and go.
        Fit::new(panel, Position::Top, cfg.clipboard.height as f32)
            .on_outside(Message::Dismiss)
            .into()
    }
}

/// Height of everything but the list: padding, search box, last line and
/// the gaps between them. A little generous.
fn around_list(font: f32) -> f32 {
    let line = 1.3;
    let search = 20.0 + font * 1.3 * line;
    let last = 8.0 + font * line;
    2.0 * PADDING + search + last + 2.0 * SPACING + 2.0
}

fn row_height(e: &Entry) -> f32 {
    match e.content {
        Content::Image { .. } => IMAGE_ROW_HEIGHT,
        _ => ROW_HEIGHT,
    }
}

fn entry_row<'a>(cfg: &'a Config, e: &'a Entry, selected: bool) -> Element<'a, Message> {
    let muted = if selected {
        theme::on_accent(&cfg.colors)
    } else {
        cfg.colors.muted
    };
    let glyph = |g| theme::label(g, cfg).size(cfg.font.size * 1.6);
    let picture: Option<Element<'_, Message>> = match (&e.content, &e.thumbnail) {
        (Content::Text(_), _) => None,
        (Content::Files(_), _) => Some(glyph(FILES).into()),
        (Content::Image { .. }, Some(handle)) => Some(
            image(handle.clone())
                .content_fit(ContentFit::ScaleDown)
                .width(120)
                .height(IMAGE_ROW_HEIGHT - 16.0)
                .into(),
        ),
        (Content::Image { .. }, None) => Some(container(glyph(IMAGE)).center_x(120).into()),
    };
    let lines = column![
        container(theme::label(e.title(), cfg).wrapping(text::Wrapping::None)).clip(true),
        theme::label(e.detail(), cfg).size(cfg.font.size * 0.85).color(muted),
    ]
    .width(Length::Fill);
    let remove = button(theme::label(CLOSE, cfg).color(muted))
        .padding([2, 6])
        .style(button::text)
        .on_press(Message::Remove(Some(e.id)));
    button(
        row![picture, lines, remove]
            .spacing(12)
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .padding([6, 12])
    .width(Length::Fill)
    .height(row_height(e))
    .style(theme::list_row(cfg, selected))
    .on_press(Message::Activate(Some(e.id)))
    .into()
}

fn surface(output: Option<&str>, cfg: &Config) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((cfg.clipboard.width, cfg.clipboard.height)),
        layer: Layer::Overlay,
        // Centered.
        anchor: Anchor::empty(),
        margin: Some((0, 0, 0, 0)),
        exclusive_zone: Some(0),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        events_transparent: false,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}
