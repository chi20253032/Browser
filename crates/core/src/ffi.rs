//! One JSON-in, JSON-out call for the phone apps, so the C and JNI surface stays tiny.
//! A handle must be used from one thread at a time.
use crate::agent::{self, phone::Phone, talk::MODELS};
use crate::extension::{self, Extension, Extensions, Transport};
use crate::pattern::Blocker;
use crate::shield::Shield;
use crate::{SavedTab, Settings, Store, display_host, resolve, theme};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ffi::{CStr, CString, c_char}, panic::{AssertUnwindSafe, catch_unwind}, path::PathBuf, sync::{OnceLock, RwLock}};

/// Asked from the threads that load pages, unlike everything else here.
static SHIELD: OnceLock<Shield> = OnceLock::new();
/// What the extensions block.
static BLOCKER: RwLock<Option<Blocker>> = RwLock::new(None);

fn share(extensions: &Extensions) {
    if let Ok(mut b) = BLOCKER.write() { *b = Some(extensions.blocker()); }
}

pub struct Core {
    store: Store,
    extensions: Extensions,
    blocker: Blocker,
    /// Read, but not agreed to yet.
    candidate: Option<Extension>,
    ai: Phone,
}

impl Core {
    fn open(path: String) -> Self {
        let path = PathBuf::from(path);
        SHIELD.get_or_init(|| Shield::new(path.with_file_name("lists")));
        let extensions = Extensions::open(path.with_file_name("extensions"));
        share(&extensions);
        Self { ai: Phone::new(path.with_file_name("agent")), store: Store::open(path), blocker: extensions.blocker(), extensions, candidate: None }
    }

    /// Shows what would be added; `installExtension` then adds it.
    fn offer(&mut self, found: Result<Extension, String>) -> Value {
        match found {
            Ok(e) => {
                let shown = json!({
                    "name": e.name, "version": e.version, "description": e.description, "grants": e.grants(),
                    "update": self.extensions.get(&e.id).is_some(),
                });
                self.candidate = Some(e);
                shown
            }
            Err(problem) => json!({ "problem": problem }),
        }
    }
    fn changed(&mut self, result: std::io::Result<()>) -> Value {
        self.blocker = self.extensions.blocker();
        share(&self.extensions);
        match result {
            Ok(()) => json!({}),
            Err(e) => json!({ "problem": e.to_string() }),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Request {
    Tokens,
    Resolve { text: String },
    Host { url: String },
    Visit { url: String, title: String },
    /// The title of a page came after the visit.
    Retitle { url: String, title: String },
    ToggleBookmark { url: String, title: String },
    IsBookmarked { url: String },
    Bookmarks,
    History { limit: usize },
    ClearHistory,
    Suggest { text: String, limit: usize },
    Settings,
    SetSettings { settings: Settings },
    Tabs,
    SetTabs { tabs: Vec<SavedTab>, active: usize },
    Theme { colour: usize, dark: bool },
    Colours,
    Export,
    Import { text: String },
    Extensions,
    Gallery,
    ReadExtension { text: String },
    ReadGallery { id: String },
    InstallExtension,
    SetExtension { id: String, on: bool },
    RemoveExtension { id: String },
    ExtensionScripts { transport: Transport },
    ExtensionMessage { id: String, text: String },
    ExtensionCommand { id: String },
    Blocks { url: String },
    WebkitRules,
    /// Bookmarks another browser exported as HTML; answers how many were new.
    ImportBookmarks { text: String },
    /// Filter lists that are missing or old.
    ShieldWanted,
    ShieldPut { file: String, text: String },
    /// Reads the lists in the background.
    ShieldBuild,
    ShieldCss { url: String },
    AgentModels,
    AgentWish { text: String, model: String, key: String },
    AgentRun { name: String },
    AgentPoll,
    AgentReply { id: u32, value: Option<Value>, problem: Option<String> },
    /// Reads a card as the user typed it.
    AgentCard { text: String },
    AgentStop,
    /// Whether everything is handed over to AIs; `on` changes it. Never called for an AI.
    AgentFree { on: Option<bool> },
    AgentSaved,
    AgentSave { name: String },
    AgentForget { name: String },
    /// AIs elsewhere: begins with what the user has switched on.
    RemoteStart { name: String },
    RemoteStop,
    /// The app is in front again.
    RemoteWake,
    RemoteState,
    /// What a QR code offers, to show before `remoteAccept`.
    RemoteRead { text: String },
    RemoteAccept { text: String },
    RemoteSet { id: String, on: bool },
    RemoteForget { id: String },
    RelayKey,
    RelayAt { text: String },
    RelayOn { on: bool },
    RelayLogin,
    RelayRevoke,
}

fn outcome(result: Result<(), String>) -> Value {
    match result {
        Ok(()) => json!({}),
        Err(problem) => json!({ "problem": problem }),
    }
}

fn told(result: Result<String, String>) -> Value {
    match result {
        Ok(text) => json!({ "text": text }),
        Err(problem) => json!({ "problem": problem }),
    }
}

pub fn call(core: &mut Core, request: &str) -> String {
    let store = &mut core.store;
    let request: Request = match serde_json::from_str(request) {
        Ok(r) => r,
        Err(e) => return json!({ "error": e.to_string() }).to_string(),
    };
    let ok: Value = match request {
        Request::Tokens => json!(crate::Tokens::default()),
        Request::Resolve { text } => json!(resolve(&text, store.settings().engine)),
        Request::Host { url } => json!(display_host(&url)),
        Request::Visit { url, title } => { store.visit(&url, &title); Value::Null }
        Request::Retitle { url, title } => { store.retitle(&url, &title); Value::Null }
        Request::ToggleBookmark { url, title } => json!(store.toggle_bookmark(&url, &title)),
        Request::IsBookmarked { url } => json!(store.is_bookmarked(&url)),
        Request::Bookmarks => json!(store.bookmarks()),
        Request::History { limit } => json!(store.history().iter().rev().take(limit).collect::<Vec<_>>()),
        Request::ClearHistory => { store.clear_history(); Value::Null }
        Request::Suggest { text, limit } => json!(store.suggest(&text, limit)),
        Request::Settings => json!(store.settings()),
        Request::SetSettings { settings } => { store.set_settings(settings); Value::Null }
        Request::Tabs => { let (tabs, active) = store.tabs(); json!({ "tabs": tabs, "active": active }) }
        Request::SetTabs { tabs, active } => { store.set_tabs(tabs, active); Value::Null }
        Request::Theme { colour, dark } => json!(theme::theme(colour, dark)),
        Request::Colours => json!(theme::HUES.map(|h| h.0)),
        Request::Export => json!(store.export()),
        Request::Import { text } => match store.import(&text) {
            Ok(changed) => json!({ "changed": changed }),
            Err(problem) => json!({ "problem": problem }),
        },
        Request::Extensions => json!(core.extensions.list().iter().map(|e| json!({
            "id": e.id, "name": e.name, "version": e.version, "description": e.description,
            "on": core.extensions.is_on(&e.id), "grants": e.grants(), "commands": e.commands,
        })).collect::<Vec<_>>()),
        Request::Gallery => json!(extension::gallery().iter().filter(|e| core.extensions.get(&e.id).is_none())
            .map(|e| json!({ "id": e.id, "name": e.name, "description": e.description })).collect::<Vec<_>>()),
        Request::ReadExtension { text } => core.offer(Extension::parse(&text)),
        Request::ReadGallery { id } =>
            core.offer(extension::gallery().into_iter().find(|e| e.id == id).ok_or("見つかりません".into())),
        Request::InstallExtension => match core.candidate.take() {
            Some(e) => { let r = core.extensions.install(e); core.changed(r) }
            None => json!({ "problem": "追加する拡張機能がありません" }),
        },
        Request::SetExtension { id, on } => { let r = core.extensions.set_on(&id, on); core.changed(r) }
        Request::RemoveExtension { id } => { let r = core.extensions.remove(&id); core.changed(r) }
        Request::ExtensionScripts { transport } => json!(core.extensions.active().filter_map(|e| Some(json!({
            "id": e.id, "listener": e.listener(), "code": e.script(transport)?,
        }))).collect::<Vec<_>>()),
        Request::ExtensionMessage { id, text } => json!(core.extensions.message(&id, &text)),
        Request::ExtensionCommand { id } => json!(extension::command(&id)),
        Request::Blocks { url } => json!(core.blocker.blocks(&url)),
        Request::ImportBookmarks { text } => {
            let new: Vec<_> = crate::migrate::html_bookmarks(&text).into_iter().filter(|e| !store.is_bookmarked(&e.url)).collect();
            for e in &new { if !store.is_bookmarked(&e.url) { store.toggle_bookmark(&e.url, &e.title); } }
            json!(new.len())
        }
        Request::ShieldWanted => json!(SHIELD.get().map(|s| s.wanted().iter().map(|l| json!({ "file": l.file, "url": l.url })).collect::<Vec<_>>())),
        Request::ShieldPut { file, text } => outcome(SHIELD.get().map_or(Ok(()), |s| s.put(&file, &text))),
        Request::ShieldBuild => {
            std::thread::spawn(|| if let Some(s) = SHIELD.get() { s.build() });
            Value::Null
        }
        Request::ShieldCss { url } => json!(SHIELD.get().map_or_else(String::new, |s| s.css(&url))),
        Request::AgentModels => json!(MODELS.map(|(id, name)| json!({ "id": id, "name": name }))),
        Request::AgentWish { text, model, key } => outcome(core.ai.wish(text, model, key)),
        Request::AgentRun { name } => outcome(core.ai.run(name)),
        // Asked many times a second, so nothing is saved.
        Request::AgentPoll => {
            let Core { ai, store, extensions, .. } = core;
            let now = ai.poll(|input| agent::control::kept(store, extensions, input));
            let changed = now["changed"].as_array().is_some_and(|c| !c.is_empty());
            if changed {
                core.blocker = core.extensions.blocker();
                share(&core.extensions);
                if let Err(e) = core.store.save() { eprintln!("cannot save: {e}") }
            }
            return json!({ "ok": now }).to_string();
        }
        Request::AgentReply { id, value, problem } => {
            core.ai.reply(id, problem.map_or_else(|| Ok(value.unwrap_or_default()), Err));
            return r#"{"ok":null}"#.into();
        }
        Request::AgentFree { on } => match on.map(|on| core.ai.set_free(on)) {
            Some(Err(problem)) => json!({ "on": core.ai.free(), "problem": problem }),
            _ => json!({ "on": core.ai.free() }),
        },
        Request::AgentCard { text } => agent::control::card(&text).unwrap_or_else(|problem| json!({ "problem": problem })),
        Request::AgentStop => { core.ai.stop(); Value::Null }
        Request::AgentSaved => json!(agent::saved(&core.ai.folder)),
        Request::AgentSave { name } => outcome(agent::save(&core.ai.folder, &name, &core.ai.steps)),
        Request::AgentForget { name } => outcome(agent::forget(&core.ai.folder, &name)),
        Request::RemoteStart { name } => { let l = core.ai.link(); outcome(core.ai.remote.start(&l, &name)) }
        Request::RemoteStop => { core.ai.remote.stop(); Value::Null }
        Request::RemoteWake => { core.ai.remote.wake(); Value::Null }
        Request::RemoteState => json!(core.ai.remote.state()),
        Request::RemoteRead { text } => match crate::remote::lan::Invitation::read(&text) {
            Ok(i) => json!({ "name": i.name, "relay": i.relay.is_some() }),
            Err(problem) => json!({ "problem": problem }),
        },
        Request::RemoteAccept { text } => { let l = core.ai.link(); outcome(core.ai.remote.accept(&l, &text)) }
        Request::RemoteSet { id, on } => { let l = core.ai.link(); outcome(core.ai.remote.set(&l, &id, on)) }
        Request::RemoteForget { id } => outcome(core.ai.remote.forget(&id)),
        Request::RelayKey => told(core.ai.remote.relay_key()),
        Request::RelayAt { text } => { let l = core.ai.link(); outcome(core.ai.remote.relay_at(&l, &text)) }
        Request::RelayOn { on } => { let l = core.ai.link(); outcome(core.ai.remote.relay_on(&l, on)) }
        Request::RelayLogin => told(core.ai.remote.login()),
        Request::RelayRevoke => outcome(core.ai.remote.revoke()),
        Request::WebkitRules => json!(core.extensions.webkit_rules()),
    };
    match core.store.save() {
        Ok(()) => json!({ "ok": ok }),
        Err(e) => json!({ "ok": ok, "error": format!("save: {e}") }),
    }
    .to_string()
}

/// # Safety
/// `path` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_open(path: *const c_char) -> *mut Core {
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    Box::into_raw(Box::new(Core::open(path)))
}

/// # Safety
/// `store` must come from `shizuku_open`; `request` must be a valid NUL-terminated string.
/// Release the result with `shizuku_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_call(store: *mut Core, request: *const c_char) -> *mut c_char {
    let request = unsafe { CStr::from_ptr(request) }.to_string_lossy();
    let store = unsafe { &mut *store };
    let reply = catch_unwind(AssertUnwindSafe(|| call(store, &request)))
        .unwrap_or_else(|_| r#"{"error":"internal error"}"#.into());
    CString::new(reply).unwrap_or_default().into_raw()
}

/// The filter lists as a JSON array of texts for WebKit. Slow; may be called from any thread. Release with `shizuku_free`.
#[unsafe(no_mangle)]
pub extern "C" fn shizuku_shield_rules() -> *mut c_char {
    let rules = catch_unwind(|| SHIELD.get().map(Shield::webkit).unwrap_or_default()).unwrap_or_default();
    CString::new(json!(rules).to_string()).unwrap_or_default().into_raw()
}

/// # Safety
/// `text` must come from this library and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_free(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use jni::{JNIEnv, objects::{JClass, JString}, sys::{jboolean, jlong, jstring}};

    fn text(env: &mut JNIEnv, s: &JString) -> String {
        env.get_string(s).map(Into::into).unwrap_or_default()
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_app_shizuku_Core_open(mut env: JNIEnv, _: JClass, path: JString) -> jlong {
        Box::into_raw(Box::new(Core::open(text(&mut env, &path)))) as jlong
    }

    /// Any thread.
    #[unsafe(no_mangle)]
    extern "system" fn Java_app_shizuku_Core_blocks(
        mut env: JNIEnv, _: JClass, url: JString, page: JString, kind: JString, shield: jboolean,
    ) -> jboolean {
        let (url, page, kind) = (text(&mut env, &url), text(&mut env, &page), text(&mut env, &kind));
        catch_unwind(|| {
            BLOCKER.read().is_ok_and(|b| b.as_ref().is_some_and(|b| b.blocks(&url)))
                || shield != 0 && SHIELD.get().is_some_and(|s| s.blocks(&url, &page, &kind))
        }).unwrap_or(false).into()
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_app_shizuku_Core_call(
        mut env: JNIEnv, _: JClass, store: jlong, request: JString,
    ) -> jstring {
        let request = text(&mut env, &request);
        // SAFETY: Core.kt passes only the handle from `open`, from the main thread.
        let store = unsafe { &mut *(store as *mut Core) };
        let reply = catch_unwind(AssertUnwindSafe(|| call(store, &request)))
            .unwrap_or_else(|_| r#"{"error":"internal error"}"#.into());
        env.new_string(reply).map_or(std::ptr::null_mut(), |s| s.into_raw())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls() {
        let dir = std::env::temp_dir().join(format!("shizuku-ffi-{}", std::process::id()));
        let mut s = Core::open(dir.join("data.json").to_string_lossy().into());
        assert_eq!(call(&mut s, r#"{"op":"resolve","text":"a.jp"}"#), r#"{"ok":"https://a.jp"}"#);
        assert_eq!(
            call(&mut s, r#"{"op":"toggleBookmark","url":"https://a.jp","title":"A"}"#),
            r#"{"ok":true}"#
        );
        assert!(call(&mut s, r#"{"op":"tokens"}"#).contains("springStiffness"));
        assert!(call(&mut s, "nope").contains("error"));
        assert!(call(&mut s, r#"{"op":"readGallery","id":"blocker"}"#).contains("通信のブロック"));
        assert_eq!(call(&mut s, r#"{"op":"installExtension"}"#), r#"{"ok":{}}"#);
        assert_eq!(call(&mut s, r#"{"op":"blocks","url":"https://x.doubleclick.net/a"}"#), r#"{"ok":true}"#);
        assert!(call(&mut s, r#"{"op":"webkitRules"}"#).contains("doubleclick"));
        assert!(call(&mut s, r#"{"op":"readExtension","text":"{}"}"#).contains("problem"));
        assert!(call(&mut s, r#"{"op":"remoteState"}"#).contains(r#""active":false"#));
        assert!(call(&mut s, r#"{"op":"remoteRead","text":"https://a.jp"}"#).contains("problem"));
        assert!(call(&mut s, r#"{"op":"relayAt","text":"http://a.jp"}"#).contains("problem"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
