//! Bar widgets. Each widget lives in its own file and follows the same shape:
//! a state struct, its own `Message` enum, `update`, `view`, and (if it needs
//! one) `subscription`. The app wraps each widget's `Message` in its own.

pub mod clock;
pub mod workspaces;
