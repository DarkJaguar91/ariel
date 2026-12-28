//! Idle detection through `ext-idle-notify-v1`, on a small Wayland
//! connection of our own (iced_layershell doesn't expose its one). One
//! notification per configured timeout; the compositor says when each goes
//! idle and when activity resumes. Idle inhibitors (a video playing, say)
//! hold these back, because we use `get_idle_notification`, not the
//! input-only variant.

use iced::futures::channel::mpsc::{Sender, UnboundedSender, unbounded};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1, ext_idle_notifier_v1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Timeout number `n` (index into the list given to [`events`]) passed.
    Idle(usize),
    /// Activity after timeout `n` had passed.
    Active(usize),
}

/// Idle events for each timeout in seconds. For `Subscription::run_with`,
/// so a changed list restarts the watcher.
// `&Vec`, not a slice: `Subscription::run_with` hands us `&D` with `D = Vec<u32>`.
#[allow(clippy::ptr_arg)]
pub fn events(timeouts: &Vec<u32>) -> impl Stream<Item = Event> + use<> {
    let timeouts = timeouts.clone();
    stream::channel(8, move |mut out: Sender<Event>| async move {
        let (tx, mut rx) = unbounded();
        std::thread::Builder::new()
            .name("ariel-idle".into())
            .spawn(move || {
                if let Err(e) = watch(&timeouts, tx) {
                    eprintln!("ariel: idle detection disabled: {e}");
                }
            })
            .expect("spawn idle thread");
        while let Some(ev) = rx.next().await {
            if out.send(ev).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}

struct State {
    tx: UnboundedSender<Event>,
}

fn watch(timeouts: &[u32], tx: UnboundedSender<Event>) -> Result<(), String> {
    if timeouts.is_empty() {
        return Ok(());
    }
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("wl_seat: {e}"))?;
    let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("ext_idle_notifier_v1: {e}"))?;
    let _notifications: Vec<_> = timeouts
        .iter()
        .enumerate()
        .map(|(i, secs)| notifier.get_idle_notification(secs.saturating_mul(1000), &seat, &qh, i))
        .collect();

    let mut state = State { tx };
    loop {
        queue.blocking_dispatch(&mut state).map_err(|e| e.to_string())?;
        // The subscription went away (config changed or shell quitting).
        if state.tx.is_closed() {
            return Ok(());
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ext_idle_notifier_v1::ExtIdleNotifierV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ext_idle_notifier_v1::ExtIdleNotifierV1,
        _: ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ev = match event {
            ext_idle_notification_v1::Event::Idled => Event::Idle(*index),
            ext_idle_notification_v1::Event::Resumed => Event::Active(*index),
            _ => return,
        };
        let _ = state.tx.unbounded_send(ev);
    }
}
