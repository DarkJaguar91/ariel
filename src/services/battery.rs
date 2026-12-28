//! Battery state from UPower's DisplayDevice: the combined view of every
//! system battery (not peripherals such as mice).

use super::dbus;
use iced::futures::Stream;
use zbus::Connection;

const DEST: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const IFACE: &str = "org.freedesktop.UPower.Device";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Charging,
    Discharging,
    Full,
    /// Plugged in but not charging (charge limit reached, or "pending").
    NotCharging,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Battery {
    pub percent: f64,
    pub state: State,
    /// Seconds until empty (discharging) or full (charging); 0 if unknown.
    pub seconds_left: i64,
}

/// `None` means no battery, or UPower isn't running.
pub fn events() -> impl Stream<Item = Option<Battery>> {
    dbus::watch(DEST, snapshot)
}

async fn snapshot(conn: Connection) -> Option<Battery> {
    let props = dbus::get_all(&conn, DEST, PATH, IFACE).await.ok()?;
    if !props.get::<bool>("IsPresent")? {
        return None;
    }
    // https://upower.freedesktop.org/docs/Device.html#Device:State
    let state = match props.get::<u32>("State")? {
        1 => State::Charging,
        2 | 3 => State::Discharging,
        4 => State::Full,
        5 | 6 => State::NotCharging,
        _ => State::Unknown,
    };
    let seconds_left = match state {
        State::Charging => props.get::<i64>("TimeToFull"),
        State::Discharging => props.get::<i64>("TimeToEmpty"),
        _ => None,
    }
    .unwrap_or(0);
    Some(Battery {
        percent: props.get::<f64>("Percentage")?,
        state,
        seconds_left,
    })
}

/// Whether the machine has a system battery (not a mouse or headset).
pub fn present() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    dir.flatten().any(|e| {
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).unwrap_or_default();
        read("type").trim() == "Battery" && read("scope").trim() != "Device"
    })
}

/// Everything the battery tab shows, from the system battery's own UPower
/// device (not the DisplayDevice aggregate).
#[derive(Debug, Clone)]
pub struct Details {
    /// UPower object path, for [`set_upower_limit`].
    pub path: String,
    pub percent: f64,
    pub state: State,
    pub seconds_left: i64,
    pub energy_wh: f64,
    pub energy_full_wh: f64,
    pub energy_design_wh: f64,
    /// Watts flowing in or out (direction from `state`).
    pub rate_w: f64,
    pub voltage: f64,
    pub cycles: Option<u32>,
    pub technology: &'static str,
    pub model: String,
    pub limit: Limit,
}

impl Details {
    /// Full capacity as a share of design capacity.
    pub fn health(&self) -> Option<f64> {
        (self.energy_design_wh > 0.0).then(|| 100.0 * self.energy_full_wh / self.energy_design_wh)
    }
}

/// How the charge limit can be controlled on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Limit {
    /// asusd: any end threshold, set without root.
    Asus {
        end: u8,
    },
    /// UPower: only on/off, with thresholds fixed by firmware or config.
    UPower {
        enabled: bool,
        start: u32,
        end: u32,
    },
    Unsupported,
}

const ASUS_DEST: &str = "xyz.ljones.Asusd";
const ASUS_PATH: &str = "/xyz/ljones";
const ASUS_IFACE: &str = "xyz.ljones.Platform";

pub async fn details() -> Option<Details> {
    let conn = Connection::system().await.ok()?;
    let reply = conn
        .call_method(
            Some(DEST),
            "/org/freedesktop/UPower",
            Some("org.freedesktop.UPower"),
            "EnumerateDevices",
            &(),
        )
        .await
        .ok()?;
    let paths: Vec<zbus::OwnedObjectPath> = reply.body().deserialize().ok()?;
    let mut battery = None;
    for path in paths {
        let Ok(p) = dbus::get_all(&conn, DEST, path.as_str(), IFACE).await else {
            continue;
        };
        // Type 2 = battery; PowerSupply excludes mice, keyboards, …
        if p.get::<u32>("Type") == Some(2) && p.get::<bool>("PowerSupply") == Some(true) {
            battery = Some((path.as_str().to_owned(), p));
            break;
        }
    }
    let (path, p) = battery?;
    let state = match p.get::<u32>("State").unwrap_or(0) {
        1 => State::Charging,
        2 | 3 => State::Discharging,
        4 => State::Full,
        5 | 6 => State::NotCharging,
        _ => State::Unknown,
    };
    let seconds_left = match state {
        State::Charging => p.get::<i64>("TimeToFull"),
        State::Discharging => p.get::<i64>("TimeToEmpty"),
        _ => None,
    }
    .unwrap_or(0);

    let asus = dbus::get_all(&conn, ASUS_DEST, ASUS_PATH, ASUS_IFACE)
        .await
        .ok()
        .and_then(|a| a.get::<u8>("ChargeControlEndThreshold"));
    let limit = match asus {
        Some(end) => Limit::Asus { end },
        None if p.get::<bool>("ChargeThresholdSupported") == Some(true) => Limit::UPower {
            enabled: p.get::<bool>("ChargeThresholdEnabled").unwrap_or(false),
            start: p.get::<u32>("ChargeStartThreshold").unwrap_or(0),
            end: p.get::<u32>("ChargeEndThreshold").unwrap_or(100),
        },
        None => Limit::Unsupported,
    };

    Some(Details {
        path,
        percent: p.get::<f64>("Percentage").unwrap_or(0.0),
        state,
        seconds_left,
        energy_wh: p.get::<f64>("Energy").unwrap_or(0.0),
        energy_full_wh: p.get::<f64>("EnergyFull").unwrap_or(0.0),
        energy_design_wh: p.get::<f64>("EnergyFullDesign").unwrap_or(0.0),
        rate_w: p.get::<f64>("EnergyRate").unwrap_or(0.0),
        voltage: p.get::<f64>("Voltage").unwrap_or(0.0),
        cycles: p.get::<i32>("ChargeCycles").filter(|c| *c > 0).map(|c| c as u32),
        technology: match p.get::<u32>("Technology").unwrap_or(0) {
            1 => "Lithium-ion",
            2 => "Lithium polymer",
            3 => "Lithium iron phosphate",
            4 => "Lead acid",
            5 => "Nickel cadmium",
            6 => "Nickel metal hydride",
            _ => "Unknown",
        },
        model: [p.get::<String>("Vendor"), p.get::<String>("Model")]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        limit,
    })
}

/// Set the charge limit through asusd.
pub async fn set_asus_limit(end: u8) -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    dbus::set(
        &conn,
        ASUS_DEST,
        ASUS_PATH,
        ASUS_IFACE,
        "ChargeControlEndThreshold",
        zbus::OwnedVariant::from(end),
    )
    .await
    .map_err(|e| e.to_string())
}

/// Charge to 100% once, then go back to the limit (asusd).
pub async fn asus_full_charge_once() -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    conn.call_method(Some(ASUS_DEST), ASUS_PATH, Some(ASUS_IFACE), "OneShotFullCharge", &())
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Turn UPower's fixed charge thresholds on or off.
pub async fn set_upower_limit(path: String, on: bool) -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    conn.call_method(Some(DEST), path.as_str(), Some(IFACE), "EnableChargeThreshold", &(on,))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
