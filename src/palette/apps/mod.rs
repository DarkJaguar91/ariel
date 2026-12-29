//! The scheme for other apps, through the files their toolkits read: GTK 3
//! and 4 ([`gtk`]), Qt 5 and 6 and KDE's libraries ([`qt`]).
//!
//! Those files belong to the user, so only ariel's own files, lines and keys
//! are touched, and turning this off takes them out again.

mod gtk;
mod ini;
mod qt;

use super::oklch::Oklch;
use super::scheme::{Rgb, Scheme};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

/// The scheme each toolkit should have; `None` for its own colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub gtk: Option<Scheme>,
    pub qt: Option<Scheme>,
}

/// Blocking. One toolkit failing doesn't stop the other.
pub fn write(wanted: &Wanted) -> Result<(), String> {
    let config = base_dir("XDG_CONFIG_HOME", ".config")?;
    let data = base_dir("XDG_DATA_HOME", ".local/share")?;
    let errors: Vec<String> = [
        gtk::write(&config, wanted.gtk.as_ref()),
        qt::write(&config, &data, wanted.qt.as_ref()),
    ]
    .into_iter()
    .filter_map(Result::err)
    .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn base_dir(var: &str, in_home: &str) -> Result<PathBuf, String> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(in_home)))
        .ok_or_else(|| format!("neither ${var} nor $HOME is set"))
}

/// Colours apps need besides the scheme's own.
struct Shades {
    /// Between background and surface: header bars, sidebars, menus.
    raised: Rgb,
    /// Text that can't be used now.
    disabled: Rgb,
    success: Rgb,
}

impl Shades {
    fn of(s: &Scheme) -> Self {
        Self {
            raised: mix(s.background, s.surface, 0.5),
            disabled: mix(s.background, s.foreground, 0.45),
            // As light and strong as the scheme's warning.
            success: Oklch {
                l: 0.80,
                c: 0.12,
                h: 150.0,
            }
            .to_rgb(),
        }
    }
}

fn mix(a: Rgb, b: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * share).round() as u8)
}

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn failed(path: &Path) -> impl Fn(Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

/// A file's text; empty if there is none.
fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        other => other.map_err(failed(path)),
    }
}

/// Write `text` unless it's there already. Whether it wasn't.
fn write_changed(path: &Path, text: &str) -> Result<bool, String> {
    if path.exists() && read(path)? == text {
        return Ok(false);
    }
    replace(path, text)?;
    Ok(true)
}

/// Swap in a new file, so no app reads half of one. A link (dotfiles kept
/// elsewhere) stays a link: the file it points at is replaced.
fn replace(path: &Path, text: &str) -> Result<(), String> {
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let dir = path.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(failed(dir))?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".ariel-new");
    let new = path.with_file_name(name);
    let written = std::fs::write(&new, text)
        .and_then(|()| match std::fs::metadata(path) {
            Ok(old) => std::fs::set_permissions(&new, old.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&new, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&new);
        failed(path)(e)
    })
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(failed(path)(e)),
        _ => Ok(()),
    }
}

/// A shared file after taking ariel's part out: gone if that was all of it.
fn write_rest(path: &Path, text: &str) -> Result<(), String> {
    // A link is the user's, even to an empty file.
    if text.trim().is_empty() && !path.is_symlink() {
        remove(path)
    } else {
        write_changed(path, text).map(drop)
    }
}

/// An empty directory for a test, removed when dropped.
#[cfg(test)]
struct TestDir(PathBuf);

#[cfg(test)]
impl TestDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ariel-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_stay_links() {
        let dir = TestDir::new("link");
        let (real, link) = (dir.0.join("real"), dir.0.join("link"));
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(write_changed(&link, "new").unwrap());
        assert!(link.is_symlink());
        assert_eq!(read(&real).unwrap(), "new");
        assert!(!write_changed(&link, "new").unwrap());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
    }
}
