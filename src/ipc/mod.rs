//! ariel's own command socket, so compositor keybinds can drive the shell:
//! `ariel msg volume-up`. One command per line; the reply is `ok` or
//! `err <message>`. Command names match Noctalia's `noctalia msg …` so
//! keybinds only need the program name swapped.

pub mod server;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;
use crate::control_center::Tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `control-center [tab]`: toggle, or open on / switch to a tab.
    OpenControlCenter(Tab),
    VolumeUp,
    VolumeDown,
    VolumeMute,
    BrightnessUp,
    BrightnessDown,
    ControlCenter,
    MediaToggle,
    MediaNext,
    MediaPrevious,
    Launcher,
    WallpaperNext,
    WallpaperSelector,
    Lock,
}

const COMMANDS: &[(&str, Command)] = &[
    ("volume-up", Command::VolumeUp),
    ("volume-down", Command::VolumeDown),
    ("volume-mute", Command::VolumeMute),
    ("brightness-up", Command::BrightnessUp),
    ("brightness-down", Command::BrightnessDown),
    ("control-center", Command::ControlCenter),
    ("media-toggle", Command::MediaToggle),
    ("media-next", Command::MediaNext),
    ("media-previous", Command::MediaPrevious),
    ("launcher", Command::Launcher),
    ("wallpaper-next", Command::WallpaperNext),
    ("wallpaper-selector", Command::WallpaperSelector),
    ("lock", Command::Lock),
];

impl FromStr for Command {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(tab) = s.strip_prefix("control-center ") {
            return Tab::from_name(tab.trim())
                .map(Command::OpenControlCenter)
                .ok_or_else(|| format!("unknown control center tab {:?}", tab.trim()));
        }
        COMMANDS
            .iter()
            .find(|(name, _)| *name == s)
            .map(|(_, cmd)| *cmd)
            .ok_or_else(|| format!("unknown command {s:?}"))
    }
}

/// `$XDG_RUNTIME_DIR/ariel-$WAYLAND_DISPLAY.sock`, like umbriel's.
pub fn socket_path() -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    PathBuf::from(runtime).join(format!("ariel-{display}.sock"))
}

/// `ariel msg <command>`: send one command to the running shell.
pub fn client(args: &[String]) -> ExitCode {
    if args.is_empty() {
        eprintln!("usage: ariel msg <command>\ncommands:");
        for (name, _) in COMMANDS {
            eprintln!("  {name}");
        }
        eprintln!("  control-center <overview|wifi|bluetooth|sound|performance|battery>");
        return ExitCode::FAILURE;
    };
    match send(&args.join(" ")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel msg: {e}");
            ExitCode::FAILURE
        }
    }
}

fn send(cmd: &str) -> Result<(), String> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).map_err(|e| format!("{}: {e} (is ariel running?)", path.display()))?;
    writeln!(stream, "{cmd}").map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).map_err(|e| e.to_string())?;
    match reply.trim() {
        "ok" => Ok(()),
        other => Err(other.strip_prefix("err ").unwrap_or(other).to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands() {
        assert_eq!("volume-up\n".parse(), Ok(Command::VolumeUp));
        assert_eq!("brightness-down".parse(), Ok(Command::BrightnessDown));
        assert!("volume".parse::<Command>().is_err());
        assert_eq!("control-center battery".parse(), Ok(Command::OpenControlCenter(Tab::Battery)));
        assert!("control-center nope".parse::<Command>().is_err());
    }
}
