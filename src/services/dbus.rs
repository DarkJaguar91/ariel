//! Shared D-Bus plumbing for the system-bus services (UPower, NetworkManager,
//! BlueZ). Each one is watched the same way: take a snapshot, then take a
//! fresh one whenever the service emits a signal. Snapshots are cheap and
//! signals carry partial state, so re-reading is simpler than merging.

use iced::futures::channel::mpsc::Sender;
use iced::futures::{FutureExt, SinkExt, Stream, StreamExt};
use iced::stream;
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream};
use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue};

/// Signals often come in bursts (one per changed object); wait this long for
/// the burst to settle before re-reading.
const DEBOUNCE: Duration = Duration::from_millis(250);
/// Re-read this often even without signals, in case one was missed.
const REFRESH: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(5);

/// A D-Bus object's properties from `org.freedesktop.DBus.Properties.GetAll`.
pub struct Props(HashMap<String, OwnedValue>);

impl Props {
    pub fn get<T: TryFrom<OwnedValue>>(&self, key: &str) -> Option<T> {
        self.0.get(key)?.try_clone().ok()?.try_into().ok()
    }

    pub fn path(&self, key: &str) -> Option<String> {
        self.get::<OwnedObjectPath>(key)
            .map(|p| p.as_str().to_owned())
            .filter(|p| p != "/")
    }
}

impl From<HashMap<String, OwnedValue>> for Props {
    fn from(map: HashMap<String, OwnedValue>) -> Self {
        Self(map)
    }
}

pub async fn get_all(conn: &Connection, dest: &str, path: &str, iface: &str) -> zbus::Result<Props> {
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(iface,),
        )
        .await?;
    let map: HashMap<String, OwnedValue> = reply.body().deserialize()?;
    Ok(map.into())
}

pub async fn set(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    key: &str,
    value: OwnedValue,
) -> zbus::Result<()> {
    conn.call_method(
        Some(dest),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(iface, key, value),
    )
    .await
    .map(|_| ())
}

#[derive(Debug, Clone, Copy)]
pub enum Bus {
    System,
    Session,
}

/// Stream of snapshots of a system-bus service: one at start, then one after
/// every burst of signals from `sender`. `snapshot` returns `None` when the
/// service (or the hardware behind it) is unavailable.
pub fn watch<T, F, Fut>(sender: &'static str, snapshot: F) -> impl Stream<Item = Option<T>>
where
    T: Send + 'static,
    F: Fn(Connection) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<T>> + Send,
{
    let rules = move || -> zbus::Result<Vec<MatchRule<'static>>> {
        Ok(vec![
            MatchRule::builder().msg_type(Type::Signal).sender(sender).build()?,
        ])
    };
    watch_rules(sender, Bus::System, rules, snapshot)
}

/// Like [`watch`], but on any bus and re-reading after signals matching any
/// of `rules`. For services without one well-known name (MPRIS players).
pub fn watch_rules<T, R, F, Fut>(label: &'static str, bus: Bus, rules: R, snapshot: F) -> impl Stream<Item = Option<T>>
where
    T: Send + 'static,
    R: Fn() -> zbus::Result<Vec<MatchRule<'static>>> + Send + Sync + 'static,
    F: Fn(Connection) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<T>> + Send,
{
    stream::channel(4, move |mut out: Sender<Option<T>>| async move {
        loop {
            if let Err(e) = follow(bus, &rules, &snapshot, &mut out).await {
                eprintln!("ariel: {label}: {e}");
            }
            if out.is_closed() || out.send(None).await.is_err() {
                return;
            }
            tokio::time::sleep(RETRY).await;
        }
    })
}

async fn follow<T, R, F, Fut>(bus: Bus, rules: &R, snapshot: &F, out: &mut Sender<Option<T>>) -> zbus::Result<()>
where
    R: Fn() -> zbus::Result<Vec<MatchRule<'static>>>,
    F: Fn(Connection) -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let conn = match bus {
        Bus::System => Connection::system().await?,
        Bus::Session => Connection::session().await?,
    };
    let mut streams = Vec::new();
    for rule in rules()? {
        streams.push(MessageStream::for_match_rule(rule, &conn, None).await?);
    }
    let mut signals = iced::futures::stream::select_all(streams);

    loop {
        let state = snapshot(conn.clone()).await;
        if out.send(state).await.is_err() {
            return Ok(());
        }
        match tokio::time::timeout(REFRESH, signals.next()).await {
            Ok(None) => return Err(zbus::Error::Failure("signal stream ended".into())),
            Ok(Some(_)) => {
                tokio::time::sleep(DEBOUNCE).await;
                while let Some(Some(_)) = signals.next().now_or_never() {}
            }
            Err(_timeout) => {}
        }
    }
}
