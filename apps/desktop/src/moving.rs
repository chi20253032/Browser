//! Finds other browsers on this computer and reads their bookmarks and history.
use shizuku_core::migrate::{Moved, chrome_bookmarks};
use std::path::{Path, PathBuf};

pub struct Found {
    pub name: String,
    pub profile: PathBuf,
}

/// Every profile of Chrome and its relatives that has something to bring along.
pub fn browsers() -> Vec<Found> {
    let base = if cfg!(target_os = "linux") { dirs::config_dir() } else if cfg!(windows) { dirs::data_local_dir() } else { dirs::data_dir() };
    let Some(base) = base else { return Vec::new() };
    let known: &[(&str, &str)] = if cfg!(target_os = "linux") {
        &[("Chrome", "google-chrome"), ("Chromium", "chromium"), ("Brave", "BraveSoftware/Brave-Browser"),
          ("Edge", "microsoft-edge"), ("Vivaldi", "vivaldi")]
    } else if cfg!(windows) {
        &[("Chrome", "Google/Chrome/User Data"), ("Chromium", "Chromium/User Data"),
          ("Brave", "BraveSoftware/Brave-Browser/User Data"), ("Edge", "Microsoft/Edge/User Data"), ("Vivaldi", "Vivaldi/User Data")]
    } else {
        &[("Chrome", "Google/Chrome"), ("Chromium", "Chromium"), ("Brave", "BraveSoftware/Brave-Browser"),
          ("Edge", "Microsoft Edge"), ("Vivaldi", "Vivaldi")]
    };
    known.iter().flat_map(|(name, folder)| profiles(name, &base.join(folder))).collect()
}

fn profiles(name: &str, folder: &Path) -> Vec<Found> {
    let mut out: Vec<Found> = std::fs::read_dir(folder).into_iter().flatten().flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            (n == "Default" || n.starts_with("Profile ")) && (e.path().join("Bookmarks").exists() || e.path().join("History").exists())
        })
        .map(|e| Found { name: name.into(), profile: e.path() })
        .collect();
    out.sort_by(|a, b| a.profile.cmp(&b.profile));
    if out.len() > 1 {
        for f in &mut out {
            f.name = format!("{name}（{}）", profile_name(&f.profile));
        }
    }
    out
}

fn profile_name(profile: &Path) -> String {
    let own = || profile.file_name().unwrap_or_default().to_string_lossy().into_owned();
    std::fs::read_to_string(profile.join("Preferences")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["profile"]["name"].as_str().map(str::to_owned))
        .unwrap_or_else(own)
}

pub fn read(profile: &Path) -> Result<Moved, String> {
    let mut moved = Moved::default();
    match std::fs::read_to_string(profile.join("Bookmarks")) {
        Ok(text) => moved.bookmarks = chrome_bookmarks(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("ブックマークを開けません: {e}")),
    }
    if profile.join("History").exists() {
        moved.history = history(profile).map_err(|e| format!("履歴を読み取れません: {e}"))?;
    }
    Ok(moved)
}

/// Chrome keeps its database locked while it runs, so a copy is read.
#[cfg(feature = "history")]
fn history(profile: &Path) -> Result<Vec<shizuku_core::Entry>, Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    for name in ["History", "History-wal", "History-journal"] {
        if profile.join(name).exists() {
            std::fs::copy(profile.join(name), folder.path().join(name))?;
        }
    }
    let db = rusqlite::Connection::open(folder.path().join("History"))?;
    let mut query = db.prepare(
        "SELECT url, title, last_visit_time, visit_count FROM urls WHERE hidden = 0 ORDER BY last_visit_time DESC LIMIT 20000")?;
    let rows = query.query_map([], |r| Ok(shizuku_core::Entry {
        url: r.get(0)?, title: r.get(1)?, time: shizuku_core::migrate::chrome_time(r.get(2)?),
        visits: r.get::<_, i64>(3)?.clamp(0, u32::MAX as i64) as u32, folder: String::new(),
    }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}
#[cfg(not(feature = "history"))]
fn history(_: &Path) -> Result<Vec<shizuku_core::Entry>, Box<dyn std::error::Error>> {
    Err("この版では使えません".into())
}

#[cfg(all(test, feature = "history"))]
mod tests {
    use super::*;

    #[test]
    fn a_running_chrome() {
        let folder = tempfile::tempdir().unwrap();
        let profile = folder.path().join("Default");
        std::fs::create_dir(&profile).unwrap();
        std::fs::write(profile.join("Bookmarks"), r#"{"roots":{"bookmark_bar":{"children":[{"name":"A","url":"https://a.jp/"}]}}}"#).unwrap();
        let db = rusqlite::Connection::open(profile.join("History")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE urls(url, title, last_visit_time INTEGER, visit_count INTEGER, hidden INTEGER);
            INSERT INTO urls VALUES('https://b.jp/','B',13300000000000000,3,0),('https://c.jp/','C',1,1,1);").unwrap();
        // The connection stays open, with the rows still in the write-ahead log.
        let found = profiles("Chrome", folder.path());
        assert_eq!((found.len(), found[0].name.as_str()), (1, "Chrome"));
        let got = read(&found[0].profile).unwrap();
        assert_eq!((got.bookmarks.len(), got.history.len()), (1, 1));
        assert_eq!((got.history[0].time, got.history[0].visits), (1_655_526_400, 3));
    }
}
