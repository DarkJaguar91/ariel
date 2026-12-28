//! Launch counts per app ("frecency"), so apps you open often and recently
//! come first. Stored in `$XDG_STATE_HOME/ariel/launcher.json`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Entry {
    count: u32,
    /// Unix seconds.
    last: u64,
}

#[derive(Debug, Default)]
pub struct History {
    entries: HashMap<String, Entry>,
}

fn path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ariel").join("launcher.json")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl History {
    pub fn load() -> Self {
        let entries = std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { entries }
    }

    pub fn record(&mut self, id: &str) {
        let e = self.entries.entry(id.to_owned()).or_default();
        e.count += 1;
        e.last = now();
        let p = path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(&self.entries)
            && let Err(e) = std::fs::write(&p, json)
        {
            eprintln!("ariel: launcher history: {}: {e}", p.display());
        }
    }

    /// Higher for apps launched often and recently; 0 for never.
    pub fn score(&self, id: &str) -> f64 {
        self.entries
            .get(id)
            .map_or(0.0, |e| weight(now().saturating_sub(e.last)) * f64::from(e.count))
    }
}

/// Recent launches count for more.
fn weight(age_secs: u64) -> f64 {
    const DAY: u64 = 86_400;
    match age_secs {
        a if a < DAY => 4.0,
        a if a < 7 * DAY => 2.0,
        a if a < 30 * DAY => 1.0,
        _ => 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::weight;

    #[test]
    fn recent_counts_more() {
        assert!(weight(60) > weight(3 * 86_400));
        assert!(weight(3 * 86_400) > weight(60 * 86_400));
    }
}
