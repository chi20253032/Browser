//! Real Chrome extensions, run by Chromium itself.
//!
//! Chromium takes them over a private pipe inside this process. A windowless Chromium has no idea
//! of our tabs, so a small script (chrome.js) in each extension asks us about them.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use shizuku_core::pattern::Pattern;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, PipeReader, PipeWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const SHIM: &str = "shizuku-tabs.js";
const START: &str = "shizuku-start.js";
/// Unpacked size of one extension, against archives made to fill the disk.
const LIMIT: u64 = 512 << 20;

/// Our ends of the pipe. Has to exist before Chromium starts.
pub struct Pipe {
    to: PipeWriter,
    from: PipeReader,
}

impl Pipe {
    /// Also returns the switches that tell Chromium about its ends.
    pub fn open() -> std::io::Result<(Self, Vec<(&'static str, String)>)> {
        let (their_in, to) = std::io::pipe()?;
        let (from, their_out) = std::io::pipe()?;
        #[cfg(unix)]
        let (to, from, switches) = {
            use std::os::fd::{AsRawFd, FromRawFd};
            // SAFETY: plain calls on descriptors this function owns.
            let high = |fd| match unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) } {
                -1 => Err(std::io::Error::last_os_error()),
                fd => Ok(fd),
            };
            // Chromium always reads from 3 and writes to 4, so everything of ours moves up first.
            let (a, b) = (high(their_in.as_raw_fd())?, high(their_out.as_raw_fd())?);
            let (up, down) = (high(to.as_raw_fd())?, high(from.as_raw_fd())?);
            drop((their_in, their_out, to, from));
            // SAFETY: 3 and 4 are free or were among those just closed; the rest is ours.
            unsafe {
                for (fd, place) in [(a, 3), (b, 4)] {
                    if libc::fcntl(place, libc::F_GETFD) != -1 { return Err(std::io::Error::other("descriptor 3 or 4 is in use")) }
                    if libc::dup2(fd, place) < 0 { return Err(std::io::Error::last_os_error()) }
                    libc::fcntl(place, libc::F_SETFD, libc::FD_CLOEXEC);
                    libc::close(fd);
                }
                (PipeWriter::from_raw_fd(up), PipeReader::from_raw_fd(down), vec![("remote-debugging-pipe", String::new())])
            }
        };
        #[cfg(windows)]
        let switches = {
            use std::os::windows::io::IntoRawHandle;
            let (a, b) = (their_in.into_raw_handle() as usize as u32, their_out.into_raw_handle() as usize as u32);
            vec![("remote-debugging-pipe", String::new()), ("remote-debugging-io-pipes", format!("{a},{b}"))]
        };
        Ok((Self { to, from }, switches))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub on: bool,
    pub popup: Option<String>,
    pub options: Option<String>,
    folder: PathBuf,
    pub granted: Vec<String>,
    hosts: Vec<Pattern>,
    pub keys: Vec<(String, String)>,
    /// The word in the address bar that calls the extension.
    pub keyword: Option<String>,
    pub side: Option<String>,
}

impl Installed {
    fn read(folder: PathBuf) -> Option<Self> {
        wake(&folder);
        let note: Value = serde_json::from_slice(&std::fs::read(folder.with_extension("json")).ok()?).ok()?;
        let m = manifest(&folder).ok()?;
        let page = |v: &Value| v.as_str().map(|s| s.trim_start_matches('/').to_owned()).filter(|s| !s.is_empty());
        let (granted, hosts) = (words(&m["permissions"]), words(&m["host_permissions"]));
        Some(Self {
            id: note["id"].as_str().unwrap_or_default().to_owned(),
            name: translated(&folder, &m, m["name"].as_str().unwrap_or("名前なし")),
            on: note["on"] == true,
            popup: page(&m["action"]["default_popup"]),
            options: page(&m["options_ui"]["page"]).or_else(|| page(&m["options_page"])),
            granted,
            keys: m["commands"].as_object().into_iter().flatten().filter_map(|(name, c)| {
                let k = &c["suggested_key"];
                let own = if cfg!(target_os = "macos") { "mac" } else if cfg!(windows) { "windows" } else { "linux" };
                Some((name.clone(), keys(k.as_str().or(k[own].as_str()).or(k["default"].as_str())?)))
            }).collect(),
            keyword: page(&m["omnibox"]["keyword"]),
            side: page(&m["side_panel"]["default_path"]),
            hosts: hosts.iter().filter_map(|h| Pattern::parse(h)).collect(),
            folder,
        })
    }
    fn note(&self) -> std::io::Result<()> {
        std::fs::write(self.folder.with_extension("json"), json!({ "id": self.id, "on": self.on }).to_string())
    }
    pub fn sees(&self, url: &str) -> bool {
        self.may("tabs") || self.hosts.iter().any(|h| h.matches(url))
    }
    pub fn may(&self, what: &str) -> bool {
        self.granted.iter().any(|p| p == what)
    }
    /// Whether it may read this page.
    pub fn reads(&self, url: &str) -> bool {
        self.hosts.iter().any(|h| h.matches(url))
    }
    pub fn url(&self, page: &str) -> String {
        format!("chrome-extension://{}/{page}", self.id)
    }
}

/// An extension that is unpacked but not yet agreed to.
#[derive(Debug)]
pub struct Offer {
    pub name: String,
    pub grants: Vec<String>,
    folder: tempfile::TempDir,
}

/// What an extension asked our script to do.
pub struct Call {
    pub extension: String,
    pub session: String,
    pub text: String,
}

pub struct Chrome {
    dir: PathBuf,
    to: Option<PipeWriter>,
    from: Receiver<Value>,
    last: i64,
    /// Folders Chromium is loading, by command.
    loading: HashMap<i64, PathBuf>,
    /// Loaded without their code at the moment, to be loaded again with it.
    renewing: Vec<PathBuf>,
    /// Background scripts by session.
    workers: HashMap<String, String>,
    pub list: Vec<Installed>,
    /// Entries for the menu of the page, by extension.
    menus: HashMap<String, Vec<Value>>,
    /// The button of an extension, for all tabs (0) or a single one.
    pub faces: HashMap<(String, i64), Face>,
    /// Chromium's own functions know tabs by numbers that only an extension gets to see.
    helper: Option<String>,
    numbers: HashMap<String, i32>,
    asked: Option<(i64, Instant)>,
}

#[derive(Default)]
pub struct Face {
    pub popup: Option<String>,
    pub badge: String,
    /// Shows the side panel when pressed.
    pub side: bool,
}

const HELPER: &str = "shizuku-helper.js";

/// Brings a shortcut into one order.
pub fn keys(text: &str) -> String {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let (last, held) = parts.split_last().unwrap_or((&"", &[]));
    let held = |names: &[&str]| held.iter().any(|k| names.contains(k));
    let mut out = String::new();
    if held(&["Ctrl", "Command"]) { out += "Ctrl+" }
    if held(&["MacCtrl"]) { out += "MacCtrl+" }
    if held(&["Alt", "Option"]) { out += "Alt+" }
    if held(&["Shift"]) { out += "Shift+" }
    out + last
}

impl Chrome {
    pub fn new(dir: PathBuf, pipe: Option<Pipe>) -> Self {
        let mut list: Vec<Installed> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| e.path().is_dir()).filter_map(|e| Installed::read(e.path())).collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let (send, from) = channel();
        let to = pipe.map(|p| {
            std::thread::spawn(move || {
                let mut input = BufReader::new(p.from);
                let mut buffer = Vec::new();
                while input.read_until(0, &mut buffer).is_ok_and(|n| n > 0) {
                    if buffer.last() == Some(&0) { buffer.pop(); }
                    if let Ok(v) = serde_json::from_slice(&buffer) && send.send(v).is_err() { break }
                    buffer.clear();
                }
            });
            p.to
        });
        let mut all = Self { dir, to, from, last: 0, loading: HashMap::new(), renewing: Vec::new(), workers: HashMap::new(), list,
            menus: HashMap::new(), faces: HashMap::new(), helper: None, numbers: HashMap::new(), asked: None };
        all.send("Target.setAutoAttach", json!({
            "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{ "type": "service_worker" }],
        }), None);
        for folder in all.list.iter().filter(|e| e.on).map(|e| e.folder.clone()).collect::<Vec<_>>() {
            // An update of the browser may have brought a newer one.
            let ours = include_str!("chrome.js");
            if std::fs::read_to_string(folder.join(SHIM)).is_ok_and(|t| t == ours) { all.load(folder); continue }
            if let Err(e) = std::fs::write(folder.join(SHIM), ours) { eprintln!("cannot update {}: {e}", folder.display()) }
            all.renew(folder);
        }
        for e in &all.list {
            if let Some(m) = std::fs::read(e.folder.with_extension("menus")).ok().and_then(|t| serde_json::from_slice(&t).ok()) {
                all.menus.insert(e.id.clone(), m);
            }
        }
        if !all.list.is_empty() { all.help() }
        all
    }

    /// Chromium keeps the old background script while the version stays the same, unless the
    /// extension was without one in between.
    fn renew(&mut self, folder: PathBuf) {
        match quiet(&folder) {
            Ok(()) => self.renewing.push(folder.clone()),
            Err(e) => eprintln!("cannot renew {}: {e}", folder.display()),
        }
        self.load(folder);
    }

    /// Starts our own little extension, which looks up the numbers of the tabs.
    fn help(&mut self) {
        if self.helper.is_some() || self.loading.values().any(|f| f.ends_with("chrome-helper")) { return }
        let folder = self.dir.with_file_name("chrome-helper");
        let manifest = json!({ "manifest_version": 3, "name": "Shizuku", "version": "1", "permissions": ["debugger"], "background": { "service_worker": HELPER } });
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(folder.join("manifest.json"), manifest.to_string()))
            .and_then(|()| std::fs::write(folder.join(HELPER), ""));
        match written {
            Ok(()) => self.load(folder),
            Err(e) => eprintln!("cannot write {}: {e}", folder.display()),
        }
    }

    /// The number of a tab for Chromium's functions, once it is known.
    pub fn number(&self, target: &str) -> Option<i32> {
        self.numbers.get(target).copied()
    }
    pub fn look_up(&mut self) {
        let now = Instant::now();
        if self.asked.is_some_and(|(_, at)| now - at < Duration::from_millis(100)) { return }
        let Some(session) = self.helper.clone() else { return };
        let id = self.send("Runtime.evaluate", json!({
            "expression": "chrome.debugger.getTargets().then((all) => all.filter((t) => t.tabId).map((t) => [t.id, t.tabId]))",
            "awaitPromise": true, "returnByValue": true,
        }), Some(&session));
        self.asked = Some((id, now));
    }

    pub fn menu(&self, id: &str) -> &[Value] {
        self.menus.get(id).map_or(&[], Vec::as_slice)
    }
    pub fn set_menu(&mut self, id: &str, items: Vec<Value>) {
        let Some(e) = self.get(id) else { return };
        // Extensions make their menu once, when they are installed.
        if let Err(e) = std::fs::write(e.folder.with_extension("menus"), Value::from(items.clone()).to_string()) { eprintln!("cannot save a menu: {e}") }
        self.menus.insert(id.to_owned(), items);
    }

    /// What the button of an extension shows on a tab.
    pub fn face<T>(&self, id: &str, tab: i64, get: impl Fn(&Face) -> Option<T>) -> Option<T> {
        [tab, 0].iter().find_map(|t| self.faces.get(&(id.to_owned(), *t)).and_then(&get))
    }

    pub fn works(&self) -> bool {
        self.to.is_some()
    }

    fn send(&mut self, method: &str, params: Value, session: Option<&str>) -> i64 {
        self.last += 1;
        let mut m = json!({ "id": self.last, "method": method, "params": params });
        if let Some(s) = session { m["sessionId"] = s.into() }
        let line = m.to_string() + "\0";
        if let Some(to) = &mut self.to && let Err(e) = to.write_all(line.as_bytes()) {
            eprintln!("cannot reach Chromium's extensions: {e}");
            self.to = None;
        }
        self.last
    }

    fn load(&mut self, folder: PathBuf) {
        let id = self.send("Extensions.loadUnpacked", json!({ "path": folder.to_string_lossy() }), None);
        self.loading.insert(id, folder);
    }

    /// Whether Chromium still works on extensions that were asked for.
    pub fn busy(&self) -> bool {
        self.works() && !self.loading.is_empty()
    }

    /// Handles what Chromium sent; returns calls for the app and messages for the user.
    pub fn poll(&mut self) -> (Vec<Call>, Vec<String>) {
        let (mut calls, mut messages) = (Vec::new(), Vec::new());
        while let Ok(m) = self.from.try_recv() {
            let p = &m["params"];
            match m["method"].as_str() {
                Some("Target.attachedToTarget") => {
                    let session = p["sessionId"].as_str().unwrap_or_default().to_owned();
                    let url = p["targetInfo"]["url"].as_str().unwrap_or_default();
                    // Workers of ordinary sites only have to be let go.
                    if let Some(id) = url.strip_prefix("chrome-extension://").and_then(|u| u.split('/').next()) {
                        if url.ends_with(HELPER) && self.get(id).is_none() { self.helper = Some(session.clone()) }
                        self.workers.insert(session.clone(), id.to_owned());
                        self.send("Runtime.enable", json!({}), Some(&session));
                        self.send("Runtime.addBinding", json!({ "name": "__shizukuSend" }), Some(&session));
                    }
                    self.send("Runtime.runIfWaitingForDebugger", json!({}), Some(&session));
                    if !self.workers.contains_key(&session) {
                        self.send("Target.detachFromTarget", json!({ "sessionId": session }), None);
                    }
                }
                Some("Target.detachedFromTarget") => {
                    let session = p["sessionId"].as_str().unwrap_or_default();
                    self.workers.remove(session);
                    if self.helper.as_deref() == Some(session) { self.helper = None }
                }
                Some("Runtime.bindingCalled") => {
                    let session = m["sessionId"].as_str().unwrap_or_default().to_owned();
                    if let Some(extension) = self.workers.get(&session).cloned() {
                        calls.push(Call { extension, session, text: p["payload"].as_str().unwrap_or_default().to_owned() });
                    }
                }
                None if self.asked.is_some_and(|(id, _)| m["id"] == id) => {
                    self.asked = None;
                    self.numbers = m["result"]["result"]["value"].as_array().into_iter().flatten()
                        .filter_map(|t| Some((t[0].as_str()?.to_owned(), t[1].as_i64()? as i32))).collect();
                }
                None => if let Some(folder) = m["id"].as_i64().and_then(|i| self.loading.remove(&i)) {
                    // Another load of the same folder may still need the file as it is.
                    if !self.loading.values().any(|f| *f == folder) { wake(&folder) }
                    if let Some(i) = self.renewing.iter().position(|f| *f == folder) {
                        self.renewing.remove(i);
                        self.load(folder);
                        continue;
                    }
                    let Some(e) = self.list.iter_mut().find(|e| e.folder == folder) else { continue };
                    if let Some(id) = m["result"]["id"].as_str() {
                        e.id = id.to_owned();
                    } else {
                        e.on = false;
                        let why = m["error"]["message"].as_str().unwrap_or("理由不明");
                        messages.push(format!("「{}」を開始できません: {why}", e.name));
                    }
                    if let Err(problem) = e.note() { messages.push(format!("保存できませんでした: {problem}")) }
                },
                _ => {}
            }
        }
        (calls, messages)
    }

    /// Runs a function of our script in the background of an extension.
    pub fn tell(&mut self, session: &str, code: &str) {
        self.send("Runtime.evaluate", json!({ "expression": code }), Some(session));
    }
    pub fn sessions(&self) -> Vec<(String, String)> {
        self.workers.iter().map(|(s, e)| (s.clone(), e.clone())).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.list.iter().find(|e| e.id == id)
    }

    pub fn accept(&mut self, offer: Offer) -> Result<(), String> {
        let m = manifest(offer.folder.path())?;
        let id = match m["key"].as_str() {
            Some(k) => id_of(&unbase64(k).ok_or("keyが正しくありません")?),
            None => id_of(offer.name.as_bytes()),
        };
        let folder = self.dir.join(&id);
        // A newer version takes the place of the old one, which keeps what the extension stored.
        self.list.retain(|e| e.folder != folder);
        let known = folder.exists();
        if known { std::fs::remove_dir_all(&folder).map_err(|e| format!("古い版を消せません: {e}"))? }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        copy(offer.folder.path(), &folder).map_err(|e| format!("保存できません: {e}"))?;
        std::fs::write(folder.with_extension("json"), json!({ "id": id, "on": true }).to_string()).map_err(|e| e.to_string())?;
        // Until Chromium answers, a folder without a key goes by our own id for it.
        self.list.push(Installed::read(folder.clone()).ok_or("読み込めません")?);
        if known { self.renew(folder) } else { self.load(folder) }
        self.help();
        Ok(())
    }

    pub fn set_on(&mut self, id: &str, on: bool) {
        let Some(e) = self.list.iter_mut().find(|e| e.id == id) else { return };
        e.on = on;
        let folder = e.folder.clone();
        if let Err(e) = e.note() { eprintln!("cannot save: {e}") }
        if on {
            wake(&folder);
            self.load(folder);
        } else if let Err(e) = quiet(&folder) {
            eprintln!("cannot turn off {}: {e}", folder.display());
        } else {
            self.load(folder);
        }
    }

    pub fn remove(&mut self, id: &str) {
        let Some(i) = self.list.iter().position(|e| e.id == id) else { return };
        let e = self.list.remove(i);
        self.send("Extensions.uninstall", json!({ "id": id }), None);
        self.menus.remove(id);
        self.faces.retain(|(e, _), _| e != id);
        let _ = std::fs::remove_file(e.folder.with_extension("menus"));
        let _ = std::fs::remove_file(e.folder.with_extension("manifest"));
        let _ = std::fs::remove_file(e.folder.with_extension("json"));
        let _ = std::fs::remove_dir_all(&e.folder);
    }
}

/// Chromium cannot switch an extension off for us, and removing it would delete what it stored.
/// So it gets to load the extension once more without anything that runs.
fn quiet(folder: &Path) -> std::io::Result<()> {
    let (real, kept) = (folder.join("manifest.json"), folder.with_extension("manifest"));
    if !kept.exists() { std::fs::copy(&real, &kept)?; }
    let m: Value = serde_json::from_slice(&std::fs::read(&kept)?)?;
    let empty: serde_json::Map<_, _> = ["manifest_version", "name", "version", "key", "default_locale"].iter()
        .filter_map(|k| Some(((*k).to_owned(), m.get(k)?.clone()))).collect();
    std::fs::write(real, Value::from(empty).to_string())
}

/// Puts back what `quiet` changed.
fn wake(folder: &Path) {
    let kept = folder.with_extension("manifest");
    if kept.exists() && let Err(e) = std::fs::rename(&kept, folder.join("manifest.json")) {
        eprintln!("cannot restore {}: {e}", folder.display());
    }
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

fn manifest(folder: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(folder.join("manifest.json")).map_err(|_| "manifest.jsonがありません")?;
    // Chrome allows comment lines here.
    let text: String = text.trim_start_matches('\u{feff}').lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    serde_json::from_str(&text).map_err(|e| format!("manifest.jsonを読めません: {e}"))
}

/// Looks up names such as `__MSG_appName__`.
fn translated(folder: &Path, m: &Value, name: &str) -> String {
    let Some(key) = name.strip_prefix("__MSG_").and_then(|n| n.strip_suffix("__")) else { return name.to_owned() };
    ["ja", m["default_locale"].as_str().unwrap_or("en"), "en"].iter()
        .filter(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .find_map(|l| {
            let all: Value = serde_json::from_slice(&std::fs::read(folder.join("_locales").join(l).join("messages.json")).ok()?).ok()?;
            let found = all.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?;
            found.1["message"].as_str().map(str::to_owned)
        })
        .unwrap_or_else(|| key.to_owned())
}

/// The 32 letters Chrome names an extension by.
fn id_of(key: &[u8]) -> String {
    Sha256::digest(key)[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect()
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|x| *x == c)?;
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 { n -= 8; out.push((bits >> n) as u8); }
    }
    Some(out)
}
fn base64(data: &[u8]) -> String {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3).flat_map(|c| {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        (0..4).map(move |i| if i <= c.len() { table[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
    }).collect()
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        // Links could lead out of the folder.
        let kind = e.file_type()?;
        if kind.is_dir() { copy(&e.path(), &to.join(e.file_name()))? }
        else if kind.is_file() { std::fs::copy(e.path(), to.join(e.file_name()))?; }
    }
    Ok(())
}

/// Address of a package in the Chrome Web Store.
pub fn store_url(id: &str) -> String {
    format!("https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx3&prodversion={}.0.0.0&x=id%3D{id}%26installsource%3Dondemand%26uc",
            cef::sys::CHROME_VERSION_MAJOR)
}

/// The extension a page of the Chrome Web Store is about.
pub fn store_id(url: &str) -> Option<&str> {
    let path = url.strip_prefix("https://chromewebstore.google.com/detail/")?;
    path.split(['?', '#']).next()?.split('/').find(|p| p.len() == 32 && p.bytes().all(|b| b.is_ascii_lowercase()))
}

/// Opens a folder or a .crx/.zip file.
pub fn offer(path: &Path) -> Result<Offer, String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    if path.is_dir() {
        copy(path, folder.path()).map_err(|e| e.to_string())?;
        return prepare(folder, None);
    }
    unpack(&std::fs::read(path).map_err(|e| format!("開けません: {e}"))?, None)
}

/// Unpacks a package. `wanted` is the extension it has to be, for downloads.
pub fn unpack(data: &[u8], wanted: Option<&str>) -> Result<Offer, String> {
    let (zip, key) = if data.starts_with(b"Cr24") { let (z, k) = signed(data)?; (z, Some(k)) } else { (data, None) };
    if wanted.is_some() && wanted != key.as_ref().map(|k| id_of(k)).as_deref() {
        return Err("届いたものが頼んだ拡張機能ではありません".into());
    }
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| format!("壊れています: {e}"))?;
    let mut left = LIMIT;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("壊れています: {e}"))?;
        let Some(name) = file.enclosed_name() else { return Err("壊れています: 不正なパス".into()) };
        // Chrome's own notes about the package; it refuses folders that carry them.
        if name.components().next() == Some(Component::Normal("_metadata".as_ref())) || file.is_symlink() { continue }
        let to = folder.path().join(name);
        let made = if file.is_dir() { std::fs::create_dir_all(&to) } else {
            to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| {
                let n = std::io::copy(&mut (&mut file).take(left + 1), &mut std::fs::File::create(&to)?)?;
                left = left.checked_sub(n).ok_or_else(|| std::io::Error::other("大きすぎます"))?;
                Ok(())
            })
        };
        made.map_err(|e| format!("展開できません: {e}"))?;
    }
    prepare(folder, key)
}

/// Checks the signature of a .crx (version 3) and returns the archive and the key of its author.
fn signed(data: &[u8]) -> Result<(&[u8], Vec<u8>), String> {
    use rsa::pkcs1v15::{Signature, VerifyingKey};
    use rsa::pkcs8::DecodePublicKey;
    use rsa::signature::Verifier;
    let bad = || "署名を確認できません".to_owned();
    let number = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if number(4) != Some(3) { return Err("古い形式のファイルです".into()) }
    let end = 12usize.checked_add(number(8).ok_or_else(bad)?).ok_or_else(bad)?;
    let (header, zip) = (data.get(12..end).ok_or_else(bad)?, &data[end..]);
    let header = fields(header).ok_or_else(bad)?;
    let signed = header.iter().find(|f| f.0 == 10000).ok_or_else(bad)?.1;
    let id = fields(signed).ok_or_else(bad)?.iter().find(|f| f.0 == 1).ok_or_else(bad)?.1;
    let mut message = b"CRX3 SignedData\0".to_vec();
    message.extend((signed.len() as u32).to_le_bytes());
    message.extend(signed);
    message.extend(zip);
    for (_, proof) in header.iter().filter(|f| f.0 == 2) {
        let proof = fields(proof).ok_or_else(bad)?;
        let part = |n| proof.iter().find(|f| f.0 == n).map(|f| f.1);
        let (Some(key), Some(signature)) = (part(1), part(2)) else { continue };
        // The Web Store signs too; the author's key is the one that gives the id.
        if &Sha256::digest(key)[..16] != id { continue }
        let public = rsa::PublicKey::from_public_key_der(key).map_err(|_| bad())?;
        let signature = Signature::try_from(signature).map_err(|_| bad())?;
        VerifyingKey::<Sha256>::new(public).verify(&message, &signature).map_err(|_| bad())?;
        return Ok((zip, key.to_vec()));
    }
    Err(bad())
}

/// The byte fields of a protocol buffer message.
fn fields(mut data: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    fn number(data: &mut &[u8]) -> Option<u64> {
        let mut n = 0u64;
        for i in 0..10 {
            let (first, rest) = data.split_first()?;
            *data = rest;
            n |= ((first & 127) as u64) << (7 * i).min(63);
            if first & 128 == 0 { return Some(n) }
        }
        None
    }
    let mut out = Vec::new();
    while !data.is_empty() {
        let tag = number(&mut data)?;
        if tag & 7 != 2 { return None }
        let length = usize::try_from(number(&mut data)?).ok()?;
        let (value, rest) = data.split_at_checked(length)?;
        out.push((tag >> 3, value));
        data = rest;
    }
    Some(out)
}

/// Puts our script in front of the extension's own background script.
fn prepare(folder: tempfile::TempDir, key: Option<Vec<u8>>) -> Result<Offer, String> {
    let dir = folder.path();
    let _ = std::fs::remove_dir_all(dir.join("_metadata"));
    let mut m = manifest(dir)?;
    if m["manifest_version"] != 3 {
        return Err("古い方式（Manifest V2）の拡張機能です。いまのChromeと同じく動きません".into());
    }
    if let Some(k) = key { m["key"] = base64(&k).into() }
    if let Some(worker) = m["background"]["service_worker"].as_str().map(str::to_owned) {
        let path = Value::from(format!("/{}", worker.trim_start_matches('/')));
        let start = if m["background"]["type"] == "module" {
            format!("import '/{SHIM}';\nimport {path};\n")
        } else {
            format!("importScripts('/{SHIM}');\nimportScripts({path});\n")
        };
        std::fs::write(dir.join(START), start).map_err(|e| e.to_string())?;
        m["background"]["service_worker"] = START.into();
    }
    std::fs::write(dir.join(SHIM), include_str!("chrome.js")).and_then(|_| pages(dir)).map_err(|e| e.to_string())?;
    let mut grants = grants(&m);
    // Chromium gives out the page in front only at its own buttons, so these get all pages. The user is told.
    let mut hosts = words(&m["host_permissions"]);
    if words(&m["permissions"]).iter().any(|p| p == "activeTab") && !hosts.iter().any(|h| h == "<all_urls>") {
        hosts.push("<all_urls>".into());
        m["host_permissions"] = hosts.into();
        if !grants.iter().any(|g| g == ALL_SITES) {
            grants.insert(0, format!("{ALL_SITES}（Chromeでは押したときだけですが、このブラウザでは常に許可されます）"));
        }
    }
    std::fs::write(dir.join("manifest.json"), m.to_string()).map_err(|e| e.to_string())?;
    Ok(Offer { name: translated(dir, &m, m["name"].as_str().unwrap_or("名前なし")), grants, folder })
}

/// Makes every page of the extension load our script first.
fn pages(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let path = e?.path();
        if path.is_dir() {
            pages(&path)?;
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")) {
            let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
            let at = start_of(&text);
            std::fs::write(&path, format!("{}<script src=\"/{SHIM}\"></script>{}", &text[..at], &text[at..]))?;
        }
    }
    Ok(())
}

/// Where the first script of a page may go: in its head, and never before the doctype.
fn start_of(page: &str) -> usize {
    let lower = page.to_ascii_lowercase();
    ["<head", "<html", "<!doctype"].iter().find_map(|tag| {
        lower.match_indices(tag).map(|(i, _)| i + tag.len())
            .find(|i| lower[*i..].starts_with(|c: char| c == '>' || c.is_whitespace()))
            .and_then(|i| Some(i + lower[i..].find('>')? + 1))
    }).unwrap_or(0)
}

const ALL_SITES: &str = "すべてのサイトの内容の読み取りと変更";

fn grants(m: &Value) -> Vec<String> {
    let mut sites = words(&m["host_permissions"]);
    for s in m["content_scripts"].as_array().into_iter().flatten() { sites.extend(words(&s["matches"])) }
    sites.sort();
    sites.dedup();
    let mut out = Vec::new();
    if sites.iter().any(|s| s == "<all_urls>" || s.contains("://*/")) {
        out.push(ALL_SITES.into());
    } else if !sites.is_empty() {
        let more = if sites.len() > 3 { format!(" ほか{}件", sites.len() - 3) } else { String::new() };
        out.push(format!("サイトの読み取りと変更: {}{more}", sites[..sites.len().min(3)].join("、")));
    }
    let known = [
        ("tabs", "開いているページの把握"), ("history", "閲覧履歴の読み取りと変更"), ("bookmarks", "ブックマークの読み取りと変更"),
        ("cookies", "Cookieの読み取りと変更"), ("downloads", "ダウンロードの管理"), ("clipboardRead", "コピーした内容の読み取り"),
        ("nativeMessaging", "このコンピューターのほかのアプリとの通信"), ("proxy", "通信経路の変更"), ("debugger", "ページのデバッガーの使用"),
        ("webRequest", "通信の監視"), ("declarativeNetRequest", "通信のブロック"), ("geolocation", "位置情報"),
        ("management", "ほかの拡張機能の管理"), ("privacy", "プライバシー設定の変更"), ("desktopCapture", "画面の撮影"),
        ("tabCapture", "タブの録画"), ("identity", "ほかのサービスへのログイン"),
    ];
    let asked = words(&m["permissions"]);
    out.extend(known.iter().filter(|(k, _)| asked.iter().any(|a| a == k)).map(|(_, t)| (*t).to_owned()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs8::EncodePublicKey;
    use rsa::signature::{SignatureEncoding, Signer};

    fn field(n: u64, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for mut v in [n << 3 | 2, data.len() as u64] {
            while v > 127 { out.push(v as u8 | 128); v >>= 7 }
            out.push(v as u8);
        }
        out.extend(data);
        out
    }

    fn package(manifest: &str, path: &str) -> (Vec<u8>, String) {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in [("manifest.json", manifest), (path, "1"), ("_metadata/x", "")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let mut seed = rsa::rand_core::UnwrapErr(getrandom::SysRng);
        let secret = rsa::PrivateKey::new(&mut seed, 1024).unwrap();
        let key = secret.to_public_key().to_public_key_der().unwrap().into_vec();
        let signed = field(1, &Sha256::digest(&key)[..16]);
        let mut message = b"CRX3 SignedData\0".to_vec();
        message.extend((signed.len() as u32).to_le_bytes());
        message.extend(&signed);
        message.extend(&zip);
        let signature = rsa::pkcs1v15::SigningKey::<Sha256>::new(secret).sign(&message).to_vec();
        let mut header = field(2, &[field(1, &key), field(2, &signature)].concat());
        header.extend(field(10000, &signed));
        let mut out = b"Cr24\x03\0\0\0".to_vec();
        out.extend((header.len() as u32).to_le_bytes());
        out.extend(header);
        out.extend(zip);
        (out, id_of(&key))
    }

    #[test]
    fn active_tab_is_told() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("manifest.json"), r#"{"manifest_version":3,"name":"a","version":"1","permissions":["activeTab"]}"#).unwrap();
        let o = offer(dir.path()).unwrap();
        assert!(o.grants[0].starts_with(ALL_SITES));
        assert_eq!(words(&manifest(o.folder.path()).unwrap()["host_permissions"]), ["<all_urls>"]);
        assert_eq!(keys("Shift+Command+Y"), "Ctrl+Shift+Y");
    }

    #[test]
    fn packages_must_be_signed_by_their_author() {
        let text = r#"{"manifest_version":3,"name":"a","background":{"service_worker":"b.js"},"permissions":["tabs"]}"#;
        let (mut data, id) = package(text, "b.js");
        let offer = unpack(&data, Some(&id)).unwrap();
        let m = manifest(offer.folder.path()).unwrap();
        assert_eq!(id_of(&unbase64(m["key"].as_str().unwrap()).unwrap()), id);
        assert_eq!(m["background"]["service_worker"], START);
        assert!(!offer.folder.path().join("_metadata").exists());
        assert!(unpack(&data, Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).is_err());
        let last = data.len() - 30;
        data[last] ^= 1;
        assert!(unpack(&data, None).is_err());
        assert!(unpack(&package(text, "../../evil").0, None).is_err());
        assert!(unpack(&package(r#"{"manifest_version":2,"name":"a"}"#, "b.js").0, None).is_err());
    }

    #[test]
    fn our_script_comes_first() {
        assert_eq!(start_of("<!DOCTYPE html><html><HEAD lang=a>x"), 34);
        assert_eq!(start_of("<!doctype html><header>x"), 15);
        assert_eq!(start_of("<p>x"), 0);
    }

    #[test]
    fn reads_store_addresses() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert_eq!(store_id(&format!("https://chromewebstore.google.com/detail/ublock/{id}?hl=ja")), Some(id));
        assert_eq!(store_id(&format!("https://example.com/detail/{id}")), None);
    }
}
