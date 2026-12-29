//! `{name}` placeholders in the config's widget `format` strings.

/// Replace each `{key}` in `template` with its value. Unknown keys are left
/// as written so a typo is visible in the bar. Surrounding whitespace is
/// trimmed, so an empty value at either end leaves no stray gap.
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let value = after
            .find('}')
            .and_then(|end| vars.iter().find(|(k, _)| *k == &after[..end]).map(|(_, v)| (end, v)));
        match value {
            Some((end, v)) => {
                out.push_str(v);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// Pick an icon from `icons` (ordered empty to full) for `percent`.
pub fn level_icon(icons: &[&'static str], percent: f64) -> &'static str {
    let i = (percent.clamp(0.0, 100.0) / 100.0 * (icons.len() - 1) as f64).round() as usize;
    icons[i]
}

/// Undo `%20`-style escapes; `None` if they're malformed.
pub fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill("{icon} {percent}%", &[("icon", "B"), ("percent", "42")]), "B 42%");
        assert_eq!(fill("{a}{a}", &[("a", "x")]), "xx");
    }

    #[test]
    fn keeps_unknown_and_unclosed() {
        assert_eq!(fill("{nope} {a", &[("a", "x")]), "{nope} {a");
        assert_eq!(fill("{{a}}", &[("a", "x")]), "{x}");
    }

    #[test]
    fn trims_empty_ends() {
        assert_eq!(fill("{icon} {name}", &[("icon", "W"), ("name", "")]), "W");
    }

    #[test]
    fn level_icons() {
        let icons = ["0", "1", "2"];
        assert_eq!(level_icon(&icons, 0.0), "0");
        assert_eq!(level_icon(&icons, 49.0), "1");
        assert_eq!(level_icon(&icons, 100.0), "2");
        assert_eq!(level_icon(&icons, 250.0), "2");
    }

    #[test]
    fn percent_decodes() {
        assert_eq!(percent_decode("/a%20b/%C3%A9.png").as_deref(), Some("/a b/é.png"));
        assert_eq!(percent_decode("/bad%2"), None);
    }
}
