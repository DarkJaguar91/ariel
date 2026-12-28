//! Wifi networks through NetworkManager: scan results, saved connections,
//! and connecting, disconnecting and forgetting. The bar's network widget
//! uses `network.rs`; this is the heavier view the Wi-Fi tab needs, so it
//! only runs while that tab is open.

use super::dbus;
use iced::futures::Stream;
use std::collections::HashMap;
use std::time::Duration;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant};

const DEST: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Open,
    /// WPA/WPA2 personal (also WPA2/WPA3 transition networks).
    Psk,
    /// WPA3 personal only.
    Sae,
    /// WPA enterprise (802.1X): needs a username and certificates, which
    /// this panel doesn't handle.
    Enterprise,
    /// Old WEP: a key (5/13 characters, or 10/26 hex digits) or a passphrase.
    Wep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// 0–100.
    pub strength: u8,
    pub security: Security,
    /// Strongest access point for this SSID, for connecting.
    pub ap: String,
    /// Saved connection profile for this SSID, if any.
    pub saved: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wifi {
    /// The wifi device's object path.
    pub device: String,
    pub enabled: bool,
    /// Visible networks, connected first, then strongest first.
    pub networks: Vec<Network>,
    /// When NetworkManager last finished a scan (ms since boot, -1 never).
    pub last_scan: i64,
}

/// `None` means NetworkManager isn't running or there's no wifi device.
pub fn events() -> impl Stream<Item = Option<Wifi>> {
    dbus::watch(DEST, snapshot)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(
    conn: &Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Result<zbus::Message, String> {
    conn.call_method(Some(DEST), path, Some(iface), method, body)
        .await
        .map_err(err)
}

async fn wifi_device(conn: &Connection) -> Option<String> {
    let reply = call(conn, ROOT, DEST, "GetDevices", &()).await.ok()?;
    let devices: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
    for d in devices {
        // A device can vanish mid-loop (USB adapter unplugged); skip it
        // rather than give up on the others.
        let Ok(props) = dbus::get_all(conn, DEST, d.as_str(), "org.freedesktop.NetworkManager.Device").await else {
            continue;
        };
        // NM_DEVICE_TYPE_WIFI
        if props.get::<u32>("DeviceType") == Some(2) {
            return Some(d.as_str().to_owned());
        }
    }
    None
}

/// SSID → saved connection path, for every saved wifi connection.
async fn saved(conn: &Connection) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(reply) = call(
        conn,
        SETTINGS,
        "org.freedesktop.NetworkManager.Settings",
        "ListConnections",
        &(),
    )
    .await
    else {
        return out;
    };
    let paths: Vec<OwnedObjectPath> = reply.body().deserialize().unwrap_or_default();
    for p in paths {
        let Ok(reply) = call(
            conn,
            p.as_str(),
            "org.freedesktop.NetworkManager.Settings.Connection",
            "GetSettings",
            &(),
        )
        .await
        else {
            continue;
        };
        let Ok(mut settings) = reply
            .body()
            .deserialize::<HashMap<String, HashMap<String, OwnedVariant>>>()
        else {
            continue;
        };
        if let Some(ssid) = settings
            .remove("802-11-wireless")
            .and_then(|w| dbus::Props::from(w).get::<Vec<u8>>("ssid"))
        {
            out.insert(String::from_utf8_lossy(&ssid).into_owned(), p.as_str().to_owned());
        }
    }
    out
}

/// NM's access point security flags → what we need to ask for.
fn security(flags: u32, wpa: u32, rsn: u32) -> Security {
    // NM_802_11_AP_SEC_KEY_MGMT_*
    const PSK: u32 = 0x100;
    const ENTERPRISE: u32 = 0x200;
    const SAE: u32 = 0x400;
    let mgmt = wpa | rsn;
    if mgmt & PSK != 0 {
        Security::Psk
    } else if mgmt & SAE != 0 {
        Security::Sae
    } else if mgmt & ENTERPRISE != 0 {
        Security::Enterprise
    } else if flags & 0x1 != 0 {
        // Privacy bit without WPA: WEP.
        Security::Wep
    } else {
        Security::Open
    }
}

async fn snapshot(conn: Connection) -> Option<Wifi> {
    let nm = dbus::get_all(&conn, DEST, ROOT, DEST).await.ok()?;
    let device = wifi_device(&conn).await?;
    let wireless = dbus::get_all(&conn, DEST, &device, WIRELESS).await.ok()?;
    let active_ap = wireless.path("ActiveAccessPoint");
    let saved = saved(&conn).await;

    let mut by_ssid: HashMap<String, Network> = HashMap::new();
    for ap in wireless.get::<Vec<OwnedObjectPath>>("AccessPoints").unwrap_or_default() {
        let Ok(p) = dbus::get_all(&conn, DEST, ap.as_str(), AP).await else {
            continue;
        };
        let ssid = String::from_utf8_lossy(&p.get::<Vec<u8>>("Ssid").unwrap_or_default()).into_owned();
        // Hidden networks don't broadcast a name; they can't be picked here.
        if ssid.is_empty() {
            continue;
        }
        let network = Network {
            strength: p.get::<u8>("Strength").unwrap_or(0),
            security: security(
                p.get::<u32>("Flags").unwrap_or(0),
                p.get::<u32>("WpaFlags").unwrap_or(0),
                p.get::<u32>("RsnFlags").unwrap_or(0),
            ),
            ap: ap.as_str().to_owned(),
            saved: saved.get(&ssid).cloned(),
            active: active_ap.as_deref() == Some(ap.as_str()),
            ssid: ssid.clone(),
        };
        // Several access points can share a name (mesh, 2.4 + 5 GHz): keep
        // the active one, else the strongest.
        match by_ssid.get_mut(&ssid) {
            Some(existing) if existing.active || existing.strength >= network.strength && !network.active => {}
            Some(existing) => *existing = network,
            None => {
                by_ssid.insert(ssid, network);
            }
        }
    }
    let mut networks: Vec<Network> = by_ssid.into_values().collect();
    networks.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.strength.cmp(&a.strength))
            .then(a.ssid.cmp(&b.ssid))
    });

    Some(Wifi {
        device,
        enabled: nm.get::<bool>("WirelessEnabled").unwrap_or(false),
        networks,
        last_scan: wireless.get::<i64>("LastScan").unwrap_or(-1),
    })
}

/// Ask for a fresh scan. NetworkManager rate-limits these; an error just
/// means one ran recently.
pub async fn scan(device: String) -> Result<(), String> {
    let conn = Connection::system().await.map_err(err)?;
    let options: HashMap<&str, Variant<'_>> = HashMap::new();
    call(&conn, &device, WIRELESS, "RequestScan", &(options,))
        .await
        .map(|_| ())
}

pub async fn disconnect(device: String) -> Result<(), String> {
    let conn = Connection::system().await.map_err(err)?;
    call(
        &conn,
        &device,
        "org.freedesktop.NetworkManager.Device",
        "Disconnect",
        &(),
    )
    .await
    .map(|_| ())
}

/// Delete a saved connection profile.
pub async fn forget(saved: String) -> Result<(), String> {
    let conn = Connection::system().await.map_err(err)?;
    call(
        &conn,
        &saved,
        "org.freedesktop.NetworkManager.Settings.Connection",
        "Delete",
        &(),
    )
    .await
    .map(|_| ())
}

/// Connect to `network`: its saved profile if it has one, else a new
/// profile with `password` (ignored for open networks). Waits until the
/// connection is up. A new profile that fails to come up is deleted, so a
/// wrong password isn't remembered.
pub async fn connect(device: String, network: Network, password: Option<String>) -> Result<(), String> {
    let conn = Connection::system().await.map_err(err)?;
    let root = "/";

    if let Some(saved) = &network.saved {
        let reply = call(
            &conn,
            ROOT,
            DEST,
            "ActivateConnection",
            &(
                OwnedObjectPath::try_from(saved.as_str()).map_err(err)?,
                OwnedObjectPath::try_from(device.as_str()).map_err(err)?,
                OwnedObjectPath::try_from(root).map_err(err)?,
            ),
        )
        .await?;
        let active: OwnedObjectPath = reply.body().deserialize().map_err(err)?;
        return wait_active(&conn, active.as_str()).await;
    }

    let mut settings: HashMap<&str, HashMap<&str, Variant<'_>>> = HashMap::new();
    match network.security {
        Security::Open => {}
        Security::Psk | Security::Sae => {
            let key_mgmt = if network.security == Security::Sae {
                "sae"
            } else {
                "wpa-psk"
            };
            let psk = password.unwrap_or_default();
            let mut sec = HashMap::new();
            sec.insert("key-mgmt", Variant::from(key_mgmt));
            sec.insert("psk", Variant::from(psk));
            settings.insert("802-11-wireless-security", sec);
        }
        Security::Wep => {
            let key = password.unwrap_or_default();
            let mut sec = HashMap::new();
            sec.insert("key-mgmt", Variant::from("none"));
            sec.insert("wep-key-type", Variant::from(wep_key_type(&key)));
            sec.insert("wep-key0", Variant::from(key));
            settings.insert("802-11-wireless-security", sec);
        }
        Security::Enterprise => return Err("enterprise (802.1X) networks aren't supported here yet".into()),
    }
    let reply = call(
        &conn,
        ROOT,
        DEST,
        "AddAndActivateConnection",
        &(
            settings,
            OwnedObjectPath::try_from(device.as_str()).map_err(err)?,
            OwnedObjectPath::try_from(network.ap.as_str()).map_err(err)?,
        ),
    )
    .await?;
    let (profile, active): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize().map_err(err)?;
    let result = wait_active(&conn, active.as_str()).await;
    if result.is_err() {
        let _ = forget(profile.as_str().to_owned()).await;
    }
    result
}

/// NM's `wep-key-type`: 1 for a key as such (5 or 13 characters, or 10 or
/// 26 hex digits), 2 for a passphrase it hashes into one.
fn wep_key_type(key: &str) -> u32 {
    let hex = key.chars().all(|c| c.is_ascii_hexdigit());
    match key.len() {
        5 | 13 => 1,
        10 | 26 if hex => 1,
        _ => 2,
    }
}

/// Poll an active connection until it's up (Ok) or gives up (Err).
async fn wait_active(conn: &Connection, active: &str) -> Result<(), String> {
    const IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
    for _ in 0..90 {
        // NM_ACTIVE_CONNECTION_STATE_*: 1 activating, 2 activated,
        // 3 deactivating, 4 deactivated. The object vanishes once it fails.
        let state = dbus::get_all(conn, DEST, active, IFACE)
            .await
            .ok()
            .and_then(|p| p.get::<u32>("State"));
        match state {
            Some(2) => return Ok(()),
            Some(3 | 4) | None => return Err("couldn't connect (wrong password?)".into()),
            _ => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
    Err("timed out connecting".into())
}

#[cfg(test)]
mod tests {
    use super::{Security, security, wep_key_type};

    #[test]
    fn security_from_flags() {
        assert_eq!(security(0, 0, 0), Security::Open);
        assert_eq!(security(1, 0, 0x188), Security::Psk);
        // WPA2/WPA3 transition: PSK wins, so older clients' settings work.
        assert_eq!(security(1, 0, 0x588), Security::Psk);
        assert_eq!(security(1, 0, 0x488), Security::Sae);
        assert_eq!(security(1, 0, 0x288), Security::Enterprise);
        assert_eq!(security(1, 0, 0), Security::Wep);
    }

    #[test]
    fn wep_keys() {
        assert_eq!(wep_key_type("abcde"), 1);
        assert_eq!(wep_key_type("0123456789"), 1);
        assert_eq!(wep_key_type("a long passphrase"), 2);
    }
}
