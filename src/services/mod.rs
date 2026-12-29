//! Backends that feed widgets: compositor IPC, D-Bus services, system state.
//! Services own no UI; they expose data types, event streams and actions.

pub mod apps;
pub mod artwork;
pub mod battery;
pub mod bluetooth;
pub mod bluetooth_agent;
pub mod brightness;
pub mod clipboard;
mod dbus;
pub mod http;
pub mod idle;
pub mod logind;
pub mod mpris;
pub mod network;
pub mod notifications;
pub mod paste;
pub mod performance;
pub mod power_profile;
pub mod sound;
pub mod spectrum;
pub mod thumbnail;
pub mod umbriel;
pub mod weather;
pub mod wifi;
