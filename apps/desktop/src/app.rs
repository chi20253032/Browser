//! Window, tabs and input. Drawing is in ui.rs.
use crate::canvas::{Canvas, Rect};
use crate::engine::{self, Ask, ContextMenu, DownloadState, Event, Gpu, Host, Pixels, TabId};
use crate::field::Field;
use crate::keys;
use cef::{ImplBrowser, ImplBrowserHost, ImplDownloadItemCallback, ImplFrame, MouseButtonType};
use shizuku_core::{SavedTab, Spring, Store, Tokens, display_host, resolve};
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
    Settings,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    /// Swallows the click, so it does not reach the page.
    Absorb,
    Back, Forward, Reload, EditAddress, Expand,
    NewTab, NewPrivate, Select(usize), Close(usize), Reopen,
    Open(String), OpenInTab(String),
    Bookmark, ShowPanel(Panel), ClosePanel,
    Find, FindNext, FindPrevious, FindClose,
    ZoomIn, ZoomOut, ZoomReset,
    ReduceTransparency, ReduceMotion, NextEngine, ClearHistory, CancelDownload(u32),
    Answer(bool),
    Copy, Cut, Paste, SelectAll, CopyText(String),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Page,
    Address,
    Find,
    Dialog,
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
    pub scroll: f64,
    pub browser: Option<cef::Browser>,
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

pub struct Download {
    pub id: u32,
    pub name: String,
    pub percent: i32,
    pub state: DownloadState,
    cancel: cef::DownloadItemCallback,
}

pub struct Question {
    pub tab: TabId,
    pub origin: String,
    pub ask: Ask,
}

struct Screen {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    canvas: Canvas,
    backdrops: [wgpu::Texture; 2],
    host: Rc<Host>,
}

pub struct App {
    screen: Option<Screen>,
    failure: Option<Error>,
    pub tokens: Tokens,
    pub store: Store,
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
    pub find_open: bool,
    pub found: (i32, i32),
    pub panel: Option<Panel>,
    /// The panel still being drawn while it shrinks away.
    pub shown_panel: Panel,
    pub panel_scroll: f32,
    pub panel_overflow: f32,
    pub context: Option<ContextMenu>,
    pub compact: Spring,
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

pub fn run(mut event_loop: EventLoop<()>, data: PathBuf) -> Result<(), Error> {
    let mut app = App::new(Store::open(data.join("data.json")));
    while !app.quitting {
        cef::do_message_loop_work();
        app.handle_engine_events();
        if let PumpStatus::Exit(_) = event_loop.pump_app_events(Some(Duration::from_millis(1)), &mut app) {
            break;
        }
        app.tick();
        if let Some(e) = app.failure.take() {
            return Err(e);
        }
    }
    app.save();
    // Browsers must be gone before Chromium shuts down.
    app.questions.clear();
    app.downloads.clear();
    let host = app.screen.as_ref().map(|s| s.host.clone());
    for tab in app.tabs.drain(..) {
        if let Some(h) = tab.host() {
            h.close_browser(1);
        }
    }
    app.private = None;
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
    fn new(store: Store) -> Self {
        let now = Instant::now();
        Self {
            screen: None, failure: None, tokens: Tokens::default(), store,
            tabs: Vec::new(), active: 0, next_id: 1, closed: Vec::new(), private: None,
            downloads: Vec::new(), questions: Vec::new(),
            focus: Focus::Page, address: Field::default(), find: Field::default(), input: Field::default(),
            find_open: false, found: (0, 0), panel: None, shown_panel: Panel::Main, panel_scroll: 0.0,
            panel_overflow: 0.0, context: None,
            compact: Spring::new(0.0), open: Spring::new(0.0), press: Spring::new(0.0), pressed: None,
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
    fn page_host(&self) -> Option<cef::BrowserHost> {
        self.page()?.host()
    }

    fn add_tab(&mut self, url: &str, title: &str, private: bool, at: usize) -> usize {
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, Tab {
            id: self.next_id, url: url.into(), title: title.into(), private,
            loading: false, progress: 0.0, back: false, forward: false, error: None, scroll: 0.0,
            browser: None, pixels: Rc::default(),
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
        if let Some(h) = self.page_host() {
            h.was_hidden(1);
            h.set_focus(0);
        }
        self.active = i;
        self.find_open = false;
        self.compact.target = 0.0;
        self.ensure_browser(i);
        if let Some(h) = self.page_host() {
            h.was_hidden(0);
            h.was_resized();
        }
        let blank = self.tab().url.is_empty();
        self.set_focus(if blank { Focus::Address } else { Focus::Page });
        self.update_title();
    }

    /// Restored tabs load only when first shown.
    fn ensure_browser(&mut self, i: usize) {
        let Some(screen) = &self.screen else { return };
        let tab = &mut self.tabs[i];
        if tab.browser.is_some() || tab.url.is_empty() {
            return;
        }
        if tab.private && self.private.is_none() {
            self.private = engine::private_context();
            if self.private.is_none() {
                tab.error = Some("プライベートモードを開始できませんでした".into());
                return;
            }
        }
        let context = if tab.private { self.private.as_mut() } else { None };
        tab.error = None;
        tab.browser = engine::open(tab.id, &screen.host, &tab.pixels, &tab.url, context);
        if tab.browser.is_none() {
            tab.error = Some("ページを開始できませんでした".into());
        }
    }

    fn navigate(&mut self, url: &str) {
        let i = self.active;
        self.tabs[i].url = url.into();
        self.tabs[i].error = None;
        self.tabs[i].title.clear();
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
        let tab = self.tabs.remove(i);
        self.questions.retain(|q| q.tab != tab.id);
        if let Some(h) = tab.host() {
            h.close_browser(1);
        }
        if !tab.private && !tab.url.is_empty() {
            self.closed.push(SavedTab { url: tab.url, title: tab.title });
        }
        if self.tabs.is_empty() {
            self.quitting = true;
            return;
        }
        // The last private tab takes its cookies with it.
        if !self.tabs.iter().any(|t| t.private) {
            self.private = None;
        }
        if self.active > i || self.active == self.tabs.len() {
            self.active -= 1;
        }
        self.select(self.active);
    }

    fn save(&mut self) {
        let keep: Vec<&Tab> = self.tabs.iter().filter(|t| !t.private && !t.url.is_empty()).collect();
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
            Action::Expand => self.compact.target = 0.0,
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
                self.panel = Some(p);
                self.shown_panel = p;
                self.panel_scroll = 0.0;
                self.compact.target = 0.0;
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
            Action::ReduceTransparency | Action::ReduceMotion | Action::NextEngine => {
                let mut s = self.store.settings().clone();
                match action {
                    Action::ReduceTransparency => s.reduce_transparency ^= true,
                    Action::ReduceMotion => s.reduce_motion ^= true,
                    _ => s.engine = s.engine.next(),
                }
                self.store.set_settings(s);
            }
            Action::ClearHistory => self.store.clear_history(),
            Action::CancelDownload(id) => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) { d.cancel.cancel() }
            }
            Action::Answer(yes) => {
                if let Some(i) = self.question() {
                    let q = self.questions.remove(i);
                    q.ask.answer(yes, &self.input.text);
                    self.set_focus(Focus::Page);
                }
            }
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
        self.questions.iter().position(|q| q.tab == id)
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
            self.compact.target = 0.0;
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
        }
    }

    fn clipboard(&mut self, cut: bool) {
        if let Some(f) = self.field() {
            if !f.selection().is_empty() {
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
        loop {
            let next = host.events.borrow_mut().pop_front();
            let Some((id, event)) = next else { break };
            let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                // The tab is gone, but Chromium still needs an answer.
                if let Event::Ask { ask, .. } = event { ask.answer(false, "") }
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
                tab.title = title;
                self.dirty = true;
                if !tab.private {
                    self.store.retitle(&tab.url, &tab.title);
                }
                if shown { self.update_title() }
            }
            Event::Address(url) => {
                if url != tab.url { tab.scroll = 0.0 }
                tab.url = url;
                if shown { self.compact.target = 0.0 }
            }
            Event::Loading { active, back, forward } => {
                let finished = tab.loading && !active;
                (tab.loading, tab.back, tab.forward) = (active, back, forward);
                if active { tab.progress = 0.05 }
                if finished && !tab.private && tab.error.is_none() {
                    self.store.visit(&tab.url, &tab.title);
                }
            }
            Event::Progress(p) => tab.progress = p as f32,
            Event::Failed(message) => tab.error = Some(message),
            Event::Crashed => {
                if let Some(h) = tab.host() { h.close_browser(1) }
                tab.browser = None;
                tab.loading = false;
                tab.error = Some("ページの表示が停止しました".into());
            }
            Event::Scrolled(y) => {
                let delta = y - tab.scroll;
                if y < 8.0 || delta < -6.0 {
                    if shown { self.compact.target = 0.0 }
                    tab.scroll = y;
                } else if delta > 6.0 {
                    if shown && self.focus == Focus::Page && self.panel.is_none() && !self.find_open {
                        self.compact.target = 1.0;
                    }
                    tab.scroll = y;
                }
            }
            Event::Cursor(kind) => if shown { self.cursor = cursor_icon(kind) },
            Event::Fullscreen(on) => if shown {
                self.fullscreen = on;
                if let Some(s) = &self.screen {
                    s.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                }
            },
            Event::OpenTab { url, background } => {
                let private = tab.private;
                let new = self.add_tab(&url, "", private, i + 1);
                if background { self.ensure_browser(new) } else { self.select(new) }
            }
            Event::Menu(menu) => if shown {
                self.panel = None;
                self.context = Some(menu);
            },
            Event::Ask { origin, ask } => {
                if let Ask::Prompt { default, .. } = &ask {
                    self.input.set(default);
                }
                let prompt = matches!(ask, Ask::Prompt { .. });
                self.questions.push(Question { tab: id, origin, ask });
                if prompt && shown { self.set_focus(Focus::Dialog) }
            }
            // Chromium has already dropped these dialogs; permission prompts stay.
            Event::Withdraw => self.questions.retain(|q| {
                q.tab != id || matches!(q.ask, Ask::Permission { .. } | Ask::Media { .. })
            }),
            Event::Found { count, active } => self.found = (count, active),
            Event::Caret(r) => if let Some(s) = &self.screen {
                s.window.set_ime_cursor_area(
                    LogicalPosition::new(r.x, r.y), LogicalSize::new(r.width.max(1), r.height.max(1)));
            },
            Event::Download { id, name, percent, state, cancel } => {
                self.dirty = true;
                match self.downloads.iter_mut().find(|d| d.id == id) {
                    Some(d) => {
                        if !name.is_empty() { d.name = name }
                        (d.percent, d.state) = (percent, state);
                    }
                    None => self.downloads.push(Download { id, name, percent, state, cancel }),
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
        for s in [&mut self.compact, &mut self.open, &mut self.press] {
            if !s.settled() {
                self.dirty = true;
                if still { s.snap(s.target) } else { s.update(dt); }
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
            s.window.set_cursor(if text { CursorIcon::Text } else if over_ui { CursorIcon::Default } else { self.cursor });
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
        screen.renderer.set_overlay(screen.canvas.data(), w, h);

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
        let mut layers = Vec::new();
        match page.as_ref() {
            Some(texture) if tab.error.is_none() && !tab.url.is_empty() => {
                // While resizing, the last page keeps its own size instead of stretching.
                let s = texture.size();
                layers.push(Layer { texture, rect: [0.0, 0.0, s.width as f32, s.height as f32] });
                if let (Some(texture), Some((x, y, w, h))) = (popup.as_ref(), tab.pixels.popup_rect.get()) {
                    layers.push(Layer { texture, rect: [x as f32 * scale, y as f32 * scale, w as f32 * scale, h as f32 * scale] });
                }
            }
            _ => layers.push(Layer {
                texture: &screen.backdrops[tab.private as usize],
                rect: [0.0, 0.0, w as f32, h as f32],
            }),
        }
        let shapes: Vec<Shape> = self.shapes.iter().map(|s| Shape {
            x: s.x * scale, y: s.y * scale, w: s.w * scale, h: s.h * scale, radius: s.radius * scale, ..*s
        }).collect();
        let gpu = &screen.host.gpu;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        screen.renderer.draw(&mut encoder, &frame.texture.create_view(&Default::default()), &Frame {
            size: (w, h), scale, light: (self.mouse.0 * scale, self.mouse.1 * scale),
            reduce_transparency: self.store.settings().reduce_transparency,
            layers: &layers, shapes: &shapes,
        });
        drop((page, popup));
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

    fn mouse_event(&self) -> cef::MouseEvent {
        cef::MouseEvent {
            x: self.mouse.0 as i32, y: self.mouse.1 as i32,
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
            self.press.target = 0.0;
            self.drag_field = false;
            if let Some(action) = self.pressed.take() {
                if button == MouseButton::Left && self.hit(self.mouse) == Some(&action) {
                    self.act(action);
                }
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
                self.press.target = 1.0;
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
        let at = self.field().map_or(0, |f| crate::ui::caret_at(&mut screen.canvas, f, area, x));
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
            // Chromium does not report scroll offsets for every page, so the wheel counts too.
            if dy > 2.0 {
                self.compact.target = 0.0;
            } else if dy < -2.0 && self.focus == Focus::Page && !self.find_open && !self.tab().url.is_empty() {
                self.compact.target = 1.0;
            }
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
                    (d, _) => match d.parse::<usize>() {
                        Ok(n @ 1..=8) => Action::Select(n - 1),
                        _ => return None,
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
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) if self.focus == Focus::Address => {
                let n = self.suggestions().len();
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

    pub fn asks_permission(&self) -> bool {
        self.question().is_some_and(|i| {
            matches!(self.questions[i].ask, Ask::Permission { .. } | Ask::Media { .. })
        })
    }

    /// Closes the topmost thing; false when there was nothing, so the page gets the key.
    fn escape(&mut self) -> bool {
        if self.panel.take().is_some() | self.context.take().is_some() {
            return true;
        }
        if self.question().is_some() {
            self.act(Action::Answer(false));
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
                let url = match self.suggestion {
                    Some(i) => self.suggestions().get(i).map(|e| e.url.clone()),
                    None => resolve(&self.address.text, self.store.settings().engine),
                };
                if let Some(url) = url { self.navigate(&url) }
            }
            Focus::Find => self.search_page(!shift, true),
            Focus::Dialog => self.act(Action::Answer(true)),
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
        let asked = std::env::var("SHIZUKU_FPS").ok().and_then(|v| v.parse::<u32>().ok());
        let display = s.window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|m| m.div_ceil(1000));
        let rate = asked.or(display).unwrap_or(60).clamp(30, 1000) as i32;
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
        s.host.view.set((logical.width.round() as i32, logical.height.round() as i32, scale as f32));
        for h in self.tabs.iter().filter_map(Tab::host) {
            h.notify_screen_info_changed();
            h.was_resized();
        }
        self.dirty = true;
    }

    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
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
        self.screen = Some(Screen {
            window, surface, config, renderer, canvas: Canvas::new(), backdrops,
            host: Rc::new(Host {
                gpu: Gpu { device, queue }, events: RefCell::default(), view: Cell::new((1, 1, 1.0)),
                frame_rate: Cell::new(60), shared_textures: Cell::new(shared), open_browsers: Cell::new(0),
            }),
        });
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
