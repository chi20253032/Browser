//! What an AI may do to the browser outside its pages, once the user has handed everything over.
use crate::extension::{self, Extensions};
use crate::{Entry, Settings, Store};
use serde_json::{Value, json};

pub const ALL: [&str; 21] = [
    "tabs", "show", "new_tab", "reopen", "bookmarks", "history", "bookmark", "unbookmark", "forget", "clear_history", "settings", "set",
    "extensions", "extension_on", "extension_off", "extension_remove", "extension_add", "downloads", "download", "files", "command",
];

type Done = Result<(Value, &'static str), String>;

fn listed<'a>(all: impl Iterator<Item = &'a Entry>, find: &str) -> Value {
    let find = find.to_lowercase();
    let lines: Vec<String> = all.filter(|e| e.url.to_lowercase().contains(&find) || e.title.to_lowercase().contains(&find)).take(200)
        .map(|e| if e.folder.is_empty() { format!("{} {}", e.title, e.url) } else { format!("[{}] {} {}", e.folder, e.title, e.url) }).collect();
    if lines.is_empty() { "ありません".into() } else { lines.join("\n").into() }
}

/// Does what concerns bookmarks, history, settings and extensions, and tells which of them has changed. Nothing when the app has to do it.
pub fn kept(store: &mut Store, extensions: &mut Extensions, input: &Value) -> Option<Done> {
    let word = |k: &str| input[k].as_str().unwrap_or_default().trim();
    let need = |k: &str| Some(word(k)).filter(|w| !w.is_empty()).ok_or_else(|| format!("{k} がありません"));
    let disk = |r: std::io::Result<()>| r.map(|()| (Value::Null, "extensions")).map_err(|e| format!("変えられませんでした: {e}"));
    let found = |extensions: &Extensions| need("id").and_then(|id| extensions.get(id).map(|e| e.id.clone()).ok_or_else(|| format!("「{id}」という拡張機能はありません")));
    Some(match word("do") {
        "bookmarks" => Ok((listed(store.bookmarks().iter().rev(), word("find")), "")),
        "history" => Ok((listed(store.history().iter().rev(), word("find")), "")),
        "bookmark" => need("url").and_then(|url| {
            let title = Some(word("title")).filter(|t| !t.is_empty()).unwrap_or(url);
            if store.put_bookmark(url, title, word("folder")) { Ok((Value::Null, "bookmarks")) } else { Err("そのURLはブックマークできません".into()) }
        }),
        "unbookmark" => need("url").and_then(|url| {
            if !store.is_bookmarked(url) { return Err("そのブックマークはありません".into()) }
            store.toggle_bookmark(url, "");
            Ok((Value::Null, "bookmarks"))
        }),
        "forget" => need("find").map(|find| {
            let find = find.to_lowercase();
            let before = store.history().len();
            store.forget(|e| e.url.to_lowercase().contains(&find) || e.title.to_lowercase().contains(&find));
            (format!("{}件消しました", before - store.history().len()).into(), "history")
        }),
        "clear_history" => { store.clear_history(); Ok((Value::Null, "history")) }
        "settings" => Ok((json!(store.settings()), "")),
        "set" => need("name").and_then(|name| {
            let mut all = json!(store.settings());
            if all.get(name).is_none() { return Err(format!("「{name}」という設定はありません。settings で確かめてください")) }
            all[name] = input["value"].clone();
            let new: Settings = serde_json::from_value(all).map_err(|e| format!("その値にはできません: {e}"))?;
            if new.colour >= crate::theme::HUES.len() { return Err(format!("colour は 0〜{} です", crate::theme::HUES.len() - 1)) }
            store.set_settings(new);
            Ok((Value::Null, "settings"))
        }),
        "extensions" => {
            let mine: Vec<Value> = extensions.list().iter().map(|e| json!({ "id": e.id, "name": e.name, "on": extensions.is_on(&e.id) })).collect();
            let more: Vec<Value> = extension::gallery().iter().filter(|e| extensions.get(&e.id).is_none())
                .map(|e| json!({ "id": e.id, "name": e.name, "description": e.description })).collect();
            Ok((json!({ "installed": mine, "available": more }), ""))
        }
        "extension_on" => found(extensions).and_then(|id| disk(extensions.set_on(&id, true))),
        "extension_off" => found(extensions).and_then(|id| disk(extensions.set_on(&id, false))),
        "extension_remove" => found(extensions).and_then(|id| disk(extensions.remove(&id))),
        "extension_add" => need("id").and_then(|id| {
            let new = extension::gallery().into_iter().find(|e| e.id == id).ok_or_else(|| format!("「{id}」は追加できるものの中にありません"))?;
            disk(extensions.install(new))
        }),
        _ => return None,
    })
}

/// A login or card in the shape that the page's script takes. `site` is scheme, host and port.
pub fn login(site: &str, user: &str, password: &str) -> Value {
    json!({ "origin": site, "user": user, "password": password })
}

/// Reads "number month/year code holder".
pub fn card(text: &str) -> Result<Value, String> {
    let bad = || "「番号 月/年 セキュリティコード 名義」の順に、空白で区切って入れてください".to_owned();
    let (mut number, mut rest) = (String::new(), text.split_whitespace().peekable());
    while let Some(part) = rest.next_if(|p| number.len() < 14 && p.chars().all(|c| c.is_ascii_digit() || c == '-')) { number.extend(part.chars().filter(char::is_ascii_digit)) }
    let (month, year) = rest.next().and_then(|d| d.split_once('/')).ok_or_else(bad)?;
    let (month, year): (u32, u32) = (month.parse().map_err(|_| bad())?, year.parse().map_err(|_| bad())?);
    let cvc = rest.next().filter(|c| (3..=4).contains(&c.len()) && c.chars().all(|c| c.is_ascii_digit())).ok_or_else(bad)?;
    if !(13..=19).contains(&number.len()) || !(1..=12).contains(&month) { return Err(bad()) }
    let year = if year < 100 { 2000 + year } else { year };
    Ok(json!({ "number": number, "month": format!("{month:02}"), "year": year.to_string(), "cvc": cvc, "holder": rest.collect::<Vec<_>>().join(" ") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_read() {
        let c = card("4242 4242 4242 4242 3/29 123 TARO SHIZUKU").unwrap();
        assert_eq!((c["number"].as_str(), c["month"].as_str(), c["year"].as_str(), c["holder"].as_str()),
                   (Some("4242424242424242"), Some("03"), Some("2029"), Some("TARO SHIZUKU")));
        assert!(card("4242424242424242 3/2029 123").is_ok());
        for bad in ["", "4242", "4242424242424242 13/29 123", "4242424242424242 3/29 12"] { assert!(card(bad).is_err(), "{bad}") }
    }

    #[test]
    fn the_browser_is_changed() {
        let dir = std::env::temp_dir().join(format!("shizuku-control-{}", std::process::id()));
        let (mut s, mut e) = (Store::open(dir.join("data.json")), Extensions::open(dir.join("extensions")));
        let mut go = |input: Value| kept(&mut s, &mut e, &input);
        go(json!({ "do": "bookmark", "url": "https://a.example/", "title": "天気" })).unwrap().unwrap();
        assert!(go(json!({ "do": "bookmarks", "find": "天" })).unwrap().unwrap().0.as_str().unwrap().contains("a.example"));
        go(json!({ "do": "unbookmark", "url": "https://a.example/" })).unwrap().unwrap();
        assert!(go(json!({ "do": "unbookmark", "url": "https://a.example/" })).unwrap().is_err());
        go(json!({ "do": "set", "name": "reduceMotion", "value": true })).unwrap().unwrap();
        assert_eq!(go(json!({ "do": "settings" })).unwrap().unwrap().0["reduceMotion"], true);
        // The switch that hands everything over is not among them.
        for name in ["free", "確認なしで全部まかせる"] { assert!(go(json!({ "do": "set", "name": name, "value": false })).unwrap().is_err()) }
        assert!(go(json!({ "do": "set", "name": "colour", "value": 999 })).unwrap().is_err());
        let id = go(json!({ "do": "extensions" })).unwrap().unwrap().0["available"][0]["id"].clone();
        assert_eq!(go(json!({ "do": "extension_add", "id": id })).unwrap().unwrap().1, "extensions");
        go(json!({ "do": "extension_remove", "id": id })).unwrap().unwrap();
        assert!(go(json!({ "do": "tabs" })).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
