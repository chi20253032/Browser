//! What Chrome extensions see of the browser, and what they may do to it. The other end is chrome.js.
use super::*;
use crate::chrome::Installed;
use serde_json::{Value, json};
use shizuku_core::pattern::Pattern;

/// As wide as Chrome makes it.
const SIDE: f32 = 360.0;

/// Not a tab: extensions still see the page below as the active one.
pub struct Popup {
    pub id: TabId,
    pub extension: String,
    pub url: String,
    pub browser: cef::Browser,
    pub pixels: Rc<Pixels>,
}

/// A tab as Chrome extensions see it.
#[derive(Clone, PartialEq)]
pub struct Shown {
    tab: TabId,
    id: i32,
    index: usize,
    active: bool,
    loading: bool,
    /// Restored, but not started yet.
    asleep: bool,
    url: String,
    title: String,
}

impl Shown {
    fn json(&self, sees: bool) -> Value {
        let mut v = json!({
            "id": self.id, "index": self.index, "windowId": 1, "active": self.active, "highlighted": self.active,
            "selected": self.active, "pinned": false, "incognito": false, "discarded": self.asleep, "frozen": false, "audible": false,
            "autoDiscardable": true, "groupId": -1, "mutedInfo": { "muted": false },
            "status": if self.asleep { "unloaded" } else if self.loading { "loading" } else { "complete" },
        });
        if sees { v["url"] = self.url.as_str().into(); v["title"] = self.title.as_str().into(); }
        v
    }
}

/// Who asked: the background of an extension, or one of its pages.
#[derive(Clone)]
pub enum Caller {
    Worker(String),
    Page(cef::Frame),
}

/// A question that takes longer to answer.
pub struct Waiting {
    caller: Caller,
    n: i64,
    tab: TabId,
    what: Wanted,
    since: Instant,
}

enum Wanted {
    /// The tab, once it has a number.
    Tab,
    /// The address a login ends at.
    Login(String),
    Picture { command: i32, kind: &'static str },
}

type Reply = Result<Value, String>;

impl App {
    fn reply(&mut self, caller: &Caller, n: i64, result: Reply) {
        let (ok, value) = match result { Ok(v) => (true, v), Err(e) => (false, e.into()) };
        self.run(caller, &format!("__shizukuReply({n},{ok},{value})"));
        self.dirty = true;
    }
    fn run(&mut self, caller: &Caller, code: &str) {
        match caller {
            Caller::Worker(session) => self.chrome.tell(session, code),
            Caller::Page(frame) => frame.execute_java_script(Some(&code.into()), None, 0),
        }
    }
    /// Reports an event to the background and the open popup of one extension.
    fn tell_chrome(&mut self, id: &str, code: &str) {
        for (session, e) in self.chrome.sessions() {
            if e == id { self.chrome.tell(&session, code) }
        }
        for f in [&self.popup, &self.side].into_iter().flatten().filter(|p| p.extension == id).filter_map(|p| p.browser.main_frame()) {
            f.execute_java_script(Some(&code.into()), None, 0);
        }
    }

    fn shown_tabs(&self) -> Vec<Shown> {
        let front = self.tabs.get(self.active).map(|t| t.id);
        self.tabs.iter().filter(|t| !t.private).filter_map(|t| {
            let asleep = t.browser.is_none();
            let id = if asleep { 1_900_000_000 + t.id as i32 } else { self.chrome.number(t.target.as_ref()?)? };
            Some((t, id, asleep))
        }).enumerate().map(|(index, (t, id, asleep))| Shown {
            tab: t.id, id, index, active: Some(t.id) == front, loading: t.loading, asleep, url: t.url.clone(), title: t.title.clone(),
        }).collect()
    }
    fn front(&self) -> Option<Shown> {
        self.shown_tabs().into_iter().find(|t| t.active)
    }
    fn spot(&self, tab: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab)
    }

    // ---- The button ----

    pub(super) fn press_chrome(&mut self, id: &str) {
        let Some(e) = self.chrome.get(id).cloned() else { return };
        let tab = self.front();
        let number = tab.as_ref().map_or(0, |t| t.id as i64);
        if self.chrome.face(id, number, |f| f.side.then_some(())).is_some() && e.side.is_some() {
            // The button that opened it closes it.
            if self.side.as_ref().is_some_and(|p| p.extension == id) { return self.close_side() }
            return self.open_side(&e, None);
        }
        let popup = self.chrome.face(id, number, |f| f.popup.clone()).or_else(|| e.popup.as_ref().map(|p| e.url(p)));
        match popup.filter(|p| !p.is_empty()) {
            Some(url) => self.open_popup(id, url),
            None if self.chrome.sessions().iter().any(|(_, s)| s == id) => {
                self.panel = None;
                let view = tab.map_or(Value::Null, |t| t.json(e.sees(&t.url) || e.may("activeTab")));
                self.tell_chrome(id, &format!("__shizukuEvent(\"onClicked\",{})", json!([view])));
            }
            None => self.notify("この拡張機能に開く画面はありません。ページの中で働きます"),
        }
    }

    fn open_side(&mut self, e: &Installed, page: Option<&str>) {
        match page.or(e.side.as_deref()) {
            Some(p) => self.show_side(&e.id, if p.contains("://") { p.to_owned() } else { e.url(p.trim_start_matches('/')) }),
            None => self.notify("この拡張機能にサイドパネルはありません"),
        }
    }

    pub fn badge(&self, id: &str) -> String {
        let tab = self.front().map_or(0, |t| t.id as i64);
        self.chrome.face(id, tab, |f| Some(f.badge.clone()).filter(|b| !b.is_empty())).unwrap_or_default()
    }

    // ---- Menu, keys and address bar ----

    /// Entries of extensions that fit what was clicked.
    pub fn chrome_menu(&self, m: &ContextMenu) -> Vec<(String, Action)> {
        let Some(tab) = self.front() else { return Vec::new() };
        let mut kinds = Vec::new();
        if !m.link.is_empty() { kinds.push("link") }
        if !m.image.is_empty() { kinds.push("image") }
        if !m.selection.is_empty() { kinds.push("selection") }
        if m.editable { kinds.push("editable") }
        if kinds.is_empty() { kinds.push("page") }
        kinds.push("all");
        let texts = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect() };
        let fits = |v: &Value, url: &str| {
            let all = texts(v);
            all.is_empty() || all.iter().filter_map(|p| Pattern::parse(p)).any(|p| p.matches(url))
        };
        let target = if m.image.is_empty() { &m.link } else { &m.image };
        let mut out = Vec::new();
        for e in self.chrome.list.iter().filter(|e| e.on) {
            let items = self.chrome.menu(&e.id);
            for i in items {
                let wanted = texts(&i["contexts"]);
                let wanted = if wanted.is_empty() { vec!["page".to_owned()] } else { wanted };
                let parent = |i: &Value| items.iter().find(|p| !i["parentId"].is_null() && p["id"] == i["parentId"]);
                if i["visible"] == false || i["enabled"] == false || i["type"] == "separator"
                    || items.iter().any(|c| c["parentId"] == i["id"])
                    || !wanted.iter().any(|w| kinds.contains(&w.as_str()))
                    || !fits(&i["documentUrlPatterns"], &tab.url)
                    || !target.is_empty() && !fits(&i["targetUrlPatterns"], target) { continue }
                let title = |i: &Value| {
                    let short: String = m.selection.chars().take(20).collect();
                    i["title"].as_str().unwrap_or_default().replace("%s", &short).replace("&&", "\0").replace('&', "").replace('\0', "&")
                };
                let mut name = title(i);
                if let Some(p) = parent(i) { name = format!("{} › {name}", title(p)) }
                if i["checked"] == true { name = format!("✓ {name}") }
                out.push((name, Action::ChromeMenu(e.id.clone(), i["id"].to_string())));
            }
        }
        out
    }

    pub(super) fn chose_chrome(&mut self, id: &str, item: &str) {
        let Some(m) = self.context.take() else { return };
        let (Some(tab), Some(e)) = (self.front(), self.chrome.get(id).cloned()) else { return };
        let mut items = self.chrome.menu(id).to_vec();
        let Some(at) = items.iter().position(|i| i["id"].to_string() == item) else { return };
        let mut info = json!({ "menuItemId": items[at]["id"], "pageUrl": tab.url, "editable": m.editable });
        for (k, v) in [("linkUrl", &m.link), ("selectionText", &m.selection), ("srcUrl", &m.image)] {
            if !v.is_empty() { info[k] = v.as_str().into() }
        }
        if !m.image.is_empty() { info["mediaType"] = "image".into() }
        if !items[at]["parentId"].is_null() { info["parentMenuItemId"] = items[at]["parentId"].clone() }
        let was = items[at]["checked"] == true;
        if let Some(kind @ ("checkbox" | "radio")) = items[at]["type"].as_str() {
            let radio = kind == "radio";
            let parent = items[at]["parentId"].clone();
            if radio {
                for i in items.iter_mut().filter(|i| i["type"] == "radio" && i["parentId"] == parent) { i["checked"] = false.into() }
            }
            items[at]["checked"] = (radio || !was).into();
            (info["wasChecked"], info["checked"]) = (was.into(), (radio || !was).into());
            self.chrome.set_menu(id, items);
        }
        let view = tab.json(e.sees(&tab.url) || e.may("activeTab"));
        self.tell_chrome(id, &format!("__shizukuEvent(\"onMenu\",{})", json!([info, view])));
    }

    pub(super) fn chrome_shortcut(&self, e: &KeyEvent) -> Option<Action> {
        let m = self.modifiers;
        let mac = cfg!(target_os = "macos");
        if !(m.control_key() || m.alt_key() || m.super_key()) || self.chrome.list.is_empty() { return None }
        let key = match &e.logical_key {
            Key::Character(c) => match c.as_str() { "," | "<" => "Comma".into(), "." | ">" => "Period".into(), c => c.to_uppercase() },
            Key::Named(k) => match k {
                NamedKey::Space => "Space".into(), NamedKey::ArrowUp => "Up".into(), NamedKey::ArrowDown => "Down".into(),
                NamedKey::ArrowLeft => "Left".into(), NamedKey::ArrowRight => "Right".into(),
                k => format!("{k:?}"),
            },
            _ => return None,
        };
        let mut pressed = String::new();
        if if mac { m.super_key() } else { m.control_key() } { pressed += "Ctrl+" }
        if mac && m.control_key() { pressed += "MacCtrl+" }
        if m.alt_key() { pressed += "Alt+" }
        if m.shift_key() { pressed += "Shift+" }
        pressed += &key;
        self.chrome.list.iter().filter(|e| e.on)
            .find_map(|e| Some(Action::ChromeKey(e.id.clone(), e.keys.iter().find(|(_, k)| *k == pressed)?.0.clone())))
    }

    pub(super) fn chrome_key(&mut self, id: &str, name: &str) {
        match name {
            "_execute_action" => self.press_chrome(id),
            "_execute_side_panel" => if let Some(e) = self.chrome.get(id).cloned() { self.open_side(&e, None) },
            _ => {
                let Some(e) = self.chrome.get(id).cloned() else { return };
                let view = self.front().map_or(Value::Null, |t| t.json(e.sees(&t.url) || e.may("activeTab")));
                self.tell_chrome(id, &format!("__shizukuEvent(\"onCommand\",{})", json!([name, view])));
            }
        }
    }

    /// Whether what is in the address bar calls an extension.
    pub(super) fn called_chrome(&mut self) -> bool {
        let Some((word, rest)) = self.address.text.split_once(' ') else { return false };
        let Some(id) = self.chrome.list.iter().find(|e| e.on && e.keyword.as_deref() == Some(word)).map(|e| e.id.clone()) else { return false };
        let code = format!("__shizukuEvent(\"onInputEntered\",{})", json!([rest.trim(), "currentTab"]));
        self.set_focus(Focus::Page);
        self.tell_chrome(&id, &code);
        true
    }

    // ---- The popup ----

    fn open_popup(&mut self, id: &str, url: String) {
        self.close_popup();
        self.panel = None;
        self.set_focus(Focus::Page);
        let Some(screen) = &self.screen else { return };
        let (tab, pixels) = (self.next_id, Rc::<Pixels>::default());
        self.next_id += 1;
        pixels.size.set(Some((360, 240)));
        let Some(browser) = engine::open(tab, &screen.host, &pixels, &url, None) else {
            return self.notify("拡張機能の画面を開けませんでした");
        };
        if let Some(h) = self.page_host() { h.set_focus(0) }
        if let Some(h) = browser.host() { engine::set_dark(&h, self.was_dark); h.set_focus(1) }
        self.popup = Some(Popup { id: tab, extension: id.into(), url, browser, pixels });
    }

    pub(super) fn close_popup(&mut self) {
        let Some(popup) = self.popup.take() else { return };
        self.end_popup(popup);
        if let Some(h) = self.key_host() { h.set_focus((self.focus == Focus::Page) as _) }
    }

    fn show_side(&mut self, id: &str, url: String) {
        self.close_popup();
        if self.side.as_ref().is_some_and(|p| p.extension == id && p.url == url) { return }
        self.close_side();
        self.panel = None;
        let Some(screen) = &self.screen else { return };
        let (tab, pixels) = (self.next_id, Rc::<Pixels>::default());
        self.next_id += 1;
        pixels.size.set(Some((SIDE as i32, 600)));
        let Some(browser) = engine::open(tab, &screen.host, &pixels, &url, None) else {
            return self.notify("拡張機能の画面を開けませんでした");
        };
        if let Some(h) = browser.host() { engine::set_dark(&h, self.was_dark) }
        self.side = Some(Popup { id: tab, extension: id.into(), url, browser, pixels });
        self.resized();
    }

    pub(super) fn close_side(&mut self) {
        if self.side.is_none() { return }
        self.keys_to_side(false);
        self.side_mouse = false;
        if let Some(side) = self.side.take() { self.end_popup(side) }
        self.resized();
    }

    fn end_popup(&mut self, popup: Popup) {
        for q in self.questions.extract_if(.., |q| q.tab == popup.id) {
            q.ask.answer(false, "", "");
        }
        if let Some(h) = popup.browser.host() { h.close_browser(1) }
        self.dirty = true;
    }

    /// How much of the window the side panel takes.
    pub fn side_width(&self, w: f32) -> f32 {
        if self.side.is_some() && !self.fullscreen { SIDE.min(w * 0.6).round() } else { 0.0 }
    }

    pub fn side_name(&self) -> Option<&str> {
        Some(&self.chrome.get(&self.side.as_ref()?.extension)?.name)
    }

    /// Where the popup's page goes, below the button of the extensions.
    pub fn popup_area(&self, w: f32, h: f32) -> Option<Rect> {
        let (pw, ph) = self.popup.as_ref()?.pixels.size.get()?;
        let (pw, ph) = ((pw as f32).min(w - 40.0), (ph as f32).min(h - HEADER - 40.0));
        Some(Rect::new(w - pw - 22.0, HEADER + 20.0, pw, ph))
    }

    pub(super) fn popup_event(&mut self, event: Event, side: bool) {
        self.dirty = true;
        let Some(popup) = (if side { &self.side } else { &self.popup }) else { return };
        let close = if side { Self::close_side } else { Self::close_popup };
        match event {
            Event::Closed => close(self),
            Event::Crashed => {
                close(self);
                self.notify("拡張機能の画面が停止しました");
            }
            Event::Failed(problem) => {
                close(self);
                self.notify(problem);
            }
            Event::Cursor(kind) => self.cursor = cursor_icon(kind),
            Event::OpenTab { url, background } => {
                let i = self.add_tab(&url, "", false, self.active + 1);
                if background { self.ensure_browser(i) } else { self.select(i) }
            }
            Event::Ask { origin, ask } => {
                let id = popup.id;
                if let Ask::Prompt { default, .. } = &ask { self.input.set(default) }
                let prompt = matches!(ask, Ask::Prompt { .. });
                self.questions.push(Question { tab: id, origin, ask });
                if prompt { self.set_focus(Focus::Dialog) }
            }
            Event::Page { frame, url, text, .. } => {
                if let Some(id) = url.strip_prefix("chrome-extension://").and_then(|u| u.split('/').next()) {
                    self.chrome_call(id, &text, Caller::Page(frame));
                }
            }
            Event::Caret(r) => if let (Some(s), Some(at)) = (&self.screen, if side { self.side_place() } else { self.popup_rect() }) {
                s.window.set_ime_cursor_area(LogicalPosition::new(at.x + r.x as f32, at.y + r.y as f32),
                                             LogicalSize::new(r.width.max(1), r.height.max(1)));
            },
            Event::Withdraw => { let id = popup.id; self.questions.retain(|q| q.tab != id) }
            _ => {}
        }
    }

    // ---- What happens ----

    pub(super) fn handle_chrome(&mut self) {
        if !self.chrome.works() || self.tabs.is_empty() { return }
        let (calls, messages) = self.chrome.poll();
        for m in messages { self.notify(m) }
        for c in calls { self.chrome_call(&c.extension, &c.text, Caller::Worker(c.session)) }
        let package = self.screen.as_ref().and_then(|s| s.remote.package.lock().ok()?.take());
        match package {
            Some((id, Some(data))) => match chrome::unpack(&data, Some(&id)) {
                Ok(offer) if self.ai.free() && self.ai.adding.take().is_some_and(|t| t.elapsed() < Duration::from_secs(60)) => {
                    let name = offer.name.clone();
                    let done = self.chrome.accept(offer);
                    self.notify(done.map_or_else(|e| e, |()| format!("「{name}」を追加しました")));
                }
                Ok(offer) => self.ask(Ask::Chrome(offer.into())),
                Err(problem) => self.notify(problem),
            },
            Some((_, None)) => self.notify("拡張機能を取得できませんでした"),
            None => {}
        }
        if self.side.as_ref().is_some_and(|p| self.chrome.get(&p.extension).is_none_or(|e| !e.on)) { self.close_side() }
        if self.chrome.list.is_empty() { return }
        self.number_tabs();
        self.answer_waiting();
        let now = Instant::now();
        if now - self.told.1 < Duration::from_millis(50) { return }
        let shown = self.shown_tabs();
        let old = std::mem::replace(&mut self.told, (shown, now)).0;
        if old != self.told.0 { self.tell_tabs(&old) }
    }

    fn number_tabs(&mut self) {
        let Some(screen) = &self.screen else { return };
        let mut unknown = false;
        for tab in self.tabs.iter_mut().filter(|t| !t.private) {
            let Some(host) = tab.host() else { continue };
            if tab.link.is_none() {
                let link = engine::Link::attach(tab.id, &screen.host, &tab.pixels, &host);
                link.ask(&host, "Target.getTargetInfo", json!({}));
                tab.link = Some(link);
            }
            unknown |= tab.target.as_ref().is_some_and(|t| self.chrome.number(t).is_none());
        }
        if unknown { self.chrome.look_up() }
    }

    pub(super) fn answered(&mut self, i: usize, command: i32, answer: &Value) {
        let result = &answer["result"];
        if let Some(id) = result["targetInfo"]["targetId"].as_str() { self.tabs[i].target = Some(id.to_owned()) }
        let tab = self.tabs[i].id;
        let Some(at) = self.waiting.iter().position(|w| w.tab == tab && matches!(w.what, Wanted::Picture { command: c, .. } if c == command)) else { return };
        let w = self.waiting.remove(at);
        let Wanted::Picture { kind, .. } = w.what else { return };
        let picture = result["data"].as_str().map(|d| format!("data:image/{kind};base64,{d}").into());
        self.reply(&w.caller, w.n, picture.ok_or("撮影できませんでした".into()));
    }

    fn answer_waiting(&mut self) {
        for w in std::mem::take(&mut self.waiting) {
            let late = w.since.elapsed() > Duration::from_secs(5);
            let place = self.spot(w.tab);
            let result = match &w.what {
                Wanted::Tab => match self.shown_tabs().into_iter().find(|t| t.tab == w.tab) {
                    Some(t) => Ok(t.json(true)),
                    None if late || place.is_none() => Err("タブを開けませんでした".into()),
                    None => { self.waiting.push(w); continue }
                },
                Wanted::Login(end) => {
                    let now = self.screen.as_ref().and_then(|s| s.remote.asked(w.tab));
                    match (now.filter(|u| u.starts_with(end)), place) {
                        (Some(url), i) => { if let Some(i) = i { self.close(i) } Ok(url.into()) }
                        (None, None) => Err("The user did not approve access.".into()),
                        _ => { self.waiting.push(w); continue }
                    }
                }
                Wanted::Picture { .. } if late || place.is_none() => Err("撮影できませんでした".into()),
                Wanted::Picture { .. } => { self.waiting.push(w); continue }
            };
            self.reply(&w.caller, w.n, result);
        }
    }

    /// Reports what changed to every extension.
    fn tell_tabs(&mut self, old: &[Shown]) {
        let new = self.told.0.clone();
        for e in self.chrome.list.clone().into_iter().filter(|e| e.on) {
            let mut events = Vec::new();
            for t in &new {
                let view = t.json(e.sees(&t.url));
                match old.iter().find(|o| o.id == t.id) {
                    None => events.push(("onCreated", json!([view]))),
                    Some(o) => {
                        let mut change = json!({});
                        if o.loading != t.loading || o.url != t.url { change["status"] = view["status"].clone() }
                        if o.url != t.url && e.sees(&t.url) { change["url"] = view["url"].clone() }
                        if o.title != t.title && e.sees(&t.url) { change["title"] = view["title"].clone() }
                        if change != json!({}) { events.push(("onUpdated", json!([t.id, change, view]))) }
                    }
                }
                if t.active && !old.iter().any(|o| o.id == t.id && o.active) {
                    events.push(("onActivated", json!([{ "tabId": t.id, "windowId": 1 }])));
                }
            }
            for o in old.iter().filter(|o| !new.iter().any(|t| t.id == o.id)) {
                events.push(("onRemoved", json!([o.id, { "windowId": 1, "isWindowClosing": false }])));
            }
            let code: String = events.iter().map(|(name, args)| format!("__shizukuEvent({name:?},{args});")).collect();
            if !code.is_empty() { self.tell_chrome(&e.id, &code) }
        }
    }

    // ---- What extensions ask for ----

    /// Carries out one of the functions of chrome.js.
    pub(super) fn chrome_call(&mut self, extension: &str, text: &str, caller: Caller) {
        let Ok(m) = serde_json::from_str::<Value>(text) else { return };
        let (Some(n), Some(op), Some(e)) = (m["n"].as_i64(), m["op"].as_str(), self.chrome.get(extension).cloned()) else { return };
        if let Some(result) = self.chrome_does(&e, op, &m["args"], &caller, n).transpose() { self.reply(&caller, n, result) }
    }

    /// Nothing means that the answer comes later.
    fn chrome_does(&mut self, e: &Installed, op: &str, args: &Value, caller: &Caller, n: i64) -> Result<Option<Value>, String> {
        let done = Ok(Some(Value::Null));
        let need = |what: &str| if e.may(what) { Ok(()) } else { Err(format!("この拡張機能には {what} の許可がありません")) };
        let word = |k: &str| args[k].as_str().unwrap_or_default();
        // Extensions open what a page could open too, and their own pages.
        let address = |v: &Value| match v.as_str() {
            None => Ok(None),
            Some(u) if u.starts_with("http://") || u.starts_with("https://") || u == "about:blank" || u.starts_with(&e.url("")) => Ok(Some(u.to_owned())),
            Some(_) => Err("この種類のアドレスは開けません".to_owned()),
        };
        let own = |v: &Value| v.as_str().filter(|u| u.is_empty() || u.starts_with(&e.url(""))).map(str::to_owned);
        let target = args["id"].as_i64();
        let found = self.shown_tabs().into_iter().find(|t| Some(t.id as i64) == target);
        let place = found.as_ref().and_then(|t| self.spot(t.tab)).ok_or_else(|| "タブが見つかりません".to_owned());
        let later = |app: &mut Self, tab, what| {
            app.waiting.push(Waiting { caller: caller.clone(), n, tab, what, since: Instant::now() });
            Ok(None)
        };
        match op {
            "hello" => done,
            "tabs" => Ok(Some(self.shown_tabs().iter().map(|t| t.json(e.sees(&t.url))).collect())),
            "current" => {
                let Caller::Page(frame) = caller else { return done };
                let id = frame.browser().map(|b| b.identifier());
                let tab = self.tabs.iter().find(|t| t.browser.as_ref().map(|b| b.identifier()) == id).map(|t| t.id);
                Ok(Some(self.shown_tabs().iter().find(|t| Some(t.tab) == tab).map_or(Value::Null, |t| t.json(true))))
            }
            "create" => {
                let url = address(&args["url"])?.unwrap_or_default();
                let at = args["index"].as_u64().map_or(self.active + 1, |i| i as usize);
                let i = self.add_tab(&url, "", false, at);
                let id = self.tabs[i].id;
                if args["active"] == false { self.ensure_browser(i) } else { self.select(i) }
                later(self, id, Wanted::Tab)
            }
            "update" => {
                let (i, url) = (place?, address(&args["url"])?);
                if args["active"] == true { self.select(i) }
                if let Some(url) = url {
                    match self.tabs[i].browser.as_ref().and_then(|b| b.main_frame()) {
                        Some(f) => f.load_url(Some(&url.as_str().into())),
                        None => self.tabs[i].url = url,
                    }
                }
                if let (Some(muted), Some(h)) = (args["muted"].as_bool(), self.tabs[i].host()) { h.set_audio_muted(muted as _) }
                let id = self.tabs[i].id;
                later(self, id, Wanted::Tab)
            }
            "move" => {
                let i = place?;
                let front = self.tabs[self.active].id;
                let tab = self.tabs.remove(i);
                let to = args["index"].as_u64().map_or(self.tabs.len(), |i| (i as usize).min(self.tabs.len()));
                self.tabs.insert(to, tab);
                self.active = self.spot(front).unwrap_or(0);
                done
            }
            "remove" => { self.close(place?); done }
            "reload" | "back" | "forward" => {
                if let Some(b) = &self.tabs[place?].browser {
                    match op {
                        "reload" if args["hard"] == true => b.reload_ignore_cache(),
                        "reload" => b.reload(), "back" => b.go_back(), _ => b.go_forward(),
                    }
                }
                done
            }
            "capture" => {
                let tab = &self.tabs[self.active];
                if tab.private || !(e.reads(&tab.url) || e.may("activeTab")) { return Err("このページを撮影する許可がありません".into()) }
                let (Some(link), Some(host)) = (&tab.link, tab.host()) else { return Err("撮影できません".into()) };
                let kind = if word("format") == "png" { "png" } else { "jpeg" };
                let mut how = json!({ "format": kind });
                if kind == "jpeg" { how["quality"] = args["quality"].as_i64().unwrap_or(92).clamp(0, 100).into() }
                let command = link.ask(&host, "Page.captureScreenshot", how);
                let id = tab.id;
                later(self, id, Wanted::Picture { command, kind })
            }
            "login" => {
                need("identity")?;
                let url = address(&args["url"])?.ok_or("アドレスがありません")?;
                let i = self.add_tab(&url, "", false, self.active + 1);
                let id = self.tabs[i].id;
                self.select(i);
                later(self, id, Wanted::Login(format!("https://{}.chromiumapp.org/", e.id)))
            }
            "search" => {
                need("search")?;
                let url = resolve(word("text"), self.store.settings().engine).ok_or("検索する言葉がありません")?;
                match self.spot(self.front().map_or(0, |t| t.tab)) {
                    Some(_) if args["here"] == true => self.navigate(&url),
                    _ => { let i = self.add_tab(&url, "", false, self.active + 1); self.select(i) }
                }
                done
            }
            "options" => { self.act(Action::ChromeOptions(e.id.clone())); done }
            "popup" => { self.press_chrome(&e.id); done }
            "side" => {
                need("sidePanel")?;
                let page = own(&args["url"]).filter(|u| !u.is_empty());
                self.open_side(e, page.as_deref());
                done
            }
            "face" => {
                let popup = own(&args["popup"]);
                let face = self.chrome.faces.entry((e.id.clone(), args["tab"].as_i64().unwrap_or(0))).or_default();
                if popup.is_some() { face.popup = popup }
                if let Some(t) = args["badge"].as_str() { face.badge = t.chars().take(8).collect() }
                if let Some(s) = args["side"].as_bool() { face.side = s }
                done
            }
            "menu" => {
                need("contextMenus")?;
                self.chrome.set_menu(&e.id, args["items"].as_array().into_iter().flatten().take(1000).cloned().collect());
                done
            }
            "menus" => Ok(Some(self.chrome.menu(&e.id).to_vec().into())),
            "bookmarks" => {
                need("bookmarks")?;
                Ok(Some(self.store.bookmarks().iter().map(|b| json!({ "url": b.url, "title": b.title, "time": b.time * 1000, "folder": b.folder })).collect()))
            }
            "bookmark" => {
                need("bookmarks")?;
                let old = args["old"].as_str().filter(|o| *o != word("url"));
                if !self.store.put_bookmark(word("url"), word("title"), word("folder")) { return Err("この種類のアドレスは保存できません".into()) }
                if let Some(old) = old && self.store.is_bookmarked(old) { self.store.toggle_bookmark(old, ""); }
                done
            }
            "unbookmark" => {
                need("bookmarks")?;
                if self.store.is_bookmarked(word("url")) { self.store.toggle_bookmark(word("url"), ""); }
                done
            }
            "history" => {
                need("history")?;
                Ok(Some(self.store.history().iter().map(|h| json!({ "id": h.url, "url": h.url, "title": h.title, "lastVisitTime": h.time * 1000, "visitCount": h.visits, "typedCount": 0 })).collect()))
            }
            "visit" => { need("history")?; self.store.visit(word("url"), word("title")); done }
            "forget" => {
                need("history")?;
                let time = |k: &str, or| args[k].as_f64().map_or(or, |t| (t / 1000.0) as u64);
                match args["url"].as_str() {
                    Some(url) => self.store.forget(|h| h.url == url),
                    None => { let (a, b) = (time("from", 0), time("to", u64::MAX)); self.store.forget(|h| (a..=b).contains(&h.time)) }
                }
                done
            }
            "size" => {
                if let Some(p) = self.popup.as_ref().filter(|p| p.extension == e.id && word("url").starts_with(&p.url)) {
                    let get = |k: &str, most| args[k].as_i64().unwrap_or(0).clamp(25, most) as i32;
                    // The limits of Chrome.
                    let size = Some((get("w", 800), get("h", 600)));
                    if p.pixels.size.replace(size) != size && let Some(h) = p.browser.host() { h.was_resized() }
                }
                done
            }
            _ => Err("対応していません".into()),
        }
    }
}
