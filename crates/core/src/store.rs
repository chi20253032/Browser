use crate::SearchEngine;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

const HISTORY_LIMIT: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub visits: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub engine: SearchEngine,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    settings: Settings,
    history: Vec<Entry>,
    bookmarks: Vec<Entry>,
    tabs: Vec<SavedTab>,
    active: usize,
}

/// One JSON file. Private tabs never reach it: callers simply do not record them.
pub struct Store {
    path: PathBuf,
    data: Data,
    dirty: bool,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn storable(url: &str) -> bool {
    ["http://", "https://", "file://"].iter().any(|s| url.to_ascii_lowercase().starts_with(s))
}

impl Store {
    /// A damaged file is kept aside as `.broken` instead of being overwritten.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let _ = fs::rename(&path, path.with_extension("broken"));
                Data::default()
            }),
            Err(_) => Data::default(),
        };
        Self { path, data, dirty: false }
    }

    /// Writes to a temporary file first, so a crash cannot truncate the data.
    pub fn save(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec(&self.data)?)?;
        fs::rename(&temp, &self.path)?;
        self.dirty = false;
        Ok(())
    }

    pub fn settings(&self) -> &Settings {
        &self.data.settings
    }
    pub fn set_settings(&mut self, settings: Settings) {
        self.data.settings = settings;
        self.dirty = true;
    }

    /// Oldest first.
    pub fn history(&self) -> &[Entry] {
        &self.data.history
    }
    pub fn visit(&mut self, url: &str, title: &str) {
        if !storable(url) {
            return;
        }
        let mut visits = 1;
        if let Some(i) = self.data.history.iter().position(|e| e.url == url) {
            visits += self.data.history.remove(i).visits;
        }
        self.data.history.push(Entry { url: url.into(), title: title.into(), time: now(), visits });
        let extra = self.data.history.len().saturating_sub(HISTORY_LIMIT);
        self.data.history.drain(..extra);
        self.dirty = true;
    }
    /// Updates the title without counting another visit.
    pub fn retitle(&mut self, url: &str, title: &str) {
        if let Some(e) = self.data.history.iter_mut().rev().find(|e| e.url == url) {
            e.title = title.into();
            self.dirty = true;
        }
    }
    pub fn clear_history(&mut self) {
        self.data.history.clear();
        self.dirty = true;
    }

    pub fn bookmarks(&self) -> &[Entry] {
        &self.data.bookmarks
    }
    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.data.bookmarks.iter().any(|e| e.url == url)
    }
    /// Returns whether the page is bookmarked afterwards.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str) -> bool {
        self.dirty = true;
        if let Some(i) = self.data.bookmarks.iter().position(|e| e.url == url) {
            self.data.bookmarks.remove(i);
            return false;
        }
        if !storable(url) {
            return false;
        }
        self.data.bookmarks.push(Entry { url: url.into(), title: title.into(), time: now(), visits: 0 });
        true
    }

    /// Bookmarks first, then the most visited and most recent pages.
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<Entry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let hit = |e: &&Entry| e.url.to_lowercase().contains(&q) || e.title.to_lowercase().contains(&q);
        let mut out: Vec<Entry> = self.data.bookmarks.iter().filter(hit).cloned().collect();
        let mut rest: Vec<&Entry> = self.data.history.iter().filter(hit).collect();
        rest.sort_by_key(|e| std::cmp::Reverse((e.visits, e.time)));
        for e in rest {
            if !out.iter().any(|o| o.url == e.url) {
                out.push(e.clone());
            }
        }
        out.truncate(limit);
        out
    }

    pub fn tabs(&self) -> (&[SavedTab], usize) {
        (&self.data.tabs, self.data.active)
    }
    pub fn set_tabs(&mut self, tabs: Vec<SavedTab>, active: usize) {
        if tabs != self.data.tabs || active != self.data.active {
            self.data.tabs = tabs;
            self.data.active = active;
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("shizuku-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("data.json")
    }

    #[test]
    fn round_trip() {
        let path = temp("round");
        let mut s = Store::open(&path);
        s.visit("https://a.example/", "A");
        s.visit("https://b.example/", "B");
        s.visit("https://a.example/", "A2");
        s.visit("data:text/html,x", "no");
        assert!(s.toggle_bookmark("https://b.example/", "B"));
        s.set_tabs(vec![SavedTab { url: "https://a.example/".into(), title: "A".into() }], 0);
        s.save().unwrap();

        let s = Store::open(&path);
        assert_eq!(s.history().len(), 2);
        assert_eq!((s.history()[1].title.as_str(), s.history()[1].visits), ("A2", 2));
        assert_eq!(s.suggest("EXAMPLE", 9)[0].title, "B");
        assert_eq!(s.tabs().0.len(), 1);
    }

    #[test]
    fn damaged_file_is_kept() {
        let path = temp("broken");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{oops").unwrap();
        assert!(Store::open(&path).history().is_empty());
        assert_eq!(fs::read_to_string(path.with_extension("broken")).unwrap(), "{oops");
    }
}
