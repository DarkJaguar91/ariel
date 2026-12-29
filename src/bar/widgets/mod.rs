//! Bar widgets. Each widget lives in its own file and follows the same shape:
//! a state struct, its own `Message` enum, `update`, `view`, and (if it needs
//! one) `subscription`. The app wraps each widget's `Message` in its own.
//! Status widgets' `view` returns `None` when there's nothing to show (no
//! battery, service not running), so the bar leaves no gap for them.

pub mod battery;
pub mod bluetooth;
pub mod clock;
pub mod control_center;
pub mod launcher_button;
pub mod media;
pub mod network;
pub mod notifications;
pub mod performance;
pub mod recording;
pub mod sound;
pub mod workspaces;

use serde::Deserialize;

/// Widget names as written in the config's `bar.left/center/right` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Workspaces,
    Clock,
    Battery,
    Sound,
    Network,
    Bluetooth,
    Performance,
    #[serde(rename = "control-center")]
    ControlCenter,
    Launcher,
    Notifications,
    /// Only shows while something plays.
    Media,
    /// Only shows while recording.
    Recording,
}
