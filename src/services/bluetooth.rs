//! Bluetooth adapter power and connected devices from BlueZ.

use super::dbus;
use iced::futures::Stream;
use std::collections::HashMap;
use zbus::Connection;
use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue};

const DEST: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";

#[derive(Debug, Clone)]
pub struct Bluetooth {
    /// Object path of the adapter, for [`set_powered`].
    pub adapter: String,
    pub powered: bool,
    pub connected: Vec<Device>,
}

#[derive(Debug, Clone)]
pub struct Device {
    pub name: String,
    pub battery: Option<u8>,
}

/// `None` means no adapter, or BlueZ isn't running.
pub fn events() -> impl Stream<Item = Option<Bluetooth>> {
    dbus::watch(DEST, snapshot)
}

pub async fn set_powered(adapter: String, on: bool) -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    dbus::set(&conn, DEST, &adapter, ADAPTER, "Powered", OwnedValue::from(on))
        .await
        .map_err(|e| e.to_string())
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

async fn snapshot(conn: Connection) -> Option<Bluetooth> {
    let reply = conn
        .call_method(Some(DEST), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
        .await
        .ok()?;
    let mut objects: Objects = reply.body().deserialize().ok()?;

    // First adapter by path (hci0 before hci1), so the choice is stable.
    let mut paths: Vec<_> = objects.keys().cloned().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let adapter = paths
        .iter()
        .find(|p| objects[*p].contains_key(ADAPTER))?
        .clone();
    let powered = dbus::Props::from(objects.get_mut(&adapter)?.remove(ADAPTER)?)
        .get::<bool>("Powered")
        .unwrap_or(false);

    let connected = paths
        .iter()
        .filter_map(|p| {
            let mut ifaces = objects.remove(p)?;
            let device = dbus::Props::from(ifaces.remove("org.bluez.Device1")?);
            if !device.get::<bool>("Connected")? {
                return None;
            }
            let battery = ifaces
                .remove("org.bluez.Battery1")
                .and_then(|b| dbus::Props::from(b).get::<u8>("Percentage"));
            Some(Device {
                name: device
                    .get::<String>("Alias")
                    .or_else(|| device.get::<String>("Name"))
                    .unwrap_or_default(),
                battery,
            })
        })
        .collect();

    Some(Bluetooth {
        adapter: adapter.as_str().to_owned(),
        powered,
        connected,
    })
}
