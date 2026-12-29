//! umbriel's `[colors]` in terms of a scheme.

use super::scheme::{Rgb, Scheme};

/// The table as inline TOML. Every key umbriel has, since setting a table
/// replaces it whole.
pub fn table(s: &Scheme) -> String {
    let hex = |[r, g, b]: Rgb, alpha: u8| format!("\"#{r:02x}{g:02x}{b:02x}{alpha:02x}\"");
    let solid = |c| hex(c, 0xff);
    let group = |entries: &[(&str, String)]| {
        let entries: Vec<String> = entries.iter().map(|(k, v)| format!("{k} = {v}")).collect();
        format!("{{ {} }}", entries.join(", "))
    };
    group(&[
        ("background", solid(s.background)),
        ("text_primary", solid(s.foreground)),
        ("text_muted", solid(s.muted)),
        ("accent_primary", solid(s.accent)),
        ("accent_secondary", solid(s.accent2)),
        ("warning", solid(s.warning)),
        ("error", solid(s.urgent)),
        ("insert_hint", hex(s.accent, 0x80)),
        ("backdrop", solid(s.base)),
        ("shadow", hex([0, 0, 0], 0x7f)),
        (
            "border",
            group(&[
                ("focused", solid(s.accent)),
                ("unfocused", solid(s.surface)),
                ("outer", solid(s.base)),
            ]),
        ),
        (
            "overview",
            group(&[
                ("background_tint", hex(s.base, 0x30)),
                ("workspace_background", hex([0, 0, 0], 0x44)),
                ("badge", solid(s.accent)),
            ]),
        ),
        (
            "tab_bar",
            group(&[
                ("background", solid(s.background)),
                ("text", solid(s.muted)),
                ("active", solid(s.accent)),
                ("active_text", solid(s.background)),
                ("active_unfocused", solid(s.surface)),
                ("active_unfocused_text", solid(s.foreground)),
                ("tab_gap", solid(s.base)),
                ("urgent", solid(s.urgent)),
                ("urgent_text", solid(s.background)),
            ]),
        ),
        (
            "title_bar",
            group(&[
                ("background", solid(s.surface)),
                ("background_unfocused", solid(s.background)),
                ("text", solid(s.foreground)),
                ("text_unfocused", solid(s.muted)),
                ("close", solid(s.urgent)),
                ("close_glyph", solid(s.background)),
                ("close_glyph_hover", solid(s.background)),
                ("maximize", solid(s.accent)),
                ("maximize_glyph", solid(s.background)),
                ("maximize_glyph_hover", solid(s.background)),
                ("minimize", solid(s.accent2)),
                ("minimize_glyph", solid(s.background)),
                ("minimize_glyph_hover", solid(s.background)),
            ]),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_one_line_of_toml() {
        let table = table(&Scheme::from_pixels(std::iter::empty()));
        assert!(!table.contains('\n'));
        let parsed: toml::Table = toml::from_str(&format!("colors = {table}")).unwrap();
        let colors = parsed["colors"].as_table().unwrap();
        assert_eq!(colors.len(), 14);
        assert_eq!(colors["border"]["focused"], colors["accent_primary"]);
    }
}
