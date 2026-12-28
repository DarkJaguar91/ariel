//! Media players over MPRIS (session bus). Several players can be running;
//! we follow one: the first playing, else the first paused, else any.

use super::dbus::{self, Bus};
use iced::futures::Stream;
use std::collections::HashMap;
use zbus::message::Type;
use zbus::{Connection, MatchRule, OwnedVariant as OwnedValue};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    /// D-Bus name, for [`act`].
    pub bus: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
}

/// `None` means no player.
pub fn events() -> impl Stream<Item = Option<Player>> {
    dbus::watch_rules("mpris", Bus::Session, rules, snapshot)
}

fn rules() -> zbus::Result<Vec<MatchRule<'static>>> {
    Ok(vec![
        // Every player's property changes (all players use the same path).
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .path(PATH)
            .build()?,
        // Players starting and quitting.
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg0ns("org.mpris.MediaPlayer2")
            .build()?,
    ])
}

pub async fn act(bus: String, action: Action) -> Result<(), String> {
    let method = match action {
        Action::PlayPause => "PlayPause",
        Action::Next => "Next",
        Action::Previous => "Previous",
    };
    let conn = Connection::session().await.map_err(|e| e.to_string())?;
    conn.call_method(Some(bus.as_str()), PATH, Some(PLAYER), method, &())
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

async fn snapshot(conn: Connection) -> Option<Player> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
        .ok()?;
    let mut names: Vec<String> = reply.body().deserialize().ok()?;
    names.retain(|n| n.starts_with(PREFIX));
    names.sort();

    let mut players = Vec::new();
    for name in names {
        let Ok(props) = dbus::get_all(&conn, &name, PATH, PLAYER).await else {
            continue;
        };
        let status = props.get::<String>("PlaybackStatus").unwrap_or_default();
        let meta: HashMap<String, OwnedValue> = props.get("Metadata").unwrap_or_default();
        let meta = dbus::Props::from(meta);
        players.push((
            status,
            Player {
                bus: name,
                title: meta.get::<String>("xesam:title").unwrap_or_default(),
                artist: meta.get::<Vec<String>>("xesam:artist").unwrap_or_default().join(", "),
                playing: false,
                can_next: props.get::<bool>("CanGoNext").unwrap_or(false),
                can_previous: props.get::<bool>("CanGoPrevious").unwrap_or(false),
            },
        ));
    }
    let rank = |status: &str| match status {
        "Playing" => 0,
        "Paused" => 1,
        _ => 2,
    };
    players.sort_by_key(|(status, _)| rank(status));
    players.into_iter().next().map(|(status, mut p)| {
        p.playing = status == "Playing";
        p
    })
}
