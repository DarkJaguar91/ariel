//! How well an app matches what was typed.
//!
//! Every typed word has to match somewhere, and where it matches decides
//! the score: the start of the name beats the middle, the name beats
//! keywords. Letters scattered through a long description don't count
//! ("fire" used to find Easy Effects that way).

use nucleo_matcher::chars::normalize;

/// An app's texts, prepared once per list.
pub struct Target {
    name: String,
    /// First letters of the name's words: "gc" for Google Chrome.
    initials: String,
    /// Generic name, keywords and binary.
    words: Vec<String>,
}

/// Lowercase, without accents.
fn fold(s: &str) -> String {
    s.chars().map(normalize).flat_map(char::to_lowercase).collect()
}

fn split(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

impl Target {
    pub fn new(name: &str, search: &str) -> Self {
        let name = fold(name.trim());
        Self {
            initials: split(&name).filter_map(|w| w.chars().next()).collect(),
            words: split(&fold(search)).map(str::to_owned).collect(),
            name,
        }
    }

    /// 0–100, or `None` if some word of `query` isn't in there.
    pub fn score(&self, query: &str) -> Option<f64> {
        let query = fold(query.trim());
        if query.is_empty() {
            return Some(0.0);
        }
        // The query as a whole first, so "text editor" finds that name.
        if let Some(whole) = self.name_score(&query)
            && whole >= 55.0
        {
            return Some(whole);
        }
        let mut total = 0.0;
        let mut words = 0;
        for word in split(&query) {
            total += self.word_score(word)?;
            words += 1;
        }
        (words > 0).then(|| total / f64::from(words))
    }

    fn word_score(&self, word: &str) -> Option<f64> {
        let name = self.name_score(word);
        // A keyword counts from its start, and needs more than one letter.
        let other = (word.chars().count() > 1 && self.words.iter().any(|w| w.starts_with(word))).then_some(45.0);
        name.into_iter().chain(other).reduce(f64::max)
    }

    fn name_score(&self, q: &str) -> Option<f64> {
        let letters = q.chars().count();
        if self.name == q {
            return Some(100.0);
        }
        if self.name.starts_with(q) {
            return Some(90.0);
        }
        // At a word's start, spaces in the query included.
        let at_word = |i: usize| !self.name[..i].ends_with(|c: char| c.is_alphanumeric());
        if self.name.match_indices(q).any(|(i, _)| at_word(i)) {
            return Some(75.0);
        }
        if letters >= 2 && self.initials.starts_with(q) {
            return Some(65.0);
        }
        if letters >= 2 && self.name.contains(q) {
            return Some(55.0);
        }
        if letters >= 3 && split(&self.name).any(|w| abbreviates(q, w)) {
            return Some(35.0);
        }
        // Shorter words are too often a letter apart: fire, file, five.
        if letters >= 5 && split(&self.name).any(|w| typo(q, w)) {
            return Some(30.0);
        }
        None
    }
}

/// `q` is `word` with letters left out ("frfx" for "firefox"): same first
/// letter, and at least half of the stretch it spans.
fn abbreviates(q: &str, word: &str) -> bool {
    let (mut rest, mut last) = (q.chars().peekable(), 0);
    if word.chars().next() != rest.peek().copied() {
        return false;
    }
    for (i, c) in word.chars().enumerate() {
        if rest.peek() == Some(&c) {
            rest.next();
            last = i + 1;
        }
    }
    rest.peek().is_none() && last <= q.chars().count() * 2
}

/// `q` is the start of `word` with one mistake: a letter wrong, missing,
/// extra, or two swapped. The first letter has to be right.
fn typo(q: &str, word: &str) -> bool {
    let (q, w): (Vec<char>, Vec<char>) = (q.chars().collect(), word.chars().collect());
    if q[0] != w[0] {
        return false;
    }
    let same = q.iter().zip(&w).take_while(|(a, b)| a == b).count();
    let (q, w) = (&q[same..], &w[same..]);
    let starts = |w: &[char], q: &[char]| w.starts_with(q);
    match (q, w) {
        // All of the word was typed, and one letter more.
        ([_], []) => true,
        ([], _) | (_, []) => false,
        ([_, q1 @ ..], [_, w1 @ ..]) => {
            starts(w1, q1)
                || starts(w1, q)
                || starts(w, q1)
                || (!q1.is_empty() && !w1.is_empty() && q[0] == w1[0] && q1[0] == w[0] && starts(&w1[1..], &q1[1..]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Vec<(&'static str, Target)> {
        [
            (
                "Easy Effects",
                "Equalizer Limiter Compressor Reverberation filters easyeffects",
            ),
            ("Firefox", "Web Browser Internet WWW Browser Web Explorer firefox"),
            ("Files", "File Manager folder manager explore disk nautilus"),
            ("Google Chrome", "Web Browser google-chrome-stable"),
            ("kitty", "Terminal emulator shell prompt command commandline kitty"),
            ("Visual Studio Code", "Text Editor vscode code"),
            ("LibreOffice Calc", "Spreadsheet Accounting Stats libreoffice"),
            ("Pokémon Démo", "game"),
        ]
        .map(|(n, s)| (n, Target::new(n, s)))
        .into()
    }

    fn find(query: &str) -> Vec<&'static str> {
        let mut found: Vec<(f64, &str)> = apps().iter().filter_map(|(n, t)| Some((t.score(query)?, *n))).collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn fire_finds_only_firefox() {
        assert_eq!(find("fire"), ["Firefox"]);
        assert_eq!(find("f"), ["Firefox", "Files"]);
    }

    #[test]
    fn ranks_by_where_it_matches() {
        assert_eq!(find("code"), ["Visual Studio Code"]);
        assert_eq!(find("browser"), ["Firefox", "Google Chrome"]);
        // In a name before in keywords.
        assert_eq!(find("file"), ["Files"]);
        assert_eq!(find("term"), ["kitty"]);
        assert_eq!(find("office"), ["LibreOffice Calc"]);
    }

    #[test]
    fn several_words() {
        assert_eq!(find("studio visual"), ["Visual Studio Code"]);
        assert_eq!(find("google browser"), ["Google Chrome"]);
        assert_eq!(find("visual studio"), ["Visual Studio Code"]);
        assert!(find("google nope").is_empty());
    }

    #[test]
    fn initials_and_abbreviations() {
        assert_eq!(find("vsc"), ["Visual Studio Code"]);
        assert_eq!(find("gc"), ["Google Chrome"]);
        assert_eq!(find("frfx"), ["Firefox"]);
    }

    #[test]
    fn small_typos() {
        for q in ["fierfox", "firfox", "firefix", "fireffox", "firefoxx", "fierf"] {
            assert_eq!(find(q), ["Firefox"], "{q}");
        }
        assert!(find("xirefox").is_empty());
        assert!(find("fzrqfox").is_empty());
    }

    #[test]
    fn case_and_accents() {
        assert_eq!(find("POKEMON"), ["Pokémon Démo"]);
        assert_eq!(find("démo"), ["Pokémon Démo"]);
    }

    #[test]
    fn punctuation_only() {
        assert!(find("-").is_empty() || find("-") == ["Google Chrome"]);
        assert!(find("???").is_empty());
    }
}
