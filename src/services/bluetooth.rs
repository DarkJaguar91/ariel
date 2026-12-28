//! Bluetooth through BlueZ: adapter power, scanning, and paired / nearby
//! devices with connect, disconnect, pair and forget.
//!
//! BlueZ ties a scan ("discovery") to the D-Bus connection that started it,
//! and stops it when that connection closes. So actions share one
//! long-lived connection ([`conn`]) instead of opening one per call.

use super::dbus;
use iced::futures::Stream;
use std::collections::HashMap;
use tokio::sync::OnceCell;
use zbus::Connection;
use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue};

const DEST: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

#[derive(Debug, Clone, PartialEq)]
pub struct Bluetooth {
    /// Object path of the adapter.
    pub adapter: String,
    pub powered: bool,
    pub discovering: bool,
    /// Known (paired) devices and named devices found by a scan: connected
    /// first, then paired, then nearby by signal strength.
    pub devices: Vec<Device>,
}

impl Bluetooth {
    pub fn connected(&self) -> Vec<&Device> {
        self.devices.iter().filter(|d| d.connected).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub address: String,
    pub kind: Kind,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    /// Signal strength in dBm while a scan sees it.
    pub rssi: Option<i16>,
}

/// From BlueZ's freedesktop icon name, for picking a glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Headphones,
    Speaker,
    Mouse,
    Keyboard,
    Gamepad,
    Phone,
    Computer,
    Other,
}

impl Kind {
    fn from_icon(icon: &str) -> Self {
        match icon {
            "audio-headset" | "audio-headphones" => Kind::Headphones,
            "audio-card" | "audio-speakers" => Kind::Speaker,
            "input-mouse" | "input-tablet" => Kind::Mouse,
            "input-keyboard" => Kind::Keyboard,
            "input-gaming" => Kind::Gamepad,
            "phone" => Kind::Phone,
            "computer" => Kind::Computer,
            _ => Kind::Other,
        }
    }
}

/// `None` means no adapter, or BlueZ isn't running.
pub fn events() -> impl Stream<Item = Option<Bluetooth>> {
    dbus::watch(DEST, snapshot)
}

/// The shared connection for actions and the pairing agent (see the
/// module docs).
pub(super) async fn conn() -> Result<&'static Connection, String> {
    static CONN: OnceCell<Connection> = OnceCell::const_new();
    CONN.get_or_try_init(|| async { Connection::system().await.map_err(|e| e.to_string()) })
        .await
}

async fn call(path: &str, iface: &str, method: &str) -> Result<(), String> {
    conn()
        .await?
        .call_method(Some(DEST), path, Some(iface), method, &())
        .await
        .map(|_| ())
        .map_err(friendly)
}

/// BlueZ errors are `org.bluez.Error.Something: details`; keep the readable bit.
fn friendly(e: zbus::Error) -> String {
    let s = e.to_string();
    let s = s.split_once("org.bluez.Error.").map_or(s.as_str(), |(_, rest)| rest);
    match s.split_once(':').map_or(s, |(name, _)| name).trim() {
        "AuthenticationFailed" | "AuthenticationRejected" => "pairing was refused".into(),
        "AuthenticationCanceled" | "AuthenticationTimeout" => "pairing timed out".into(),
        "ConnectionAttemptFailed" | "Failed" => "couldn't connect (is it on and in range?)".into(),
        "InProgress" => "already in progress".into(),
        "AlreadyExists" => "already paired".into(),
        "NotReady" => "Bluetooth is off".into(),
        other => other.to_owned(),
    }
}

pub async fn set_powered(adapter: String, on: bool) -> Result<(), String> {
    dbus::set(conn().await?, DEST, &adapter, ADAPTER, "Powered", OwnedValue::from(on))
        .await
        .map_err(friendly)
}

pub async fn start_scan(adapter: String) -> Result<(), String> {
    call(&adapter, ADAPTER, "StartDiscovery").await
}

pub async fn stop_scan(adapter: String) -> Result<(), String> {
    call(&adapter, ADAPTER, "StopDiscovery").await
}

/// Connect a paired device, or pair, trust and connect a new one.
pub async fn connect(device: String, paired: bool) -> Result<(), String> {
    if !paired {
        super::bluetooth_agent::register().await?;
        super::bluetooth_agent::set_pairing(Some(device.clone()));
        let paired = call(&device, DEVICE, "Pair").await;
        super::bluetooth_agent::set_pairing(None);
        paired?;
        // Trusted lets it reconnect by itself later without asking.
        dbus::set(conn().await?, DEST, &device, DEVICE, "Trusted", OwnedValue::from(true))
            .await
            .map_err(friendly)?;
    }
    call(&device, DEVICE, "Connect").await
}

pub async fn disconnect(device: String) -> Result<(), String> {
    call(&device, DEVICE, "Disconnect").await
}

/// Unpair and remove a device.
pub async fn forget(adapter: String, device: String) -> Result<(), String> {
    let path = OwnedObjectPath::try_from(device.as_str()).map_err(|e| e.to_string())?;
    conn()
        .await?
        .call_method(Some(DEST), adapter.as_str(), Some(ADAPTER), "RemoveDevice", &(path,))
        .await
        .map(|_| ())
        .map_err(friendly)
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

async fn snapshot(conn: Connection) -> Option<Bluetooth> {
    let reply = conn
        .call_method(
            Some(DEST),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    let mut objects: Objects = reply.body().deserialize().ok()?;

    // First adapter by path (hci0 before hci1), so the choice is stable.
    let mut paths: Vec<_> = objects.keys().cloned().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let adapter = paths.iter().find(|p| objects[*p].contains_key(ADAPTER))?.clone();
    let props = dbus::Props::from(objects.get_mut(&adapter)?.remove(ADAPTER)?);

    // Devices of this adapter only. With the slash, so hci1 doesn't also
    // claim hci10's devices.
    let prefix = format!("{}/", adapter.as_str());
    let mut devices: Vec<Device> = paths
        .iter()
        .filter(|p| p.as_str().starts_with(&prefix))
        .filter_map(|p| {
            let mut ifaces = objects.remove(p)?;
            let d = dbus::Props::from(ifaces.remove(DEVICE)?);
            let paired = d.get::<bool>("Paired").unwrap_or(false);
            // Unnamed nearby devices (beacons, other people's gadgets
            // advertising only an address) aren't worth listing.
            let name = d.get::<String>("Name");
            if name.is_none() && !paired {
                return None;
            }
            Some(Device {
                path: p.as_str().to_owned(),
                name: d.get::<String>("Alias").or(name).unwrap_or_default(),
                address: d.get::<String>("Address").unwrap_or_default(),
                kind: Kind::from_icon(&d.get::<String>("Icon").unwrap_or_default()),
                paired,
                connected: d.get::<bool>("Connected").unwrap_or(false),
                battery: ifaces
                    .remove("org.bluez.Battery1")
                    .and_then(|b| dbus::Props::from(b).get::<u8>("Percentage")),
                rssi: d.get::<i16>("RSSI"),
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.paired.cmp(&a.paired))
            .then(b.rssi.unwrap_or(i16::MIN).cmp(&a.rssi.unwrap_or(i16::MIN)))
            .then(a.name.cmp(&b.name))
    });

    Some(Bluetooth {
        adapter: adapter.as_str().to_owned(),
        powered: props.get::<bool>("Powered").unwrap_or(false),
        discovering: props.get::<bool>("Discovering").unwrap_or(false),
        devices,
    })
}

#[cfg(test)]
mod tests {
    use super::Kind;

    #[test]
    fn kinds() {
        assert_eq!(Kind::from_icon("audio-headset"), Kind::Headphones);
        assert_eq!(Kind::from_icon("input-gaming"), Kind::Gamepad);
        assert_eq!(Kind::from_icon(""), Kind::Other);
    }
}
