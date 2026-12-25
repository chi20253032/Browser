use crate::SearchEngine;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, hash::{BuildHasher, Hasher}, io, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const HISTORY_LIMIT: usize = 20_000;
const DOWNLOAD_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub visits: u32,
    /// Bookmarks only: folder names from the top, separated by "/".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDownload {
    pub path: String,
    pub time: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Look {
    #[default]
    Glass,
    /// Material 3 Expressive.
    Expressive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Bright {
    /// As the rest of the system.
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub engine: SearchEngine,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    pub look: Look,
    /// Desktop only: phones have a switch of their own.
    pub bright: Bright,
    /// Index into `theme::HUES`.
    pub colour: usize,
    /// Desktop only: a folder that a cloud drive keeps the same on every computer.
    pub sync_folder: String,
    /// Ads, trackers and the empty boxes they leave behind.
    pub shield: Shields,
    /// Sites the user has turned the shield off for.
    pub trusted: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shields {
    Off,
    #[default]
    On,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Removed {
    url: String,
    time: u64,
}

/// What devices exchange. Removals travel too, or a deleted bookmark would come back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Shared {
    history: Vec<Entry>,
    bookmarks: Vec<Entry>,
    removed: Vec<Removed>,
    /// Everything visited up to then was cleared.
    cleared: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    settings: Settings,
    #[serde(flatten)]
    shared: Shared,
    tabs: Vec<SavedTab>,
    active: usize,
    downloads: Vec<SavedDownload>,
    /// Names this device's file in the sync folder.
    device: String,
}

/// One JSON file. Private tabs never reach it: callers simply do not record them.
pub struct Store {
    path: PathBuf,
    data: Data,
    dirty: bool,
    /// Files of other devices that were already merged.
    seen: HashMap<PathBuf, SystemTime>,
    /// What this device last wrote for the others.
    sent: Option<Shared>,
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
        Self { path, data, dirty: false, seen: HashMap::new(), sent: None }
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
        &self.data.shared.history
    }
    pub fn visit(&mut self, url: &str, title: &str) {
        if !storable(url) {
            return;
        }
        let mut visits = 1;
        if let Some(i) = self.data.shared.history.iter().position(|e| e.url == url) {
            visits += self.data.shared.history.remove(i).visits;
        }
        self.data.shared.history.push(Entry {
            url: url.into(), title: title.into(), time: now().max(self.data.shared.cleared + 1), visits,
            folder: String::new(),
        });
        let extra = self.data.shared.history.len().saturating_sub(HISTORY_LIMIT);
        self.data.shared.history.drain(..extra);
        self.dirty = true;
    }
    /// Updates the title without counting another visit.
    pub fn retitle(&mut self, url: &str, title: &str) {
        if let Some(e) = self.data.shared.history.iter_mut().rev().find(|e| e.url == url) {
            e.title = title.into();
            self.dirty = true;
        }
    }
    pub fn clear_history(&mut self) {
        let latest = self.data.shared.history.iter().map(|e| e.time).max().unwrap_or(0);
        self.data.shared.cleared = now().max(latest);
        self.data.shared.history.clear();
        self.dirty = true;
    }

    pub fn bookmarks(&self) -> &[Entry] {
        &self.data.shared.bookmarks
    }
    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.data.shared.bookmarks.iter().any(|e| e.url == url)
    }
    /// Returns whether the page is bookmarked afterwards.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str) -> bool {
        self.dirty = true;
        if let Some(i) = self.data.shared.bookmarks.iter().position(|e| e.url == url) {
            let old = self.data.shared.bookmarks.remove(i);
            self.data.shared.removed.push(Removed { url: old.url, time: now().max(old.time) });
            return false;
        }
        if !storable(url) {
            return false;
        }
        let shared = &mut self.data.shared;
        let after = shared.removed.iter().find(|r| r.url == url).map_or(0, |r| r.time + 1);
        shared.removed.retain(|r| r.url != url);
        shared.bookmarks.push(Entry { url: url.into(), title: title.into(), time: now().max(after), visits: 0, folder: String::new() });
        true
    }

    /// Adds a bookmark, or changes the one of this address.
    pub fn put_bookmark(&mut self, url: &str, title: &str, folder: &str) -> bool {
        if !self.is_bookmarked(url) && !self.toggle_bookmark(url, title) { return false }
        for e in self.data.shared.bookmarks.iter_mut().filter(|e| e.url == url) {
            if e.title != title || e.folder != folder { e.time = now().max(e.time + 1) }
            (e.title, e.folder) = (title.into(), folder.into());
        }
        self.dirty = true;
        true
    }

    /// Takes single pages out of the history.
    pub fn forget(&mut self, matches: impl Fn(&Entry) -> bool) {
        self.data.shared.history.retain(|e| !matches(e));
        self.dirty = true;
    }

    /// Bookmarks first, then the most visited and most recent pages.
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<Entry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let hit = |e: &&Entry| e.url.to_lowercase().contains(&q) || e.title.to_lowercase().contains(&q);
        let mut out: Vec<Entry> = self.data.shared.bookmarks.iter().filter(hit).cloned().collect();
        let mut rest: Vec<&Entry> = self.data.shared.history.iter().filter(hit).collect();
        rest.sort_by_key(|e| std::cmp::Reverse((e.visits, e.time)));
        for e in rest {
            if !out.iter().any(|o| o.url == e.url) {
                out.push(e.clone());
            }
        }
        out.truncate(limit);
        out
    }

    /// Oldest first.
    pub fn downloads(&self) -> &[SavedDownload] {
        &self.data.downloads
    }
    pub fn add_download(&mut self, path: &str) {
        self.data.downloads.push(SavedDownload { path: path.into(), time: now() });
        let extra = self.data.downloads.len().saturating_sub(DOWNLOAD_LIMIT);
        self.data.downloads.drain(..extra);
        self.dirty = true;
    }
    pub fn clear_downloads(&mut self) {
        self.data.downloads.clear();
        self.dirty = true;
    }

    /// Bookmarks and history as text, for another device.
    pub fn export(&self) -> String {
        serde_json::to_string(&self.data.shared).unwrap_or_default()
    }
    /// Adds what another device exported. Returns whether anything changed.
    pub fn import(&mut self, text: &str) -> Result<bool, String> {
        let other: Shared = serde_json::from_str(text).map_err(|e| format!("同期データを読み取れません: {e}"))?;
        let merged = merge(&self.data.shared, &other);
        let changed = merged != self.data.shared;
        self.data.shared = merged;
        self.dirty |= changed;
        Ok(changed)
    }

    /// Takes over bookmarks and history from another browser; what is already here stays.
    /// Returns how many of each are new.
    pub fn adopt(&mut self, moved: crate::migrate::Moved) -> (usize, usize) {
        let before = (self.data.shared.bookmarks.len(), self.data.shared.history.len());
        // The user asks for these now, so an earlier removal or clearing does not count against them.
        self.data.shared.removed.retain(|r| !moved.bookmarks.iter().any(|b| b.url == r.url));
        let known: std::collections::HashSet<&str> = self.data.shared.bookmarks.iter().map(|b| b.url.as_str()).collect();
        let bookmarks = moved.bookmarks.into_iter().filter(|b| !known.contains(b.url.as_str())).collect();
        let other = Shared { bookmarks, history: moved.history, ..Default::default() };
        self.data.shared = merge(&self.data.shared, &other);
        self.dirty = true;
        (self.data.shared.bookmarks.len() - before.0, self.data.shared.history.len().saturating_sub(before.1))
    }

    /// Each device writes only its own file, so a cloud drive never sees two writers.
    pub fn sync(&mut self, folder: &Path) -> Result<bool, String> {
        const PREFIX: &str = "shizuku-sync-";
        if self.data.device.is_empty() {
            let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
            self.data.device = format!("{random:016x}");
            self.dirty = true;
        }
        let own = folder.join(format!("{PREFIX}{}.json", self.data.device));
        let mut changed = false;
        for f in fs::read_dir(folder).map_err(|e| format!("同期フォルダーを開けません: {e}"))?.flatten() {
            let path = f.path();
            let name = f.file_name().to_string_lossy().into_owned();
            let Ok(time) = f.metadata().and_then(|m| m.modified()) else { continue };
            if path == own || !name.starts_with(PREFIX) || !name.ends_with(".json") || self.seen.get(&path) == Some(&time) {
                continue;
            }
            // A file that is still arriving is tried again when it changes.
            if let Ok(text) = fs::read_to_string(&path) {
                changed |= self.import(&text).unwrap_or(false);
                self.seen.insert(path, time);
            }
        }
        if self.sent.as_ref() != Some(&self.data.shared) || !own.exists() {
            let temp = own.with_extension("tmp");
            fs::write(&temp, self.export())
                .and_then(|()| fs::rename(&temp, &own))
                .map_err(|e| format!("同期フォルダーに書き込めません: {e}"))?;
            self.sent = Some(self.data.shared.clone());
        }
        Ok(changed)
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

/// The newer side wins for each address, so the order of merging does not matter.
fn merge(a: &Shared, b: &Shared) -> Shared {
    fn newest(entries: impl Iterator<Item = Entry>) -> HashMap<String, Entry> {
        let mut out: HashMap<String, Entry> = HashMap::new();
        for e in entries.filter(|e| storable(&e.url)) {
            match out.get_mut(&e.url) {
                Some(old) => {
                    let visits = old.visits.max(e.visits);
                    if (e.time, &e.title) > (old.time, &old.title) {
                        *old = e;
                    }
                    old.visits = visits;
                }
                None => { out.insert(e.url.clone(), e); }
            }
        }
        out
    }
    fn sorted(map: HashMap<String, Entry>) -> Vec<Entry> {
        let mut out: Vec<Entry> = map.into_values().collect();
        out.sort_by(|a, b| (a.time, &a.url).cmp(&(b.time, &b.url)));
        out
    }
    let cleared = a.cleared.max(b.cleared);
    let mut history = sorted(newest(a.history.iter().chain(&b.history).filter(|e| e.time > cleared).cloned()));
    history.drain(..history.len().saturating_sub(HISTORY_LIMIT));

    let mut removed: HashMap<&str, u64> = HashMap::new();
    for r in a.removed.iter().chain(&b.removed) {
        let t = removed.entry(&r.url).or_default();
        *t = r.time.max(*t);
    }
    let mut bookmarks = newest(a.bookmarks.iter().chain(&b.bookmarks).cloned());
    bookmarks.retain(|url, e| removed.get(url.as_str()).is_none_or(|t| e.time > *t));
    let mut removed: Vec<Removed> = removed.into_iter()
        .filter(|(url, _)| !bookmarks.contains_key(*url))
        .map(|(url, time)| Removed { url: url.into(), time })
        .collect();
    removed.sort_by(|a, b| (a.time, &a.url).cmp(&(b.time, &b.url)));
    Shared { history, bookmarks: sorted(bookmarks), removed, cleared }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_can_be_changed_in_place() {
        let mut s = Store::open(std::env::temp_dir().join(format!("shizuku-none-{}.json", std::process::id())));
        assert!(s.put_bookmark("https://a.jp/", "A", "") && s.put_bookmark("https://a.jp/", "B", "x/y"));
        assert_eq!(s.bookmarks().len(), 1);
        assert_eq!((s.bookmarks()[0].title.as_str(), s.bookmarks()[0].folder.as_str()), ("B", "x/y"));
        assert!(!s.put_bookmark("javascript:1", "", ""));
        s.visit("https://a.jp/", "A");
        s.forget(|h| h.url.starts_with("https://a"));
        assert!(s.history().is_empty());
    }

    #[test]
    fn devices_agree() {
        let dir = temp("sync").parent().unwrap().to_owned();
        let shared = dir.join("cloud");
        fs::create_dir_all(&shared).unwrap();
        let mut a = Store::open(dir.join("a.json"));
        let mut b = Store::open(dir.join("b.json"));
        a.toggle_bookmark("https://a.jp/", "A");
        a.visit("https://a.jp/", "A");
        b.toggle_bookmark("https://b.jp/", "B");
        a.sync(&shared).unwrap();
        assert!(b.sync(&shared).unwrap());
        assert!(a.sync(&shared).unwrap());
        assert!(!b.sync(&shared).unwrap());
        assert_eq!((a.bookmarks(), a.history()), (b.bookmarks(), b.history()));
        assert_eq!(a.bookmarks().len(), 2);
        // A removal reaches the other side, and adding it again wins over the removal.
        b.toggle_bookmark("https://a.jp/", "A");
        b.clear_history();
        a.import(&b.export()).unwrap();
        assert!(!a.is_bookmarked("https://a.jp/") && a.history().is_empty());
        a.toggle_bookmark("https://a.jp/", "A");
        b.import(&a.export()).unwrap();
        assert!(b.is_bookmarked("https://a.jp/"));
        assert!(a.import("{oops").is_err());
    }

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
