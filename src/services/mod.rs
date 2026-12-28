//! Backends that feed widgets: compositor IPC, D-Bus services, system state.
//! Services own no UI; they expose data types, event streams and actions.

pub mod battery;
pub mod brightness;
pub mod bluetooth;
mod dbus;
pub mod network;
pub mod performance;
pub mod sound;
pub mod umbriel;
