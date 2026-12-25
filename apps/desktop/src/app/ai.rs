//! The app's side of the AI: does on the main thread what drivers ask for, and keeps the conversation.
use super::*;
use crate::link::{self, Server};
use shizuku_core::agent::talk::{self, Brain, MODELS, Say};
use shizuku_core::agent::{self, Driver, Link, Need, Reply, Request, Way};
use shizuku_core::remote::{self, Desk, lan::{Hub, Phones, Seen}, relay::Relay};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// What one of our own dialogs asks the user to type.
#[derive(Clone, PartialEq, Debug)]
pub enum Input {
    /// A bank card that AIs may fill in without seeing it.
    Card,
    Wish,
    Key,
    Local,
    Name,
    Relay,
}

/// Puts the relay of this repository into the user's own account.
pub const DEPLOY: &str = "https://deploy.workers.cloudflare.com/?url=https://github.com/chi20253032/browser/tree/claude/wizardly-allen-7c0nlc/relay";

pub struct Ai {
    pub folder: PathBuf,
    inbox: Receiver<Request>,
    outbox: Sender<Request>,
    stop: Arc<AtomicBool>,
    /// Commands Chromium still works on.
    pending: HashMap<(TabId, i32), Reply>,
    /// Tabs an AI opened.
    pub mine: HashSet<TabId>,
    opened: HashMap<TabId, Vec<TabId>>,
    /// Requests of a page that are still under way.
    busy: HashMap<TabId, HashSet<String>>,
    /// Told to load something, which has not begun yet.
    going: HashMap<TabId, Instant>,
    /// The AI's own cookies, apart from the user's.
    pub context: Option<cef::RequestContext>,
    /// Set by the user alone: nothing is asked, nothing kept apart.
    free: Arc<AtomicBool>,
    /// When an AI last looked at a tab while everything is handed over.
    pub held: HashMap<TabId, Instant>,
    /// Pages whose questions are agreed to for now, and the text they get.
    pub answers: HashMap<TabId, String>,
    /// What pages asked, for the AI.
    pub told: HashMap<TabId, Vec<String>>,
    /// An AI is adding an extension from the store.
    pub adding: Option<Instant>,
    server: Option<Server>,
    hub: Option<Hub>,
    /// What AIs on this computer see of the hub.
    phones: Arc<Mutex<Option<Phones>>>,
    relay: Option<Relay>,
    relay_kept: RelayKept,
    /// Connections as last shown: phones here, the relay, and whether a QR code and a number work.
    seen: (usize, &'static str, bool, bool),
    talk: Option<(Brain, Sender<String>, Receiver<Say>)>,
    pub lines: Vec<Say>,
    pub working: bool,
    pub steps: Vec<Value>,
    key: Option<String>,
    pub model: usize,
    /// Address and model of an AI on this computer; it takes the place of Claude.
    pub local: Option<(String, String)>,
}

#[derive(Default)]
struct RelayKept {
    url: String,
    key: String,
    /// This computer's number at the relay.
    id: String,
}

/// Where phones on the same network find this computer.
fn addresses() -> Vec<String> {
    let mut all: Vec<String> = if_addrs::get_if_addrs().unwrap_or_default().into_iter()
        .filter(|i| !i.is_loopback() && !i.is_link_local() && i.ip().is_ipv4()).map(|i| i.ip().to_string()).collect();
    // Stays the same when the router hands out other addresses.
    all.push(format!("{}.local", computer().trim_end_matches(".local")));
    all
}

fn computer() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

impl Ai {
    pub fn new(data: &std::path::Path) -> Self {
        let folder = data.join("agent");
        if let Err(e) = std::fs::create_dir_all(&folder) { eprintln!("cannot create {}: {e}", folder.display()) }
        let (outbox, inbox) = channel();
        let kept: Value = std::fs::read(folder.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut ai = Self {
            folder, inbox, outbox, stop: Default::default(), pending: HashMap::new(), mine: HashSet::new(), opened: HashMap::new(),
            busy: HashMap::new(), going: HashMap::new(), context: None, free: Arc::new(AtomicBool::new(kept["free"] == true)), held: HashMap::new(), answers: HashMap::new(), told: HashMap::new(), adding: None, server: None, hub: None, phones: Default::default(), relay: None, seen: (0, "", false, false),
            relay_kept: { let t = |k: &str| kept["relay"][k].as_str().unwrap_or_default().to_owned(); RelayKept { url: t("url"), key: t("key"), id: t("id") } }, talk: None, lines: Vec::new(), working: false,
            steps: Vec::new(), key: None,
            model: MODELS.iter().position(|m| kept["model"] == m.0).unwrap_or(0),
            local: Some((kept["url"].as_str().unwrap_or("").to_owned(), kept["local"].as_str().unwrap_or("").to_owned())).filter(|l| !l.0.is_empty()),
        };
        if kept["link"] == true && let Err(e) = ai.allow_others(true) { eprintln!("{e}") }
        if kept["phones"] == true && let Err(e) = ai.use_phones(true) { eprintln!("{e}") }
        if kept["relay"]["on"] == true && let Err(e) = ai.use_relay(true) { eprintln!("{e}") }
        ai
    }

    fn keep(&self) {
        let (url, local) = self.local.clone().unwrap_or_default();
        let text = json!({ "model": MODELS[self.model].0, "url": url, "local": local, "link": self.server.is_some(), "phones": self.hub.is_some(), "free": self.free(),
            "relay": { "url": self.relay_kept.url, "key": self.relay_kept.key, "id": self.relay_kept.id, "on": self.relay.is_some() } }).to_string();
        if let Err(e) = std::fs::write(self.folder.join("settings.json"), text) { eprintln!("cannot save the AI's settings: {e}") }
    }

    fn link(&self) -> Link {
        Link { to: self.outbox.clone(), stop: self.stop.clone(), gone: Default::default(), way: Way::Chromium, free: self.free.clone() }
    }

    pub fn free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }
    pub fn set_free(&mut self, on: bool) {
        self.free.store(on, Ordering::Relaxed);
        self.keep();
    }

    pub fn others_allowed(&self) -> bool {
        self.server.is_some()
    }
    pub fn allow_others(&mut self, on: bool) -> Result<(), String> {
        self.server = None;
        if on {
            // Drivers stopped earlier stay stopped.
            self.stop = Default::default();
            self.talk = None;
            self.server = Some(Server::start(self.link(), self.folder.clone(), self.phones.clone())?);
        }
        self.keep();
        Ok(())
    }

    pub fn phones_on(&self) -> bool {
        self.hub.is_some()
    }
    pub fn use_phones(&mut self, on: bool) -> Result<(), String> {
        *self.phones.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.hub = None;
        if on {
            let hub = Hub::start(&self.folder, computer(), addresses)?;
            *self.phones.lock().unwrap_or_else(|e| e.into_inner()) = Some(hub.phones());
            self.hub = Some(hub);
        }
        self.keep();
        Ok(())
    }
    pub fn phones(&self) -> Vec<Seen> {
        self.hub.as_ref().map(|h| h.phones().list()).unwrap_or_default()
    }
    pub fn forget_phone(&mut self, id: &str) -> Result<(), String> {
        self.hub.as_ref().map_or(Ok(()), |h| h.forget(id))
    }

    pub fn relay_on(&self) -> bool {
        self.relay.is_some()
    }
    pub fn relay_url(&self) -> &str {
        &self.relay_kept.url
    }
    pub fn relay_state(&self) -> &'static str {
        match &self.relay { None => "オフ", Some(r) if r.here() => "接続中", _ => "つながっていません" }
    }
    pub fn relay_problem(&self) -> Option<String> {
        self.relay.as_ref().filter(|r| !r.here())?.problem()
    }
    fn relay_key(&mut self) -> Result<String, String> {
        if self.relay_kept.key.is_empty() {
            self.relay_kept.key = remote::hex(&remote::random::<32>()?);
            self.keep();
        }
        Ok(self.relay_kept.key.clone())
    }
    pub fn use_relay(&mut self, on: bool) -> Result<(), String> {
        self.relay = None;
        if on && !self.relay_kept.url.is_empty() {
            let key = self.relay_key()?;
            if self.relay_kept.id.is_empty() { self.relay_kept.id = remote::hex(&remote::random::<4>()?) }
            // Its own switch: stopping the built-in AI does not end this one's.
            let link = Link { stop: Default::default(), ..self.link() };
            let busy: Arc<std::sync::atomic::AtomicUsize> = Default::default();
            let desk = Desk::new(link, self.folder.clone(), busy.clone());
            self.relay = Some(Relay::start(self.relay_kept.url.clone(), key, self.relay_kept.id.clone(), computer(), desk, busy));
        }
        self.keep();
        Ok(())
    }
    pub fn revoke_relay(&self) -> Result<(), String> {
        self.relay.as_ref().ok_or("中継につながっていません")?.revoke()
    }

    fn key(&mut self) -> Option<String> {
        if self.key.is_none() {
            self.key = keyring::Entry::new("Shizuku", "anthropic").and_then(|e| e.get_password()).ok().filter(|k| !k.is_empty());
        }
        self.key.clone()
    }
    pub fn brain_name(&self) -> &str {
        self.local.as_ref().map_or(MODELS[self.model].1, |l| &l.1)
    }
    pub fn next_model(&mut self) {
        self.local = None;
        self.model = (self.model + 1) % MODELS.len();
        self.keep();
    }

    /// Whether a page behaves as the AI's: no questions, no saved logins, never in front by itself.
    pub fn owns(&self, tab: TabId) -> bool {
        self.mine.contains(&tab)
    }

    pub fn handled(&mut self, tab: TabId, command: i32, answer: Value) {
        let Some(reply) = self.pending.remove(&(tab, command)) else { return };
        let _ = reply.send(match answer.get("error") {
            Some(e) => Err(e["message"].as_str().unwrap_or("失敗しました").to_owned()),
            None => Ok(answer["result"].clone()),
        });
    }
    pub fn traffic(&mut self, tab: TabId, request: String, begins: bool) {
        let all = self.busy.entry(tab).or_default();
        if begins { all.insert(request); } else { all.remove(&request); }
    }
    /// A tab has begun to load.
    pub fn moved(&mut self, tab: TabId) {
        self.going.remove(&tab);
        self.busy.remove(&tab);
    }
    pub fn closed(&mut self, tab: TabId) {
        self.pending.retain(|k, _| k.0 != tab);
        self.mine.remove(&tab);
        self.opened.remove(&tab);
        self.held.remove(&tab);
        self.answers.remove(&tab);
        self.told.remove(&tab);
        self.moved(tab);
    }
    pub fn popup(&mut self, from: TabId, new: TabId) {
        if self.owns(from) { self.mine.insert(new); }
        if self.free() && self.held.contains_key(&from) { self.held.insert(new, Instant::now()); }
        self.opened.entry(from).or_default().push(new);
    }
}

/// Text cut into lines for the panel; wide letters take twice the room.
pub fn fold(text: &str, most: f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (mut now, mut width) = (String::new(), 0.0);
        for c in line.chars() {
            let w = if c.is_ascii() { 0.56 } else { 1.0 };
            if width + w > most { out.push(std::mem::take(&mut now)); width = 0.0; }
            now.push(c);
            width += w;
        }
        if !now.is_empty() { out.push(now) }
    }
    out
}

impl App {
    /// The conversation, one row per line; the flag marks what only tells of progress.
    pub fn ai_lines(&self) -> Vec<(String, bool)> {
        self.ai.lines.iter().flat_map(|s| {
            let (text, small) = match s {
                Say::Doing(t) => (t.clone(), true),
                Say::Answer(t) => (t.clone(), false),
                Say::Problem(t) => (format!("⚠ {t}"), false),
                Say::Done(_) => return Vec::new(),
            };
            fold(&text, 27.0).into_iter().map(|l| (l, small)).collect()
        }).collect()
    }

    pub fn ai_answer(&self) -> Option<String> {
        self.ai.lines.iter().rev().find_map(|s| if let Say::Answer(t) = s { Some(t.clone()) } else { None })
    }

    pub fn ask_input(&mut self, kind: Input) {
        let tab = self.tab().id;
        self.questions.retain(|q| !matches!(q.ask, Ask::Input(_)));
        let secret = matches!(kind, Input::Key | Input::Card);
        self.input.set("");
        self.secret.set("");
        self.questions.push(Question { tab, origin: String::new(), ask: Ask::Input(kind) });
        self.panel = None;
        self.set_focus(if secret { Focus::Secret } else { Focus::Dialog });
    }

    pub fn typed(&mut self, kind: Input) {
        let text = self.input.text.trim().to_owned();
        match kind {
            Input::Wish => if !text.is_empty() { self.wish(text) },
            Input::Key => {
                let key = self.secret.text.trim().to_owned();
                if key.is_empty() { return }
                let kept = keyring::Entry::new("Shizuku", "anthropic").and_then(|e| e.set_password(&key));
                self.ai.key = Some(key);
                self.ai.talk = None;
                self.notify(if kept.is_ok() { "APIキーを保存しました" } else { "この端末の鍵保管庫を使えないので、APIキーは終了するまで有効です" });
            }
            Input::Card => {
                let card = self.secret.text.trim().to_owned();
                let done = if card.is_empty() {
                    super::hands::card_entry().and_then(|e| match e.delete_credential() { Ok(()) | Err(keyring::Error::NoEntry) => Ok("カードを消しました"), Err(e) => Err(e.to_string()) })
                } else {
                    agent::control::card(&card).and_then(|_| super::hands::card_entry()?.set_password(&card).map_err(|e| format!("保存できませんでした: {e}"))).map(|()| "カードを保存しました")
                };
                self.notify(done.map_or_else(|e| e, str::to_owned));
            }
            Input::Local => {
                let mut parts = text.split_whitespace();
                let (Some(url), Some(model)) = (parts.next(), parts.next()) else { return self.notify("アドレスとモデル名を空白で区切って入力してください") };
                // What the AI reads must not leave this computer by mistake.
                let host = display_host(url);
                if !url.starts_with("http://") || !["localhost", "127.0.0.1", "[::1]"].iter().any(|h| host.strip_prefix(h).is_some_and(|r| r.is_empty() || r.starts_with(':'))) {
                    return self.notify("このPCの中のアドレス（http://localhost など）だけ使えます");
                }
                self.ai.local = Some((url.trim_end_matches('/').to_owned(), model.to_owned()));
                self.ai.keep();
                self.notify(format!("{model} を使います"));
            }
            Input::Relay => {
                if text.is_empty() {
                    self.ai.relay_kept.url.clear();
                    self.ai.relay_kept.key.clear();
                    return self.tell(|ai| ai.use_relay(false));
                }
                match remote::relay::address(&text) {
                    Ok(url) => { self.ai.relay_kept.url = url; self.tell(|ai| ai.use_relay(true)); }
                    Err(e) => return self.notify(e),
                }
                self.act(Action::ShowPanel(Panel::Phones));
            }
            Input::Name => {
                let done = agent::save(&self.ai.folder, &text, &self.ai.steps);
                self.notify(done.map_or_else(|e| e, |()| format!("「{text}」を保存しました")));
            }
        }
    }

    /// Changes something about the AI's connections and says what went wrong, if anything.
    pub fn tell(&mut self, change: impl FnOnce(&mut Ai) -> Result<(), String>) {
        if let Err(e) = change(&mut self.ai) { self.notify(e) }
        self.dirty = true;
    }

    fn show(&mut self, title: &str, text: String, qr: Option<crate::canvas::Qr>) {
        let tab = self.tab().id;
        self.questions.retain(|q| !matches!(q.ask, Ask::Show { .. }));
        self.questions.push(Question { tab, origin: String::new(), ask: Ask::Show { title: title.into(), text, qr } });
        self.set_focus(Focus::Page);
    }

    /// Shows the QR code that lets one phone in.
    pub fn invite(&mut self) {
        let k = &self.ai.relay_kept;
        let relay = Some((k.url.clone(), k.key.clone())).filter(|r| !r.0.is_empty() && !r.1.is_empty());
        let Some(hub) = &self.ai.hub else { return };
        match hub.invite(relay).and_then(|t| crate::canvas::Qr::new(&t)) {
            Ok(qr) => self.show("スマホを追加", "スマホのShizukuで、AI →「PCとつなぐ」からこのコードを読み取ってください。5分間、1台だけ使えます。人に見せないでください".into(), Some(qr)),
            Err(e) => self.notify(e),
        }
    }

    pub fn copy_relay_key(&mut self) {
        match self.ai.relay_key() {
            Ok(k) => { set_clipboard(&k); self.notify("鍵をコピーしました。中継を作るときに DEVICE_KEY に貼り付けてください") }
            Err(e) => self.notify(e),
        }
    }

    pub fn show_login(&mut self) {
        let code = match &self.ai.relay { Some(r) if r.here() => r.login(), _ => Err("先に中継につないでください".into()) };
        match code {
            Ok(c) => self.show(&format!("ログイン番号  {} {}", &c[..4], &c[4..]), "Claudeのアプリで中継に接続すると出るページに、この番号を入れてください。10分間、1回だけ使えます。自分で始めた接続でなければ、入れないでください".into(), None),
            Err(e) => self.notify(e),
        }
    }

    /// Gives the AI something to do.
    pub fn wish(&mut self, text: String) {
        if self.ai.working { return self.notify("AIは前の依頼を進めています") }
        let brain = match (self.ai.local.clone(), self.ai.key()) {
            (Some((url, model)), _) => Brain::Local { url, model },
            (None, Some(key)) => Brain::Claude { model: MODELS[self.ai.model].0.into(), key },
            (None, None) => {
                self.notify("先にAPIキーを入れてください");
                return self.ask_input(Input::Key);
            }
        };
        if self.ai.stop.load(Ordering::Relaxed) { self.ai.stop = Default::default(); self.ai.talk = None; }
        if self.ai.talk.as_ref().is_none_or(|t| t.0 != brain) {
            let (wishes, wished) = channel();
            let (say, said) = channel();
            let driver = Driver::new(self.ai.link(), self.ai.folder.clone(), self.ai.brain_name());
            let mind = brain.clone();
            std::thread::spawn(move || talk::run(mind, driver, wished, say));
            self.ai.talk = Some((brain, wishes, said));
            self.ai.lines.clear();
        }
        self.ai.lines.push(Say::Doing(format!("あなた: {text}")));
        self.ai.steps.clear();
        self.ai.working = self.ai.talk.as_ref().is_some_and(|t| t.1.send(text).is_ok());
        self.act(Action::ShowPanel(Panel::Ai));
        self.panel_scroll = f32::MAX;
    }

    /// Repeats saved steps; no AI takes part.
    pub fn run_saved(&mut self, name: String) {
        if self.ai.working { return self.notify("AIは前の依頼を進めています") }
        if self.ai.stop.load(Ordering::Relaxed) { self.ai.stop = Default::default() }
        let (say, said) = channel();
        let mut driver = Driver::new(self.ai.link(), self.ai.folder.clone(), "保存した手順");
        self.ai.lines = vec![Say::Doing(format!("手順「{name}」を実行"))];
        self.ai.steps.clear();
        self.ai.working = true;
        std::thread::spawn(move || {
            let start = Instant::now();
            let _ = say.send(match driver.replay(&name) {
                Ok(text) => Say::Answer(format!("{:.1}秒で終わりました\n{text}", start.elapsed().as_secs_f32())),
                Err(e) => Say::Problem(e),
            });
            let _ = say.send(Say::Done(Vec::new()));
        });
        // Another conversation starts afresh after this.
        self.ai.talk = Some((Brain::Local { url: String::new(), model: String::new() }, channel().0, said));
        self.act(Action::ShowPanel(Panel::Ai));
    }

    pub fn stop_ai(&mut self) {
        self.ai.stop.store(true, Ordering::Relaxed);
        for q in self.questions.extract_if(.., |q| matches!(q.ask, Ask::Agent { .. })) { q.ask.answer(false, "", "") }
        if self.ai.server.take().is_some() | self.ai.relay.take().is_some() {
            self.ai.keep();
            self.notify("AIを止め、ほかのAIからの操作もオフにしました");
        }
        self.dirty = true;
    }

    pub fn stop_ai_for_good(&mut self) {
        self.ai.stop.store(true, Ordering::Relaxed);
        self.ai.server = None;
        self.ai.hub = None;
        self.ai.relay = None;
        self.ai.pending.clear();
    }

    pub fn handle_ai(&mut self) {
        let lines = (self.ai.phones().iter().filter(|p| p.here).count(), self.ai.relay_state(), self.ai.hub.as_ref().is_some_and(Hub::inviting),
                     self.ai.relay.as_ref().is_some_and(Relay::logging_in));
        if lines != self.ai.seen {
            // The code has been read, or is too old.
            if self.ai.seen.2 && !lines.2 {
                self.questions.retain(|q| !matches!(q.ask, Ask::Show { qr: Some(_), .. }));
                if lines.0 > self.ai.seen.0 { self.notify("スマホとつながりました") }
            }
            if self.ai.seen.3 && !lines.3 { self.questions.retain(|q| !matches!(q.ask, Ask::Show { qr: None, .. })) }
            self.ai.seen = lines;
            self.dirty = true;
        }
        while let Ok(Request { need, reply }) = self.ai.inbox.try_recv() {
            if let Err(e) = self.serve(need, &reply) { let _ = reply.send(Err(e)); }
        }
        let asked = self.questions.len();
        self.questions.retain(|q| !matches!(&q.ask, Ask::Agent { waits, .. } if waits.strong_count() == 0));
        self.dirty |= self.questions.len() != asked;
        let said: Vec<Say> = self.ai.talk.as_ref().map(|t| t.2.try_iter().collect()).unwrap_or_default();
        for s in said {
            match s {
                Say::Done(steps) => {
                    self.ai.working = false;
                    self.ai.steps = steps;
                    if self.panel != Some(Panel::Ai) { self.notify("AIの作業が終わりました") }
                }
                other => self.ai.lines.push(other),
            }
            self.panel_scroll = if self.panel == Some(Panel::Ai) { f32::MAX } else { self.panel_scroll };
            self.dirty = true;
        }
    }

    pub(super) fn place(&self, tab: TabId) -> Result<usize, String> {
        self.tabs.iter().position(|t| t.id == tab).ok_or_else(|| "そのタブはもうありません".into())
    }

    /// Lets us talk to a page over Chromium's developer protocol.
    pub fn attach_ai(&mut self, i: usize) -> Result<(), String> {
        let Some(screen) = &self.screen else { return Err("まだ準備中です".into()) };
        let tab = &mut self.tabs[i];
        let host = tab.host().ok_or("ページを開始できませんでした")?;
        let fresh = tab.worlds.is_none();
        let w = tab.worlds.get_or_insert_with(|| Worlds::attach(tab.id, &screen.host, &tab.pixels, &host));
        let ours = self.ai.owns(tab.id) || self.ai.held.contains_key(&tab.id);
        if fresh || ours {
            w.send(&host, "Network.enable", json!({}));
        }
        if ours {
            // A page behind others is as lively as the one in front.
            w.send(&host, "Emulation.setFocusEmulationEnabled", json!({ "enabled": true }));
        }
        Ok(())
    }

    fn serve(&mut self, need: Need, reply: &Reply) -> Result<(), String> {
        let answer = match need {
            Need::Open { url, own, private } => {
                if self.tabs.len() > 60 { return Err("タブが多すぎます。使い終わったものを閉じてください".into()) }
                let i = self.add_tab(&url, "", !own || private, self.tabs.len());
                let id = self.tabs[i].id;
                // Handed over, it is a tab like any other.
                if self.ai.free() { self.ai.held.insert(id, Instant::now()); } else { self.ai.mine.insert(id); }
                self.ai.going.insert(id, Instant::now());
                self.ensure_browser(i);
                self.attach_ai(i)?;
                self.dirty = true;
                id.into()
            }
            Need::Current => {
                // The page under the AI's own tabs is the one the user means.
                let t = Some(self.tab()).filter(|t| !self.ai.owns(t.id)).ok_or("利用者のページが前に出ていません")?;
                if t.private && !self.ai.free() { return Err("プライベートタブは使えません".into()) }
                if !t.url.starts_with("http") { return Err("操作できるページが開かれていません".into()) }
                let answer = json!({ "tab": t.id, "url": t.url });
                if self.ai.free() { let id = t.id; self.ai.held.insert(id, Instant::now()); }
                self.attach_ai(self.active)?;
                answer
            }
            Need::Look(tab) => {
                self.place(tab)?;
                if self.ai.free() {
                    self.ai.held.insert(tab, Instant::now());
                    self.answer_waiting_pages(tab);
                }
                let dialogs = self.ai.told.remove(&tab).unwrap_or_default();
                let t = &self.tabs[self.place(tab)?];
                // What Chromium shows counts, not what was asked for.
                let url = t.browser.as_ref().and_then(|b| b.main_frame()).map(|f| engine::owned(&f.url())).unwrap_or_default();
                let blank = url.is_empty() || url == "about:blank" || t.worlds.as_ref().is_some_and(|w| w.first.is_some());
                let going = self.ai.going.get(&tab).is_some_and(|g| g.elapsed() < Duration::from_secs(5));
                json!({
                    "url": url, "loading": t.loading || going, "error": t.error, "blank": blank || going,
                    "dialogs": dialogs, "busy": self.ai.busy.get(&tab).map_or(0, HashSet::len), "opened": self.ai.opened.remove(&tab).unwrap_or_default(),
                })
            }
            Need::Go { tab, url } => {
                let i = self.place(tab)?;
                self.tabs[i].error = None;
                self.ai.going.insert(tab, Instant::now());
                let frame = self.tabs[i].browser.as_ref().and_then(|b| b.main_frame()).ok_or("ページがありません")?;
                frame.load_url(Some(&url.as_str().into()));
                Value::Null
            }
            Need::Close(tab) => {
                let i = self.place(tab)?;
                if self.tabs.len() == 1 { self.add_tab("", "", false, 1); }
                self.close(i);
                Value::Null
            }
            Need::Take(tab) => {
                let i = self.place(tab)?;
                if self.tabs[i].url.is_empty() { return Err("そのタブにはページがありません".into()) }
                self.ai.held.insert(tab, Instant::now());
                if self.tabs[i].browser.is_none() { self.ai.going.insert(tab, Instant::now()); }
                self.ensure_browser(i);
                self.attach_ai(i)?;
                Value::Null
            }
            Need::Dialog { tab, yes, text } => {
                if yes { self.ai.answers.insert(tab, text); } else { self.ai.answers.remove(&tab); }
                Value::Null
            }
            Need::Secret { url, card } => self.secret_for(&url, card)?,
            Need::File(name) => super::hands::file(&name)?,
            Need::Control(input) => self.control(&input)?,
            Need::Command { tab, method, params } => {
                let t = &self.tabs[self.place(tab)?];
                let (Some(w), Some(host)) = (&t.worlds, t.host()) else { return Err("ページが止まっています".into()) };
                let id = w.send(&host, method, params);
                self.ai.pending.insert((tab, id), reply.clone());
                return Ok(());
            }
            Need::Eval { .. } | Need::Shot(_) | Need::Fetch { .. } => return Err("できません".into()),
            Need::Ask { title, text, waits } => {
                self.questions.push(Question { tab: 0, origin: String::new(), ask: Ask::Agent { title, text, reply: reply.clone(), waits } });
                self.set_focus(Focus::Page);
                if let Some(s) = &self.screen {
                    s.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
                }
                return Ok(());
            }
        };
        let _ = reply.send(Ok(answer));
        Ok(())
    }

    pub fn copy_link_setup(&mut self) {
        set_clipboard(&link::setup());
        self.notify("設定をコピーしました。使いたいAIの設定ファイルに貼り付けてください");
    }
}
