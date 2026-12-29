//! Media players over MPRIS (session bus). Several can be running; they're
//! listed playing ones first, then paused, and the first is the *current*
//! one, which the media keys and the bar follow.

use super::dbus::{self, Bus};
use iced::futures::Stream;
use std::collections::HashMap;
use std::time::Duration;
use zbus::message::Type;
use zbus::{Connection, MatchRule, OwnedObjectPath, OwnedVariant as OwnedValue};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// Mirrors whichever player was used last, so it would be listed twice.
const PROXY: &str = "org.mpris.MediaPlayer2.playerctld";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    /// D-Bus name, for [`act`].
    pub bus: String,
    /// The app, e.g. "Mozilla Firefox".
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// `file://` or `http(s)://`; empty if there's none.
    pub art_url: String,
    pub status: Status,
    /// `None` for live streams and players that don't say.
    pub length: Option<Duration>,
    /// When it was read; see [`position`] for a fresh one.
    pub position: Duration,
    /// For [`seek`].
    track: Option<OwnedObjectPath>,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
}

impl Player {
    pub fn playing(&self) -> bool {
        self.status == Status::Playing
    }

    /// A playing one, for tests elsewhere.
    #[cfg(test)]
    pub fn test(title: &str, artist: &str) -> Self {
        Self {
            bus: format!("{PREFIX}test"),
            app: "Test".into(),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            art_url: String::new(),
            status: Status::Playing,
            length: Some(Duration::from_secs(60)),
            position: Duration::ZERO,
            track: None,
            can_next: false,
            can_previous: false,
            can_seek: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
}

/// Every player, current one first. Empty without any.
pub fn events() -> impl Stream<Item = Vec<Player>> {
    use iced::futures::StreamExt;
    dbus::watch_rules("mpris", Bus::Session, rules, snapshot).map(Option::unwrap_or_default)
}

fn rules() -> zbus::Result<Vec<MatchRule<'static>>> {
    Ok(vec![
        // Every player's property changes (all players use the same path).
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .path(PATH)
            .build()?,
        // Jumps within a track, which aren't property changes.
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(PLAYER)
            .path(PATH)
            .build()?,
        // Players starting and quitting.
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg0ns(ROOT)
            .build()?,
    ])
}

/// One connection for all actions.
async fn conn() -> Result<&'static Connection, String> {
    static CONN: tokio::sync::OnceCell<Connection> = tokio::sync::OnceCell::const_new();
    CONN.get_or_try_init(Connection::session)
        .await
        .map_err(|e| e.to_string())
}

pub async fn act(bus: String, action: Action) -> Result<(), String> {
    let method = match action {
        Action::PlayPause => "PlayPause",
        Action::Next => "Next",
        Action::Previous => "Previous",
    };
    conn()
        .await?
        .call_method(Some(bus.as_str()), PATH, Some(PLAYER), method, &())
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Where in the track a player is. Players don't announce this as it moves.
pub async fn position(bus: String) -> Option<Duration> {
    let props = dbus::get_all(conn().await.ok()?, &bus, PATH, PLAYER).await.ok()?;
    props.get::<i64>("Position").map(micros)
}

/// Jump to `to` in the current track.
pub async fn seek(player: Player, to: Duration) -> Result<(), String> {
    let conn = conn().await?;
    let to = to.as_micros() as i64;
    let result = match &player.track {
        // Names the track, so a jump that arrives after a track change
        // does nothing.
        Some(track) => {
            conn.call_method(
                Some(player.bus.as_str()),
                PATH,
                Some(PLAYER),
                "SetPosition",
                &(track, to),
            )
            .await
        }
        None => {
            let from = position(player.bus.clone()).await.ok_or("no position")?;
            let by = to - from.as_micros() as i64;
            conn.call_method(Some(player.bus.as_str()), PATH, Some(PLAYER), "Seek", &(by,))
                .await
        }
    };
    result.map(|_| ()).map_err(|e| e.to_string())
}

fn micros(us: i64) -> Duration {
    Duration::from_micros(us.max(0) as u64)
}

async fn snapshot(conn: Connection) -> Option<Vec<Player>> {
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
    names.retain(|n| n.starts_with(PREFIX) && n != PROXY);
    names.sort();

    let mut players = Vec::new();
    for name in names {
        let Ok(props) = dbus::get_all(&conn, &name, PATH, PLAYER).await else {
            continue;
        };
        let app = match dbus::get_all(&conn, &name, PATH, ROOT).await {
            Ok(root) => root.get::<String>("Identity").unwrap_or_default(),
            Err(_) => String::new(),
        };
        players.push(player(name, app, &props));
    }
    // Stable, so players of equal status keep their order.
    players.sort_by_key(|p| p.status);
    Some(players)
}

fn player(bus: String, app: String, props: &dbus::Props) -> Player {
    let meta: HashMap<String, OwnedValue> = props.get("Metadata").unwrap_or_default();
    let meta = dbus::Props::from(meta);
    // Some players send the length unsigned.
    let length = meta
        .get::<i64>("mpris:length")
        .or_else(|| meta.get::<u64>("mpris:length").and_then(|l| i64::try_from(l).ok()));
    Player {
        app: if app.is_empty() {
            bus[PREFIX.len()..].split('.').next().unwrap_or_default().to_owned()
        } else {
            app
        },
        title: meta.get("xesam:title").unwrap_or_default(),
        artist: meta.get::<Vec<String>>("xesam:artist").unwrap_or_default().join(", "),
        album: meta.get("xesam:album").unwrap_or_default(),
        art_url: meta.get("mpris:artUrl").unwrap_or_default(),
        status: match props.get::<String>("PlaybackStatus").as_deref() {
            Some("Playing") => Status::Playing,
            Some("Paused") => Status::Paused,
            _ => Status::Stopped,
        },
        length: length.filter(|l| *l > 0).map(micros),
        position: micros(props.get("Position").unwrap_or(0)),
        track: meta
            .path("mpris:trackid")
            // "No track", says the spec.
            .filter(|t| t != "/org/mpris/MediaPlayer2/TrackList/NoTrack")
            .and_then(|t| OwnedObjectPath::try_from(t).ok()),
        can_next: props.get("CanGoNext").unwrap_or(false),
        can_previous: props.get("CanGoPrevious").unwrap_or(false),
        can_seek: props.get("CanSeek").unwrap_or(false),
        bus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    fn props(entries: Vec<(&str, Variant<'_>)>) -> HashMap<String, OwnedValue> {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().unwrap()))
            .collect()
    }

    #[test]
    fn reads_a_player() {
        let meta = props(vec![
            ("xesam:title", Variant::from("Song")),
            ("xesam:artist", Variant::from(vec!["A", "B"])),
            ("mpris:length", Variant::U64(90_000_000)),
        ]);
        let p = player(
            "org.mpris.MediaPlayer2.mpv.instance2".into(),
            String::new(),
            &props(vec![
                ("PlaybackStatus", Variant::from("Playing")),
                ("Metadata", Variant::from(meta)),
                ("Position", Variant::I64(-5)),
            ])
            .into(),
        );
        assert_eq!(
            (p.app.as_str(), p.title.as_str(), p.artist.as_str()),
            ("mpv", "Song", "A, B")
        );
        assert_eq!(p.length, Some(Duration::from_secs(90)));
        assert_eq!(p.position, Duration::ZERO);
        assert!(p.playing() && !p.can_seek && p.track.is_none());
    }

    #[test]
    fn order() {
        assert!(Status::Playing < Status::Paused && Status::Paused < Status::Stopped);
    }
}
