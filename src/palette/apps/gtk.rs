//! GTK: named colours in `ariel.css`, imported from the user's `gtk.css`.
//! libadwaita apps know the names; GTK 3 ones need the adw-gtk3 theme. Read
//! when an app starts, so running ones keep their colours.

use super::{Shades, hex, read, remove, write_changed, write_rest};
use crate::palette::scheme::Scheme;
use std::fmt::Write;
use std::path::Path;

const IMPORT: &str = "@import url(\"ariel.css\");";

pub fn write(config: &Path, scheme: Option<&Scheme>) -> Result<(), String> {
    for version in [3, 4] {
        let dir = config.join(format!("gtk-{version}.0"));
        let (colours, user) = (dir.join("ariel.css"), dir.join("gtk.css"));
        let text = read(&user)?;
        match scheme {
            Some(s) => {
                write_changed(&colours, &css(s, version))?;
                write_changed(&user, &with_import(&text))?;
            }
            None => {
                if text.lines().any(is_ours) {
                    write_rest(&user, &without_import(&text))?;
                }
                remove(&colours)?;
            }
        }
    }
    Ok(())
}

fn is_ours(line: &str) -> bool {
    line.trim() == IMPORT
}

/// Our line goes after the other imports, so that it wins over what another
/// shell left there, but the user's own rules win over it.
fn with_import(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().filter(|l| !is_ours(l)).collect();
    let at = lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("@import"))
        .map_or(0, |i| i + 1);
    lines.insert(at, IMPORT);
    lines.join("\n") + "\n"
}

fn without_import(text: &str) -> String {
    text.lines().filter(|l| !is_ours(l)).map(|l| format!("{l}\n")).collect()
}

fn css(s: &Scheme, version: u32) -> String {
    let shades = Shades::of(s);
    let on_accent = s.background;
    let colours = [
        ("accent_color", s.accent),
        ("accent_bg_color", s.accent),
        ("accent_fg_color", on_accent),
        ("destructive_color", s.urgent),
        ("destructive_bg_color", s.urgent),
        ("destructive_fg_color", on_accent),
        ("error_color", s.urgent),
        ("error_bg_color", s.urgent),
        ("error_fg_color", on_accent),
        ("warning_color", s.warning),
        ("warning_bg_color", s.warning),
        ("warning_fg_color", on_accent),
        ("success_color", shades.success),
        ("success_bg_color", shades.success),
        ("success_fg_color", on_accent),
        ("window_bg_color", s.background),
        ("window_fg_color", s.foreground),
        ("view_bg_color", s.base),
        ("view_fg_color", s.foreground),
        ("headerbar_bg_color", shades.raised),
        ("headerbar_fg_color", s.foreground),
        ("headerbar_backdrop_color", s.background),
        ("sidebar_bg_color", shades.raised),
        ("sidebar_fg_color", s.foreground),
        ("sidebar_backdrop_color", s.background),
        ("secondary_sidebar_bg_color", s.background),
        ("secondary_sidebar_fg_color", s.foreground),
        ("secondary_sidebar_backdrop_color", s.background),
        ("card_bg_color", shades.raised),
        ("card_fg_color", s.foreground),
        ("popover_bg_color", shades.raised),
        ("popover_fg_color", s.foreground),
        ("dialog_bg_color", shades.raised),
        ("dialog_fg_color", s.foreground),
        ("thumbnail_bg_color", shades.raised),
        ("thumbnail_fg_color", s.foreground),
        ("overview_bg_color", s.background),
        ("overview_fg_color", s.foreground),
    ];
    let mut css = String::from("/* Made by ariel from the wallpaper; changes here are lost. */\n");
    for (name, colour) in colours {
        let _ = writeln!(css, "@define-color {name} {};", hex(colour));
    }
    // libadwaita's current names for the same.
    if version == 4 {
        css.push_str(":root {\n");
        for (name, colour) in colours {
            let _ = writeln!(css, "  --{}: {};", name.replace('_', "-"), hex(colour));
        }
        css.push_str("}\n");
    }
    css
}

#[cfg(test)]
mod tests {
    use super::super::TestDir;
    use super::*;

    #[test]
    fn import_goes_after_imports_and_before_rules() {
        let theirs = "@import url(\"noctalia.css\");\nwindow { color: red; }\n";
        let ours = with_import(theirs);
        assert_eq!(
            ours,
            "@import url(\"noctalia.css\");\n@import url(\"ariel.css\");\nwindow { color: red; }\n"
        );
        assert_eq!(with_import(&ours), ours);
        assert_eq!(without_import(&ours), theirs);
    }

    #[test]
    fn leaves_nothing_behind() {
        let dir = TestDir::new("gtk");
        let scheme = Scheme::from_pixels(std::iter::empty());
        let own = dir.0.join("gtk-3.0/gtk.css");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "window { color: red; }\n").unwrap();

        write(&dir.0, Some(&scheme)).unwrap();
        assert!(read(&own).unwrap().starts_with(IMPORT));
        assert!(
            read(&dir.0.join("gtk-4.0/ariel.css"))
                .unwrap()
                .contains("--window-bg-color: #")
        );

        write(&dir.0, None).unwrap();
        assert_eq!(read(&own).unwrap(), "window { color: red; }\n");
        assert!(!dir.0.join("gtk-3.0/ariel.css").exists());
        assert!(!dir.0.join("gtk-4.0/gtk.css").exists());
    }
}
