//! Changing single keys of an INI file (qt6ct.conf, kdeglobals) and leaving
//! every other line as it was.

/// Groups are named by their whole header, brackets included, since KDE
/// nests them: `[Colors:Header][Inactive]`.
pub struct Ini(Vec<String>);

impl Ini {
    pub fn parse(text: &str) -> Self {
        Self(text.lines().map(str::to_owned).collect())
    }

    /// The lines of a group, without its header.
    fn group(&self, group: &str) -> Option<std::ops::Range<usize>> {
        let start = self.0.iter().position(|l| l.trim() == group)? + 1;
        let len = self.0[start..].iter().position(|l| l.trim_start().starts_with('['));
        Some(start..len.map_or(self.0.len(), |n| start + n))
    }

    fn line(&self, group: &str, key: &str) -> Option<usize> {
        self.group(group)?
            .find(|&i| self.0[i].split_once('=').is_some_and(|(k, _)| k.trim() == key))
    }

    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        let line = &self.0[self.line(group, key)?];
        line.split_once('=').map(|(_, v)| v.trim())
    }

    pub fn set(&mut self, group: &str, key: &str, value: &str) {
        let new = format!("{key}={value}");
        if let Some(i) = self.line(group, key) {
            self.0[i] = new;
        } else if let Some(lines) = self.group(group) {
            // After the last key, before the blank lines that follow.
            let blank = self.0[lines.clone()].iter().rev().take_while(|l| l.trim().is_empty());
            let at = lines.end - blank.count();
            self.0.insert(at, new);
        } else {
            if self.0.last().is_some_and(|l| !l.trim().is_empty()) {
                self.0.push(String::new());
            }
            self.0.extend([group.to_owned(), new]);
        }
    }

    /// Takes the group out too if nothing is left in it.
    pub fn remove(&mut self, group: &str, key: &str) {
        let Some(i) = self.line(group, key) else { return };
        self.0.remove(i);
        if let Some(lines) = self.group(group)
            && self.0[lines.clone()].iter().all(|l| l.trim().is_empty())
        {
            self.0.drain(lines.start - 1..lines.end);
            // Nor the blank line that set it apart, if it was the last.
            if lines.end > self.0.len() {
                while self.0.last().is_some_and(|l| l.trim().is_empty()) {
                    self.0.pop();
                }
            }
        }
    }

    pub fn text(&self) -> String {
        self.0.iter().map(|l| format!("{l}\n")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# mine\n[A]\nx = 1\n\n[A][B]\nx=2\n";

    #[test]
    fn changes_only_the_key() {
        let mut ini = Ini::parse(TEXT);
        assert_eq!(ini.get("[A]", "x"), Some("1"));
        assert_eq!(ini.get("[A][B]", "x"), Some("2"));
        assert_eq!(ini.get("[A]", "y"), None);
        ini.set("[A][B]", "x", "3");
        ini.set("[A]", "y", "4");
        ini.set("[C]", "z", "5");
        assert_eq!(ini.text(), "# mine\n[A]\nx = 1\ny=4\n\n[A][B]\nx=3\n\n[C]\nz=5\n");
    }

    #[test]
    fn removing_drops_empty_groups() {
        let mut ini = Ini::parse(TEXT);
        ini.remove("[A]", "x");
        ini.remove("[A]", "x");
        assert_eq!(ini.text(), "# mine\n[A][B]\nx=2\n");
    }

    #[test]
    fn starts_from_nothing() {
        let mut ini = Ini::parse("");
        ini.set("[A]", "x", "1");
        assert_eq!(ini.text(), "[A]\nx=1\n");
        ini.remove("[A]", "x");
        assert_eq!(ini.text(), "");
    }
}
