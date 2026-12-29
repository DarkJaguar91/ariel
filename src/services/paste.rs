//! Press an app's paste shortcut for the user, with a virtual keyboard
//! (`zwp_virtual_keyboard_v1`) on a short-lived Wayland connection.

use super::umbriel::{self, Window};
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd};
use std::time::Duration;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};

/// How long the window gets to have the keyboard back.
const FOCUS_TIMEOUT: Duration = Duration::from_secs(1);
const FOCUS_POLL: Duration = Duration::from_millis(15);
/// Apps drop keys that arrive together with a new keymap.
const SETTLE: Duration = Duration::from_millis(60);

/// Terminals by app id (its last part) or process name.
const TERMINALS: &[&str] = &[
    "alacritty",
    "blackbox",
    "console",
    "contour",
    "foot",
    "footclient",
    "ghostty",
    "gnome-terminal-server",
    "kitty",
    "konsole",
    "ptyxis",
    "rio",
    "terminal",
    "terminator",
    "tilix",
    "wezterm",
    "wezterm-gui",
    "xfce4-terminal",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    CtrlV,
    /// Terminals, where Ctrl+V is an ordinary key.
    CtrlShiftV,
}

impl Shortcut {
    /// What pastes into `window`; `terminals` are more app ids to treat as
    /// terminals. Images go in with Ctrl+V even there: terminals can't
    /// paste them, but programs in them may read the clipboard on Ctrl+V.
    pub fn for_window(window: &Window, image: bool, terminals: &[String]) -> Self {
        let process = std::fs::read_to_string(format!("/proc/{}/comm", window.pid)).unwrap_or_default();
        if !image && is_terminal(&window.app_id, process.trim(), terminals) {
            Self::CtrlShiftV
        } else {
            Self::CtrlV
        }
    }
}

fn is_terminal(app_id: &str, process: &str, more: &[String]) -> bool {
    // Nix wraps programs: `kitty` runs as `.kitty-wrapped`.
    let process = process.trim_start_matches('.').trim_end_matches("-wrapped");
    let known = |name: &str| TERMINALS.contains(&name.to_lowercase().as_str());
    known(app_id.rsplit('.').next().unwrap_or(app_id))
        || known(process)
        || more.iter().any(|t| t.eq_ignore_ascii_case(app_id))
}

/// Wait until `window` has the keyboard (again), then paste. An error, and
/// no key pressed, if it doesn't get it: better than typing somewhere else.
pub async fn into(window: Window, shortcut: Shortcut) -> Result<(), String> {
    let focused = async {
        let mut asked = false;
        loop {
            match umbriel::focused_window().await? {
                Some(w) if w.focused && w.id == window.id => return Ok::<(), String>(()),
                // Closing the picker can hand focus to the window under
                // the pointer.
                Some(w) if w.focused && !asked => {
                    asked = true;
                    umbriel::focus_window(&window.id).await?;
                }
                _ => {}
            }
            tokio::time::sleep(FOCUS_POLL).await;
        }
    };
    tokio::time::timeout(FOCUS_TIMEOUT, focused)
        .await
        .map_err(|_| "the window didn't get focus back")??;
    tokio::task::spawn_blocking(move || press(shortcut))
        .await
        .map_err(|e| e.to_string())?
}

/// Only the keys needed, where they are on a real keyboard. Its own keymap,
/// so V is V in every layout.
const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "ariel" { minimum = 8; maximum = 255; <LCTL> = 37; <LFSH> = 50; <AB04> = 55; };
xkb_types "ariel" { include "complete" };
xkb_compatibility "ariel" { include "complete" };
xkb_symbols "ariel" {
  key <LCTL> { [ Control_L ] };
  key <LFSH> { [ Shift_L ] };
  key <AB04> { [ v, V ] };
  modifier_map Control { <LCTL> };
  modifier_map Shift { <LFSH> };
};
};
"#;
// Kernel key codes: the keymap's minus 8.
const CTRL: u32 = 29;
const SHIFT: u32 = 42;
const V: u32 = 47;
const SHIFT_MASK: u32 = 1;
const CTRL_MASK: u32 = 4;

struct State;

fn press(shortcut: Shortcut) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("wl_seat: {e}"))?;
    let manager: Manager = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("zwp_virtual_keyboard_manager_v1: {e}"))?;
    let keyboard: Keyboard = manager.create_virtual_keyboard(&seat, &qh, ());

    let keymap = keymap_file().map_err(|e| format!("keymap: {e}"))?;
    // 1: XKB v1 text. The size counts the closing NUL.
    keyboard.keymap(1, keymap.as_fd(), KEYMAP.len() as u32 + 1);
    keyboard.modifiers(0, 0, 0, 0);
    let mut sync = |state: &mut State| queue.roundtrip(state).map(drop).map_err(|e| e.to_string());
    sync(&mut State)?;
    std::thread::sleep(SETTLE);

    let (modifiers, mask): (&[u32], u32) = match shortcut {
        Shortcut::CtrlV => (&[CTRL], CTRL_MASK),
        Shortcut::CtrlShiftV => (&[CTRL, SHIFT], CTRL_MASK | SHIFT_MASK),
    };
    let start = std::time::Instant::now();
    let key = |code: u32, down: bool| keyboard.key(start.elapsed().as_millis() as u32, code, u32::from(down));
    modifiers.iter().for_each(|m| key(*m, true));
    keyboard.modifiers(mask, 0, 0, 0);
    key(V, true);
    key(V, false);
    modifiers.iter().rev().for_each(|m| key(*m, false));
    keyboard.modifiers(0, 0, 0, 0);
    // Everything sent before the keyboard goes away.
    sync(&mut State)?;
    keyboard.destroy();
    sync(&mut State)
}

/// The keymap in an anonymous file, which is how Wayland passes them.
fn keymap_file() -> std::io::Result<std::fs::File> {
    // SAFETY: a valid NUL-terminated name; the descriptor is checked and
    // then owned by the File alone.
    let mut file = unsafe {
        let fd = libc::memfd_create(c"ariel-keymap".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        std::fs::File::from_raw_fd(fd)
    };
    file.write_all(KEYMAP.as_bytes())?;
    file.write_all(&[0])?;
    Ok(file)
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore Keyboard);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_terminals() {
        let terminal = |id, process| is_terminal(id, process, &["my.App".into()]);
        assert!(terminal("kitty", ""));
        assert!(terminal("com.mitchellh.ghostty", ""));
        assert!(terminal("org.gnome.Console", ""));
        // Started with its own app id.
        assert!(terminal("scratch", ".kitty-wrapped"));
        assert!(terminal("my.app", ""));
        assert!(!terminal("firefox", ".firefox-wrapped"));
        assert!(!terminal("", ""));
    }
}
