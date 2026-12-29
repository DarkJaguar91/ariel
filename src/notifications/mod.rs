//! Notifications: popups, their history, and do-not-disturb. The D-Bus
//! server is `services::notifications`; the history is shown by the control
//! center's Notifications tab and counted by the bar's bell.
//!
//! All popups share one surface, resized to fit them, which exists only
//! while there are any. Each grows into place and shrinks away, the others
//! moving along; one that's ended is kept in `leaving` until it's gone.
//! A popup that times out moves to the history, where its actions keep
//! working; the app is told it closed only once it's dismissed there (or if
//! the app set the timeout itself).

pub mod card;
mod glint;

use crate::app;
use crate::config::{Config, NotificationPosition};
use crate::grow;
use crate::services::notifications::{self as service, DEFAULT_ACTION, Event, Notification, Reason, Timeout, Urgency};
use crate::services::umbriel;
use card::{Picture, Place};
use chrono::{DateTime, Local};
use glint::Countdown;
use iced::alignment::Vertical;
use iced::widget::{container, keyed, mouse_area};
use iced::window::{self, Id};
use iced::{Element, Length, Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const NAMESPACE: &str = "ariel-notifications";

/// Space between popups.
const SPACING: u32 = 8;

#[derive(Clone)]
pub struct Item {
    pub n: Notification,
    pub picture: Option<Picture>,
    pub at: DateTime<Local>,
    /// The app still listens for actions.
    pub live: bool,
    read: bool,
    popup: Option<Popup>,
}

impl Item {
    pub fn has_default(&self) -> bool {
        self.live && self.n.has_default
    }

    pub fn critical(&self) -> bool {
        self.n.urgency == Urgency::Critical
    }
}

impl Popup {
    fn countdown(&self, held: bool) -> Option<Countdown> {
        Some(Countdown {
            total: self.total?,
            left: self.left?,
            since: self.started,
            held,
        })
    }
}

#[derive(Clone)]
struct Popup {
    /// Tells popups on the surface apart; newer ones are higher.
    serial: u64,
    motion: grow::Motion,
    text: card::Fitted,
    /// The whole time it gets; `None` stays until dismissed.
    total: Option<Duration>,
    /// Time left when the timer (re)started, or while it's held.
    left: Option<Duration>,
    started: Instant,
    /// Matches the timer that may end this popup; older ones are ignored.
    generation: u64,
}

#[derive(Default)]
pub struct Notifications {
    /// Newest first: popups and history.
    items: VecDeque<Item>,
    dnd: bool,
    /// ariel owns the D-Bus name.
    serving: bool,
    window: Option<Window>,
    /// The pointer is on the popups, which holds their timers.
    hovered: bool,
    generation: u64,
    /// Popups that have ended, still shrinking.
    leaving: Vec<Leaving>,
    serial: u64,
}

/// A copy to draw: the item itself may be in the history or gone.
struct Leaving {
    item: Item,
    popup: Popup,
    /// Its timer runs, in case no frames are drawn.
    timed: bool,
}

struct Window {
    id: Id,
    output: Option<String>,
    created: (u32, u32),
    size: (u32, u32),
}

#[derive(Debug, Clone)]
pub enum Message {
    Server(Event),
    Expire {
        id: u32,
        generation: u64,
    },
    Hovered(bool),
    /// Clicked: the default action, else dismiss it (popups only).
    Activate(u32, Place),
    Action(u32, String),
    Dismiss(u32),
    Clear,
    /// Put the popups away, into the history.
    HidePopups,
    ToggleDnd,
    /// The popup with this serial has shrunk away.
    Gone(u64),
    /// A window opened; ours may need another size by now.
    Opened(Id),
    /// A signal went out.
    Sent,
}

impl Notifications {
    pub fn window(&self) -> Option<Id> {
        self.window.as_ref().map(|w| w.id)
    }

    pub fn dnd(&self) -> bool {
        self.dnd
    }

    pub fn serving(&self) -> bool {
        self.serving
    }

    /// Everything kept, newest first.
    pub fn items(&self) -> impl ExactSizeIterator<Item = &Item> {
        self.items.iter()
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }

    pub fn subscription(&self, cfg: &Config) -> Subscription<Message> {
        if !cfg.notifications.enabled {
            return Subscription::none();
        }
        Subscription::batch([
            Subscription::run(service::events).map(Message::Server),
            window::open_events().map(Message::Opened),
        ])
    }

    /// `output` is where popups open (the focused one). `tab_open`: the
    /// history is on screen, so new ones go straight there.
    pub fn update(
        &mut self,
        message: Message,
        cfg: &Config,
        output: Option<&str>,
        tab_open: bool,
    ) -> Task<app::Message> {
        let task = match message {
            Message::Server(Event::Serving(serving)) => {
                self.serving = serving;
                Task::none()
            }
            Message::Server(Event::Added(n)) => self.add(*n, cfg, tab_open),
            Message::Server(Event::Withdrawn(id)) => {
                self.remove(id);
                Task::none()
            }
            Message::Expire { id, generation } => {
                let due = self
                    .items
                    .iter()
                    .any(|i| i.n.id == id && i.popup.as_ref().is_some_and(|p| p.generation == generation));
                if due { self.end_popup(id) } else { Task::none() }
            }
            Message::Hovered(on) => self.hover(on),
            Message::Activate(id, place) => match self.find(id) {
                Some(item) if item.has_default() => self.invoke(id, DEFAULT_ACTION.into()),
                Some(_) if place == Place::Popup => self.dismiss(id),
                _ => Task::none(),
            },
            Message::Action(id, key) => self.invoke(id, key),
            Message::Dismiss(id) => self.dismiss(id),
            Message::Clear => {
                let ids: Vec<u32> = self.items.iter().map(|i| i.n.id).collect();
                ids.iter().for_each(|id| self.remove(*id));
                Task::batch(ids.into_iter().map(|id| close(id, Reason::Dismissed)))
            }
            Message::HidePopups => self.end_popups(|_| true),
            Message::ToggleDnd => {
                self.dnd = !self.dnd;
                if self.dnd {
                    self.end_popups(|i| !i.critical())
                } else {
                    Task::none()
                }
            }
            Message::Gone(serial) => {
                self.leaving.retain(|l| l.popup.serial != serial);
                Task::none()
            }
            Message::Opened(id) => {
                return match &self.window {
                    // A size change sent before the surface existed was lost.
                    Some(w) if w.id == id && w.size != w.created => {
                        Task::done(app::Message::SizeChange { id, size: w.size })
                    }
                    _ => Task::none(),
                };
            }
            Message::Sent => return Task::none(),
        };
        let trimmed = self.trim(cfg);
        // Surface last: it follows from everything above.
        Task::batch([task, trimmed, self.sync(cfg, output)])
    }

    /// The history came on screen: it's all been seen, popups included.
    pub fn seen(&mut self, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        let task = self.end_popups(|_| true);
        for item in &mut self.items {
            item.read = true;
        }
        Task::batch([task, self.sync(cfg, output)])
    }

    /// Popups were measured with the old font and width.
    pub fn config_changed(&mut self, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        for item in &mut self.items {
            if let Some(popup) = &mut item.popup {
                popup.text = card::fit(&item.n, item.picture.is_some(), cfg);
            }
        }
        // The position may have changed, so start over with a new surface.
        let old = self.window.take().map(|w| window::close(w.id));
        self.leaving.clear();
        self.hovered = false;
        let trimmed = self.trim(cfg);
        Task::batch(old.into_iter().chain([trimmed, self.sync(cfg, output)]))
    }

    /// Outputs changed: if the popups' one is gone, move them.
    pub fn set_outputs(
        &mut self,
        outputs: &[umbriel::Output],
        cfg: &Config,
        output: Option<&str>,
    ) -> Task<app::Message> {
        let exists = |name: &str| outputs.iter().any(|o| o.enabled && o.name == name);
        let gone = self
            .window
            .take_if(|w| w.output.as_deref().is_some_and(|name| !exists(name)));
        let close = gone.map(|w| {
            self.leaving.clear();
            self.hovered = false;
            window::close(w.id)
        });
        // The focused output may be the stale one.
        let output = output
            .filter(|name| exists(name))
            .or_else(|| outputs.iter().find(|o| o.enabled).map(|o| o.name.as_str()));
        let sync = match output {
            Some(_) => self.sync(cfg, output),
            None => Task::none(),
        };
        Task::batch(close.into_iter().chain([sync]))
    }

    pub fn closed(&mut self, id: Id) {
        if self.window.take_if(|w| w.id == id).is_some() {
            self.leaving.clear();
            self.hovered = false;
        }
    }

    fn find(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.n.id == id)
    }

    /// Take the item's popup off the screen: it shrinks away.
    fn retire(&mut self, index: usize) {
        let item = &mut self.items[index];
        let Some(popup) = item.popup.take() else { return };
        // Without a surface there's nothing to see.
        if self.window.is_some() {
            self.leaving.push(Leaving {
                item: item.clone(),
                popup,
                timed: false,
            });
        }
    }

    fn remove(&mut self, id: u32) {
        if let Some(index) = self.items.iter().position(|i| i.n.id == id) {
            self.retire(index);
            self.items.remove(index);
        }
    }

    fn add(&mut self, n: Notification, cfg: &Config, tab_open: bool) -> Task<app::Message> {
        let c = &cfg.notifications;
        let old = self.items.iter().position(|i| i.n.id == n.id);
        // Updated in place while it's up, so it doesn't jump around.
        let slot = old.filter(|&i| self.items[i].popup.is_some()).unwrap_or(0);
        let show = !tab_open && (!self.dnd || n.urgency == Urgency::Critical);
        let mut shown = None;
        if let Some(i) = old {
            if show {
                shown = self.items[i].popup.as_ref().map(|p| (p.serial, p.motion.clone()));
            } else {
                self.retire(i);
            }
            self.items.remove(i);
        }
        let (serial, motion) = shown.unwrap_or_else(|| {
            self.serial += 1;
            (self.serial, grow::Motion::default())
        });

        if !show && n.transient {
            return close(n.id, Reason::Undefined);
        }
        let picture = n.icon.as_ref().map(Picture::new);
        let total = match (n.timeout, n.urgency) {
            (Timeout::After(t), _) => Some(t),
            (Timeout::Never, _) => None,
            (Timeout::Default, Urgency::Critical) => nonzero(c.critical_timeout),
            (Timeout::Default, _) => nonzero(c.timeout),
        };
        let popup = show.then(|| Popup {
            serial,
            motion,
            text: card::fit(&n, picture.is_some(), cfg),
            total,
            left: total,
            started: Instant::now(),
            generation: 0,
        });
        self.items.insert(
            slot,
            Item {
                picture,
                at: Local::now(),
                live: true,
                read: tab_open,
                popup,
                n,
            },
        );

        let timer = if self.hovered {
            Task::none()
        } else {
            self.start_timer(slot)
        };
        Task::batch([timer, self.limit_popups(c.max_visible)])
    }

    /// Too many popups: put away the oldest, critical ones last.
    fn limit_popups(&mut self, max: usize) -> Task<app::Message> {
        let mut tasks = Vec::new();
        loop {
            let shown = || self.items.iter().filter(|i| i.popup.is_some());
            if shown().count() <= max.max(1) {
                return Task::batch(tasks);
            }
            let oldest = shown().rfind(|i| !i.critical()).or_else(|| shown().next_back());
            let Some(id) = oldest.map(|i| i.n.id) else {
                return Task::batch(tasks);
            };
            tasks.push(self.end_popup(id));
        }
    }

    fn start_timer(&mut self, index: usize) -> Task<app::Message> {
        self.generation += 1;
        let generation = self.generation;
        let item = &mut self.items[index];
        let id = item.n.id;
        let Some(popup) = &mut item.popup else {
            return Task::none();
        };
        popup.generation = generation;
        popup.started = Instant::now();
        let Some(left) = popup.left else { return Task::none() };
        Task::perform(async move { tokio::time::sleep(left).await }, move |()| {
            app::Message::Notifications(Message::Expire { id, generation })
        })
    }

    /// Hold every timer while the pointer is on the popups.
    fn hover(&mut self, on: bool) -> Task<app::Message> {
        if self.hovered == on {
            return Task::none();
        }
        self.hovered = on;
        if !on {
            return Task::batch((0..self.items.len()).map(|i| self.start_timer(i)).collect::<Vec<_>>());
        }
        for popup in self.items.iter_mut().filter_map(|i| i.popup.as_mut()) {
            popup.left = popup.left.map(|l| l.saturating_sub(popup.started.elapsed()));
            // No timer has this one.
            popup.generation = 0;
        }
        Task::none()
    }

    /// Take a popup off the screen, into the history if it belongs there.
    fn end_popup(&mut self, id: u32) -> Task<app::Message> {
        let Some(index) = self.items.iter().position(|i| i.n.id == id) else {
            return Task::none();
        };
        self.retire(index);
        let item = &mut self.items[index];
        if item.n.transient {
            self.items.remove(index);
            return close(id, Reason::Expired);
        }
        // The app asked for it to close by now, so tell it that it did.
        if matches!(item.n.timeout, Timeout::After(_)) {
            item.live = false;
            return close(id, Reason::Expired);
        }
        Task::none()
    }

    fn end_popups(&mut self, which: impl Fn(&Item) -> bool) -> Task<app::Message> {
        let ids: Vec<u32> = self
            .items
            .iter()
            .filter(|i| i.popup.is_some() && which(i))
            .map(|i| i.n.id)
            .collect();
        Task::batch(ids.into_iter().map(|id| self.end_popup(id)).collect::<Vec<_>>())
    }

    fn dismiss(&mut self, id: u32) -> Task<app::Message> {
        self.remove(id);
        close(id, Reason::Dismissed)
    }

    fn invoke(&mut self, id: u32, key: String) -> Task<app::Message> {
        let Some(item) = self.items.iter_mut().find(|i| i.n.id == id && i.live) else {
            return Task::none();
        };
        let resident = item.n.resident;
        if resident {
            item.read = true;
        } else {
            self.remove(id);
        }
        Task::perform(service::invoke(id, key, resident), |()| {
            app::Message::Notifications(Message::Sent)
        })
    }

    /// Drop the oldest beyond the history's limit (never a visible popup).
    fn trim(&mut self, cfg: &Config) -> Task<app::Message> {
        let mut kept = 0;
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            kept += usize::from(i.popup.is_none());
            let keep = i.popup.is_some() || kept <= cfg.notifications.history;
            if !keep {
                dropped.push(i.n.id);
            }
            keep
        });
        Task::batch(dropped.into_iter().map(|id| close(id, Reason::Undefined)))
    }

    /// Open, resize or close the surface to fit the popups there are.
    /// It's as tall as they'll be, so it doesn't follow every step of them
    /// growing and shrinking.
    fn sync(&mut self, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        let height: u32 = self.popups().map(|(_, p, _)| p.text.height + SPACING).sum();
        if height == 0 {
            self.hovered = false;
            return self.window.take().map_or_else(Task::none, |w| window::close(w.id));
        }
        let timers = self.leaving.iter_mut().filter(|l| !l.timed).map(|l| {
            l.timed = true;
            let serial = l.popup.serial;
            Task::perform(grow::closed(), move |()| {
                app::Message::Notifications(Message::Gone(serial))
            })
        });
        let timers = Task::batch(timers.collect::<Vec<_>>());
        let size = (cfg.notifications.width, height);
        let surface = match &mut self.window {
            Some(w) if w.size == size => Task::none(),
            Some(w) => {
                w.size = size;
                Task::done(app::Message::SizeChange { id: w.id, size })
            }
            None => {
                let id = Id::unique();
                self.window = Some(Window {
                    id,
                    output: output.map(str::to_owned),
                    created: size,
                    size,
                });
                Task::done(app::Message::NewLayerShell {
                    settings: surface(output, cfg, size),
                    id,
                })
            }
        };
        Task::batch([timers, surface])
    }

    /// Everything on the surface, in no order; `true` for those leaving.
    fn popups(&self) -> impl Iterator<Item = (&Item, &Popup, bool)> {
        let shown = self.items.iter().filter_map(|i| Some((i, i.popup.as_ref()?, false)));
        shown.chain(self.leaving.iter().map(|l| (&l.item, &l.popup, true)))
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, Message> {
        let bottom = cfg.notifications.position.is_bottom();
        // Newest nearest the screen edge.
        let mut popups: Vec<_> = self.popups().collect();
        popups.sort_by_key(|(_, p, _)| p.serial);
        if !bottom {
            popups.reverse();
        }
        // Keyed, so buttons keep their state as others come and go.
        let cards = popups.into_iter().map(|(item, popup, leaving)| {
            let countdown = popup.countdown(self.hovered).filter(|_| !leaving);
            let gone = leaving.then_some(Message::Gone(popup.serial));
            (
                popup.serial,
                card::popup(item, &popup.text, countdown, gone, popup.motion.clone(), cfg),
            )
        });
        let popups = mouse_area(keyed::Column::with_children(cards))
            .on_enter(Message::Hovered(true))
            .on_exit(Message::Hovered(false));
        container(popups)
            .height(Length::Fill)
            .align_y(if bottom { Vertical::Bottom } else { Vertical::Top })
            .into()
    }
}

fn nonzero(ms: u64) -> Option<Duration> {
    (ms > 0).then(|| Duration::from_millis(ms))
}

fn close(id: u32, reason: Reason) -> Task<app::Message> {
    Task::perform(service::close(id, reason), |()| {
        app::Message::Notifications(Message::Sent)
    })
}

fn surface(output: Option<&str>, cfg: &Config, size: (u32, u32)) -> NewLayerShellSettings {
    use NotificationPosition::*;
    let position = cfg.notifications.position;
    let vertical = if position.is_bottom() {
        Anchor::Bottom
    } else {
        Anchor::Top
    };
    let horizontal = match position {
        TopLeft | BottomLeft => Anchor::Left,
        Top | Bottom => Anchor::empty(),
        TopRight | BottomRight => Anchor::Right,
    };
    let m = cfg.notifications.margin;
    NewLayerShellSettings {
        size: Some(size),
        layer: Layer::Overlay,
        anchor: vertical | horizontal,
        margin: Some((m, m, m, m)),
        // 0: stay clear of the bars' exclusive zones without reserving space.
        exclusive_zone: Some(0),
        // The control center closes when any other ariel surface has focus.
        keyboard_interactivity: KeyboardInteractivity::None,
        events_transparent: false,
        output_option: match output {
            Some(name) => OutputOption::OutputName(name.to_owned()),
            None => OutputOption::LastOutput,
        },
        namespace: Some(NAMESPACE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32) -> Notification {
        Notification {
            id,
            app: "app".into(),
            summary: format!("n{id}"),
            body: String::new(),
            icon: None,
            actions: Vec::new(),
            has_default: false,
            urgency: Urgency::Normal,
            timeout: Timeout::Default,
            transient: false,
            resident: false,
            progress: None,
        }
    }

    fn ids(s: &Notifications) -> Vec<u32> {
        s.items().map(|i| i.n.id).collect()
    }

    fn popups(s: &Notifications) -> Vec<u32> {
        s.items().filter(|i| i.popup.is_some()).map(|i| i.n.id).collect()
    }

    /// Feeds messages in, with a small config.
    struct Test(Notifications, Config, bool);

    impl Test {
        fn new() -> Self {
            let mut cfg = Config::default();
            cfg.notifications.max_visible = 2;
            cfg.notifications.history = 3;
            Self(Notifications::default(), cfg, false)
        }
        fn send(&mut self, m: Message) {
            let _ = self.0.update(m, &self.1, None, self.2);
        }
        fn add(&mut self, n: Notification) {
            self.send(Message::Server(Event::Added(Box::new(n))));
        }
        fn expire(&mut self, id: u32) {
            let generation = self.0.find(id).unwrap().popup.as_ref().unwrap().generation;
            self.send(Message::Expire { id, generation });
        }
        /// Every ended popup finishes shrinking.
        fn settle(&mut self) {
            let serials: Vec<u64> = self.0.leaving.iter().map(|l| l.popup.serial).collect();
            serials.into_iter().for_each(|s| self.send(Message::Gone(s)));
        }
    }

    #[test]
    fn surface_stays_until_popups_are_gone() {
        let mut t = Test::new();
        (1..=2).for_each(|id| t.add(note(id)));
        let size = |t: &Test| t.0.window.as_ref().map(|w| w.size.1);
        let both = size(&t).unwrap();
        // Dismissed, so no longer an item, but still in view.
        t.send(Message::Dismiss(1));
        assert_eq!((ids(&t.0), t.0.popups().count()), (vec![2], 2));
        assert_eq!(size(&t), Some(both));
        t.settle();
        assert_eq!(size(&t), Some(both / 2));
        // Back before the old one is gone: a popup of its own.
        t.expire(2);
        t.add(note(2));
        let mut serials: Vec<u64> = t.0.popups().map(|(_, p, _)| p.serial).collect();
        serials.dedup();
        assert_eq!(serials.len(), 2);
        t.settle();
        assert_eq!(popups(&t.0), [2]);
        t.send(Message::Clear);
        t.settle();
        assert!(t.0.window().is_none());
    }

    #[test]
    fn popups_become_history() {
        let mut t = Test::new();
        (1..=3).for_each(|id| t.add(note(id)));
        assert_eq!(popups(&t.0), [3, 2]);
        assert_eq!(ids(&t.0), [3, 2, 1]);
        t.expire(3);
        t.expire(2);
        t.settle();
        assert!(t.0.window().is_none());
        assert_eq!(t.0.unread(), 3);
        // The history is full: the oldest goes.
        t.add(note(4));
        t.expire(4);
        assert_eq!(ids(&t.0), [4, 3, 2]);
        let _ = t.0.seen(&t.1, None);
        assert_eq!(t.0.unread(), 0);
        t.send(Message::Clear);
        assert!(ids(&t.0).is_empty());
    }

    #[test]
    fn critical_ones_outlast_others() {
        let mut t = Test::new();
        t.add(Notification {
            urgency: Urgency::Critical,
            ..note(1)
        });
        (2..=3).for_each(|id| t.add(note(id)));
        assert_eq!(popups(&t.0), [3, 1]);
    }

    #[test]
    fn replacing_updates_in_place() {
        let mut t = Test::new();
        (1..=2).for_each(|id| t.add(note(id)));
        t.add(Notification {
            summary: "new".into(),
            ..note(1)
        });
        assert_eq!(ids(&t.0), [2, 1]);
        assert_eq!(t.0.find(1).unwrap().n.summary, "new");
        // From the history it comes back to the front, as a popup.
        t.expire(1);
        t.add(note(1));
        assert_eq!(popups(&t.0), [1, 2]);
    }

    #[test]
    fn transient_and_explicit_timeouts() {
        let mut t = Test::new();
        t.add(Notification {
            transient: true,
            ..note(1)
        });
        t.expire(1);
        assert!(ids(&t.0).is_empty());
        t.add(Notification {
            timeout: Timeout::After(Duration::from_secs(1)),
            has_default: true,
            ..note(2)
        });
        assert!(t.0.find(2).unwrap().has_default());
        t.expire(2);
        assert!(!t.0.find(2).unwrap().has_default());
    }

    #[test]
    fn hovering_holds_timers() {
        let mut t = Test::new();
        t.add(note(1));
        let generation = t.0.items[0].popup.as_ref().unwrap().generation;
        t.send(Message::Hovered(true));
        t.send(Message::Expire { id: 1, generation });
        assert_eq!(popups(&t.0), [1]);
        t.send(Message::Hovered(false));
        // The old timer still doesn't count; the restarted one does.
        t.send(Message::Expire { id: 1, generation });
        assert_eq!(popups(&t.0), [1]);
        t.expire(1);
        assert!(popups(&t.0).is_empty());
    }

    #[test]
    fn do_not_disturb() {
        let mut t = Test::new();
        t.add(note(1));
        t.send(Message::ToggleDnd);
        assert!(popups(&t.0).is_empty());
        t.add(note(2));
        t.add(Notification {
            transient: true,
            ..note(3)
        });
        t.add(Notification {
            urgency: Urgency::Critical,
            ..note(4)
        });
        assert_eq!(popups(&t.0), [4]);
        assert_eq!(ids(&t.0), [4, 2, 1]);
    }

    #[test]
    fn open_history_gets_them_directly() {
        let mut t = Test::new();
        t.2 = true;
        t.add(note(1));
        assert!(popups(&t.0).is_empty());
        assert_eq!((ids(&t.0).len(), t.0.unread()), (1, 0));
    }

    #[test]
    fn clicks() {
        let mut t = Test::new();
        t.add(note(1));
        t.send(Message::Activate(1, Place::History));
        assert_eq!(ids(&t.0), [1]);
        t.send(Message::Activate(1, Place::Popup));
        assert!(ids(&t.0).is_empty());
        t.add(Notification {
            has_default: true,
            resident: true,
            ..note(2)
        });
        t.send(Message::Activate(2, Place::Popup));
        assert_eq!(ids(&t.0), [2]);
        t.send(Message::Server(Event::Withdrawn(2)));
        assert!(ids(&t.0).is_empty());
    }
}
