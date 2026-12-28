//! Installed applications from `.desktop` files, and launching them.
//!
//! Entries come from `$XDG_DATA_HOME` then `$XDG_DATA_DIRS` (on NixOS: the
//! user and system profiles), first one wins per desktop id, so a user
//! override hides the system entry. Hidden, NoDisplay and other-desktop-only
//! entries are left out.

use freedesktop_desktop_entry as fde;
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// Desktop id, e.g. `firefox` (file name without `.desktop`).
    pub id: String,
    pub name: String,
    /// Generic name or comment, for the second line.
    pub description: String,
    /// Extra words to match against (keywords, generic name, binary).
    pub search: String,
    /// Shell command with field codes removed.
    pub command: String,
    /// Working directory (`Path=`), if the entry sets one.
    pub dir: Option<String>,
    pub terminal: bool,
    pub icon: Option<PathBuf>,
}

/// Scan for applications. Blocking file IO, so it runs off the UI thread.
pub async fn load() -> Vec<App> {
    tokio::task::spawn_blocking(scan).await.unwrap_or_default()
}

fn scan() -> Vec<App> {
    let locales = fde::get_languages_from_env();
    let theme = fde_icon_theme();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let desktops: Vec<&str> = desktop.split(':').filter(|d| !d.is_empty()).collect();

    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for path in fde::Iter::new(fde::default_paths()) {
        let Ok(entry) = fde::DesktopEntry::from_path(&path, Some(&locales)) else {
            continue;
        };
        if !seen.insert(entry.id().to_owned()) {
            continue;
        }
        if entry.type_() != Some("Application") || entry.no_display() || entry.hidden() {
            continue;
        }
        if let Some(only) = entry.only_show_in()
            && !only.iter().any(|d| desktops.contains(d))
        {
            continue;
        }
        if entry
            .not_show_in()
            .is_some_and(|not| not.iter().any(|d| desktops.contains(d)))
        {
            continue;
        }
        let Some(exec) = entry.exec() else { continue };
        let Some(name) = entry.name(&locales).map(|n| n.into_owned()) else {
            continue;
        };

        let generic = entry.generic_name(&locales).map(|g| g.into_owned()).unwrap_or_default();
        let comment = entry.comment(&locales).map(|c| c.into_owned()).unwrap_or_default();
        let keywords = entry.keywords(&locales).unwrap_or_default().join(" ");
        let binary = exec.split_whitespace().next().unwrap_or_default();
        let binary = binary.rsplit('/').next().unwrap_or(binary);

        let command = sanitize_exec(exec);
        let dir = entry.path().filter(|p| !p.is_empty()).map(str::to_owned);
        apps.push(App {
            id: entry.id().to_owned(),
            description: if generic.is_empty() { comment } else { generic.clone() },
            search: format!("{generic} {keywords} {binary}"),
            command,
            dir,
            terminal: entry.terminal(),
            icon: entry.icon().and_then(|i| find_icon(i, theme.as_deref())),
            name,
        });
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn fde_icon_theme() -> Option<String> {
    freedesktop_icons::default_theme_gtk()
}

/// The file for a themed icon name. Blocking.
pub fn icon(name: &str) -> Option<PathBuf> {
    find_icon(name, fde_icon_theme().as_deref())
}

/// The icon of the app with desktop id `id`, else a themed icon of that
/// name. Blocking.
pub fn app_icon(id: &str) -> Option<PathBuf> {
    let file = format!("{id}.desktop");
    fde::default_paths()
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
        .and_then(|p| fde::DesktopEntry::from_path(p, None::<&[&str]>).ok())
        .and_then(|entry| icon(entry.icon()?))
        .or_else(|| icon(id))
}

/// An icon name (themed lookup) or an absolute path.
fn find_icon(icon: &str, theme: Option<&str>) -> Option<PathBuf> {
    if icon.starts_with('/') {
        let p = PathBuf::from(icon);
        return p.exists().then_some(p);
    }
    let lookup = |theme: &str| {
        freedesktop_icons::lookup(icon)
            .with_size(48)
            .with_theme(theme)
            .with_cache()
            .find()
    };
    theme
        .and_then(lookup)
        .or_else(|| lookup("hicolor"))
        .or_else(|| {
            // Plain pixmaps, the old way.
            ["png", "svg", "xpm"]
                .iter()
                .map(|ext| PathBuf::from(format!("/run/current-system/sw/share/pixmaps/{icon}.{ext}")))
                .find(|p| p.exists())
        })
        // iced can't draw XPM.
        .filter(|p| p.extension().is_some_and(|e| e != "xpm"))
}

/// Remove `.desktop` Exec field codes (`%f`, `%U`, …); `%%` is a literal `%`.
pub fn sanitize_exec(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        // `%%` is a literal `%`; any other field code is dropped with its letter.
        if chars.next() == Some('%') {
            out.push('%');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Launch through umbriel, so the app gets its own systemd scope and an
/// activation token (focus on open). Terminal apps run in `terminal`.
pub async fn launch(app: App, terminal: String) -> Result<(), String> {
    let command = shell_command(&app, &terminal);
    super::umbriel::request(json!({"cmd": "action", "action": "spawn", "command": command}))
        .await
        .map(|_| ())
}

/// The `sh -c` line that starts `app`. The `cd` comes first, so a terminal
/// app's terminal starts in the directory too (and `&&` isn't swallowed
/// by `terminal -e`).
fn shell_command(app: &App, terminal: &str) -> String {
    let run = if app.terminal {
        format!("{terminal} -e {}", app.command)
    } else {
        app.command.clone()
    };
    match &app.dir {
        Some(dir) => format!("cd {} && {run}", shell_quote(dir)),
        None => run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let app = |terminal: bool, dir: Option<&str>| App {
            id: "x".into(),
            name: "X".into(),
            description: String::new(),
            search: String::new(),
            command: "htop -d 5".into(),
            dir: dir.map(str::to_owned),
            terminal,
            icon: None,
        };
        assert_eq!(shell_command(&app(false, None), "kitty"), "htop -d 5");
        assert_eq!(shell_command(&app(true, None), "kitty"), "kitty -e htop -d 5");
        assert_eq!(
            shell_command(&app(true, Some("/a b")), "kitty"),
            "cd '/a b' && kitty -e htop -d 5"
        );
    }

    #[test]
    fn strips_field_codes() {
        assert_eq!(sanitize_exec("firefox %u"), "firefox");
        assert_eq!(sanitize_exec("code --new-window %F"), "code --new-window");
        assert_eq!(sanitize_exec("printf 100%% %i"), "printf 100%");
        assert_eq!(sanitize_exec("app %"), "app");
    }

    #[test]
    fn quotes() {
        assert_eq!(shell_quote("/a b"), "'/a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}
