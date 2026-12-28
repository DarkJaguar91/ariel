//! The notification server: `org.freedesktop.Notifications` on the session
//! bus (Desktop Notifications spec 1.2 / 1.3). No UI: it turns `Notify`
//! calls into [`Event`]s and sends the signals apps wait for.
//!
//! Only one program can own the name. ariel queues for it, so if another
//! daemon (Noctalia, mako…) has it, ariel takes over once that one quits.

mod icon;
mod text;

pub use icon::{Icon, child_main as icon_child_main};

use super::umbriel;
use iced::futures::channel::mpsc::Sender;
use iced::futures::stream::select_all;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;
use zbus::message::Type;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant};

const BUS: &str = "org.freedesktop.DBus";
const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const RETRY: Duration = Duration::from_secs(5);

/// Longest text kept; the UI shows far less.
const MAX_SUMMARY: usize = 200;
const MAX_BODY: usize = 2000;
const MAX_ACTIONS: usize = 8;

/// Key of the action a click on the notification itself runs.
pub const DEFAULT_ACTION: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

/// How long the app wants it shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
    /// Up to us.
    Default,
    Never,
    After(Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    pub summary: String,
    /// Plain text: markup is already removed.
    pub body: String,
    pub icon: Option<Icon>,
    /// Buttons; [`DEFAULT_ACTION`] isn't among them.
    pub actions: Vec<Action>,
    pub has_default: bool,
    pub urgency: Urgency,
    pub timeout: Timeout,
    /// Not worth keeping once its popup is gone.
    pub transient: bool,
    /// Stays after one of its actions runs.
    pub resident: bool,
    /// `value` hint: a progress bar, 0–100.
    pub progress: Option<u8>,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// New, or replacing the one with the same id.
    Added(Box<Notification>),
    /// The app withdrew it.
    Withdrawn(u32),
    /// Whether ariel is the session's notification server.
    Serving(bool),
}

/// Why a notification closed (numbers from the spec).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Withdrawn = 3,
    /// Dropped by us, e.g. pushed out of a full history.
    Undefined = 4,
}

/// Connection the server runs on, for the signals.
static CONN: Mutex<Option<Connection>> = Mutex::new(None);
/// Notifications whose app hasn't been told they closed.
static OPEN: Mutex<Ids> = Mutex::new(Ids { last: 0, open: None });

struct Ids {
    last: u32,
    open: Option<HashSet<u32>>,
}

impl Ids {
    /// The id for a `Notify` call: `replaces` if that one is still open,
    /// else a new one (never 0, which means "none").
    fn assign(&mut self, replaces: u32) -> u32 {
        let open = self.open.get_or_insert_default();
        if replaces != 0 && open.contains(&replaces) {
            return replaces;
        }
        loop {
            self.last = self.last.wrapping_add(1);
            if self.last != 0 && open.insert(self.last) {
                return self.last;
            }
        }
    }

    fn close(&mut self, id: u32) -> bool {
        self.open.as_mut().is_some_and(|open| open.remove(&id))
    }
}

struct Server {
    out: Sender<Event>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&'static str> {
        // No body-markup: apps then send plain text, which is what we show.
        vec!["actions", "body", "icon-static", "persistence"]
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("ariel", "ariel", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(out_args("id"))]
    #[allow(clippy::too_many_arguments)] // the spec's signature
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        mut hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        let id = OPEN.lock().unwrap().assign(replaces_id);
        let icon = icon::resolve(&app_icon, &app_name, &mut hints).await;
        let notification = build(id, app_name, &summary, &body, &actions, &hints, expire_timeout, icon);
        let _ = self.out.clone().send(Event::Added(Box::new(notification))).await;
        id
    }

    async fn close_notification(&self, id: u32) {
        let _ = self.out.clone().send(Event::Withdrawn(id)).await;
        close(id, Reason::Withdrawn).await;
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(emitter: &SignalEmitter<'_>, id: u32, activation_token: &str) -> zbus::Result<()>;
}

#[allow(clippy::too_many_arguments)]
fn build(
    id: u32,
    app: String,
    summary: &str,
    body: &str,
    actions: &[String],
    hints: &HashMap<String, OwnedVariant>,
    expire_timeout: i32,
    icon: Option<Icon>,
) -> Notification {
    // A flat list: key, label, key, label…
    let pairs = actions.as_chunks::<2>().0;
    Notification {
        id,
        app: text::one_line(&app, MAX_SUMMARY),
        summary: text::one_line(summary, MAX_SUMMARY),
        body: text::plain(body, MAX_BODY),
        icon,
        actions: pairs
            .iter()
            .filter(|[key, label]| key != DEFAULT_ACTION && !label.trim().is_empty())
            .take(MAX_ACTIONS)
            .map(|[key, label]| Action {
                key: key.clone(),
                label: text::one_line(label, MAX_SUMMARY),
            })
            .collect(),
        has_default: pairs.iter().any(|[key, _]| key == DEFAULT_ACTION),
        urgency: match hint::<u8>(hints, "urgency") {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        },
        timeout: match expire_timeout {
            0 => Timeout::Never,
            ms => u64::try_from(ms).map_or(Timeout::Default, |ms| Timeout::After(Duration::from_millis(ms))),
        },
        transient: hint(hints, "transient").unwrap_or(false),
        resident: hint(hints, "resident").unwrap_or(false),
        progress: hint::<i32>(hints, "value").map(|v| v.clamp(0, 100) as u8),
    }
}

fn hint<T: TryFrom<OwnedVariant>>(hints: &HashMap<String, OwnedVariant>, key: &str) -> Option<T> {
    hints.get(key)?.try_clone().ok()?.try_into().ok()
}

fn emitter() -> Option<SignalEmitter<'static>> {
    let conn = CONN.lock().unwrap().clone()?;
    SignalEmitter::new(&conn, PATH).ok()
}

/// Tell the app its notification closed. Only the first call per
/// notification does anything.
pub async fn close(id: u32, reason: Reason) {
    if !OPEN.lock().unwrap().close(id) {
        return;
    }
    if let Some(e) = emitter() {
        let _ = Server::notification_closed(&e, id, reason as u32).await;
    }
}

/// Run one of a notification's actions, with an activation token so the
/// app may focus its window, then close it unless it's `resident`.
pub async fn invoke(id: u32, key: String, resident: bool) {
    let token = umbriel::activation_token().await;
    if let Some(e) = emitter() {
        match token {
            Ok(token) => {
                let _ = Server::activation_token(&e, id, &token).await;
            }
            // The action still runs; the app just may not get focus.
            Err(e) => eprintln!("ariel: notifications: no activation token: {e}"),
        }
        let _ = Server::action_invoked(&e, id, &key).await;
    }
    if !resident {
        close(id, Reason::Dismissed).await;
    }
}

/// Run the server for as long as the stream is polled. Reconnects if the
/// session bus goes away.
pub fn events() -> impl Stream<Item = Event> {
    stream::channel(32, |mut out: Sender<Event>| async move {
        loop {
            if let Err(e) = serve(&mut out).await {
                eprintln!("ariel: notifications: {e}");
            }
            if out.send(Event::Serving(false)).await.is_err() {
                return;
            }
            tokio::time::sleep(RETRY).await;
        }
    })
}

/// Forgets the connection when the server stops, so it closes and another
/// daemon can have the name.
struct Registered;

impl Drop for Registered {
    fn drop(&mut self) {
        CONN.lock().unwrap().take();
    }
}

async fn serve(out: &mut Sender<Event>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    conn.object_server().at(PATH, Server { out: out.clone() }).await?;
    *CONN.lock().unwrap() = Some(conn.clone());
    let _registered = Registered;

    // Listening before asking, so no change of owner is missed.
    let mut owner = Vec::new();
    for member in ["NameAcquired", "NameLost"] {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(BUS)
            .interface(BUS)
            .member(member)
            .arg(0, NAME)
            .build()?;
        owner.push(MessageStream::for_match_rule(rule, &conn, None).await?);
    }
    let mut owner = select_all(owner);
    // No flags: wait in the queue, and don't let others take it from us.
    let reply = conn
        .call_method(
            Some(BUS),
            "/org/freedesktop/DBus",
            Some(BUS),
            "RequestName",
            &(NAME, 0u32),
        )
        .await?;
    // 1: we own it now, 4: already did.
    let serving = matches!(reply.body().deserialize::<u32>()?, 1 | 4);
    if !serving {
        eprintln!("ariel: notifications: another program is handling them; taking over when it quits");
    }
    if out.send(Event::Serving(serving)).await.is_err() {
        return Ok(());
    }

    while let Some(signal) = owner.next().await {
        let signal = signal?;
        let serving = signal.header().member().is_some_and(|m| m == "NameAcquired");
        if out.send(Event::Serving(serving)).await.is_err() {
            return Ok(());
        }
    }
    Err(zbus::Error::Failure("lost the session bus".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant as Value;

    #[test]
    fn ids() {
        let mut ids = Ids { last: 0, open: None };
        assert_eq!(ids.assign(0), 1);
        assert_eq!(ids.assign(1), 1);
        // Unknown (from before a restart, say): a new one.
        assert_eq!(ids.assign(40), 2);
        assert!(ids.close(1));
        assert!(!ids.close(1));
        assert_eq!(ids.assign(1), 3);
        ids.last = u32::MAX - 1;
        assert_eq!(ids.assign(0), u32::MAX);
        // Skips 0 and those still open.
        assert_eq!(ids.assign(0), 1);
        assert_eq!(ids.assign(0), 4);
    }

    fn make(actions: &[&str], hints: Vec<(&str, Value<'_>)>, timeout: i32) -> Notification {
        let actions: Vec<String> = actions.iter().map(|s| s.to_string()).collect();
        let hints = hints
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().unwrap()))
            .collect();
        build(1, "App".into(), "Hi", "there", &actions, &hints, timeout, None)
    }

    #[test]
    fn reads_the_call() {
        let n = make(
            &["default", "Open", "reply", "Reply", "odd"],
            vec![
                ("urgency", Value::U8(2)),
                ("transient", Value::Bool(true)),
                ("value", Value::I32(140)),
            ],
            2500,
        );
        assert!(n.has_default && n.transient && !n.resident);
        assert_eq!(n.actions.len(), 1);
        assert_eq!(n.actions[0].key, "reply");
        assert_eq!(n.urgency, Urgency::Critical);
        assert_eq!(n.progress, Some(100));
        assert_eq!(n.timeout, Timeout::After(Duration::from_millis(2500)));
    }

    #[test]
    fn defaults() {
        // A hint of the wrong type is ignored.
        let n = make(&[], vec![("urgency", Value::from("high"))], -1);
        assert_eq!(n.urgency, Urgency::Normal);
        assert_eq!(n.timeout, Timeout::Default);
        assert_eq!(make(&[], vec![], 0).timeout, Timeout::Never);
        assert!(!n.has_default && n.progress.is_none());
    }
}
