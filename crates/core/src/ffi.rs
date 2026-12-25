//! One JSON-in, JSON-out call for the phone apps, so the C and JNI surface stays tiny.
//! A handle must be used from one thread at a time.
use crate::extension::{self, Extension, Extensions, Transport};
use crate::pattern::Blocker;
use crate::{SavedTab, Settings, Store, display_host, resolve, theme};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ffi::{CStr, CString, c_char}, panic::{AssertUnwindSafe, catch_unwind}, path::PathBuf};

pub struct Core {
    store: Store,
    extensions: Extensions,
    blocker: Blocker,
    /// Read, but not agreed to yet.
    candidate: Option<Extension>,
}

impl Core {
    fn open(path: String) -> Self {
        let path = PathBuf::from(path);
        let extensions = Extensions::open(path.with_file_name("extensions"));
        Self { store: Store::open(path), blocker: extensions.blocker(), extensions, candidate: None }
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

/// # Safety
/// `text` must come from `shizuku_call` and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_free(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use jni::{JNIEnv, objects::{JClass, JString}, sys::{jlong, jstring}};

    fn text(env: &mut JNIEnv, s: &JString) -> String {
        env.get_string(s).map(Into::into).unwrap_or_default()
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_app_shizuku_Core_open(mut env: JNIEnv, _: JClass, path: JString) -> jlong {
        Box::into_raw(Box::new(Core::open(text(&mut env, &path)))) as jlong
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
        let _ = std::fs::remove_dir_all(dir);
    }
}
