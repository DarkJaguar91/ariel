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

        let mut command = sanitize_exec(exec);
        if let Some(dir) = entry.path().filter(|p| !p.is_empty()) {
            command = format!("cd {} && {command}", shell_quote(dir));
        }
        apps.push(App {
            id: entry.id().to_owned(),
            description: if generic.is_empty() { comment } else { generic.clone() },
            search: format!("{generic} {keywords} {binary}"),
            command,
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

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Launch through umbriel, so the app gets its own systemd scope and an
/// activation token (focus on open). Terminal apps run in `terminal`.
pub async fn launch(app: App, terminal: String) -> Result<(), String> {
    let command = if app.terminal {
        format!("{terminal} -e {}", app.command)
    } else {
        app.command
    };
    super::umbriel::request(json!({"cmd": "action", "action": "spawn", "command": command}))
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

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
