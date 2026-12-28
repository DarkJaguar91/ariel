//! Power profile (power-saver / balanced / performance) from
//! power-profiles-daemon.

use super::dbus;
use iced::futures::Stream;
use std::collections::HashMap;
use zbus::{Connection, OwnedVariant as OwnedValue};

const DEST: &str = "org.freedesktop.UPower.PowerProfiles";
const PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    pub active: String,
    /// In the daemon's order (power-saver, balanced, performance).
    pub available: Vec<String>,
}

impl Profiles {
    /// The profile after the active one, wrapping around.
    pub fn next(&self) -> Option<&str> {
        let i = self.available.iter().position(|p| *p == self.active)?;
        self.available.get((i + 1) % self.available.len()).map(String::as_str)
    }
}

/// `None` means power-profiles-daemon isn't running.
pub fn events() -> impl Stream<Item = Option<Profiles>> {
    dbus::watch(DEST, snapshot)
}

pub async fn set(profile: String) -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    dbus::set(
        &conn,
        DEST,
        PATH,
        DEST,
        "ActiveProfile",
        OwnedValue::from(zbus::Str::from(profile)),
    )
    .await
    .map_err(|e| e.to_string())
}

async fn snapshot(conn: Connection) -> Option<Profiles> {
    let props = dbus::get_all(&conn, DEST, PATH, DEST).await.ok()?;
    let available = props
        .get::<Vec<HashMap<String, OwnedValue>>>("Profiles")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| dbus::Props::from(p).get::<String>("Profile"))
        .collect();
    Some(Profiles {
        active: props.get::<String>("ActiveProfile")?,
        available,
    })
}

#[cfg(test)]
mod tests {
    use super::Profiles;

    #[test]
    fn cycles() {
        let p = |active: &str| Profiles {
            active: active.into(),
            available: vec!["power-saver".into(), "balanced".into(), "performance".into()],
        };
        assert_eq!(p("balanced").next(), Some("performance"));
        assert_eq!(p("performance").next(), Some("power-saver"));
        assert_eq!(p("unknown").next(), None);
    }
}
