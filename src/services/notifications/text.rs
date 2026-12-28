//! Text apps send, made safe to show: markup out, entities decoded,
//! control characters and length under control.

/// Tags the spec allows in a body, plus line breaks some apps send. Only
/// these are removed, so "a < b" and "<file>" survive.
const TAGS: &[&str] = &["b", "i", "u", "a", "img", "br", "p"];

/// A body as plain text of at most `max` characters.
pub fn plain(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max * 4));
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => {
                if let Some((tag, len)) = tag(rest) {
                    if tag == "br" {
                        out.push('\n');
                    }
                    rest = &rest[len..];
                    continue;
                }
                out.push(c);
            }
            '&' => {
                if let Some((decoded, len)) = entity(rest) {
                    out.push(decoded);
                    rest = &rest[len..];
                    continue;
                }
                out.push(c);
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    limit(out.trim(), max)
}

/// `s` on one line, at most `max` characters.
pub fn one_line(s: &str, max: usize) -> String {
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    limit(&words.join(" "), max)
}

fn limit(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_owned(),
    }
}

/// If `s` starts with a known tag: its name and whole length.
fn tag(s: &str) -> Option<(&'static str, usize)> {
    let end = s.find('>')?;
    let inner = s[1..end].trim_start_matches('/');
    let name = inner.split([' ', '/', '\n', '\t']).next()?;
    let known = TAGS.iter().find(|t| t.eq_ignore_ascii_case(name))?;
    Some((known, end + 1))
}

/// If `s` starts with an entity: its character and length.
fn entity(s: &str) -> Option<(char, usize)> {
    // Longest: "&#x10FFFF;".
    let end = s.char_indices().take(10).find(|(_, c)| *c == ';')?.0;
    let decoded = match &s[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        name => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control())?
        }
    };
    Some((decoded, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_markup() {
        assert_eq!(plain("<b>Hi</b> <a href=\"x\">there</a>", 99), "Hi there");
        assert_eq!(plain("one<br/>two<BR>three", 99), "one\ntwo\nthree");
        assert_eq!(plain("<img src='a' alt='b'/>x", 99), "x");
    }

    #[test]
    fn keeps_plain_text() {
        assert_eq!(plain("a < b && c > d", 99), "a < b && c > d");
        assert_eq!(plain("Vec<u8> in <main.rs>", 99), "Vec<u8> in <main.rs>");
        assert_eq!(plain("unclosed <b", 99), "unclosed <b");
        assert_eq!(plain("héllo\u{7} wörld", 99), "héllo wörld");
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(plain("a &lt;b&gt; &amp;amp; &#39;x&#x27;", 99), "a <b> &amp; 'x'");
        assert_eq!(
            plain("AT&T; R&D &bogus; &#xFFFFFF; &", 99),
            "AT&T; R&D &bogus; &#xFFFFFF; &"
        );
    }

    #[test]
    fn limits() {
        assert_eq!(plain("héllo wörld", 5), "héllo…");
        assert_eq!(one_line("  a\n b\tc ", 99), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc…");
    }
}
