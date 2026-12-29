//! What's been copied, newest first. In memory only, on purpose: copied
//! text is often private, so it never reaches the disk.

use crate::services::clipboard::{Content, uris};
use crate::services::thumbnail::Pixels;
use chrono::{DateTime, Local};
use iced::widget::image;

/// All entries together hold at most this much; the oldest go first.
const MAX_BYTES: usize = 48 << 20;
/// Searching looks at this much of each entry.
const SEARCHED: usize = 20_000;

pub struct Entry {
    pub id: u64,
    pub content: Content,
    pub at: DateTime<Local>,
    /// Images, once it's made.
    pub thumbnail: Option<image::Handle>,
}

impl Entry {
    /// Whether every word of `query` (lowercase) is in it.
    fn matches(&self, words: &[String]) -> bool {
        let text = match &self.content {
            Content::Text(s) | Content::Files(s) => {
                let end = s.char_indices().nth(SEARCHED).map_or(s.len(), |(i, _)| i);
                s[..end].to_lowercase()
            }
            Content::Image { mime, .. } => (*mime).to_owned(),
        };
        words.iter().all(|w| text.contains(w))
    }

    /// First line of the row: the text, or what else it is.
    pub fn title(&self) -> String {
        match &self.content {
            Content::Text(s) => preview(s),
            Content::Files(s) => {
                let names: Vec<String> = uris(s).take(5).map(file_name).collect();
                preview(&names.join(", "))
            }
            Content::Image { size: (w, h), .. } => format!("Image {w}×{h}"),
        }
    }

    /// Second line: when, and how much.
    pub fn detail(&self) -> String {
        let much = match &self.content {
            Content::Text(s) => match (s.trim().lines().count(), s.trim().chars().count()) {
                (0 | 1, 1) => "1 character".to_owned(),
                (0 | 1, chars) => format!("{chars} characters"),
                (lines, _) => format!("{lines} lines"),
            },
            Content::Files(s) => match uris(s).count() {
                1 => "1 file".to_owned(),
                n => format!("{n} files"),
            },
            Content::Image { data, .. } => match data.len() >> 10 {
                kb if kb >= 1024 => format!("{:.1} MB", kb as f32 / 1024.0),
                kb => format!("{} KB", kb.max(1)),
            },
        };
        let today = self.at.date_naive() == Local::now().date_naive();
        let format = if today { "%H:%M" } else { "%b %-d %H:%M" };
        format!("{} · {much}", self.at.format(format))
    }
}

/// The start of `s` on one line.
fn preview(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.trim_start().chars().take(400).enumerate() {
        if i >= 200 {
            out.push('…');
            break;
        }
        match c {
            // Indentation and line breaks become one space.
            c if c.is_whitespace() || c.is_control() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// `file:///a/some%20file` → `some file`.
fn file_name(uri: &str) -> String {
    let name = uri.trim_end_matches('/').rsplit('/').next().unwrap_or(uri);
    crate::format::percent_decode(name).unwrap_or_else(|| name.to_owned())
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    last_id: u64,
}

impl History {
    /// Add `content` at the front. The same thing copied again moves there.
    pub fn add(&mut self, content: Content, max: usize) -> u64 {
        if let Some(i) = self.entries.iter().position(|e| e.content == content) {
            let id = self.entries[i].id;
            self.touch(id);
            return id;
        }
        self.last_id += 1;
        self.entries.insert(
            0,
            Entry {
                id: self.last_id,
                content,
                at: Local::now(),
                thumbnail: None,
            },
        );
        self.limit(max);
        self.last_id
    }

    /// Move an entry to the front, as just copied.
    pub fn touch(&mut self, id: u64) {
        if let Some(i) = self.entries.iter().position(|e| e.id == id) {
            self.entries[..=i].rotate_right(1);
            self.entries[0].at = Local::now();
        }
    }

    /// Drop the oldest beyond `max` entries or [`MAX_BYTES`].
    pub fn limit(&mut self, max: usize) {
        let mut bytes = 0;
        let keep = self
            .entries
            .iter()
            .take(max)
            .take_while(|e| {
                bytes += e.content.len();
                bytes <= MAX_BYTES
            })
            .count();
        self.entries.truncate(keep);
    }

    pub fn set_thumbnail(&mut self, id: u64, pixels: Pixels) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.thumbnail = Some(image::Handle::from_rgba(pixels.width, pixels.height, pixels.data));
        }
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Ids of entries with every word of `query`, newest first.
    pub fn search(&self, query: &str) -> Vec<u64> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries
            .iter()
            .filter(|e| e.matches(&words))
            .map(|e| e.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Content {
        Content::Text(s.into())
    }

    fn titles(h: &History) -> Vec<String> {
        h.entries.iter().map(Entry::title).collect()
    }

    #[test]
    fn newest_first_without_repeats() {
        let mut h = History::default();
        let a = h.add(text("a"), 9);
        h.add(text("b"), 9);
        assert_eq!(h.add(text("a"), 9), a);
        assert_eq!(titles(&h), ["a", "b"]);
        h.add(text("c"), 2);
        assert_eq!(titles(&h), ["c", "a"]);
        h.touch(a);
        assert_eq!(titles(&h), ["a", "c"]);
        h.remove(a);
        assert_eq!(titles(&h), ["c"]);
    }

    #[test]
    fn limits_bytes() {
        let mut h = History::default();
        for i in 0..4u8 {
            let content = Content::Image {
                mime: "image/png",
                data: vec![i; 16 << 20].into(),
                size: (1, 1),
            };
            h.add(content, 99);
        }
        assert_eq!(h.entries.len(), 3);
    }

    #[test]
    fn searches() {
        let mut h = History::default();
        let a = h.add(text("Hello big World"), 9);
        let b = h.add(text("hello"), 9);
        assert_eq!(h.search(" "), [b, a]);
        assert_eq!(h.search("wor HEL"), [a]);
        assert!(h.search("nope").is_empty());
    }

    #[test]
    fn describes() {
        let mut h = History::default();
        let title = |h: &History, id| h.get(id).unwrap().title();
        let id = h.add(text("\n  fn main() {\n\t\tx();\n}\n"), 9);
        assert_eq!(title(&h, id), "fn main() { x(); } ");
        assert!(h.get(id).unwrap().detail().ends_with("3 lines"));
        let id = h.add(text(&"é".repeat(500)), 9);
        assert_eq!(title(&h, id).chars().count(), 201);
        let id = h.add(Content::Files("file:///a/my%20file.txt\r\nfile:///dir/\r\n".into()), 9);
        assert_eq!(title(&h, id), "my file.txt, dir");
        assert!(h.get(id).unwrap().detail().ends_with("2 files"));
    }
}
