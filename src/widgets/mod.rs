//! Bar widgets. Each widget lives in its own file and follows the same shape:
//! a state struct, its own `Message` enum, `update`, `view`, and (if it needs
//! one) `subscription`. The app wraps each widget's `Message` in its own.

pub mod clock;
pub mod workspaces;

use serde::Deserialize;

/// Widget names as written in the config's `bar.left/center/right` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Workspaces,
    Clock,
}
