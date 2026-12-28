//! Primary network connection from NetworkManager.

use super::dbus;
use iced::futures::Stream;
use zbus::Connection;

const DEST: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Network {
    Disconnected,
    Connecting,
    Wifi { ssid: String, strength: u8 },
    Wired { name: String },
    /// VPN, mobile broadband, bridge, …: whatever NM calls the connection.
    Other { name: String },
}

/// `None` means NetworkManager isn't running.
pub fn events() -> impl Stream<Item = Option<Network>> {
    dbus::watch(DEST, snapshot)
}

async fn snapshot(conn: Connection) -> Option<Network> {
    let nm = dbus::get_all(&conn, DEST, ROOT, DEST).await.ok()?;
    let Some(primary) = nm.path("PrimaryConnection") else {
        // https://networkmanager.dev/docs/api/latest/nm-dbus-types.html#NMState
        let connecting = nm.get::<u32>("State") == Some(40);
        return Some(if connecting { Network::Connecting } else { Network::Disconnected });
    };

    let active = dbus::get_all(&conn, DEST, &primary, "org.freedesktop.NetworkManager.Connection.Active")
        .await
        .ok()?;
    let name = active.get::<String>("Id").unwrap_or_default();
    let kind = active.get::<String>("Type").unwrap_or_default();

    Some(match kind.as_str() {
        "802-11-wireless" => wifi(&conn, &active).await.unwrap_or(Network::Wifi { ssid: name, strength: 0 }),
        "802-3-ethernet" => Network::Wired { name },
        _ => Network::Other { name },
    })
}

async fn wifi(conn: &Connection, active: &dbus::Props) -> Option<Network> {
    let device = active
        .get::<Vec<zbus::OwnedObjectPath>>("Devices")?
        .into_iter()
        .next()?;
    let wireless = dbus::get_all(conn, DEST, device.as_str(), "org.freedesktop.NetworkManager.Device.Wireless")
        .await
        .ok()?;
    let ap_path = wireless.path("ActiveAccessPoint")?;
    let ap = dbus::get_all(conn, DEST, &ap_path, "org.freedesktop.NetworkManager.AccessPoint")
        .await
        .ok()?;
    Some(Network::Wifi {
        ssid: String::from_utf8_lossy(&ap.get::<Vec<u8>>("Ssid")?).into_owned(),
        strength: ap.get::<u8>("Strength").unwrap_or(0),
    })
}
