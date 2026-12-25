//! Shizuku's own extensions: one JSON file each, the same on every system.
//!
//! The apps ask `script` for the code to put into every page, and hand what that code sends back
//! to `message`. Extensions run only in ordinary tabs; blocking also covers private ones.
use crate::pattern::{Blocker, Pattern};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io, path::{Path, PathBuf}};

const LIMIT: u64 = 4 << 20;
const STORAGE_LIMIT: usize = 4 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    matches: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    #[serde(default)]
    js: Vec<String>,
    #[serde(default)]
    css: Vec<String>,
    #[serde(default)]
    at: When,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum When {
    Start,
    #[default]
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    Storage,
    Tabs,
    Copy,
    Notify,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    permissions: Vec<Permission>,
    #[serde(default)]
    scripts: Vec<Script>,
    #[serde(default)]
    block: Vec<String>,
    #[serde(default)]
    pub commands: Vec<Command>,
    /// Name to content of everything the scripts mention.
    #[serde(default)]
    files: BTreeMap<String, String>,
}

/// How the wrapped code talks to the app.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
    /// A DevTools binding that exists only in the extension's isolated world.
    Binding,
    /// A WebKit message handler in the extension's content world.
    WebKit,
    /// An Android message listener, taken away from the page before its own code runs.
    Listener,
}

/// What an extension asked the app to do.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Effect {
    OpenTab { url: String },
    Copy { text: String },
    Notify { text: String },
    /// The extension is running in this page and ready for commands.
    Hello,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Outcome {
    /// Goes back to the page as is.
    pub reply: Option<String>,
    pub effect: Option<Effect>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Message {
    Hello,
    StorageGet { key: String },
    StorageSet { key: String, value: Value },
    OpenTab { url: String },
    Copy { text: String },
    Notify { text: String },
}

fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Code that parses on its own cannot close the function it is put into and run on other sites.
fn check_js(name: &str, source: &str) -> Result<(), String> {
    use oxc_parser::{ParseOptions, Parser};
    let memory = oxc_allocator::Allocator::default();
    let options = ParseOptions { allow_return_outside_function: true, ..Default::default() };
    let parsed = Parser::new(&memory, source, oxc_span::SourceType::cjs()).with_options(options).parse();
    if !parsed.diagnostics.is_empty() {
        let why = parsed.diagnostics.first().map_or(String::new(), |e| format!(": {e}"));
        return Err(format!("{name} を読み取れません{why}"));
    }
    Ok(())
}

impl Extension {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() as u64 > LIMIT {
            return Err("拡張機能が大きすぎます（上限4MB）".into());
        }
        let e: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("拡張機能の形式が正しくありません: {e}"))?;
        e.check()?;
        Ok(e)
    }

    /// Reads a folder with `extension.json` and the files it mentions.
    pub fn read_folder(dir: &Path) -> Result<Self, String> {
        let read = |name: &str| {
            let path = dir.join(name);
            // A link or `..` must not pull in files from elsewhere.
            let inside = path.canonicalize().ok().zip(dir.canonicalize().ok()).is_some_and(|(p, d)| p.starts_with(d));
            if !inside {
                return Err(format!("{name} が見つかりません"));
            }
            if fs::metadata(&path).map_or(0, |m| m.len()) > LIMIT {
                return Err(format!("{name} が大きすぎます"));
            }
            fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))
        };
        let mut e: Self = serde_json::from_str(read("extension.json")?.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("extension.json: {e}"))?;
        let names: Vec<String> = e.scripts.iter().flat_map(|s| s.js.iter().chain(&s.css)).cloned().collect();
        for name in names {
            e.files.insert(name.clone(), read(&name)?);
        }
        e.check()?;
        Ok(e)
    }

    /// A folder or a packed file.
    pub fn read(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Self::read_folder(path);
        }
        if fs::metadata(path).map_or(0, |m| m.len()) > LIMIT {
            return Err("拡張機能が大きすぎます（上限4MB）".into());
        }
        Self::parse(&fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    fn check(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err("idには英小文字、数字、- だけを使えます（40文字まで）".into());
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 60 || self.name.chars().any(char::is_control) {
            return Err("nameは1〜60文字にしてください".into());
        }
        for p in self.scripts.iter().flat_map(|s| s.matches.iter().chain(&s.exclude)).chain(&self.block) {
            Pattern::parse(p).ok_or_else(|| format!("対象の書き方が正しくありません: {p}"))?;
        }
        for s in &self.scripts {
            for name in s.js.iter().chain(&s.css) {
                self.files.get(name).ok_or_else(|| format!("{name} が入っていません"))?;
            }
            for name in &s.js {
                check_js(name, &self.files[name])?;
            }
        }
        Ok(())
    }

    fn sites(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self.scripts.iter().flat_map(|s| &s.matches).filter_map(|p| Pattern::parse(p)) {
            if !out.iter().any(|s| s == p.site()) {
                out.push(p.site().into());
            }
        }
        out.sort();
        out
    }

    /// What the person agrees to; a version that wants more has to be agreed to again.
    pub fn grants(&self) -> Vec<String> {
        let mut out = Vec::new();
        let sites = self.sites();
        if !sites.is_empty() {
            out.push(format!("ページの読み取りと変更: {}", sites.join("、")));
        }
        if !self.block.is_empty() {
            out.push("通信のブロック".into());
        }
        let mut wanted = self.permissions.clone();
        wanted.sort();
        wanted.dedup();
        out.extend(wanted.iter().map(|p| match p {
            Permission::Storage => "拡張機能専用のデータの保存",
            Permission::Tabs => "新しいタブを開く",
            Permission::Copy => "クリップボードへの書き込み",
            Permission::Notify => "お知らせの表示",
        }.to_owned()));
        out
    }

    /// Whether any script of it runs on this page.
    pub fn runs_on(&self, url: &str) -> bool {
        let hit = |list: &[String]| list.iter().filter_map(|p| Pattern::parse(p)).any(|p| p.matches(url));
        self.scripts.iter().any(|s| hit(&s.matches) && !hit(&s.exclude))
    }

    /// The code to put at the start of every page; it checks the address itself.
    pub fn script(&self, transport: Transport) -> Option<String> {
        if self.scripts.is_empty() {
            return None;
        }
        let regex = |list: &[String]| list.iter().filter_map(|p| Pattern::parse(p)).map(|p| p.regex()).collect::<Vec<_>>();
        let spec = json!({
            "name": self.name,
            "scripts": self.scripts.iter().map(|s| json!({
                "matches": regex(&s.matches), "exclude": regex(&s.exclude), "start": s.at == When::Start,
                "css": s.css.iter().map(|n| &self.files[n]).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        let direct = "let receive; globalThis.__shizukuReceive = (t) => receive?.(t);";
        let bridge = match transport {
            Transport::Binding => format!("const send = globalThis[{:?}]; {direct}", self.listener()),
            Transport::WebKit =>
                format!("const send = (t) => webkit.messageHandlers.shizuku.postMessage(t); {direct}"),
            Transport::Listener => format!(
                "const name = {:?}; const port = window[name]; delete window[name];
                 const send = port && !(name in window) ? port.postMessage.bind(port) : null;
                 let receive; port?.addEventListener('message', (e) => receive?.(e.data));",
                self.listener()
            ),
        };
        let code: String = self.scripts.iter().map(|s| {
            let parts: String = s.js.iter().map(|n| format!("function (shizuku) {{\n{}\n}},", self.files[n])).collect();
            format!("[{parts}],")
        }).collect();
        // Split instead of replace, so that nothing in the extension is taken for a marker.
        let (a, rest) = include_str!("extension.js").split_once("/*SPEC*/")?;
        let (b, rest) = rest.split_once("/*TRANSPORT*/")?;
        let (c, d) = rest.split_once("/*CODE*/")?;
        Some([a, &spec.to_string(), b, &bridge, c, &code, d].concat())
    }

    /// The name under which its code reaches the app.
    pub fn listener(&self) -> String {
        format!("shizuku_{}", self.id.replace('-', "_"))
    }
}

/// Extensions that come with the browser, ready to be added.
pub fn gallery() -> Vec<Extension> {
    macro_rules! bundled {
        ($dir:literal $(, $file:literal)*) => {{
            #[allow(unused_mut)]
            let mut e: Extension =
                serde_json::from_str(include_str!(concat!("../../../extensions/", $dir, "/extension.json"))).unwrap();
            $(e.files.insert($file.into(), include_str!(concat!("../../../extensions/", $dir, "/", $file)).into());)*
            e
        }};
    }
    vec![bundled!("blocker"), bundled!("dark", "dark.js"), bundled!("reader", "reader.js")]
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    on: bool,
    /// The grants that were agreed to.
    agreed: Vec<String>,
}

pub struct Extensions {
    dir: PathBuf,
    list: Vec<Extension>,
    state: BTreeMap<String, State>,
}

fn write(path: &Path, text: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, text)?;
    fs::rename(&temp, path)
}

impl Extensions {
    pub fn open(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let state = fs::read(dir.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut list: Vec<Extension> = fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "shizuku"))
            .filter_map(|f| match Extension::read(&f.path()) {
                Ok(e) if f.path().file_stem().is_some_and(|s| s == e.id.as_str()) => Some(e),
                Ok(_) => None,
                Err(error) => {
                    eprintln!("{}: {error}", f.path().display());
                    None
                }
            })
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        Self { dir, list, state }
    }

    pub fn list(&self) -> &[Extension] {
        &self.list
    }
    pub fn get(&self, id: &str) -> Option<&Extension> {
        self.list.iter().find(|e| e.id == id)
    }
    /// On, and nothing about it was changed behind the person's back.
    pub fn is_on(&self, id: &str) -> bool {
        self.get(id).zip(self.state.get(id)).is_some_and(|(e, s)| s.on && s.agreed == e.grants())
    }
    pub fn active(&self) -> impl Iterator<Item = &Extension> {
        self.list.iter().filter(|e| self.is_on(&e.id))
    }

    fn save_state(&self) -> io::Result<()> {
        write(&self.dir.join("state.json"), &serde_json::to_vec(&self.state)?)
    }

    /// Call only after the person has agreed to `grants`. Replaces an older version.
    pub fn install(&mut self, e: Extension) -> io::Result<()> {
        write(&self.dir.join(format!("{}.shizuku", e.id)), &serde_json::to_vec(&e)?)?;
        self.state.insert(e.id.clone(), State { on: true, agreed: e.grants() });
        self.list.retain(|o| o.id != e.id);
        self.list.push(e);
        self.list.sort_by(|a, b| a.name.cmp(&b.name));
        self.save_state()
    }
    /// Turning on also means agreeing to what it may do now.
    pub fn set_on(&mut self, id: &str, on: bool) -> io::Result<()> {
        let Some(agreed) = self.get(id).map(Extension::grants) else { return Ok(()) };
        self.state.insert(id.into(), State { on, agreed });
        self.save_state()
    }
    /// Its stored data goes with it.
    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        if self.get(id).is_none() {
            return Ok(());
        }
        fs::remove_file(self.dir.join(format!("{id}.shizuku")))?;
        let _ = fs::remove_file(self.data_path(id));
        self.list.retain(|e| e.id != id);
        self.state.remove(id);
        self.save_state()
    }

    pub fn blocker(&self) -> Blocker {
        Blocker::new(self.active().flat_map(|e| &e.block).filter_map(|p| Pattern::parse(p)))
    }
    /// The same rules in WebKit's format; empty when there are none.
    pub fn webkit_rules(&self) -> String {
        let rules: Vec<Value> = self.active().flat_map(|e| &e.block).filter_map(|p| Pattern::parse(p)).map(|p| json!({
            "trigger": {
                "url-filter": p.regex(),
                "resource-type": ["image", "style-sheet", "script", "font", "raw", "svg-document", "media", "popup", "ping"],
            },
            "action": { "type": "block" },
        })).collect();
        if rules.is_empty() { String::new() } else { Value::from(rules).to_string() }
    }

    fn data_path(&self, id: &str) -> PathBuf {
        self.dir.join("data").join(format!("{id}.json"))
    }

    /// Answers one message from the code of extension `id`.
    pub fn message(&mut self, id: &str, text: &str) -> Outcome {
        if !self.is_on(id) {
            return Outcome::default();
        }
        let Ok(value) = serde_json::from_str::<Value>(text) else { return Outcome::default() };
        let number = value["id"].clone();
        let Ok(message) = serde_json::from_value::<Message>(value) else { return Outcome::default() };
        let allowed = self.get(id).map(|e| e.permissions.clone()).unwrap_or_default();
        let (needs, result, effect) = match message {
            Message::Hello => return Outcome { reply: None, effect: Some(Effect::Hello) },
            Message::StorageGet { key } => {
                let read = |_| Ok(self.data(id).get(&key).cloned().unwrap_or(Value::Null));
                (Permission::Storage, if allowed.contains(&Permission::Storage) { read(()) } else { Ok(Value::Null) }, None)
            }
            Message::StorageSet { key, value } => {
                let result = if allowed.contains(&Permission::Storage) { self.store(id, key, value) } else { Ok(()) };
                (Permission::Storage, result.map(|()| Value::Null), None)
            }
            Message::OpenTab { url } => {
                let web = url.starts_with("https://") || url.starts_with("http://");
                (Permission::Tabs, web.then_some(Value::Null).ok_or("開けないアドレスです".into()),
                 web.then_some(Effect::OpenTab { url }))
            }
            Message::Copy { text } => (Permission::Copy, Ok(Value::Null), Some(Effect::Copy { text })),
            Message::Notify { text } => {
                let text = text.chars().take(200).collect();
                (Permission::Notify, Ok(Value::Null), Some(Effect::Notify { text }))
            }
        };
        if !allowed.contains(&needs) {
            let error = format!("permissionsに{}がありません", json!(needs));
            return Outcome { reply: Some(json!({ "id": number, "error": error }).to_string()), effect: None };
        }
        let reply = match result {
            Ok(ok) => json!({ "id": number, "ok": ok }),
            Err(error) => json!({ "id": number, "error": error }),
        };
        Outcome { reply: Some(reply.to_string()), effect }
    }

    fn data(&self, id: &str) -> BTreeMap<String, Value> {
        fs::read(self.data_path(id)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn store(&self, id: &str, key: String, value: Value) -> Result<(), String> {
        let mut data = self.data(id);
        if value.is_null() {
            data.remove(&key);
        } else {
            data.insert(key, value);
        }
        let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
        if bytes.len() > STORAGE_LIMIT {
            return Err("保存できる量を超えました（上限4MB）".into());
        }
        write(&self.data_path(id), &bytes).map_err(|e| e.to_string())
    }
}

/// What the app sends to the page to run one command.
pub fn command(id: &str) -> String {
    json!({ "command": id }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(js: &str) -> String {
        json!({
            "id": "a-b", "name": "A", "version": "1", "permissions": ["storage"],
            "scripts": [{ "matches": ["*://a.jp/*"], "js": ["m.js"] }], "files": { "m.js": js },
        }).to_string()
    }
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("shizuku-ext-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn gallery_is_valid() {
        for e in gallery() {
            e.check().unwrap();
            if let Some(s) = e.script(Transport::Listener) {
                check_js("wrapped", &s).unwrap();
            }
        }
    }

    #[test]
    fn code_cannot_leave_its_wrapper() {
        assert!(Extension::parse(&sample("return 1 // x")).is_ok());
        for bad in ["} evil(); {", "}]]; evil(); [[function(){", "`", "/*", "let x = {", "}, function () {"] {
            assert!(Extension::parse(&sample(bad)).is_err(), "{bad}");
        }
        let e = Extension::parse(&sample("'/*CODE*/ /*TRANSPORT*/'")).unwrap();
        for t in [Transport::Binding, Transport::WebKit, Transport::Listener] {
            check_js("wrapped", &e.script(t).unwrap()).unwrap();
        }
    }

    #[test]
    fn bad_packages() {
        assert!(Extension::parse(&sample("1").replace("a-b", "../x")).is_err());
        assert!(Extension::parse(&sample("1").replace("*://a.jp/*", "a.jp")).is_err());
        assert!(Extension::parse(&sample("1").replace("\"storage\"", "\"everything\"")).is_err());
    }

    #[test]
    fn messages_and_permissions() {
        let dir = temp("msg");
        let mut all = Extensions::open(&dir);
        all.install(Extension::parse(&sample("1")).unwrap()).unwrap();
        assert_eq!(all.message("a-b", r#"{"id":1,"op":"storageSet","key":"k","value":[1]}"#).reply.unwrap(), r#"{"id":1,"ok":null}"#);
        let mut all = Extensions::open(&dir);
        assert_eq!(all.message("a-b", r#"{"id":2,"op":"storageGet","key":"k"}"#).reply.unwrap(), r#"{"id":2,"ok":[1]}"#);
        let denied = all.message("a-b", r#"{"id":3,"op":"copy","text":"x"}"#);
        assert!(denied.reply.unwrap().contains("error") && denied.effect.is_none());
        assert_eq!(all.message("other", r#"{"id":1,"op":"hello"}"#), Outcome::default());
        all.set_on("a-b", false).unwrap();
        assert_eq!(all.message("a-b", r#"{"id":1,"op":"hello"}"#), Outcome::default());
    }

    #[test]
    fn a_changed_file_needs_a_new_yes() {
        let dir = temp("grow");
        let mut all = Extensions::open(&dir);
        all.install(Extension::parse(&sample("1")).unwrap()).unwrap();
        fs::write(dir.join("a-b.shizuku"), sample("1").replace("*://a.jp/*", "*://*/*")).unwrap();
        let mut all = Extensions::open(&dir);
        assert!(!all.is_on("a-b"));
        all.set_on("a-b", true).unwrap();
        assert!(all.is_on("a-b") && all.get("a-b").unwrap().runs_on("https://b.jp/"));
        all.remove("a-b").unwrap();
        assert!(Extensions::open(&dir).list().is_empty());
    }

    #[test]
    fn folder() {
        let dir = temp("folder");
        fs::create_dir_all(&dir).unwrap();
        let manifest = |js: &str| json!({
            "id": "f", "name": "F", "version": "1", "scripts": [{ "matches": ["*://a.jp/*"], "js": [js] }],
        }).to_string();
        fs::write(dir.join("m.js"), "1").unwrap();
        fs::write(dir.join("extension.json"), manifest("m.js")).unwrap();
        assert!(Extension::read(&dir).is_ok());
        fs::write(dir.join("extension.json"), manifest("../../etc/hostname")).unwrap();
        assert!(Extension::read(&dir).is_err());
    }
}
