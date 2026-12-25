//! One JSON-in, JSON-out call for the phone apps, so the C and JNI surface stays tiny.
//! A handle must be used from one thread at a time.
use crate::{SavedTab, Settings, Store, display_host, resolve};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ffi::{CStr, CString, c_char}, panic::{AssertUnwindSafe, catch_unwind}};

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
}

pub fn call(store: &mut Store, request: &str) -> String {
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
    };
    match store.save() {
        Ok(()) => json!({ "ok": ok }),
        Err(e) => json!({ "ok": ok, "error": format!("save: {e}") }),
    }
    .to_string()
}

/// # Safety
/// `path` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_open(path: *const c_char) -> *mut Store {
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    Box::into_raw(Box::new(Store::open(path)))
}

/// # Safety
/// `store` must come from `shizuku_open`; `request` must be a valid NUL-terminated string.
/// Release the result with `shizuku_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shizuku_call(store: *mut Store, request: *const c_char) -> *mut c_char {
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
        Box::into_raw(Box::new(Store::open(text(&mut env, &path)))) as jlong
    }

    #[unsafe(no_mangle)]
    extern "system" fn Java_app_shizuku_Core_call(
        mut env: JNIEnv, _: JClass, store: jlong, request: JString,
    ) -> jstring {
        let request = text(&mut env, &request);
        // SAFETY: Core.kt passes only the handle from `open`, from the main thread.
        let store = unsafe { &mut *(store as *mut Store) };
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
        let mut s = Store::open(dir.join("data.json"));
        assert_eq!(call(&mut s, r#"{"op":"resolve","text":"a.jp"}"#), r#"{"ok":"https://a.jp"}"#);
        assert_eq!(
            call(&mut s, r#"{"op":"toggleBookmark","url":"https://a.jp","title":"A"}"#),
            r#"{"ok":true}"#
        );
        assert!(call(&mut s, r#"{"op":"tokens"}"#).contains("springStiffness"));
        assert!(call(&mut s, "nope").contains("error"));
    }
}
