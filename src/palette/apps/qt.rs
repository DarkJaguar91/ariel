//! Qt: a palette for qt5ct/qt6ct (used when `QT_QPA_PLATFORMTHEME` names
//! one), and a KDE colour scheme, since apps with KDE's libraries take most
//! of their colours from `kdeglobals` instead.

use super::ini::Ini;
use super::{Shades, hex, mix, read, remove, replace, write_changed, write_rest};
use crate::palette::scheme::{Rgb, Scheme};
use std::path::Path;

const APPEARANCE: &str = "[Appearance]";
/// The KDE scheme's id, which is its file's name.
const NAME: &str = "ariel";

pub fn write(config: &Path, data: &Path, scheme: Option<&Scheme>) -> Result<(), String> {
    for tool in ["qt5ct", "qt6ct"] {
        qtct(&config.join(tool), tool, scheme)?;
    }
    kde(config, data, scheme)
}

fn qtct(dir: &Path, tool: &str, scheme: Option<&Scheme>) -> Result<(), String> {
    let colours = dir.join("colors").join("ariel.conf");
    let settings = dir.join(format!("{tool}.conf"));
    let mut ini = Ini::parse(&read(&settings)?);
    // Quoted: Qt splits a bare value at commas.
    let ours = format!("\"{}\"", colours.display());
    // qt6ct drops the quotes when it saves.
    let chosen = ini
        .get(APPEARANCE, "color_scheme_path")
        .is_some_and(|p| p.trim_matches('"') == ours.trim_matches('"'));
    match scheme {
        Some(s) => {
            let new = write_changed(&colours, &qtct_palette(s))?;
            let active = chosen && ini.get(APPEARANCE, "custom_palette") == Some("true");
            if !active {
                ini.set(APPEARANCE, "color_scheme_path", &ours);
                ini.set(APPEARANCE, "custom_palette", "true");
            }
            // Running apps watch this directory, not the one with the
            // colours, so replacing the settings is what recolours them.
            if new || !active {
                replace(&settings, &ini.text())?;
            }
        }
        None => {
            if chosen {
                ini.remove(APPEARANCE, "color_scheme_path");
                ini.remove(APPEARANCE, "custom_palette");
                write_rest(&settings, &ini.text())?;
            }
            remove(&colours)?;
        }
    }
    Ok(())
}

/// In the order of `QPalette::ColorRole`.
fn qtct_palette(s: &Scheme) -> String {
    let shades = Shades::of(s);
    let roles = |text: Rgb, highlight: Rgb, on_highlight: Rgb| {
        [
            text,                               // window text
            shades.raised,                      // button; Fusion's panels are a lighter one
            mix(s.surface, s.foreground, 0.25), // light
            mix(s.surface, s.foreground, 0.12), // midlight
            s.base,                             // dark
            shades.raised,                      // mid
            text,                               // text
            s.foreground,                       // bright text
            text,                               // button text
            s.base,                             // base
            s.background,                       // window
            [0, 0, 0],                          // shadow
            highlight,                          // highlight
            on_highlight,                       // highlighted text
            s.accent,                           // link
            s.accent2,                          // visited link
            s.background,                       // alternate base
            s.background,                       // no role
            shades.raised,                      // tooltip base
            s.foreground,                       // tooltip text
            s.muted,                            // placeholder text
            highlight,                          // accent
        ]
        .map(hex)
        .join(", ")
    };
    let normal = roles(s.foreground, s.accent, s.background);
    let disabled = roles(shades.disabled, s.surface, shades.disabled);
    format!("[ColorScheme]\nactive_colors={normal}\ninactive_colors={normal}\ndisabled_colors={disabled}\n")
}

/// The scheme as a file, for apps that let you pick one, and in
/// `kdeglobals`, where the libraries look first.
fn kde(config: &Path, data: &Path, scheme: Option<&Scheme>) -> Result<(), String> {
    let file = data.join("color-schemes").join(format!("{NAME}.colors"));
    let globals = config.join("kdeglobals");
    let mut ini = Ini::parse(&read(&globals)?);
    // Chooses the scheme in apps that would pick Breeze by themselves.
    let choice = ("[UiSettings]", "ColorScheme");
    match scheme {
        Some(s) => {
            let mut alone = Ini::parse("");
            alone.set("[General]", "Name", NAME);
            for (group, key, value) in kde_scheme(s) {
                alone.set(&group, key, &value);
                ini.set(&group, key, &value);
            }
            ini.set(choice.0, choice.1, NAME);
            write_changed(&file, &alone.text())?;
            write_changed(&globals, &ini.text())?;
        }
        None => {
            if ini.get("[General]", "ColorScheme") == Some(NAME) {
                // Only the names matter here.
                for (group, key, _) in kde_scheme(&Scheme::from_pixels(std::iter::empty())) {
                    ini.remove(&group, key);
                }
                if ini.get(choice.0, choice.1) == Some(NAME) {
                    ini.remove(choice.0, choice.1);
                }
                write_rest(&globals, &ini.text())?;
            }
            remove(&file)?;
        }
    }
    Ok(())
}

fn kde_scheme(s: &Scheme) -> Vec<(String, &'static str, String)> {
    let shades = Shades::of(s);
    let csv = |[r, g, b]: Rgb| format!("{r},{g},{b}");
    let mut entries = vec![("[General]".to_owned(), "ColorScheme", NAME.to_owned())];
    // Group, its background, and every other row's.
    let groups = [
        ("[Colors:Window]", s.background, shades.raised),
        ("[Colors:View]", s.base, s.background),
        ("[Colors:Button]", s.surface, shades.raised),
        ("[Colors:Header]", shades.raised, s.background),
        ("[Colors:Header][Inactive]", s.background, shades.raised),
        ("[Colors:Tooltip]", shades.raised, s.background),
        ("[Colors:Complementary]", s.base, s.background),
        ("[Colors:Selection]", s.accent, s.accent),
    ];
    for (group, background, alternate) in groups {
        let selection = background == s.accent;
        // On the accent everything is the one dark colour.
        let on = |colour| if selection { s.background } else { colour };
        let colours = [
            ("BackgroundNormal", background),
            ("BackgroundAlternate", alternate),
            ("DecorationFocus", s.accent),
            ("DecorationHover", s.accent),
            ("ForegroundNormal", on(s.foreground)),
            ("ForegroundInactive", on(s.muted)),
            ("ForegroundActive", on(s.accent)),
            ("ForegroundLink", on(s.accent)),
            ("ForegroundVisited", on(s.accent2)),
            ("ForegroundNegative", on(s.urgent)),
            ("ForegroundNeutral", on(s.warning)),
            ("ForegroundPositive", on(shades.success)),
        ];
        entries.extend(colours.map(|(key, c)| (group.to_owned(), key, csv(c))));
    }
    let title_bars = [
        ("activeBackground", shades.raised),
        ("activeForeground", s.foreground),
        ("inactiveBackground", s.background),
        ("inactiveForeground", s.muted),
    ];
    entries.extend(title_bars.map(|(key, c)| ("[WM]".to_owned(), key, csv(c))));
    entries
}

#[cfg(test)]
mod tests {
    use super::super::TestDir;
    use super::*;

    #[test]
    fn palette_has_every_role() {
        let text = qtct_palette(&Scheme::from_pixels(std::iter::empty()));
        for line in text.lines().skip(1) {
            assert_eq!(line.split(", ").count(), 22, "{line}");
        }
    }

    #[test]
    fn leaves_the_users_settings() {
        let dir = TestDir::new("qt");
        let (config, data) = (dir.0.join("config"), dir.0.join("data"));
        let (qt, kde) = (config.join("qt6ct/qt6ct.conf"), config.join("kdeglobals"));
        let (own_qt, own_kde) = ("[Appearance]\nstyle=Breeze\n", "[General]\nfont=Inter\n");
        std::fs::create_dir_all(qt.parent().unwrap()).unwrap();
        std::fs::write(&qt, own_qt).unwrap();
        std::fs::write(&kde, own_kde).unwrap();

        let scheme = Scheme::from_pixels(std::iter::empty());
        write(&config, &data, Some(&scheme)).unwrap();
        let text = read(&qt).unwrap();
        assert!(text.contains("style=Breeze\n") && text.contains("custom_palette=true\n"));
        assert!(read(&kde).unwrap().contains("font=Inter\nColorScheme=ariel\n"));
        assert!(data.join("color-schemes/ariel.colors").exists());

        write(&config, &data, None).unwrap();
        assert_eq!(read(&qt).unwrap(), own_qt);
        assert_eq!(read(&kde).unwrap(), own_kde);
        assert!(!config.join("qt5ct/qt5ct.conf").exists());
        assert!(!data.join("color-schemes/ariel.colors").exists());
    }

    #[test]
    fn another_choice_is_kept_when_off() {
        let dir = TestDir::new("qt-other");
        let kde = dir.0.join("kdeglobals");
        let own = "[General]\nColorScheme=BreezeDark\n\n[Colors:Window]\nBackgroundNormal=1,2,3\n";
        std::fs::write(&kde, own).unwrap();
        write(&dir.0, &dir.0, None).unwrap();
        assert_eq!(read(&kde).unwrap(), own);
    }
}
