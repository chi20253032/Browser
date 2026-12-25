//! Window, tabs and input. Drawing is in ui.rs.
pub mod ai;

use crate::chrome::{self, Chrome};
use crate::canvas::{Canvas, Rect};
use crate::engine::{self, Ask, ContextMenu, DownloadState, Event, Gpu, Host, Pixels, TabId};
use crate::field::Field;
use crate::keys;
use crate::moving;
use crate::vault::{self, Vault};
use crate::engine::{Remote, Worlds};
use crate::ui::HEADER;
use cef::{DragOperationsMask, ImplBrowser, ImplBrowserHost, ImplDownloadItemCallback, ImplDragData, ImplFrame, MouseButtonType};
use shizuku_core::extension::{self, Command, Effect, Extension, Extensions, Transport};
use shizuku_core::migrate::{self, Password};
use shizuku_core::shield::Shield;
use shizuku_core::store::Shields;
use shizuku_core::theme::{HUES, Theme, theme};
use shizuku_core::{Look, SavedTab, Spring, Store, Tokens, display_host, resolve};
use shizuku_glass::{Frame, Layer, Renderer, Shape};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{CursorIcon, Fullscreen, Window, WindowId};

pub type Error = Box<dyn std::error::Error>;

pub fn data_dir() -> PathBuf {
    match std::env::var_os("SHIZUKU_DATA") {
        Some(dir) => dir.into(),
        None => dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("Shizuku"),
    }
}

pub fn event_loop() -> Result<EventLoop<()>, Error> {
    Ok(EventLoop::new()?)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    Main,
    Tabs,
    Bookmarks,
    History,
    Downloads,
    Extensions,
    Settings,
    Moving,
    Passwords,
    Ai,
    AiSettings,
}

/// What a file dialog is open for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pick {
    ExtensionFile,
    ExtensionFolder,
    ChromeFile,
    ChromeFolder,
    SyncFolder,
    BookmarkFile,
    PasswordFile,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    /// Swallows the click, so it does not reach the page.
    Absorb,
    Back, Forward, Reload, EditAddress,
    NewTab, NewPrivate, Select(usize), Close(usize), Reopen,
    Open(String), OpenInTab(String),
    Bookmark, ShowPanel(Panel), ClosePanel,
    Find, FindNext, FindPrevious, FindClose,
    ZoomIn, ZoomOut, ZoomReset,
    ReduceTransparency, ReduceMotion, NextEngine, NextLook, NextColour, ClearHistory,
    CancelDownload(u32), Reveal(String), ClearDownloads,
    RunCommand(String, String), ToggleExtension(String), RemoveExtension(String), AddGallery(String),
    OpenChrome(String), ChromeOptions(String), ToggleChrome(String), RemoveChrome(String), AddFromStore(String),
    Pick(Pick), StopSync,
    ToggleShield, TrustSite, MoveFrom(PathBuf), MakeDefault, CopyPassword(usize), RemovePassword(usize), OpenPasswords,
    Answer(bool),
    AskAi, Wish(String), StopAi, NextModel, AiInput(ai::Input), AllowOthers, CopyLink, RunSaved(String), ForgetSaved(String),
    Copy, Cut, Paste, SelectAll, CopyText(String),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Page,
    Address,
    Find,
    Dialog,
    Secret,
}

/// Not a tab: extensions still see the page below as the active one.
struct Popup {
    id: TabId,
    extension: String,
    url: String,
    browser: cef::Browser,
    pixels: Rc<Pixels>,
}

pub struct Tab {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub private: bool,
    pub loading: bool,
    pub progress: f32,
    pub back: bool,
    pub forward: bool,
    pub error: Option<String>,
    pub browser: Option<cef::Browser>,
    worlds: Option<Worlds>,
    pub pixels: Rc<Pixels>,
}

impl Tab {
    pub fn label(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if !self.url.is_empty() {
            display_host(&self.url)
        } else if self.private {
            "プライベートタブ"
        } else {
            "新しいタブ"
        }
    }
    fn host(&self) -> Option<cef::BrowserHost> {
        self.browser.as_ref()?.host()
    }
}

/// A tab as Chrome extensions see it.
#[derive(Clone, PartialEq)]
struct Shown {
    id: i32,
    index: usize,
    active: bool,
    loading: bool,
    url: String,
    title: String,
}

impl Shown {
    fn json(&self, sees: bool) -> serde_json::Value {
        let mut v = serde_json::json!({
            "id": self.id, "index": self.index, "windowId": 1, "active": self.active, "highlighted": self.active,
            "selected": self.active, "pinned": false, "incognito": false, "discarded": false, "audible": false,
            "autoDiscardable": true, "groupId": -1, "mutedInfo": { "muted": false },
            "status": if self.loading { "loading" } else { "complete" },
        });
        if sees { v["url"] = self.url.as_str().into(); v["title"] = self.title.as_str().into(); }
        v
    }
}

pub struct Download {
    pub id: u32,
    pub path: String,
    pub private: bool,
    pub percent: i32,
    pub state: DownloadState,
    cancel: cef::DownloadItemCallback,
}

pub struct Question {
    pub tab: TabId,
    pub origin: String,
    pub ask: Ask,
}

/// Something dragged over the page, from the page itself or from another program.
struct Drag {
    allowed: DragOperationsMask,
    over: DragOperationsMask,
}

struct Screen {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    canvas: Canvas,
    backdrops: [wgpu::Texture; 2],
    host: Rc<Host>,
    remote: Arc<Remote>,
}

pub struct App {
    screen: Option<Screen>,
    failure: Option<Error>,
    pub tokens: Tokens,
    pub store: Store,
    pub theme: Theme,
    pub extensions: Extensions,
    pub gallery: Vec<Extension>,
    pub chrome: Chrome,
    /// What Chrome extensions were last told about our tabs.
    told: (Vec<Shown>, Instant),
    /// An extension's popup, over the page.
    popup: Option<Popup>,
    pub vault: Vault,
    pub ai: ai::Ai,
    pub browsers: Vec<moving::Found>,
    data: PathBuf,
    last_lists: Option<Instant>,
    /// The login a page just used, until it is saved or refused.
    refused: Vec<(String, String)>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next_id: TabId,
    closed: Vec<SavedTab>,
    private: Option<cef::RequestContext>,
    pub downloads: Vec<Download>,
    pub questions: Vec<Question>,

    pub focus: Focus,
    pub address: Field,
    pub find: Field,
    pub input: Field,
    pub secret: Field,
    /// A short message, and when it goes away.
    pub notice: Option<(String, Instant)>,
    pub clock: f32,
    pick: Option<Pick>,
    drag: Option<Drag>,
    dropped: Vec<PathBuf>,
    dropped_at: Instant,
    last_sync: Option<Instant>,
    pub find_open: bool,
    pub found: (i32, i32),
    pub panel: Option<Panel>,
    /// The panel still being drawn while it shrinks away.
    pub shown_panel: Panel,
    pub panel_scroll: f32,
    pub panel_overflow: f32,
    pub context: Option<ContextMenu>,
    pub open: Spring,
    pub press: Spring,
    pub pressed: Option<Action>,
    pub fullscreen: bool,
    pub suggestion: Option<usize>,

    pub shapes: Vec<Shape>,
    pub hits: Vec<(Rect, Action)>,
    pub fields: Vec<(Rect, Focus)>,
    pub mouse: (f32, f32),
    modifiers: ModifiersState,
    buttons: u32,
    clicks: (Instant, (f32, f32), i32),
    drag_page: bool,
    drag_field: bool,
    composing: bool,
    cursor: CursorIcon,
    dirty: bool,
    last: Instant,
    last_save: Instant,
    pub quitting: bool,
}

pub fn run(mut event_loop: EventLoop<()>, data: PathBuf, pipe: Option<chrome::Pipe>) -> Result<(), Error> {
    let chrome = Chrome::new(data.join("chrome-extensions"), pipe);
    let mut app = App::new(chrome, Store::open(data.join("data.json")), Extensions::open(data.join("extensions")), data);
    while !app.quitting {
        cef::do_message_loop_work();
        app.handle_engine_events();
        app.handle_chrome();
        app.handle_ai();
        if let PumpStatus::Exit(_) = event_loop.pump_app_events(Some(Duration::from_millis(1)), &mut app) {
            break;
        }
        #[cfg(target_os = "macos")]
        for url in crate::mac::opened() {
            app.relaunched(Some(url));
        }
        for given in engine::RELAUNCHES.take() {
            app.relaunched(given);
        }
        app.tick();
        // A file dialog runs its own loop, so it must not open from within an event.
        if let Some(pick) = app.pick.take() {
            app.choose(pick);
        }
        if let Some(e) = app.failure.take() {
            return Err(e);
        }
    }
    app.save();
    app.stop_ai_for_good();
    // Browsers must be gone before Chromium shuts down.
    app.questions.clear();
    app.downloads.clear();
    let host = app.screen.as_ref().map(|s| s.host.clone());
    for mut tab in app.tabs.drain(..) {
        tab.worlds = None;
        if let Some(h) = tab.host() {
            h.close_browser(1);
        }
    }
    app.private = None;
    app.ai.context = None;
    if let Some(host) = host {
        let limit = Instant::now() + Duration::from_secs(5);
        while host.open_browsers.get() > 0 && Instant::now() < limit {
            cef::do_message_loop_work();
            host.events.borrow_mut().clear();
            std::thread::sleep(Duration::from_millis(2));
        }
        host.events.borrow_mut().clear();
    }
    Ok(())
}

impl App {
    fn new(chrome: Chrome, store: Store, extensions: Extensions, data: PathBuf) -> Self {
        let now = Instant::now();
        Self {
            screen: None, failure: None, tokens: Tokens::default(),
            theme: theme(0, false), store, extensions, gallery: extension::gallery(), chrome, told: (Vec::new(), now), popup: None,
            ai: ai::Ai::new(&data),
            vault: Vault::new(data.join("passwords.bin")), browsers: Vec::new(), data, last_lists: None, refused: Vec::new(),
            tabs: Vec::new(), active: 0, next_id: 1, closed: Vec::new(), private: None,
            downloads: Vec::new(), questions: Vec::new(),
            focus: Focus::Page, address: Field::default(), find: Field::default(), input: Field::default(),
            secret: Field { secret: true, ..Default::default() }, notice: None, clock: 0.0, pick: None, drag: None,
            dropped: Vec::new(), dropped_at: now, last_sync: None,
            find_open: false, found: (0, 0), panel: None, shown_panel: Panel::Main, panel_scroll: 0.0,
            panel_overflow: 0.0, context: None,
            open: Spring::new(0.0), press: Spring::new(0.0), pressed: None,
            fullscreen: false, suggestion: None,
            shapes: Vec::new(), hits: Vec::new(), fields: Vec::new(), mouse: (0.0, 0.0),
            modifiers: ModifiersState::empty(), buttons: 0, clicks: (now, (0.0, 0.0), 0),
            drag_page: false, drag_field: false, composing: false, cursor: CursorIcon::Default,
            dirty: true, last: now, last_save: now, quitting: false,
        }
    }

    // ---- Tabs ----

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn page(&self) -> Option<&cef::Browser> {
        self.tabs.get(self.active)?.browser.as_ref()
    }
    /// What takes the mouse and the keys: the popup while there is one.
    fn page_host(&self) -> Option<cef::BrowserHost> {
        self.popup.as_ref().map(|p| &p.browser).or(self.page())?.host()
    }

    fn add_tab(&mut self, url: &str, title: &str, private: bool, at: usize) -> usize {
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, Tab {
            id: self.next_id, url: url.into(), title: title.into(), private,
            loading: false, progress: 0.0, back: false, forward: false, error: None,
            browser: None, worlds: None, pixels: Rc::default(),
        });
        self.next_id += 1;
        if at <= self.active && self.tabs.len() > 1 {
            self.active += 1;
        }
        at
    }

    fn select(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.close_popup();
        if let Some(h) = self.page_host() {
            h.was_hidden(1);
            h.set_focus(0);
        }
        self.active = i;
        self.find_open = false;
        self.drag = None;
        self.ensure_browser(i);
        if let Some(h) = self.page_host() {
            h.was_hidden(0);
            h.was_resized();
        }
        let blank = self.tab().url.is_empty();
        self.set_focus(if blank { Focus::Address } else { Focus::Page });
        self.update_title();
        self.update_theme();
    }

    /// Restored tabs load only when first shown.
    fn ensure_browser(&mut self, i: usize) {
        let Some(screen) = &self.screen else { return };
        let tab = &mut self.tabs[i];
        if tab.browser.is_some() || tab.url.is_empty() {
            return;
        }
        let jar = if self.ai.owns(tab.id) { &mut self.ai.context } else { &mut self.private };
        if tab.private && jar.is_none() {
            *jar = engine::private_context();
            if jar.is_none() {
                tab.error = Some("プライベートモードを開始できませんでした".into());
                return;
            }
        }
        let context = if tab.private { jar.as_mut() } else { None };
        tab.error = None;
        let code = if tab.private { Vec::new() } else { extension_code(&self.extensions) };
        // Extension code has to be in place before the first page starts loading.
        let first = if code.is_empty() { tab.url.as_str() } else { "about:blank" };
        tab.browser = engine::open(tab.id, &screen.host, &tab.pixels, first, context);
        let Some(browser) = &tab.browser else {
            tab.error = Some("ページを開始できませんでした".into());
            return;
        };
        if !code.is_empty() && let Some(host) = browser.host() {
            let mut worlds = Worlds::attach(tab.id, &screen.host, &tab.pixels, &host);
            worlds.set(&host, &code);
            worlds.load_when_ready(&tab.url);
            tab.worlds = Some(worlds);
        }
    }

    fn navigate(&mut self, url: &str) {
        let i = self.active;
        self.tabs[i].url = url.into();
        self.tabs[i].error = None;
        self.tabs[i].title.clear();
        if let Some(first) = self.tabs[i].worlds.as_mut().and_then(|w| w.first.as_mut()) {
            first.1 = url.into();
            return self.set_focus(Focus::Page);
        }
        match self.tabs[i].browser.as_ref().and_then(|b| b.main_frame()) {
            Some(frame) => frame.load_url(Some(&url.into())),
            None => self.ensure_browser(i),
        }
        self.set_focus(Focus::Page);
    }

    fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let mut tab = self.tabs.remove(i);
        tab.worlds = None;
        let ours = self.ai.owns(tab.id);
        self.ai.closed(tab.id);
        for q in self.questions.extract_if(.., |q| q.tab == tab.id) {
            q.ask.answer(false, "", "");
        }
        if let Some(h) = tab.host() {
            h.close_browser(1);
        }
        if !tab.private && !ours && !tab.url.is_empty() {
            self.closed.push(SavedTab { url: tab.url, title: tab.title });
        }
        if self.tabs.is_empty() {
            self.quitting = true;
            return;
        }
        // The last private tab takes its cookies with it.
        if !self.tabs.iter().any(|t| t.private && !self.ai.owns(t.id)) {
            self.private = None;
        }
        if !self.tabs.iter().any(|t| t.private && self.ai.owns(t.id)) {
            self.ai.context = None;
        }
        if self.active > i || self.active == self.tabs.len() {
            self.active -= 1;
        }
        self.select(self.active);
    }

    fn save(&mut self) {
        let keep: Vec<&Tab> = self.tabs.iter().filter(|t| !t.private && !self.ai.owns(t.id) && !t.url.is_empty()).collect();
        let current = self.tabs.get(self.active).map(|t| t.id);
        let active = keep.iter().position(|t| Some(t.id) == current).unwrap_or(0);
        let tabs = keep.iter().map(|t| SavedTab { url: t.url.clone(), title: t.title.clone() }).collect();
        self.store.set_tabs(tabs, active);
        if let Err(e) = self.store.save() {
            eprintln!("cannot save: {e}");
        }
    }

    fn update_title(&self) {
        if let Some(s) = &self.screen {
            s.window.set_title(&format!("{} — Shizuku", self.tab().label()));
        }
    }

    // ---- Actions ----

    pub fn act(&mut self, action: Action) {
        self.dirty = true;
        if !matches!(action, Action::Absorb | Action::Answer(_) | Action::SelectAll | Action::Copy | Action::Cut | Action::Paste) {
            self.close_popup();
        }
        let keeps_context = matches!(action, Action::Absorb);
        match action {
            Action::Absorb => {}
            Action::Back => { if let Some(b) = self.page() { b.go_back() } }
            Action::Forward => { if let Some(b) = self.page() { b.go_forward() } }
            Action::Reload => {
                let i = self.active;
                let url = self.tab().url.clone();
                if self.tab().loading {
                    if let Some(b) = self.page() { b.stop_load() }
                } else if self.tab().error.is_some() {
                    self.navigate(&url);
                } else if let Some(b) = self.page() {
                    b.reload();
                }
                self.tabs[i].error = None;
            }
            Action::EditAddress => self.set_focus(Focus::Address),
            Action::NewTab | Action::NewPrivate => {
                let i = self.add_tab("", "", action == Action::NewPrivate, self.tabs.len());
                self.panel = None;
                self.select(i);
            }
            Action::Select(i) => { self.panel = None; self.select(i) }
            Action::Close(i) => self.close(i),
            Action::Reopen => {
                self.panel = None;
                if let Some(t) = self.closed.pop() {
                    let i = self.add_tab(&t.url, &t.title, false, self.active + 1);
                    self.select(i);
                }
            }
            Action::Open(url) => { self.panel = None; self.navigate(&url) }
            Action::OpenInTab(url) => {
                let private = self.tab().private;
                let i = self.add_tab(&url, "", private, self.active + 1);
                self.ensure_browser(i);
            }
            Action::Bookmark => {
                let (url, title) = (self.tab().url.clone(), self.tab().label().to_owned());
                self.store.toggle_bookmark(&url, &title);
            }
            Action::ShowPanel(p) => {
                if p == Panel::Moving { self.browsers = moving::browsers() }
                self.panel = Some(p);
                self.shown_panel = p;
                self.panel_scroll = 0.0;
                self.set_focus(Focus::Page);
            }
            Action::ClosePanel => self.panel = None,
            Action::Find => {
                self.panel = None;
                if self.page().is_some() {
                    self.find_open = true;
                    self.set_focus(Focus::Find);
                }
            }
            Action::FindNext | Action::FindPrevious => self.search_page(action == Action::FindNext, true),
            Action::FindClose => {
                self.find_open = false;
                if let Some(h) = self.page_host() { h.stop_finding(1) }
                self.set_focus(Focus::Page);
            }
            Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => {
                if let Some(h) = self.page_host() {
                    let level = match action {
                        Action::ZoomIn => (h.zoom_level() + 0.5).min(8.0),
                        Action::ZoomOut => (h.zoom_level() - 0.5).max(-7.0),
                        _ => 0.0,
                    };
                    h.set_zoom_level(level);
                }
            }
            Action::ReduceTransparency | Action::ReduceMotion | Action::NextEngine | Action::NextLook | Action::NextColour => {
                let mut s = self.store.settings().clone();
                match action {
                    Action::ReduceTransparency => s.reduce_transparency ^= true,
                    Action::ReduceMotion => s.reduce_motion ^= true,
                    Action::NextLook => s.look = if s.look == Look::Glass { Look::Expressive } else { Look::Glass },
                    Action::NextColour => s.colour = (s.colour + 1) % HUES.len(),
                    _ => s.engine = s.engine.next(),
                }
                self.store.set_settings(s);
                self.update_theme();
            }
            Action::ClearHistory => self.store.clear_history(),
            Action::CancelDownload(id) => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) { d.cancel.cancel() }
            }
            Action::Reveal(path) => reveal(&path),
            Action::ClearDownloads => self.store.clear_downloads(),
            Action::Pick(pick) => self.pick = Some(pick),
            Action::StopSync => {
                let mut s = self.store.settings().clone();
                s.sync_folder.clear();
                self.store.set_settings(s);
            }
            Action::ToggleShield => {
                let mut s = self.store.settings().clone();
                s.shield = if s.shield == Shields::On { Shields::Off } else { Shields::On };
                self.store.set_settings(s);
                self.update_shield();
                self.notify("ページを再読み込みすると反映されます");
            }
            Action::TrustSite => {
                let host = display_host(&self.tab().url).to_owned();
                let mut s = self.store.settings().clone();
                if s.trusted.contains(&host) { s.trusted.retain(|h| *h != host) } else { s.trusted.push(host) }
                self.store.set_settings(s);
                self.update_shield();
                if let Some(b) = self.page() { b.reload() }
            }
            Action::MoveFrom(profile) => match moving::read(&profile) {
                Ok(moved) => {
                    let (bookmarks, history) = self.store.adopt(moved);
                    self.notify(format!("ブックマーク{bookmarks}件と履歴{history}件を取り込みました"));
                }
                Err(problem) => self.notify(problem),
            },
            Action::MakeDefault => match crate::standard::make_default() {
                Ok(text) => self.notify(text),
                Err(problem) => self.notify(problem),
            },
            Action::OpenPasswords => match self.vault.unlock() {
                Ok(()) => return self.act(Action::ShowPanel(Panel::Passwords)),
                Err(problem) => self.notify(problem),
            },
            Action::CopyPassword(i) => if let Some(p) = self.vault.all().get(i) {
                set_clipboard(&p.password);
                self.notify("パスワードをコピーしました");
            },
            Action::RemovePassword(i) => if let Err(problem) = self.vault.remove(i) { self.notify(problem) },
            Action::RunCommand(id, command) => {
                self.panel = None;
                let tab = self.tab();
                if let (Some(w), Some(h)) = (&tab.worlds, tab.host()) && let Some(context) = w.running.get(&id) {
                    w.tell(&h, *context, &extension::command(&command));
                }
            }
            Action::AddGallery(id) => {
                if let Some(e) = self.gallery.iter().find(|e| e.id == id).cloned() { self.ask(Ask::Install(e.into())) }
            }
            Action::ToggleExtension(id) => {
                if self.extensions.is_on(&id) {
                    let result = self.extensions.set_on(&id, false);
                    self.extensions_changed(result);
                } else if let Some(e) = self.extensions.get(&id) {
                    self.ask(Ask::Enable { id, name: e.name.clone(), grants: e.grants() });
                }
            }
            Action::RemoveExtension(id) => {
                let result = self.extensions.remove(&id);
                self.extensions_changed(result);
            }
            Action::OpenChrome(id) => self.open_popup(&id),
            Action::ChromeOptions(id) => {
                if let Some(url) = self.chrome.get(&id).and_then(|e| e.options.as_ref().map(|p| e.url(p))) {
                    let i = self.add_tab(&url, "", false, self.active + 1);
                    self.panel = None;
                    self.select(i);
                }
            }
            Action::ToggleChrome(id) => {
                let on = self.chrome.get(&id).is_some_and(|e| e.on);
                self.chrome.set_on(&id, !on);
                self.notify("ページを再読み込みすると反映されます");
            }
            Action::RemoveChrome(id) => self.chrome.remove(&id),
            Action::AddFromStore(id) => if let Some(s) = &self.screen {
                engine::fetch_package(&id, &s.remote);
                self.panel = None;
                self.notify("拡張機能を取得しています");
            },
            Action::Answer(yes) => {
                if let Some(i) = self.question() {
                    let q = self.questions.remove(i);
                    if let Ask::Input(kind) = q.ask {
                        self.set_focus(Focus::Page);
                        if yes { self.typed(kind) }
                        self.secret.set("");
                        return;
                    }
                    if let Ask::Chrome(offer) = q.ask {
                        if yes {
                            let name = offer.name.clone();
                            let done = self.chrome.accept(*offer);
                            self.notify(done.map_or_else(|e| e, |()| format!("「{name}」を追加しました")));
                        }
                        return self.set_focus(Focus::Page);
                    }
                    let result = match &q.ask {
                        Ask::Install(e) if yes => Some(self.extensions.install((**e).clone())),
                        Ask::Enable { id, .. } if yes => Some(self.extensions.set_on(id, true)),
                        Ask::SaveLogin(p) if yes => {
                            let saved = self.vault.add([p.clone()]);
                            self.notify(saved.map_or_else(|e| e, |_| "ログインを保存しました".into()));
                            None
                        }
                        Ask::SaveLogin(p) => {
                            self.refused.push((p.url.clone(), p.user.clone()));
                            None
                        }
                        Ask::FillLogin(p) if yes => {
                            self.fill(p.clone());
                            None
                        }
                        _ => None,
                    };
                    if let Some(result) = result { self.extensions_changed(result) }
                    q.ask.answer(yes, &self.input.text, &self.secret.text);
                    self.secret.set("");
                    self.set_focus(Focus::Page);
                }
            }
            Action::AskAi => self.ask_input(ai::Input::Wish),
            Action::Wish(text) => self.wish(text),
            Action::StopAi => self.stop_ai(),
            Action::NextModel => self.ai.next_model(),
            Action::AiInput(kind) => self.ask_input(kind),
            Action::AllowOthers => {
                let on = !self.ai.others_allowed();
                if let Err(e) = self.ai.allow_others(on) { self.notify(e) }
            }
            Action::CopyLink => self.copy_link_setup(),
            Action::RunSaved(name) => self.run_saved(name),
            Action::ForgetSaved(name) => if let Err(e) = shizuku_core::agent::forget(&self.ai.folder, &name) { self.notify(e) },
            Action::Copy => self.clipboard(false),
            Action::Cut => self.clipboard(true),
            Action::Paste => self.paste(),
            Action::SelectAll => match self.field() {
                Some(f) => f.select_all(),
                None => { if let Some(f) = self.page().and_then(|b| b.focused_frame()) { f.select_all() } }
            },
            Action::CopyText(t) => set_clipboard(&t),
        }
        if !keeps_context {
            self.context = None;
        }
    }

    /// The oldest question of the visible tab.
    pub fn question(&self) -> Option<usize> {
        let id = self.tabs.get(self.active)?.id;
        // An AI's questions, and those of the pages it works in, show whatever tab is in front.
        self.questions.iter().position(|q| q.tab == id || q.tab == 0 || self.popup.as_ref().is_some_and(|p| p.id == q.tab) || self.ai.owns(q.tab))
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now() + Duration::from_secs(5)));
        self.dirty = true;
    }

    // ---- Shield and logins ----

    fn update_shield(&mut self) {
        let Some(s) = &self.screen else { return };
        let settings = self.store.settings();
        s.remote.shield_on.store(settings.shield == Shields::On, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut t) = s.remote.trusted.write() { t.clone_from(&settings.trusted) }
    }

    /// Reads the filter lists in the background and renews old ones.
    fn update_lists(&mut self, now: Instant) {
        let Some(remote) = self.screen.as_ref().map(|s| s.remote.clone()) else { return };
        let due = self.last_lists.is_none_or(|t| now - t > Duration::from_secs(3600));
        if due {
            self.last_lists = Some(now);
            remote.shield.wanted().into_iter().for_each(|l| engine::fetch(l, &remote));
        }
        let arrived = remote.fetched.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default();
        let mut changed = false;
        for (file, bytes) in arrived {
            match remote.shield.put(file, &String::from_utf8_lossy(&bytes)) {
                Ok(()) => changed = true,
                Err(problem) => eprintln!("{file}: {problem}"),
            }
        }
        if changed {
            std::thread::spawn(move || remote.shield.build());
        }
    }

    pub fn blocked(&self) -> u32 {
        self.screen.as_ref().and_then(|s| s.remote.blocked.lock().ok()?.get(&self.tab().id).copied()).unwrap_or(0)
    }

    fn page_message(&mut self, i: usize, frame: cef::Frame, url: String, main: bool, text: &str) {
        if let Some(id) = url.strip_prefix("chrome-extension://").and_then(|u| u.split('/').next()) {
            if let Some(code) = self.chrome_call(id, text) { frame.execute_java_script(Some(&code.as_str().into()), None, 0) }
            return;
        }
        let Ok(m) = serde_json::from_str::<serde_json::Value>(text) else { return };
        let Some(remote) = self.screen.as_ref().map(|s| s.remote.clone()) else { return };
        let words = |k: &str| -> Vec<String> {
            m[k].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
        };
        let word = |k: &str| m[k].as_str().unwrap_or_default().to_owned();
        let tab = &self.tabs[i];
        match m["op"].as_str() {
            Some("names") if remote.guards(&tab.url) => {
                let css = remote.shield.css_for(&url, &words("classes"), &words("ids"));
                add_css(&frame, &css);
            }
            Some("form") if main && !tab.private && !self.ai.owns(tab.id) && self.vault.exists() => {
                if self.vault.unlock().is_ok() && let Some(p) = self.vault.for_page(&url).cloned() {
                    self.offer_login(i, Ask::FillLogin(p));
                }
            }
            Some("login") if main && !tab.private && !self.ai.owns(tab.id) => {
                let Some(site) = vault::origin(&url) else { return };
                let p = Password { url: site, user: word("user"), password: word("password") };
                let known = self.vault.all().contains(&p) || self.refused.contains(&(p.url.clone(), p.user.clone()));
                if !known { self.offer_login(i, Ask::SaveLogin(p)) }
            }
            _ => {}
        }
    }

    fn offer_login(&mut self, i: usize, ask: Ask) {
        let tab = self.tabs[i].id;
        self.questions.retain(|q| q.tab != tab || !matches!(q.ask, Ask::SaveLogin(_) | Ask::FillLogin(_)));
        self.questions.push(Question { tab, origin: String::new(), ask });
        self.dirty = true;
    }

    /// Types a saved login into the page, if it still shows the site it belongs to.
    fn fill(&self, p: Password) {
        let Some(frame) = self.page().and_then(|b| b.main_frame()) else { return };
        let now = engine::owned(&frame.url());
        if vault::origin(&now).as_ref() != Some(&p.url) { return }
        let code = format!("({})({}, {})", include_str!("fill.js"), serde_json::Value::from(p.user), serde_json::Value::from(p.password));
        frame.execute_java_script(Some(&code.as_str().into()), None, 0);
    }

    // ---- Extensions ----

    fn ask(&mut self, ask: Ask) {
        self.panel = None;
        let tab = self.tab().id;
        self.questions.retain(|q| q.tab != tab || !matches!(q.ask, Ask::Install(_) | Ask::Enable { .. } | Ask::Chrome(_)));
        self.questions.push(Question { tab, origin: String::new(), ask });
        self.set_focus(Focus::Page);
    }

    /// Commands of the extensions that run in the visible page.
    pub fn commands(&self) -> Vec<(String, Command)> {
        let tab = self.tab();
        let Some(worlds) = &tab.worlds else { return Vec::new() };
        self.extensions.active()
            .filter(|e| worlds.running.contains_key(&e.id) && e.runs_on(&tab.url))
            .flat_map(|e| e.commands.iter().map(|c| (e.id.clone(), c.clone())))
            .collect()
    }

    fn extensions_changed(&mut self, result: std::io::Result<()>) {
        if let Err(e) = result {
            self.notify(format!("保存できませんでした: {e}"));
        }
        let Some(screen) = &self.screen else { return };
        if let Ok(mut b) = screen.remote.blocker.write() {
            *b = self.extensions.blocker();
        }
        let code = extension_code(&self.extensions);
        for tab in self.tabs.iter_mut().filter(|t| !t.private) {
            let Some(host) = tab.host() else { continue };
            if tab.worlds.is_none() && !code.is_empty() {
                tab.worlds = Some(Worlds::attach(tab.id, &screen.host, &tab.pixels, &host));
            }
            if let Some(w) = &mut tab.worlds { w.set(&host, &code) }
        }
        if self.notice.is_none() && self.page().is_some() {
            self.notify("ページを再読み込みすると反映されます");
        }
    }

    fn extension_message(&mut self, i: usize, listener: &str, context: i64, text: &str) {
        let Some(id) = self.extensions.list().iter().find(|e| e.listener() == listener).map(|e| e.id.clone()) else { return };
        let outcome = self.extensions.message(&id, text);
        let tab = &mut self.tabs[i];
        let host = tab.host();
        let Some(worlds) = &mut tab.worlds else { return };
        if let (Some(reply), Some(host)) = (outcome.reply, host) {
            worlds.tell(&host, context, &reply);
        }
        match outcome.effect {
            Some(Effect::Hello) => { worlds.running.insert(id, context); }
            Some(Effect::OpenTab { url }) => {
                let new = self.add_tab(&url, "", false, i + 1);
                self.ensure_browser(new);
            }
            Some(Effect::Copy { text }) => set_clipboard(&text),
            Some(Effect::Notify { text }) => {
                let name = self.extensions.get(&id).map_or("", |e| &e.name);
                self.notify(format!("{name}: {text}"));
            }
            None => {}
        }
    }

    // ---- Chrome extensions ----

    fn shown_tabs(&self) -> Vec<Shown> {
        let front = self.tabs.get(self.active).map(|t| t.id);
        self.tabs.iter().filter(|t| !t.private)
            .filter_map(|t| Some((t, t.browser.as_ref()?.identifier()))).enumerate()
            .map(|(index, (t, id))| Shown {
                id, index, active: Some(t.id) == front, loading: t.loading, url: t.url.clone(), title: t.title.clone(),
            }).collect()
    }

    fn open_popup(&mut self, id: &str) {
        let Some(url) = self.chrome.get(id).and_then(|e| e.popup.as_ref().map(|p| e.url(p))) else {
            return self.notify("この拡張機能に開く画面はありません。ページの中で働きます");
        };
        self.close_popup();
        self.panel = None;
        self.set_focus(Focus::Page);
        let Some(screen) = &self.screen else { return };
        let (tab, pixels) = (self.next_id, Rc::<Pixels>::default());
        self.next_id += 1;
        // Out of sight until it says how large it is.
        pixels.size.set(Some((360, 240)));
        let Some(browser) = engine::open(tab, &screen.host, &pixels, &url, None) else {
            return self.notify("拡張機能の画面を開けませんでした");
        };
        if let Some(h) = self.page_host() { h.set_focus(0) }
        if let Some(h) = browser.host() { h.set_focus(1) }
        self.popup = Some(Popup { id: tab, extension: id.into(), url, browser, pixels });
    }

    fn close_popup(&mut self) {
        let Some(popup) = self.popup.take() else { return };
        for q in self.questions.extract_if(.., |q| q.tab == popup.id) {
            q.ask.answer(false, "", "");
        }
        if let Some(h) = popup.browser.host() { h.close_browser(1) }
        if let Some(h) = self.page_host() { h.set_focus((self.focus == Focus::Page) as _) }
        self.dirty = true;
    }

    /// Where the popup's page goes, below the button of the extensions.
    pub fn popup_area(&self, w: f32, h: f32) -> Option<Rect> {
        let (pw, ph) = self.popup.as_ref()?.pixels.size.get()?;
        let (pw, ph) = ((pw as f32).min(w - 40.0), (ph as f32).min(h - HEADER - 40.0));
        Some(Rect::new(w - pw - 22.0, HEADER + 20.0, pw, ph))
    }

    fn popup_event(&mut self, event: Event) {
        self.dirty = true;
        let Some(popup) = &self.popup else { return };
        match event {
            Event::Closed => self.close_popup(),
            Event::Crashed => {
                self.close_popup();
                self.notify("拡張機能の画面が停止しました");
            }
            Event::Failed(problem) => {
                self.close_popup();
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
                if let Some(id) = url.strip_prefix("chrome-extension://").and_then(|u| u.split('/').next())
                    && let Some(code) = self.chrome_call(id, &text) {
                    frame.execute_java_script(Some(&code.as_str().into()), None, 0);
                }
            }
            Event::Withdraw => { let id = popup.id; self.questions.retain(|q| q.tab != id) }
            _ => {}
        }
    }

    fn handle_chrome(&mut self) {
        if !self.chrome.works() || self.tabs.is_empty() { return }
        let (calls, messages) = self.chrome.poll();
        for m in messages { self.notify(m) }
        for c in calls {
            if let Some(code) = self.chrome_call(&c.extension, &c.text) { self.chrome.tell(&c.session, &code) }
        }
        let package = self.screen.as_ref().and_then(|s| s.remote.package.lock().ok()?.take());
        match package {
            Some((id, Some(data))) => match chrome::unpack(&data, Some(&id)) {
                Ok(offer) => self.ask(Ask::Chrome(offer.into())),
                Err(problem) => self.notify(problem),
            },
            Some((_, None)) => self.notify("拡張機能を取得できませんでした"),
            None => {}
        }
        let now = Instant::now();
        if self.chrome.list.is_empty() || now - self.told.1 < Duration::from_millis(50) { return }
        let shown = self.shown_tabs();
        let old = std::mem::replace(&mut self.told, (shown, now)).0;
        if old != self.told.0 { self.tell_tabs(&old) }
    }

    /// Reports what changed to the background of every extension.
    fn tell_tabs(&mut self, old: &[Shown]) {
        use serde_json::json;
        let new = self.told.0.clone();
        for (session, id) in self.chrome.sessions() {
            let Some(e) = self.chrome.get(&id).cloned() else { continue };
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
            if !code.is_empty() { self.chrome.tell(&session, &code) }
        }
    }

    /// Carries out one of the functions of chrome.js; returns the code that delivers the answer.
    fn chrome_call(&mut self, extension: &str, text: &str) -> Option<String> {
        let m: serde_json::Value = serde_json::from_str(text).ok()?;
        let e = self.chrome.get(extension)?.clone();
        let args = &m["args"];
        let target = args["id"].as_i64();
        let find = |app: &Self| app.tabs.iter().position(|t| {
            !t.private && t.browser.as_ref().is_some_and(|b| Some(b.identifier() as i64) == target)
        });
        // Extensions open what a page could open too, and their own pages.
        let address = |v: &serde_json::Value| v.as_str().filter(|u| {
            u.starts_with("http://") || u.starts_with("https://") || *u == "about:blank" || u.starts_with(&e.url(""))
        }).map(str::to_owned);
        let done = || Ok(serde_json::Value::Null);
        let result: Result<serde_json::Value, &str> = match m["op"].as_str()? {
            "hello" => done(),
            "tabs" => Ok(self.shown_tabs().iter().map(|t| t.json(e.sees(&t.url))).collect()),
            "create" => match (args["url"].is_null(), address(&args["url"])) {
                (false, None) => Err("この種類のアドレスは開けません"),
                (_, url) => {
                    let i = self.add_tab(&url.unwrap_or_default(), "", false, self.active + 1);
                    let id = self.tabs[i].id;
                    if args["active"] == false { self.ensure_browser(i) } else { self.select(i) }
                    let real = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.browser.as_ref()).map(|b| b.identifier());
                    let shown = self.shown_tabs().into_iter().find(|t| Some(t.id) == real);
                    Ok(shown.map_or(serde_json::Value::Null, |t| t.json(true)))
                }
            },
            "update" => match find(self) {
                None => Err("タブが見つかりません"),
                Some(i) => {
                    if args["active"] == true { self.select(i) }
                    match (args["url"].is_null(), address(&args["url"])) {
                        (false, None) => Err("この種類のアドレスは開けません"),
                        (_, url) => {
                            if let Some(url) = url && let Some(f) = self.tabs[i].browser.as_ref().and_then(|b| b.main_frame()) {
                                f.load_url(Some(&url.as_str().into()));
                            }
                            let shown = self.shown_tabs().into_iter().find(|t| Some(t.id as i64) == target);
                            Ok(shown.map_or(serde_json::Value::Null, |t| t.json(e.sees(&t.url))))
                        }
                    }
                }
            },
            op @ ("remove" | "reload" | "back" | "forward") => match find(self) {
                None => Err("タブが見つかりません"),
                Some(i) => {
                    if op == "remove" { self.close(i) }
                    else if let Some(b) = &self.tabs[i].browser {
                        match op { "reload" => b.reload(), "back" => b.go_back(), _ => b.go_forward() }
                    }
                    done()
                }
            },
            "options" => { self.act(Action::ChromeOptions(e.id.clone())); done() }
            "size" => {
                if let Some(p) = self.popup.as_ref().filter(|p| p.extension == e.id && args["url"].as_str().is_some_and(|u| u.starts_with(&p.url))) {
                    let get = |k: &str, most| args[k].as_i64().unwrap_or(0).clamp(25, most) as i32;
                    // The limits of Chrome.
                    let size = Some((get("w", 800), get("h", 600)));
                    if p.pixels.size.replace(size) != size && let Some(h) = p.browser.host() { h.was_resized() }
                }
                done()
            }
            "popup" => { self.open_popup(&e.id); done() }
            _ => Err("対応していません"),
        };
        self.dirty = true;
        let (ok, value) = match result { Ok(v) => (true, v), Err(e) => (false, e.into()) };
        Some(format!("__shizukuReply({},{ok},{value})", m["n"].as_i64()?))
    }

    /// Someone started the program again: show this window, with the address in a new tab.
    fn relaunched(&mut self, given: Option<String>) {
        if let Some(path) = given.as_deref().map(std::path::Path::new)
            && path.is_absolute() && (path.extension().is_some_and(|e| e == "crx") || path.join("manifest.json").is_file()) {
            return self.offer_chrome(path);
        }
        let url = given.and_then(|a| resolve(&a, self.store.settings().engine)).unwrap_or_default();
        let tab = self.add_tab(&url, "", false, self.tabs.len());
        self.select(tab);
        if let Some(s) = &self.screen {
            s.window.set_minimized(false);
            s.window.focus_window();
        }
    }

    fn offer(&mut self, path: &std::path::Path) {
        match Extension::read(path) {
            Ok(e) => self.ask(Ask::Install(e.into())),
            Err(problem) => self.notify(problem),
        }
    }

    fn offer_chrome(&mut self, path: &std::path::Path) {
        match chrome::offer(path) {
            Ok(offer) => self.ask(Ask::Chrome(offer.into())),
            Err(problem) => self.notify(problem),
        }
    }

    fn choose(&mut self, pick: Pick) {
        let dialog = rfd::FileDialog::new();
        let path = match pick {
            Pick::ExtensionFile => dialog.set_title("拡張機能を選ぶ").add_filter("拡張機能", &["shizuku"]).pick_file(),
            Pick::ExtensionFolder => dialog.set_title("extension.jsonのあるフォルダーを選ぶ").pick_folder(),
            Pick::ChromeFile => dialog.set_title("Chrome拡張機能を選ぶ").add_filter("Chrome拡張機能", &["crx", "zip"]).pick_file(),
            Pick::ChromeFolder => dialog.set_title("manifest.jsonのあるフォルダーを選ぶ").pick_folder(),
            Pick::BookmarkFile => dialog.set_title("書き出したブックマークを選ぶ").add_filter("HTML", &["html", "htm"]).pick_file(),
            Pick::PasswordFile => dialog.set_title("書き出したパスワードを選ぶ").add_filter("CSV", &["csv"]).pick_file(),
            Pick::SyncFolder => dialog.set_title("クラウドドライブ内のフォルダーを選ぶ").pick_folder(),
        };
        let Some(path) = path else { return };
        match pick {
            Pick::SyncFolder => {}
            Pick::ExtensionFile | Pick::ExtensionFolder => return self.offer(&path),
            Pick::ChromeFile | Pick::ChromeFolder => return self.offer_chrome(&path),
            Pick::BookmarkFile => {
                let moved = std::fs::read(&path).map(|b| migrate::Moved {
                    bookmarks: migrate::html_bookmarks(&String::from_utf8_lossy(&b)), ..Default::default()
                });
                return match moved {
                    Ok(m) => { let n = self.store.adopt(m).0; self.notify(format!("ブックマーク{n}件を取り込みました")) }
                    Err(e) => self.notify(format!("開けません: {e}")),
                };
            }
            Pick::PasswordFile => {
                let done = std::fs::read_to_string(&path).map_err(|e| e.to_string())
                    .and_then(|t| migrate::passwords(&t)).and_then(|p| self.vault.add(p));
                return match done {
                    Ok(n) => self.notify(format!("{n}件を取り込みました。CSVは暗号化されていないので削除してください")),
                    Err(problem) => self.notify(problem),
                };
            }
        }
        let mut s = self.store.settings().clone();
        s.sync_folder = path.to_string_lossy().into_owned();
        self.store.set_settings(s);
        self.last_sync = None;
    }

    /// Files dropped on the window: extensions are offered, anything else goes to the page.
    fn drop_files(&mut self) {
        let files = std::mem::take(&mut self.dropped);
        if let [one] = &files[..]
            && (one.extension().is_some_and(|e| e == "shizuku") || one.join("extension.json").is_file()) {
            return self.offer(&one.clone());
        }
        if let [one] = &files[..]
            && (one.extension().is_some_and(|e| e == "crx") || one.join("manifest.json").is_file()) {
            return self.offer_chrome(&one.clone());
        }
        let Some(h) = self.page_host() else { return };
        let Some(mut data) = cef::drag_data_create() else { return };
        for f in &files {
            data.add_file(Some(&f.to_string_lossy().as_ref().into()), Some(&file_name(&f.to_string_lossy()).into()));
        }
        let (at, copy) = (self.mouse_event(), engine::drag_copy());
        h.drag_target_drag_enter(Some(&mut data), Some(&at), copy);
        h.drag_target_drag_over(Some(&at), copy);
        h.drag_target_drop(Some(&at));
    }

    fn end_drag(&mut self, dropped: bool) {
        let (Some(drag), Some(h)) = (self.drag.take(), self.page_host()) else { return };
        let at = self.mouse_event();
        if dropped { h.drag_target_drop(Some(&at)) } else { h.drag_target_drag_leave() }
        h.drag_source_ended_at(at.x, at.y, if dropped { drag.over } else { engine::drag_none() });
        h.drag_source_system_drag_ended();
        self.dirty = true;
    }

    fn update_theme(&mut self) {
        let dark = self.screen.as_ref().and_then(|s| s.window.theme()) == Some(winit::window::Theme::Dark);
        let private = self.tabs.get(self.active).is_some_and(|t| t.private);
        self.theme = theme(self.store.settings().colour, dark || private);
        self.dirty = true;
    }

    fn search_page(&self, forward: bool, again: bool) {
        if let Some(h) = self.page_host() {
            if self.find.text.is_empty() {
                h.stop_finding(1);
            } else {
                h.find(Some(&self.find.text.as_str().into()), forward as _, 0, again as _);
            }
        }
    }

    pub fn set_focus(&mut self, focus: Focus) {
        if self.focus != focus && let Some(f) = self.field() {
            f.focused = false;
            f.preedit.clear();
        }
        self.focus = focus;
        self.suggestion = None;
        self.composing = false;
        if focus == Focus::Address {
            self.panel = None;
            let url = self.tab().url.clone();
            self.address.set(&url);
        }
        if focus == Focus::Find {
            self.find.select_all();
        }
        if let Some(f) = self.field() {
            f.focused = true;
        }
        if let Some(h) = self.page_host() {
            h.set_focus((focus == Focus::Page) as _);
        }
        self.dirty = true;
    }

    pub fn field(&mut self) -> Option<&mut Field> {
        match self.focus {
            Focus::Page => None,
            Focus::Address => Some(&mut self.address),
            Focus::Find => Some(&mut self.find),
            Focus::Dialog => Some(&mut self.input),
            Focus::Secret => Some(&mut self.secret),
        }
    }

    fn clipboard(&mut self, cut: bool) {
        if let Some(f) = self.field() {
            if !f.selection().is_empty() && !f.secret {
                set_clipboard(f.selected());
                if cut {
                    f.insert("");
                    self.edited();
                }
            }
        } else if let Some(f) = self.page().and_then(|b| b.focused_frame()) {
            if cut { f.cut() } else { f.copy() }
        }
    }

    fn paste(&mut self) {
        if self.focus == Focus::Page {
            if let Some(f) = self.page().and_then(|b| b.focused_frame()) {
                f.paste();
            }
            return;
        }
        let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) else { return };
        if let Some(f) = self.field() {
            f.insert(text.trim());
        }
        self.edited();
    }

    fn edited(&mut self) {
        self.suggestion = None;
        if self.focus == Focus::Find {
            self.search_page(true, false);
        }
    }

    /// Whether what is in the address field could be something for the AI to do.
    pub fn can_wish(&self) -> bool {
        self.focus == Focus::Address && self.address.text != self.tab().url && self.address.text.trim().chars().count() > 3
    }

    pub fn suggestions(&self) -> Vec<shizuku_core::Entry> {
        // Nothing to suggest until the shown address has been changed.
        if self.focus != Focus::Address || self.address.text == self.tab().url {
            return Vec::new();
        }
        self.store.suggest(&self.address.text, 5)
    }

    // ---- Chromium events ----

    fn handle_engine_events(&mut self) {
        let Some(host) = self.screen.as_ref().map(|s| s.host.clone()) else { return };
        let logins = host.remote.logins.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        for (id, l) in logins {
            host.events.borrow_mut().push_back((id, Event::Ask {
                origin: l.origin, ask: Ask::Login { host: l.host, reply: l.reply },
            }));
        }
        loop {
            let next = host.events.borrow_mut().pop_front();
            let Some((id, event)) = next else { break };
            if self.popup.as_ref().is_some_and(|p| p.id == id) {
                self.popup_event(event);
                continue;
            }
            let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                // The tab is gone, but Chromium still needs an answer.
                if let Event::Ask { ask, .. } = event { ask.answer(false, "", "") }
                continue;
            };
            self.engine_event(i, id, event);
        }
    }

    fn engine_event(&mut self, i: usize, id: TabId, event: Event) {
        let shown = i == self.active;
        self.dirty |= shown;
        let tab = &mut self.tabs[i];
        match event {
            Event::Painted | Event::Closed => {}
            Event::Title(title) => {
                if tab.worlds.as_ref().is_some_and(|w| w.blank) { return }
                tab.title = title;
                self.dirty = true;
                if !tab.private {
                    self.store.retitle(&tab.url, &tab.title);
                }
                if shown { self.update_title() }
            }
            Event::Address(url) => {
                if url.split('#').next() != tab.url.split('#').next()
                    && let Some(mut b) = self.screen.as_ref().and_then(|s| s.remote.blocked.lock().ok()) {
                    b.insert(id, 0);
                }
                let host = tab.host();
                if let (Some(w), Some(host)) = (&mut tab.worlds, host) && w.blank {
                    if url == "about:blank" { return }
                    w.blank = false;
                    w.forget_blank(&host);
                }
                tab.url = url;
            }
            Event::Loading { active, back, forward } => {
                let finished = tab.loading && !active;
                (tab.loading, tab.back, tab.forward) = (active, back, forward);
                if active { self.ai.moved(id) }
                self.dirty = true;
                if active { tab.progress = 0.05 }
                if active && let (Some(s), Some(f)) = (&self.screen, tab.browser.as_ref().and_then(|b| b.main_frame()))
                    && s.remote.guards(&tab.url) {
                    add_css(&f, &s.remote.shield.css(&tab.url));
                }
                let blank = tab.worlds.as_ref().is_some_and(|w| w.blank);
                if finished && !blank && !tab.private && tab.error.is_none() {
                    self.store.visit(&tab.url, &tab.title);
                }
            }
            Event::Progress(p) => tab.progress = p as f32,
            Event::Failed(message) => { self.ai.moved(id); tab.error = Some(message) }
            Event::Crashed => {
                self.ai.moved(id);
                if let Some(h) = tab.host() { h.close_browser(1) }
                tab.browser = None;
                tab.worlds = None;
                tab.loading = false;
                tab.error = Some("ページの表示が停止しました".into());
            }
            Event::Cursor(kind) => if shown { self.cursor = cursor_icon(kind) },
            Event::Fullscreen(on) => if shown {
                self.fullscreen = on;
                self.panel = None;
                if let Some(s) = &self.screen {
                    s.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                }
                self.resized();
            },
            Event::OpenTab { url, background } => {
                let private = tab.private;
                let new = self.add_tab(&url, "", private, i + 1);
                let new_id = self.tabs[new].id;
                self.ai.popup(id, new_id);
                if self.ai.owns(new_id) { self.ensure_browser(new); let _ = self.attach_ai(new); } else if background { self.ensure_browser(new) } else { self.select(new) }
            }
            Event::Menu(mut menu) => if shown {
                menu.at.1 += self.page_top();
                self.panel = None;
                self.context = Some(menu);
            },
            // Nobody looks at these pages, so they get no permissions and their messages are taken as read.
            Event::Ask { ask: ask @ (Ask::Alert { .. } | Ask::Permission { .. } | Ask::Media { .. } | Ask::Login { .. }), .. } if self.ai.owns(id) => {
                let read = matches!(ask, Ask::Alert { .. });
                ask.answer(read, "", "");
            }
            Event::Ask { origin, ask } => {
                if let Ask::Prompt { default, .. } = &ask {
                    self.input.set(default);
                }
                if matches!(ask, Ask::Login { .. }) {
                    self.input.set("");
                    self.secret.set("");
                }
                let prompt = matches!(ask, Ask::Prompt { .. } | Ask::Login { .. });
                self.questions.push(Question { tab: id, origin, ask });
                if prompt && shown { self.set_focus(Focus::Dialog) }
            }
            // Chromium has already dropped these dialogs; permission prompts stay.
            Event::Withdraw => self.questions.retain(|q| {
                q.tab != id || !matches!(q.ask, Ask::Alert { .. } | Ask::Confirm { .. } | Ask::Prompt { .. } | Ask::Leave { .. })
            }),
            Event::Found { count, active } => self.found = (count, active),
            Event::Caret(r) => if let Some(s) = &self.screen {
                s.window.set_ime_cursor_area(
                    LogicalPosition::new(r.x as f32, r.y as f32 + self.page_top()), LogicalSize::new(r.width.max(1), r.height.max(1)));
            },
            Event::Page { frame, url, main, text } => self.page_message(i, frame, url, main, &text),
            Event::Message { listener, context, text } => self.extension_message(i, &listener, context, &text),
            Event::Traffic { request, begins } => self.ai.traffic(id, request, begins),
            Event::Handled { command, script, answer } => { self.ai.handled(id, command, answer); if let Some(w) = &mut tab.worlds {
                w.scripts.extend(script);
                if let Some((_, url)) = w.first.take_if(|f| f.0 <= command)
                    && let Some(f) = tab.browser.as_ref().and_then(|b| b.main_frame()) {
                    f.load_url(Some(&url.as_str().into()));
                }
            } },
            Event::Drag { mut data, allowed } => {
                let h = tab.host();
                if let (true, Some(h)) = (shown && self.drag_page, h) {
                    self.drag = Some(Drag { allowed, over: engine::drag_none() });
                    h.drag_target_drag_enter(Some(&mut data), Some(&self.mouse_event()), allowed);
                }
            }
            Event::DragOver(over) => if let Some(d) = &mut self.drag { d.over = over },
            Event::Download { id, path, percent, state, cancel } => {
                self.dirty = true;
                let private = tab.private;
                if !self.downloads.iter().any(|d| d.id == id) {
                    self.downloads.push(Download { id, path: String::new(), private, percent, state, cancel });
                    self.notify("ダウンロードを開始しました");
                }
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    if !path.is_empty() { d.path = path }
                    let finished = d.state != DownloadState::Done && state == DownloadState::Done;
                    (d.percent, d.state) = (percent, state);
                    let path = d.path.clone();
                    if finished {
                        if !private { self.store.add_download(&path) }
                        self.notify(format!("ダウンロードしました: {}", file_name(&path)));
                    }
                }
                // A tab opened only to start a download has nothing to show.
                if self.tabs.len() > 1 && let Some(t) = self.tabs.get(i)
                    && t.pixels.page.borrow().is_none() && !t.back && t.title.is_empty() {
                    self.close(i);
                }
            }
        }
    }

    // ---- Frame ----

    fn tick(&mut self) {
        if self.quitting || self.tabs.is_empty() {
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        self.open.target = (self.panel.is_some() || self.context.is_some()) as u8 as f32;
        let still = self.store.settings().reduce_motion;
        for s in [&mut self.open, &mut self.press] {
            if !s.settled() {
                self.dirty = true;
                if still { s.snap(s.target) } else { s.update(dt); }
            }
        }
        if self.tab().loading {
            self.clock += dt;
            self.dirty = true;
        }
        if self.notice.as_ref().is_some_and(|n| n.1 < now) {
            self.notice = None;
            self.dirty = true;
        }
        if !self.dropped.is_empty() && now - self.dropped_at > Duration::from_millis(80) {
            self.drop_files();
        }
        self.update_lists(now);
        if self.last_sync.is_none_or(|t| now - t > Duration::from_secs(30)) {
            self.last_sync = Some(now);
            let folder = self.store.settings().sync_folder.clone();
            if !folder.is_empty() && let Err(problem) = self.store.sync(folder.as_ref()) {
                self.notify(problem);
            }
        }
        if self.dirty {
            self.dirty = false;
            self.render();
        }
        if now - self.last_save > Duration::from_secs(5) {
            self.last_save = now;
            self.save();
        }
        if let Some(s) = &self.screen {
            let over_ui = !self.drag_page && self.hit(self.mouse).is_some();
            let text = self.fields.iter().any(|f| f.0.contains(self.mouse));
            let dragging = self.drag.as_ref().map(|d| if d.over == engine::drag_none() { CursorIcon::NoDrop } else { CursorIcon::Grabbing });
            s.window.set_cursor(if let Some(icon) = dragging { icon } else if text { CursorIcon::Text } else if over_ui { CursorIcon::Default } else { self.cursor });
        }
    }

    fn render(&mut self) {
        let Some(mut screen) = self.screen.take() else { return };
        let (w, h) = (screen.config.width, screen.config.height);
        let scale = screen.window.scale_factor() as f32;
        screen.canvas.begin(w, h, scale);
        self.shapes.clear();
        self.hits.clear();
        self.fields.clear();
        if !self.fullscreen {
            self.build(&mut screen.canvas, w as f32 / scale, h as f32 / scale);
            if let Some(caret) = self.caret_area(&mut screen.canvas) {
                screen.window.set_ime_cursor_area(
                    LogicalPosition::new(caret.x, caret.y), LogicalSize::new(caret.w, caret.h));
            }
        }
        let dark = self.tab().private || screen.window.theme() == Some(winit::window::Theme::Dark);
        #[cfg(target_os = "macos")]
        let native = {
            let settings = self.store.settings();
            let own = settings.look == Look::Expressive || settings.reduce_transparency;
            crate::native_glass::show(&screen.window, if own { &[] } else { &self.shapes }, screen.canvas.data(), (w, h), dark,
                                      self.tokens.accent) && !own
        };
        #[cfg(not(target_os = "macos"))]
        let native = false;
        if !native { screen.renderer.set_overlay(screen.canvas.data(), w, h) }

        use wgpu::CurrentSurfaceTexture as Current;
        let (frame, stale) = match screen.surface.get_current_texture() {
            Current::Success(f) => (f, false),
            Current::Suboptimal(f) => (f, true),
            Current::Outdated | Current::Lost => {
                screen.surface.configure(&screen.host.gpu.device, &screen.config);
                self.dirty = true;
                self.screen = Some(screen);
                return;
            }
            _ => {
                self.screen = Some(screen);
                return;
            }
        };
        let tab = &self.tabs[self.active];
        let page = tab.pixels.page.borrow();
        let popup = tab.pixels.popup.borrow();
        let top = (self.page_top() * scale).round();
        let mut layers = Vec::new();
        let bubble = self.popup.as_ref().map(|p| p.pixels.page.borrow());
        let above = self.popup_area(w as f32 / scale, h as f32 / scale).filter(|_| self.question().is_none())
            .zip(bubble.as_ref().and_then(|b| b.as_ref()))
            .map(|(r, texture)| Layer { texture, rect: [r.x * scale, r.y * scale, r.w * scale, r.h * scale].map(f32::round) });
        match page.as_ref() {
            Some(texture) if tab.error.is_none() && !tab.url.is_empty() => {
                // While resizing, the last page keeps its own size instead of stretching.
                let s = texture.size();
                let (w, h) = (s.width as f32, s.height as f32);
                if top > 0.0 {
                    // Mirrored upwards, so that the glass above the page has its colours to bend.
                    layers.push(Layer { texture, rect: [0.0, top, w, -h] });
                }
                layers.push(Layer { texture, rect: [0.0, top, w, h] });
                if let (Some(texture), Some((x, y, w, h))) = (popup.as_ref(), tab.pixels.popup_rect.get()) {
                    layers.push(Layer { texture, rect: [x as f32 * scale, top + y as f32 * scale, w as f32 * scale, h as f32 * scale] });
                }
            }
            _ => layers.push(Layer {
                texture: &screen.backdrops[tab.private as usize],
                rect: [0.0, 0.0, w as f32, h as f32],
            }),
        }
        // The system draws its glass itself.
        let shapes: Vec<Shape> = self.shapes.iter().filter(|_| !native).map(|s| Shape {
            x: s.x * scale, y: s.y * scale, w: s.w * scale, h: s.h * scale, radius: s.radius * scale, ..*s
        }).collect();
        let expressive = self.store.settings().look == Look::Expressive;
        let gpu = &screen.host.gpu;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        screen.renderer.draw(&mut encoder, &frame.texture.create_view(&Default::default()), &Frame {
            size: (w, h), scale, dark,
            reduce_transparency: self.store.settings().reduce_transparency,
            layers: &layers, shapes: &shapes, top: above.as_ref(),
            accent: if expressive { self.theme.primary } else { self.tokens.accent },
            merge: if expressive { [0.0, 24.0, 0.0, 0.0] } else { [0.0, 24.0, self.tokens.merge, self.tokens.merge] },
        });
        drop((page, popup));
        drop(bubble);
        gpu.queue.submit([encoder.finish()]);
        screen.window.pre_present_notify();
        gpu.queue.present(frame);
        if stale {
            screen.surface.configure(&gpu.device, &screen.config);
        }
        self.screen = Some(screen);
    }

    // ---- Input ----

    pub fn hit(&self, p: (f32, f32)) -> Option<&Action> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, a)| a)
    }

    /// Where the page begins, in logical pixels.
    fn page_top(&self) -> f32 {
        if self.fullscreen { 0.0 } else { HEADER }
    }

    fn popup_rect(&self) -> Option<Rect> {
        let s = self.screen.as_ref()?;
        let scale = s.window.scale_factor() as f32;
        self.popup_area(s.config.width as f32 / scale, s.config.height as f32 / scale)
    }

    fn mouse_event(&self) -> cef::MouseEvent {
        let (x, y) = self.popup_rect().map_or((0.0, self.page_top()), |r| (r.x, r.y));
        cef::MouseEvent {
            x: (self.mouse.0 - x) as i32, y: (self.mouse.1 - y) as i32,
            modifiers: keys::modifiers(self.modifiers) | self.buttons,
        }
    }

    fn mouse_button(&mut self, state: ElementState, button: MouseButton) {
        let down = state == ElementState::Pressed;
        let (kind, flag) = match button {
            MouseButton::Left => (MouseButtonType::LEFT, 16),
            MouseButton::Middle => (MouseButtonType::MIDDLE, 32),
            MouseButton::Right => (MouseButtonType::RIGHT, 64),
            MouseButton::Back => return if down { self.act(Action::Back) },
            MouseButton::Forward => return if down { self.act(Action::Forward) },
            _ => return,
        };
        self.dirty = true;
        if !down {
            self.press.press(false);
            self.drag_field = false;
            if let Some(action) = self.pressed.take() {
                if button == MouseButton::Left && self.hit(self.mouse) == Some(&action) {
                    self.act(action);
                }
                return;
            }
            if self.drag.is_some() {
                self.end_drag(true);
                self.buttons = 0;
                self.drag_page = false;
                return;
            }
            if self.drag_page {
                self.buttons &= !flag;
                self.drag_page = self.buttons != 0;
                if let Some(h) = self.page_host() {
                    h.send_mouse_click_event(Some(&self.mouse_event()), kind, 1, self.clicks.2);
                }
            }
            return;
        }
        let near = (self.clicks.1.0 - self.mouse.0).abs() < 4.0 && (self.clicks.1.1 - self.mouse.1).abs() < 4.0;
        let again = near && self.clicks.0.elapsed() < Duration::from_millis(450);
        self.clicks = (Instant::now(), self.mouse, if again { self.clicks.2 % 3 + 1 } else { 1 });

        if let Some(&(area, focus)) = self.fields.iter().find(|f| f.0.contains(self.mouse)) {
            if self.focus == focus {
                if self.clicks.2 > 1 {
                    if let Some(f) = self.field() { f.select_all() }
                } else {
                    let at = self.position_in(area);
                    let extend = self.modifiers.shift_key();
                    if let Some(f) = self.field() { f.to(at, extend) }
                    self.drag_field = true;
                }
            } else {
                self.set_focus(focus);
            }
            return;
        }
        if let Some(action) = self.hit(self.mouse).cloned() {
            if button == MouseButton::Middle {
                if let Action::Select(i) = action { self.act(Action::Close(i)) }
            } else if button == MouseButton::Left {
                self.press.press(true);
                self.pressed = Some(action);
            }
            return;
        }
        // A click beside an open panel only closes it.
        if self.panel.take().is_some() | self.context.take().is_some() {
            return;
        }
        if self.question().is_some() {
            return;
        }
        if self.popup_rect().is_some_and(|r| !r.contains(self.mouse)) {
            return self.close_popup();
        }
        if self.focus != Focus::Page {
            self.set_focus(Focus::Page);
        }
        self.buttons |= flag;
        self.drag_page = true;
        if let Some(h) = self.page_host() {
            h.send_mouse_click_event(Some(&self.mouse_event()), kind, 0, self.clicks.2);
        }
    }

    fn position_in(&mut self, area: Rect) -> usize {
        let Some(mut screen) = self.screen.take() else { return 0 };
        let x = self.mouse.0;
        let at = self.field().map_or(0, |f| f.real(crate::ui::caret_at(&mut screen.canvas, &f.visible(), area, x)));
        self.screen = Some(screen);
        at
    }

    fn moved(&mut self) {
        // The light on the glass follows the pointer.
        self.dirty = true;
        if self.drag_field {
            if let Some(&(area, _)) = self.fields.iter().find(|f| f.1 == self.focus) {
                let at = self.position_in(area);
                if let Some(f) = self.field() { f.to(at, true) }
            }
            return;
        }
        if let Some(drag) = &self.drag {
            if let Some(h) = self.page_host() {
                h.drag_target_drag_over(Some(&self.mouse_event()), drag.allowed);
            }
            return;
        }
        if let Some(h) = self.page_host() {
            let leave = !self.drag_page && self.hit(self.mouse).is_some();
            h.send_mouse_move_event(Some(&self.mouse_event()), leave as _);
        }
    }

    fn wheel(&mut self, dx: f32, dy: f32) {
        if self.panel.is_some() {
            self.panel_scroll = (self.panel_scroll - dy).clamp(0.0, self.panel_overflow);
            self.dirty = true;
        } else if self.hit(self.mouse).is_none() && let Some(h) = self.page_host() {
            h.send_mouse_wheel_event(Some(&self.mouse_event()), dx as i32, dy as i32);
        }
    }

    fn shortcut(&mut self, e: &KeyEvent) -> Option<Action> {
        let m = self.modifiers;
        let mac = cfg!(target_os = "macos");
        let command = if mac { m.super_key() } else { m.control_key() && !m.alt_key() };
        match &e.logical_key {
            Key::Named(NamedKey::Tab) if m.control_key() => {
                let n = self.tabs.len();
                Some(Action::Select((self.active + if m.shift_key() { n - 1 } else { 1 }) % n))
            }
            Key::Named(NamedKey::ArrowLeft) if !mac && m.alt_key() => Some(Action::Back),
            Key::Named(NamedKey::ArrowRight) if !mac && m.alt_key() => Some(Action::Forward),
            Key::Named(NamedKey::F5) => Some(Action::Reload),
            Key::Named(NamedKey::F12) => {
                if let Some(h) = self.page_host() {
                    h.show_dev_tools(Some(&Default::default()), None, None, None);
                }
                Some(Action::Absorb)
            }
            Key::Character(c) if command => {
                let editing = self.focus != Focus::Page;
                Some(match (c.to_lowercase().as_str(), m.shift_key()) {
                    ("t", false) => Action::NewTab,
                    ("t", true) => Action::Reopen,
                    ("n", true) => Action::NewPrivate,
                    ("w", false) => Action::Close(self.active),
                    ("l", false) => Action::EditAddress,
                    ("r", false) => Action::Reload,
                    ("f", false) => Action::Find,
                    ("d", false) => Action::Bookmark,
                    ("k", false) => Action::AskAi,
                    ("h", false) if !mac => Action::ShowPanel(Panel::History),
                    ("y", false) if mac => Action::ShowPanel(Panel::History),
                    ("j", false) => Action::ShowPanel(Panel::Downloads),
                    ("+" | "=" | ";", _) => Action::ZoomIn,
                    ("-", _) => Action::ZoomOut,
                    ("0", _) => Action::ZoomReset,
                    ("[", _) if mac => Action::Back,
                    ("]", _) if mac => Action::Forward,
                    ("q", _) => { self.quitting = true; Action::Absorb }
                    // In a page, Chromium handles editing keys itself, except on macOS.
                    ("a", false) if editing || mac => Action::SelectAll,
                    ("c", false) if editing || mac => Action::Copy,
                    ("x", false) if editing || mac => Action::Cut,
                    ("v", false) if editing || mac => Action::Paste,
                    ("9", _) => Action::Select(self.tabs.len() - 1),
                    (d, shift) => match d.parse::<usize>() {
                        Ok(n @ 1..=8) => Action::Select(n - 1),
                        _ => {
                            let pressed = format!("Ctrl+Shift+{}", d.to_uppercase());
                            let (id, command) = self.commands().into_iter().find(|(_, c)| shift && c.key == pressed)?;
                            Action::RunCommand(id, command.id)
                        }
                    },
                })
            }
            _ => None,
        }
    }

    fn key(&mut self, e: KeyEvent) {
        self.dirty = true;
        let down = e.state == ElementState::Pressed;
        if down {
            if let Some(action) = self.shortcut(&e) {
                return self.act(action);
            }
            if e.logical_key == Key::Named(NamedKey::Escape) && self.escape() {
                return;
            }
        }
        if self.question().is_some() && self.focus == Focus::Page {
            if down && e.logical_key == Key::Named(NamedKey::Enter) && !self.asks_permission() {
                self.act(Action::Answer(true));
            }
            return;
        }
        if self.focus == Focus::Page {
            if let Some(h) = self.page_host() {
                for k in keys::translate(&e, self.modifiers) {
                    h.send_key_event(Some(&k));
                }
            }
            return;
        }
        if !down || self.composing {
            return;
        }
        let shift = self.modifiers.shift_key();
        match &e.logical_key {
            Key::Named(NamedKey::Enter) => return self.submit(shift),
            Key::Named(NamedKey::Tab) if self.focus == Focus::Dialog && self.asks_login() => return self.set_focus(Focus::Secret),
            Key::Named(NamedKey::Tab) if self.focus == Focus::Secret && self.asks_login() => return self.set_focus(Focus::Dialog),
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) if self.focus == Focus::Address => {
                // The last row hands the text to the AI.
                let n = self.suggestions().len() + self.can_wish() as usize;
                if n > 0 {
                    let up = e.logical_key == Key::Named(NamedKey::ArrowUp);
                    self.suggestion = Some(match self.suggestion {
                        None => if up { n - 1 } else { 0 },
                        Some(i) => (i + if up { n - 1 } else { 1 }) % n,
                    });
                }
                return;
            }
            _ => {}
        }
        let Some(f) = self.field() else { return };
        let before = f.text.clone();
        match &e.logical_key {
            Key::Named(NamedKey::Backspace) => f.backspace(),
            Key::Named(NamedKey::Delete) => f.delete(),
            Key::Named(NamedKey::ArrowLeft) => f.left(shift),
            Key::Named(NamedKey::ArrowRight) => f.right(shift),
            Key::Named(NamedKey::Home) => f.to(0, shift),
            Key::Named(NamedKey::End) => f.to(usize::MAX, shift),
            _ => if let Some(t) = &e.text { f.insert(t) },
        }
        if f.text != before {
            self.edited();
        }
    }

    fn asks_login(&self) -> bool {
        self.question().is_some_and(|i| matches!(self.questions[i].ask, Ask::Login { .. }))
    }

    pub fn asks_permission(&self) -> bool {
        self.question().is_some_and(|i| {
            matches!(self.questions[i].ask,
                Ask::Permission { .. } | Ask::Media { .. } | Ask::Agent { .. } | Ask::Install(_) | Ask::Enable { .. }
                | Ask::SaveLogin(_) | Ask::FillLogin(_))
        })
    }

    /// Closes the topmost thing; false when there was nothing, so the page gets the key.
    fn escape(&mut self) -> bool {
        if self.drag.is_some() {
            self.end_drag(false);
            return true;
        }
        if self.panel.take().is_some() | self.context.take().is_some() {
            return true;
        }
        if self.question().is_some() {
            self.act(Action::Answer(false));
        } else if self.popup.is_some() {
            self.close_popup();
        } else if self.find_open {
            self.act(Action::FindClose);
        } else if self.focus != Focus::Page {
            self.set_focus(Focus::Page);
        } else if self.fullscreen {
            if let Some(h) = self.page_host() { h.exit_fullscreen(1) }
        } else {
            return false;
        }
        true
    }

    fn submit(&mut self, shift: bool) {
        match self.focus {
            Focus::Address => {
                if self.suggestion == Some(self.suggestions().len()) {
                    let text = self.address.text.clone();
                    return self.act(Action::Wish(text));
                }
                let url = match self.suggestion {
                    Some(i) => self.suggestions().get(i).map(|e| e.url.clone()),
                    None => resolve(&self.address.text, self.store.settings().engine),
                };
                if let Some(url) = url { self.navigate(&url) }
            }
            Focus::Find => self.search_page(!shift, true),
            Focus::Dialog if self.asks_login() => self.set_focus(Focus::Secret),
            Focus::Dialog | Focus::Secret => self.act(Action::Answer(true)),
            Focus::Page => {}
        }
    }

    fn ime(&mut self, event: Ime) {
        self.dirty = true;
        if self.focus == Focus::Page {
            let Some(h) = self.page_host() else { return };
            match event {
                Ime::Preedit(text, cursor) => {
                    if text.is_empty() {
                        if self.composing { h.ime_cancel_composition() }
                        self.composing = false;
                        return;
                    }
                    self.composing = true;
                    // Chromium counts UTF-16 units, winit bytes.
                    let units = |bytes: usize| text.get(..bytes).unwrap_or(&text).encode_utf16().count() as u32;
                    let end = units(text.len());
                    let (from, to) = cursor.map_or((end, end), |(a, b)| (units(a), units(b)));
                    let line = cef::CompositionUnderline {
                        range: cef::Range { from: 0, to: end }, color: 0xFF00_0000, ..Default::default()
                    };
                    let none = cef::Range { from: u32::MAX, to: u32::MAX };
                    h.ime_set_composition(Some(&text.as_str().into()), Some(&[line]), Some(&none),
                                          Some(&cef::Range { from, to }));
                }
                Ime::Commit(text) => {
                    self.composing = false;
                    let none = cef::Range { from: u32::MAX, to: u32::MAX };
                    h.ime_commit_text(Some(&text.as_str().into()), Some(&none), 0);
                }
                _ => {}
            }
            return;
        }
        match event {
            Ime::Preedit(text, _) => {
                self.composing = !text.is_empty();
                if let Some(f) = self.field() { f.preedit = text }
            }
            Ime::Commit(text) => {
                self.composing = false;
                if let Some(f) = self.field() {
                    f.preedit.clear();
                    f.insert(&text);
                }
                self.edited();
            }
            _ => {}
        }
    }

    /// Pages repaint as often as the display the window is on.
    fn match_display(&mut self) {
        let Some(s) = &self.screen else { return };
        let asked = std::env::var("SHIZUKU_FPS").ok().and_then(|v| v.parse::<i32>().ok());
        let display = s.window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|m| m.div_ceil(1000) as i32);
        let rate = asked.or(display).unwrap_or(60).max(1);
        if s.host.frame_rate.replace(rate) != rate {
            for h in self.tabs.iter().filter_map(Tab::host) {
                h.set_windowless_frame_rate(rate);
            }
        }
    }

    fn resized(&mut self) {
        self.match_display();
        let Some(s) = &mut self.screen else { return };
        let size = s.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        s.config.width = size.width;
        s.config.height = size.height;
        s.surface.configure(&s.host.gpu.device, &s.config);
        let scale = s.window.scale_factor();
        let logical: LogicalSize<f64> = size.to_logical(scale);
        let top = if self.fullscreen { 0.0 } else { HEADER as f64 };
        s.host.view.set((logical.width.round() as i32, (logical.height - top).round().max(1.0) as i32, scale as f32));
        for h in self.tabs.iter().filter_map(Tab::host).chain(self.popup.as_ref().and_then(|p| p.browser.host())) {
            h.notify_screen_info_changed();
            h.was_resized();
        }
        self.dirty = true;
    }

    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
        let shield = Arc::new(Shield::new(self.data.join("lists")));
        let lists = {
            let shield = shield.clone();
            std::thread::spawn(move || shield.build())
        };
        let window = Arc::new(event_loop.create_window(
            Window::default_attributes()
                .with_title("Shizuku")
                .with_inner_size(LogicalSize::new(1200.0, 780.0))
                .with_min_inner_size(LogicalSize::new(520.0, 400.0)),
        )?);
        window.set_ime_allowed(true);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::PRIMARY },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let hardware = adapter.get_info().device_type != wgpu::DeviceType::Cpu;
        // Linux passes frames as DMA-BUFs, which the driver has to support.
        let dma_buf = if cfg!(target_os = "linux") {
            wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF
        } else {
            wgpu::Features::empty()
        };
        let supported = adapter.features().contains(dma_buf);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & dma_buf,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))?;
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        // Pages arrive sRGB-encoded, so the surface must not encode again.
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).ok_or("no usable surface format")?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the window cannot be drawn to")?;
        config.format = format;
        config.view_formats = vec![];
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);

        let backdrop = |private| {
            let (w, h) = (256u32, 160u32);
            shizuku_glass::upload_page(&device, &queue, None, &crate::ui::backdrop(w, h, private), w, h)
        };
        let backdrops = [backdrop(false), backdrop(true)];
        let renderer = Renderer::new(&device, &queue, format);
        let shared = hardware && supported && std::env::var_os("SHIZUKU_SOFTWARE_PAINT").is_none();
        let remote = Arc::new(Remote::new(shield));
        if let Ok(mut b) = remote.blocker.write() {
            *b = self.extensions.blocker();
        }
        self.screen = Some(Screen {
            remote: remote.clone(),
            window, surface, config, renderer, canvas: Canvas::new(), backdrops,
            host: Rc::new(Host {
                gpu: Gpu { device, queue }, events: RefCell::default(), view: Cell::new((1, 1, 1.0)),
                frame_rate: Cell::new(60), shared_textures: Cell::new(shared), open_browsers: Cell::new(0), remote,
            }),
        });
        if let Some(c) = cef::request_context_get_global_context() { engine::protect(&c) }
        self.update_shield();
        // No page may load before the shield is up; other work went on meanwhile.
        let _ = lists.join();
        // Nor before the extensions are, but one that hangs must not keep the browser closed.
        let limit = Instant::now() + Duration::from_secs(4);
        while self.chrome.busy() && Instant::now() < limit {
            cef::do_message_loop_work();
            for m in self.chrome.poll().1 { self.notify(m) }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.resized();

        let (saved, active) = self.store.tabs();
        let (saved, active) = (saved.to_vec(), active);
        for t in saved {
            self.add_tab(&t.url, &t.title, false, self.tabs.len());
        }
        self.active = active.min(self.tabs.len().saturating_sub(1));
        let given = std::env::args().skip(1).find(|a| !a.starts_with('-'));
        if given.is_some() || self.tabs.is_empty() {
            let url = given.and_then(|a| resolve(&a, self.store.settings().engine)).unwrap_or_default();
            self.active = self.add_tab(&url, "", false, self.tabs.len());
        }
        self.select(self.active);
        Ok(())
    }
}

pub fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Shows a file in the system's file manager; never opens the file itself.
fn reveal(path: &str) {
    use std::process::Command;
    let path = std::path::Path::new(path);
    let folder = path.parent().unwrap_or(path);
    let result = if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(windows) {
        Command::new("explorer").arg(folder).spawn()
    } else {
        Command::new("xdg-open").arg(folder).spawn()
    };
    if let Err(e) = result {
        eprintln!("cannot show {}: {e}", folder.display());
    }
}

/// Id, link name and code of every extension that is on.
fn extension_code(all: &Extensions) -> Vec<(String, String, String)> {
    all.active().filter_map(|e| Some((e.id.clone(), e.listener(), e.script(Transport::Binding)?))).collect()
}

/// Adds rules that a page's own rules about styles do not apply to.
fn add_css(frame: &cef::Frame, css: &str) {
    if css.is_empty() { return }
    let code = format!("(()=>{{const s=new CSSStyleSheet();s.replaceSync({});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}})()",
                       serde_json::Value::from(css));
    frame.execute_java_script(Some(&code.as_str().into()), None, 0);
}

fn set_clipboard(text: &str) {
    if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
        eprintln!("clipboard: {e}");
    }
}

fn cursor_icon(kind: cef::CursorType) -> CursorIcon {
    use cef::CursorType as C;
    match kind {
        C::HAND => CursorIcon::Pointer,
        C::IBEAM => CursorIcon::Text,
        C::VERTICALTEXT => CursorIcon::VerticalText,
        C::CROSS => CursorIcon::Crosshair,
        C::WAIT => CursorIcon::Wait,
        C::PROGRESS => CursorIcon::Progress,
        C::HELP => CursorIcon::Help,
        C::MOVE => CursorIcon::Move,
        C::GRAB => CursorIcon::Grab,
        C::GRABBING => CursorIcon::Grabbing,
        C::NOTALLOWED | C::NODROP => CursorIcon::NotAllowed,
        C::ZOOMIN => CursorIcon::ZoomIn,
        C::ZOOMOUT => CursorIcon::ZoomOut,
        C::EASTRESIZE | C::WESTRESIZE | C::EASTWESTRESIZE => CursorIcon::EwResize,
        C::COLUMNRESIZE => CursorIcon::ColResize,
        C::ROWRESIZE => CursorIcon::RowResize,
        C::NORTHRESIZE | C::SOUTHRESIZE | C::NORTHSOUTHRESIZE => CursorIcon::NsResize,
        C::NORTHEASTRESIZE | C::SOUTHWESTRESIZE | C::NORTHEASTSOUTHWESTRESIZE => CursorIcon::NeswResize,
        C::NORTHWESTRESIZE | C::SOUTHEASTRESIZE | C::NORTHWESTSOUTHEASTRESIZE => CursorIcon::NwseResize,
        _ => CursorIcon::Default,
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screen.is_none() && let Err(e) = self.start(event_loop) {
            self.failure = Some(e);
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.tabs.is_empty() {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.quitting = true,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.resized(),
            WindowEvent::Moved(_) => self.match_display(),
            WindowEvent::ThemeChanged(_) => self.update_theme(),
            WindowEvent::DroppedFile(path) => {
                self.dropped.push(path);
                self.dropped_at = Instant::now();
            }
            WindowEvent::RedrawRequested => self.dirty = true,
            WindowEvent::Focused(on) => {
                if let Some(h) = self.page_host() {
                    h.set_focus((on && self.focus == Focus::Page) as _);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => self.key(event),
            WindowEvent::Ime(event) => self.ime(event),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.screen.as_ref().map_or(1.0, |s| s.window.scale_factor());
                let p = position.to_logical::<f32>(scale);
                self.mouse = (p.x, p.y);
                self.moved();
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(h) = self.page_host() {
                    h.send_mouse_move_event(Some(&self.mouse_event()), 1);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(state, button),
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => self.wheel(x * 100.0, y * 100.0),
                MouseScrollDelta::PixelDelta(p) => {
                    let scale = self.screen.as_ref().map_or(1.0, |s| s.window.scale_factor());
                    let p = p.to_logical::<f32>(scale);
                    self.wheel(p.x, p.y);
                }
            },
            _ => {}
        }
    }
}
