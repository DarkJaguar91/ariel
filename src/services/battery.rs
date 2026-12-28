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
