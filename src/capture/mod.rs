//! Screenshots (`screenshot.rs`) and screen recording (`recording.rs`).
//!
//! Screenshots are taken by umbriel (`screenshot-window|region|output`,
//! whose region mode has its own frozen-screen selector) and piped to a
//! child, `ariel __screenshot`, which stores the PNG and cuts display tiles
//! before telling the shell. The shell then shows the review overlay:
//! the shot, and a bar with Copy and Save. Nothing is saved until asked.
//!
//! Recordings run wf-recorder on the focused output, the focused window's
//! area (from umbriel) or an area picked with slurp. The same command
//! stops it; SIGINT lets wf-recorder finish the file.

pub mod recording;
pub mod screenshot;

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The focused window.
    Window,
    /// An area picked by dragging.
    Region,
    /// The focused output.
    Screen,
}

impl Mode {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "window" => Some(Self::Window),
            "region" | "area" => Some(Self::Region),
            "screen" | "output" => Some(Self::Screen),
            _ => None,
        }
    }
}

/// Wrap `s` in single quotes for `sh -c`.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn cache_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    base.join("ariel")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn modes() {
        assert_eq!(Mode::from_name("window"), Some(Mode::Window));
        assert_eq!(Mode::from_name("area"), Some(Mode::Region));
        assert_eq!(Mode::from_name("nope"), None);
    }
}
