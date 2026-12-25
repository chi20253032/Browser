//! What AIs may do once the user has handed everything over: tabs, files, logins and the browser's own controls.
use super::*;
use base64::Engine;
use serde_json::{Value, json};
use shizuku_core::agent::control;
use std::path::Path;

/// A page counts as the AI's for this long after it last looked at it; then its questions are the user's again.
const HOLDS: Duration = Duration::from_secs(15);
/// The biggest file that goes into a page.
const BIGGEST: u64 = 30_000_000;

const COMMANDS: &str = "zoom_in / zoom_out / zoom_reset（tab を指定）\nmute / unmute（tab を指定）\nlogins（保存したログインのサイトと名前。パスワードは出ません）\n\
clear_downloads\nmake_default（既定のブラウザにする）\nchrome_extensions（Chrome拡張機能の一覧）\nchrome_on / chrome_off / chrome_remove / chrome_open / chrome_add（id を指定。chrome_add はChromeウェブストアのID）\n\
extension_command（id に「拡張機能のID/コマンドのID」。利用できるものは extension_commands で見られます）\nextension_commands";

/// Folders whose files may be attached. Hidden files and everything else on the computer stay out of reach.
fn folders() -> Vec<PathBuf> {
    [dirs::download_dir().or_else(|| dirs::home_dir().map(|h| h.join("Downloads"))), dirs::document_dir(), dirs::picture_dir(), dirs::desktop_dir(), dirs::video_dir()]
        .into_iter().flatten().filter_map(|d| d.canonicalize().ok()).filter(|d| dirs::home_dir().and_then(|h| h.canonicalize().ok()).is_none_or(|h| *d != h)).collect()
}

fn files() -> Vec<PathBuf> {
    let mut all: Vec<_> = folders().iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (m.modified().ok(), e.path())) }).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|f| f.1).collect()
}

fn kind(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", "svg" => "image/svg+xml",
        "pdf" => "application/pdf", "txt" | "md" => "text/plain", "csv" => "text/csv", "json" => "application/json", "zip" => "application/zip",
        "mp4" => "video/mp4", "mp3" => "audio/mpeg", "wav" => "audio/wav",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// By its name, or by its whole path inside one of the folders.
pub fn file(name: &str) -> Result<Value, String> {
    let gone = || format!("「{name}」はありません。browser_control の files で確かめてください");
    let path = if Path::new(name).is_absolute() { Path::new(name).canonicalize().map_err(|_| gone())? }
        else { files().into_iter().find(|f| f.file_name().is_some_and(|n| n == name)).and_then(|f| f.canonicalize().ok()).ok_or_else(gone)? };
    let inside = folders().iter().any(|d| path.strip_prefix(d).is_ok_and(|r| !r.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))));
    if !inside { return Err("添付できるのは、ダウンロード・書類・ピクチャ・ビデオ・デスクトップの中のファイルだけです".into()) }
    if std::fs::metadata(&path).map_err(|_| gone())?.len() > BIGGEST { return Err("30MBより大きいファイルは添付できません".into()) }
    let data = std::fs::read(&path).map_err(|e| format!("ファイルを読めません: {e}"))?;
    Ok(json!({ "name": path.file_name().unwrap_or_default().to_string_lossy(), "type": kind(&path), "data": base64::engine::general_purpose::STANDARD.encode(data) }))
}

pub fn card_entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new("Shizuku", "card").map_err(|e| format!("この端末の鍵保管庫を使えません: {e}"))
}

impl App {
    /// Whether an AI is at work in this tab, with everything handed over.
    pub fn driven(&self, tab: TabId) -> bool {
        self.ai.free() && self.ai.held.get(&tab).is_some_and(|t| t.elapsed() < HOLDS)
    }

    /// Answers a page's question in place of the user. Gives it back when it is not the AI's to answer.
    pub fn answer_page(&mut self, tab: TabId, origin: &str, ask: Ask) -> Option<Ask> {
        let yes = self.ai.answers.get(&tab).cloned();
        let told = |what: &str, text: &str, yes: bool| format!("{what}「{text}」→ {}", if yes { "OK" } else { "キャンセル" });
        let said = match &ask {
            Ask::Alert { text, .. } => { let s = format!("お知らせ「{text}」"); ask.answer(true, "", ""); s }
            Ask::Confirm { text, .. } => { let s = told("確認", text, yes.is_some()); ask.answer(yes.is_some(), "", ""); s }
            Ask::Prompt { text, .. } => { let s = told("入力の求め", text, yes.is_some()); ask.answer(yes.is_some(), yes.as_deref().unwrap_or(""), ""); s }
            Ask::Leave { .. } => { ask.answer(true, "", ""); return None }
            Ask::Permission { what, .. } | Ask::Media { what, .. } => { let s = format!("許可の求め: {what} → 許可"); ask.answer(true, "", ""); s }
            Ask::Login { host, .. } => {
                let kept = self.vault.unlock().ok().and_then(|()| self.vault.for_page(origin).cloned());
                let s = format!("ログインの求め: {host} → {}", if kept.is_some() { "保存したログインで入りました" } else { "保存したログインがないのでキャンセル" });
                match kept { Some(p) => ask.answer(true, &p.user, &p.password), None => ask.answer(false, "", "") }
                s
            }
            _ => return Some(ask),
        };
        self.ai.told.entry(tab).or_default().push(said);
        None
    }

    /// Questions that were there before the AI came to this tab.
    pub fn answer_waiting_pages(&mut self, tab: TabId) {
        let waiting: Vec<Question> = self.questions.extract_if(.., |q| q.tab == tab && matches!(q.ask,
            Ask::Alert { .. } | Ask::Confirm { .. } | Ask::Prompt { .. } | Ask::Leave { .. } | Ask::Permission { .. } | Ask::Media { .. } | Ask::Login { .. })).collect();
        for q in waiting { self.answer_page(tab, &q.origin, q.ask); }
    }

    pub fn secret_for(&mut self, url: &str, card: bool) -> Result<Value, String> {
        if card {
            if !url.starts_with("https://") { return Err("保護されていないページにはカードを入れません".into()) }
            return match card_entry()?.get_password() {
                Ok(text) => control::card(&text),
                Err(_) => Err("カードが保存されていません。「AIの設定」で利用者に登録してもらってください".into()),
            };
        }
        self.vault.unlock()?;
        let p = self.vault.for_page(url).ok_or("このサイトのログインは保存されていません")?;
        Ok(control::login(&p.url, &p.user, &p.password))
    }

    pub fn control(&mut self, input: &Value) -> Result<Value, String> {
        if let Some(done) = control::kept(&mut self.store, &mut self.extensions, input) {
            let (answer, changed) = done?;
            match changed {
                "settings" => { self.update_theme(); self.update_shield() }
                "extensions" => self.extensions_changed(Ok(())),
                _ => {}
            }
            self.dirty = true;
            return Ok(answer);
        }
        let word = |k: &str| input[k].as_str().unwrap_or_default().trim();
        let tab = || input["tab"].as_u64().and_then(|n| n.try_into().ok()).ok_or_else(|| "tab がありません".to_owned());
        self.dirty = true;
        Ok(match word("do") {
            "tabs" => self.tabs.iter().enumerate().map(|(i, t)| {
                let mut line = format!("{} {} {}", t.id, t.label(), t.url);
                if i == self.active { line += "（前に出ている）" }
                if t.private { line += "（プライベート）" }
                line
            }).collect::<Vec<_>>().join("\n").into(),
            "show" => { let i = self.place(tab()?)?; self.panel = None; self.select(i); Value::Null }
            "new_tab" => { self.act(Action::NewTab); self.tab().id.to_string().into() }
            "reopen" => {
                if self.closed.is_empty() { return Err("閉じたタブはありません".into()) }
                self.act(Action::Reopen);
                self.tab().id.to_string().into()
            }
            "downloads" => {
                let mut all: Vec<String> = self.downloads.iter().rev().filter(|d| !d.private && d.state != DownloadState::Done).map(|d| match d.state {
                    DownloadState::Running => format!("{} {}%", d.path, d.percent),
                    _ => format!("{} 止まりました", d.path),
                }).collect();
                all.extend(self.store.downloads().iter().rev().map(|d| d.path.clone()));
                if all.is_empty() { "ありません".into() } else { all.join("\n").into() }
            }
            "download" => {
                let url = word("url");
                if !url.starts_with("http://") && !url.starts_with("https://") { return Err("url がありません".into()) }
                let i = match input["tab"].is_null() { true => self.active, false => self.place(tab()?)? };
                self.tabs[i].host().ok_or("ページのあるタブを tab で指定してください")?.start_download(Some(&url.into()));
                "始めました。downloads で確かめられます".into()
            }
            "files" => {
                let find = word("find").to_lowercase();
                let all: Vec<String> = files().iter().map(|f| f.to_string_lossy().into_owned()).filter(|f| f.to_lowercase().contains(&find)).take(100).collect();
                if all.is_empty() { "ありません".into() } else { all.join("\n").into() }
            }
            "command" => return self.command_for(word("name"), word("id"), input),
            other => return Err(format!("「{other}」はできません")),
        })
    }

    fn command_for(&mut self, name: &str, id: &str, input: &Value) -> Result<Value, String> {
        let chrome = |app: &Self| if app.chrome.get(id).is_some() { Ok(id.to_owned()) } else { Err(format!("「{id}」というChrome拡張機能はありません")) };
        Ok(match name {
            "" => COMMANDS.into(),
            "zoom_in" | "zoom_out" | "zoom_reset" | "mute" | "unmute" => {
                let i = match input["tab"].as_u64() { None => self.active, Some(n) => self.place(n.try_into().map_err(|_| "tab が正しくありません")?)? };
                let h = self.tabs[i].host().ok_or("そのタブにはページがありません")?;
                match name {
                    "zoom_in" => h.set_zoom_level((h.zoom_level() + 0.5).min(8.0)),
                    "zoom_out" => h.set_zoom_level((h.zoom_level() - 0.5).max(-7.0)),
                    "zoom_reset" => h.set_zoom_level(0.0),
                    _ => h.set_audio_muted((name == "mute") as _),
                }
                Value::Null
            }
            "logins" => {
                self.vault.unlock()?;
                let all: Vec<String> = self.vault.all().iter().map(|p| format!("{} {}", p.url, p.user)).collect();
                if all.is_empty() { "ありません".into() } else { all.join("\n").into() }
            }
            "clear_downloads" => { self.store.clear_downloads(); Value::Null }
            "make_default" => crate::standard::make_default()?.into(),
            "chrome_extensions" => {
                let all: Vec<Value> = self.chrome.list.iter().map(|e| json!({ "id": e.id, "name": e.name, "on": e.on })).collect();
                Value::from(all).to_string().into()
            }
            "chrome_on" | "chrome_off" => { let id = chrome(self)?; self.chrome.set_on(&id, name == "chrome_on"); "ページを再読み込みすると反映されます".into() }
            "chrome_remove" => { let id = chrome(self)?; self.chrome.remove(&id); Value::Null }
            "chrome_open" => { let id = chrome(self)?; self.act(Action::OpenChrome(id)); Value::Null }
            "chrome_add" => {
                if id.len() != 32 || !id.bytes().all(|b| (b'a'..=b'p').contains(&b)) { return Err("ChromeウェブストアのID（32文字）を id に入れてください".into()) }
                self.ai.adding = Some(Instant::now());
                self.act(Action::AddFromStore(id.into()));
                "取得しています。chrome_extensions で確かめてください".into()
            }
            "extension_commands" => {
                let all: Vec<String> = self.commands().iter().map(|(e, c)| format!("{e}/{} {}", c.id, c.title)).collect();
                if all.is_empty() { "前に出ているページで使えるものはありません".into() } else { all.join("\n").into() }
            }
            "extension_command" => {
                let (e, c) = self.commands().into_iter().find(|(e, c)| format!("{e}/{}", c.id) == id).ok_or("そのコマンドはありません")?;
                self.act(Action::RunCommand(e, c.id));
                Value::Null
            }
            _ => return Err(format!("「{name}」という操作はありません。使えるもの:\n{COMMANDS}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_some_files() {
        assert!(file("/etc/passwd").is_err() && file("../../etc/passwd").is_err() && file("").is_err());
        assert!(files().iter().all(|f| !f.file_name().unwrap().to_string_lossy().starts_with('.')));
    }
}
