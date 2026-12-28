//! systemd-logind: suspend, the "lock before sleep" handshake, and
//! `loginctl lock-session`.
//!
//! Lock before sleep: we hold a *delay* sleep inhibitor. When logind
//! announces `PrepareForSleep(true)` we report [`Event::Sleeping`] (the
//! shell locks), wait until the session's `LockedHint` is set (umbriel sets
//! it once every output shows the lock screen) or a few seconds pass, then
//! release the inhibitor so the machine can sleep. After waking we take a
//! new one.

use super::dbus;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use std::time::Duration;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath};

const DEST: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
/// Longest we hold up sleep waiting for the lock screen.
const LOCK_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// About to suspend or hibernate: lock now.
    Sleeping,
    /// `loginctl lock-session` (or another program asked logind to lock).
    LockRequested,
}

/// `lock_before_sleep`: take the sleep inhibitor and report `Sleeping`.
/// Lock requests are reported either way. For `Subscription::run_with`.
pub fn events(lock_before_sleep: &bool) -> impl Stream<Item = Event> + use<> {
    let lock_before_sleep = *lock_before_sleep;
    stream::channel(4, move |mut out: Sender<Event>| async move {
        loop {
            if let Err(e) = follow(&mut out, lock_before_sleep).await {
                eprintln!("ariel: logind: {e}");
            }
            if out.is_closed() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    })
}

async fn session_path(conn: &Connection) -> zbus::Result<OwnedObjectPath> {
    // Our own session if we run inside one, else the user's display
    // session (when started as a systemd user service).
    let reply = match std::env::var("XDG_SESSION_ID") {
        Ok(id) => {
            conn.call_method(Some(DEST), MANAGER_PATH, Some(MANAGER), "GetSession", &(id,))
                .await
        }
        Err(_) => {
            conn.call_method(Some(DEST), MANAGER_PATH, Some(MANAGER), "GetSession", &("auto",))
                .await
        }
    }?;
    reply.body().deserialize()
}

async fn inhibit(conn: &Connection) -> zbus::Result<zbus::OwnedFd> {
    let reply = conn
        .call_method(
            Some(DEST),
            MANAGER_PATH,
            Some(MANAGER),
            "Inhibit",
            &("sleep", "ariel", "Lock the screen before sleeping", "delay"),
        )
        .await?;
    reply.body().deserialize()
}

async fn follow(out: &mut Sender<Event>, lock_before_sleep: bool) -> zbus::Result<()> {
    let conn = Connection::system().await?;
    let session = session_path(&conn).await?;

    let sleep_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(DEST)
        .interface(MANAGER)
        .member("PrepareForSleep")
        .build()?;
    let lock_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(DEST)
        .path(session.as_str())
        .interface(SESSION)
        .member("Lock")
        .build()?;
    let sleep = MessageStream::for_match_rule(sleep_rule, &conn, None)
        .await?
        .map(|m| (true, m));
    let lock = MessageStream::for_match_rule(lock_rule, &conn, None)
        .await?
        .map(|m| (false, m));
    let mut signals = iced::futures::stream::select(sleep, lock);

    let take = || async {
        if lock_before_sleep {
            inhibit(&conn).await.ok()
        } else {
            None
        }
    };
    let mut inhibitor = take().await;
    while let Some((is_sleep, msg)) = signals.next().await {
        let msg = msg?;
        if !is_sleep {
            if out.send(Event::LockRequested).await.is_err() {
                return Ok(());
            }
            continue;
        }
        let starting: bool = msg.body().deserialize().unwrap_or(false);
        if !starting {
            // Woke up: be ready for the next sleep.
            inhibitor = take().await;
            continue;
        }
        if !lock_before_sleep {
            continue;
        }
        if out.send(Event::Sleeping).await.is_err() {
            return Ok(());
        }
        wait_locked(&conn, session.as_str()).await;
        // Dropping the fd releases the inhibitor; logind proceeds.
        drop(inhibitor.take());
    }
    Ok(())
}

async fn wait_locked(conn: &Connection, session: &str) {
    let deadline = tokio::time::Instant::now() + LOCK_WAIT;
    while tokio::time::Instant::now() < deadline {
        let locked = dbus::get_all(conn, DEST, session, SESSION)
            .await
            .ok()
            .and_then(|p| p.get::<bool>("LockedHint"));
        if locked == Some(true) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Suspend, once the session is locked (or [`LOCK_WAIT`] passed). The
/// caller starts the locker first. Without this wait, and with
/// `lock_before_sleep` off (no inhibitor to hold sleep back), the machine
/// could sleep before the lock screen is up and wake showing the desktop.
pub async fn suspend() -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    let session = session_path(&conn).await.map_err(|e| e.to_string())?;
    wait_locked(&conn, session.as_str()).await;
    conn.call_method(Some(DEST), MANAGER_PATH, Some(MANAGER), "Suspend", &(false,))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
