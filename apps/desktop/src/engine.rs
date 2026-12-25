//! Chromium: every callback becomes an `Event` that the app handles in its own loop.
//! CEF runs its UI thread on our main thread, so plain `Rc` is enough here.
use cef::osr_texture_import::SharedTextureHandle;
use cef::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::raw::c_int;
use std::path::PathBuf;
use std::rc::Rc as Shared;
use std::sync::{Arc, Mutex, RwLock};
use shizuku_core::{Extension, display_host};
use shizuku_core::migrate::Password;
use shizuku_core::shield::{List, Shield, clean};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use shizuku_core::pattern::Blocker;

pub type TabId = u32;

pub enum Ask {
    Permission { what: String, reply: PermissionPromptCallback },
    Media { what: String, wanted: u32, reply: MediaAccessCallback },
    Alert { text: String, reply: JsdialogCallback },
    Confirm { text: String, reply: JsdialogCallback },
    Prompt { text: String, default: String, reply: JsdialogCallback },
    Leave { reply: JsdialogCallback },
    Login { host: String, reply: AuthCallback },
    /// These two come from the browser itself; the app acts on the answer.
    Install(Box<Extension>),
    Enable { id: String, name: String, grants: Vec<String> },
    Chrome(Box<crate::chrome::Offer>),
    /// An AI needs the user's consent.
    Agent { title: String, text: String, reply: shizuku_core::agent::Reply, waits: std::sync::Weak<()> },
    /// Whether AIs may do everything without asking.
    Free,
    Input(crate::app::ai::Input),
    /// Something for a phone: a QR code or a number.
    Show { title: String, text: String, qr: Option<crate::canvas::Qr> },
    SaveLogin(Password),
    FillLogin(Password),
}

impl Ask {
    /// Chromium waits for exactly one answer.
    pub fn answer(self, yes: bool, input: &str, secret: &str) {
        match self {
            Ask::Permission { reply, .. } => reply.cont(if yes {
                PermissionRequestResult::ACCEPT
            } else {
                PermissionRequestResult::DENY
            }),
            Ask::Media { wanted, reply, .. } => if yes { reply.cont(wanted) } else { reply.cancel() },
            Ask::Alert { reply, .. } | Ask::Confirm { reply, .. } | Ask::Leave { reply } => {
                reply.cont(yes as _, None)
            }
            Ask::Login { reply, .. } => if yes { reply.cont(Some(&input.into()), Some(&secret.into())) } else { reply.cancel() },
            Ask::Agent { reply, .. } => { let _ = reply.send(Ok(yes.into())); }
            Ask::Free | Ask::Input(_) | Ask::Show { .. } | Ask::Install(_) | Ask::Enable { .. } | Ask::Chrome(_) | Ask::SaveLogin(_) | Ask::FillLogin(_) => {}
            Ask::Prompt { reply, .. } => reply.cont(yes as _, Some(&input.into())),
        }
    }
}

pub struct ContextMenu {
    pub at: (f32, f32),
    pub link: String,
    pub image: String,
    pub selection: String,
    pub editable: bool,
}

pub enum Event {
    Painted,
    Title(String),
    Address(String),
    Loading { active: bool, back: bool, forward: bool },
    Progress(f64),
    Failed(String),
    Crashed,
    Cursor(CursorType),
    Fullscreen(bool),
    OpenTab { url: String, background: bool },
    Menu(ContextMenu),
    Ask { origin: String, ask: Ask },
    Withdraw,
    Found { count: i32, active: i32 },
    Caret(Rect),
    Download { id: u32, path: String, percent: i32, state: DownloadState, cancel: DownloadItemCallback },
    Closed,
    /// Our script in a page (see page.js) reports something; `url` is where Chromium says it runs.
    Page { frame: Frame, url: String, main: bool, text: String },
    Drag { data: DragData, allowed: DragOperationsMask },
    DragOver(DragOperationsMask),
    /// Code of an extension sent something from its world in this page.
    Message { listener: String, context: i64, text: String },
    /// Chromium has carried out a command of `Worlds`; `script` names an added script.
    Handled { command: i32, script: Option<String>, answer: serde_json::Value },
    /// What came of a question asked through `Link`.
    Answer { command: i32, answer: serde_json::Value },
    /// A request of the page begins or ends.
    Traffic { request: String, begins: bool },
}

/// What Chromium's network thread shares with us. Everything else stays on the main thread.
pub struct Remote {
    pub blocker: RwLock<Blocker>,
    pub shield: Arc<Shield>,
    pub shield_on: AtomicBool,
    /// Hosts the shield leaves alone.
    pub trusted: RwLock<Vec<String>>,
    /// How much was blocked on the current page of each tab.
    pub blocked: Mutex<HashMap<TabId, u32>>,
    /// The address each tab last asked for.
    pages: Mutex<HashMap<TabId, String>>,
    /// Filter lists that arrived.
    pub fetched: Mutex<Vec<(&'static str, Vec<u8>)>>,
    /// An extension from the Chrome Web Store, by id; nothing when the download failed.
    pub package: Mutex<Option<(String, Option<Vec<u8>>)>>,
    pub logins: Mutex<Vec<(TabId, Login)>>,
}

impl Remote {
    /// Where a tab is heading, even if nothing is there.
    pub fn asked(&self, tab: TabId) -> Option<String> {
        self.pages.lock().ok()?.get(&tab).cloned()
    }
    pub fn new(shield: Arc<Shield>) -> Self {
        Self {
            blocker: Default::default(), shield, shield_on: AtomicBool::new(true),
            trusted: Default::default(), blocked: Default::default(), pages: Default::default(), fetched: Default::default(), package: Default::default(), logins: Default::default(),
        }
    }
    pub fn guards(&self, page: &str) -> bool {
        self.shield_on.load(Ordering::Relaxed)
            && !self.trusted.read().is_ok_and(|t| t.iter().any(|h| h == display_host(page)))
    }
}

pub struct Login {
    pub origin: String,
    pub host: String,
    pub reply: AuthCallback,
}
// SAFETY: the reference count is atomic and CEF lets any thread answer.
unsafe impl Send for Login {}

#[derive(Clone, Copy, PartialEq)]
pub enum DownloadState {
    Running,
    Done,
    Stopped,
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// What all tabs share with Chromium.
pub struct Host {
    pub gpu: Gpu,
    pub events: RefCell<VecDeque<(TabId, Event)>>,
    /// Page size in logical pixels, and the display scale.
    pub view: Cell<(i32, i32, f32)>,
    /// Follows the refresh rate of the display.
    pub frame_rate: Cell<i32>,
    pub shared_textures: Cell<bool>,
    pub open_browsers: Cell<usize>,
    pub remote: Arc<Remote>,
}

/// The latest pixels of one tab.
#[derive(Default)]
pub struct Pixels {
    pub page: RefCell<Option<wgpu::Texture>>,
    pub popup: RefCell<Option<wgpu::Texture>>,
    /// Where an open `<select>` list goes, in logical pixels.
    pub popup_rect: Cell<Option<(i32, i32, i32, i32)>>,
    /// For pages that do not fill the window, in logical pixels.
    pub size: Cell<Option<(i32, i32)>>,
}

#[derive(Clone)]
pub struct Sink {
    id: TabId,
    host: Shared<Host>,
    pixels: Shared<Pixels>,
}

impl Sink {
    fn send(&self, event: Event) {
        self.host.events.borrow_mut().push_back((self.id, event));
    }
    fn target(&self, kind: PaintElementType) -> &RefCell<Option<wgpu::Texture>> {
        if kind == PaintElementType::POPUP { &self.pixels.popup } else { &self.pixels.page }
    }
}

fn text(s: Option<&CefString>) -> String {
    s.map(|s| s.to_string()).unwrap_or_default()
}
pub fn owned(s: &CefStringUserfree) -> String {
    CefString::from(s).to_string()
}

wrap_render_handler! {
    struct Render { sink: Sink }
    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let (w, h, _) = self.sink.host.view.get();
                let (w, h) = self.sink.pixels.size.get().unwrap_or((w, h));
                *rect = Rect { x: 0, y: 0, width: w.max(1), height: h.max(1) };
            }
        }
        fn screen_info(&self, _browser: Option<&mut Browser>, info: Option<&mut ScreenInfo>) -> c_int {
            let Some(info) = info else { return 0 };
            let (w, h, scale) = self.sink.host.view.get();
            info.device_scale_factor = scale;
            info.depth = 24;
            info.depth_per_component = 8;
            info.rect = Rect { x: 0, y: 0, width: w, height: h };
            info.available_rect = info.rect.clone();
            1
        }
        fn screen_point(&self, _browser: Option<&mut Browser>, view_x: c_int, view_y: c_int,
                        screen_x: Option<&mut c_int>, screen_y: Option<&mut c_int>) -> c_int {
            if let (Some(x), Some(y)) = (screen_x, screen_y) { *x = view_x; *y = view_y; }
            1
        }
        fn on_popup_show(&self, _browser: Option<&mut Browser>, show: c_int) {
            if show == 0 {
                self.sink.pixels.popup_rect.set(None);
                self.sink.pixels.popup.replace(None);
                self.sink.send(Event::Painted);
            }
        }
        fn on_popup_size(&self, _browser: Option<&mut Browser>, rect: Option<&Rect>) {
            self.sink.pixels.popup_rect.set(rect.map(|r| (r.x, r.y, r.width, r.height)));
        }
        fn on_paint(&self, _browser: Option<&mut Browser>, type_: PaintElementType, _dirty: Option<&[Rect]>,
                    buffer: *const u8, width: c_int, height: c_int) {
            if buffer.is_null() || width <= 0 || height <= 0 { return; }
            // SAFETY: CEF passes width * height BGRA pixels, valid during this call.
            let bgra = unsafe { std::slice::from_raw_parts(buffer, width as usize * height as usize * 4) };
            let gpu = &self.sink.host.gpu;
            let target = self.sink.target(type_);
            let old = target.take();
            let new = shizuku_glass::upload_page(&gpu.device, &gpu.queue, old, bgra, width as u32, height as u32);
            target.replace(Some(new));
            self.sink.send(Event::Painted);
        }
        fn on_accelerated_paint(&self, _browser: Option<&mut Browser>, type_: PaintElementType,
                                _dirty: Option<&[Rect]>, info: Option<&AcceleratedPaintInfo>) {
            let Some(info) = info else { return };
            let gpu = &self.sink.host.gpu;
            // SAFETY: called within the paint callback, while the shared frame is valid.
            match unsafe { SharedTextureHandle::new(info).import_texture(&gpu.device, &gpu.queue) } {
                Ok(texture) => {
                    self.sink.target(type_).replace(Some(texture));
                    self.sink.send(Event::Painted);
                }
                Err(error) => {
                    // New tabs, and this one once reloaded by the app, copy through memory instead.
                    if self.sink.host.shared_textures.replace(false) {
                        eprintln!("shared textures are unavailable, using memory copies: {error}");
                        self.sink.send(Event::Crashed);
                    }
                }
            }
        }
        fn start_dragging(&self, _browser: Option<&mut Browser>, data: Option<&mut DragData>,
                          allowed: DragOperationsMask, _x: c_int, _y: c_int) -> c_int {
            // Cloning makes it writable; the pixels of a dragged picture need not come along.
            let Some(data) = data.and_then(|d| ImplDragData::clone(d)) else { return 0 };
            data.reset_file_contents();
            self.sink.send(Event::Drag { data, allowed });
            1
        }
        fn update_drag_cursor(&self, _browser: Option<&mut Browser>, operation: DragOperationsMask) {
            self.sink.send(Event::DragOver(operation));
        }
        fn on_ime_composition_range_changed(&self, _browser: Option<&mut Browser>, _selected: Option<&Range>,
                                            bounds: Option<&[Rect]>) {
            if let Some(last) = bounds.and_then(|b| b.last()) {
                self.sink.send(Event::Caret(last.clone()));
            }
        }
    }
}

wrap_display_handler! {
    struct Display { sink: Sink }
    impl DisplayHandler {
        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                self.sink.send(Event::Address(text(url)));
            }
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            self.sink.send(Event::Title(text(title)));
        }
        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: c_int) {
            self.sink.send(Event::Fullscreen(fullscreen != 0));
        }
        fn on_loading_progress_change(&self, _browser: Option<&mut Browser>, progress: f64) {
            self.sink.send(Event::Progress(progress));
        }
        fn on_cursor_change(&self, _browser: Option<&mut Browser>, _cursor: CursorHandle, type_: CursorType,
                            _custom: Option<&CursorInfo>) -> c_int {
            self.sink.send(Event::Cursor(type_));
            1
        }
    }
}

wrap_load_handler! {
    struct Load { sink: Sink }
    impl LoadHandler {
        fn on_loading_state_change(&self, _browser: Option<&mut Browser>, is_loading: c_int, back: c_int, forward: c_int) {
            self.sink.send(Event::Loading { active: is_loading != 0, back: back != 0, forward: forward != 0 });
        }
        fn on_load_error(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, code: Errorcode,
                         error: Option<&CefString>, _url: Option<&CefString>) {
            // An aborted load is a download or a newer navigation, not a failure.
            if frame.is_some_and(|f| f.is_main() != 0) && code != Errorcode::ABORTED {
                self.sink.send(Event::Failed(text(error)));
            }
        }
    }
}

/// The names filter lists use.
fn kind(t: ResourceType) -> &'static str {
    use sys::cef_resource_type_t::*;
    match *t.as_ref() {
        RT_SUB_FRAME | RT_NAVIGATION_PRELOAD_SUB_FRAME => "sub_frame",
        RT_STYLESHEET => "stylesheet",
        RT_SCRIPT | RT_WORKER | RT_SHARED_WORKER | RT_SERVICE_WORKER => "script",
        RT_IMAGE | RT_FAVICON => "image",
        RT_FONT_RESOURCE => "font",
        RT_OBJECT | RT_PLUGIN_RESOURCE => "object",
        RT_MEDIA => "media",
        RT_XHR => "xmlhttprequest",
        RT_PING | RT_CSP_REPORT => "ping",
        _ => "other",
    }
}

wrap_resource_request_handler! {
    struct Block { remote: Arc<Remote>, id: TabId }
    impl ResourceRequestHandler {
        fn on_before_resource_load(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
                                   request: Option<&mut Request>, _callback: Option<&mut Callback>) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            let (url, main) = (owned(&request.url()), request.resource_type() == ResourceType::MAIN_FRAME);
            // Filter lists judge by the top page, inside frames too. Chromium tells this thread
            // about a new page late, so it is remembered from the request for the page itself.
            let page = self.remote.pages.lock().map(|mut p| {
                if main { p.insert(self.id, url.clone()); }
                p.get(&self.id).cloned().unwrap_or_default()
            }).unwrap_or_default();
            let guarded = self.remote.guards(&page);
            if guarded {
                // Tells sites, under laws such as California's, not to sell the visitor's data.
                request.set_header_by_name(Some(&"Sec-GPC".into()), Some(&"1".into()), 1);
            }
            if main {
                if guarded && owned(&request.method()) == "GET" && let Some(url) = clean(&url) {
                    request.set_url(Some(&url.as_str().into()));
                }
                return ReturnValue::CONTINUE;
            }
            let blocked = self.remote.blocker.read().is_ok_and(|b| b.blocks(&url))
                || guarded && self.remote.shield.blocks(&url, &page, kind(request.resource_type()));
            if !blocked { return ReturnValue::CONTINUE }
            if let Ok(mut b) = self.remote.blocked.lock() { *b.entry(self.id).or_default() += 1 }
            ReturnValue::CANCEL
        }
    }
}

wrap_request_handler! {
    // The first two methods run on the network thread and must not touch `sink`, which is not shared.
    struct Requests { sink: Sink, id: TabId, remote: Arc<Remote> }
    impl RequestHandler {
        fn resource_request_handler(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
                _request: Option<&mut Request>, _navigation: c_int, _download: c_int, _initiator: Option<&CefString>,
                _disable: Option<&mut c_int>) -> Option<ResourceRequestHandler> {
            Some(Block::new(self.remote.clone(), self.id))
        }
        fn auth_credentials(&self, _browser: Option<&mut Browser>, origin: Option<&CefString>, _proxy: c_int,
                host: Option<&CefString>, port: c_int, realm: Option<&CefString>, _scheme: Option<&CefString>,
                callback: Option<&mut AuthCallback>) -> c_int {
            let (Some(reply), Ok(mut logins)) = (callback, self.remote.logins.lock()) else { return 0 };
            let realm = text(realm);
            let host = format!("{}:{port}", text(host)) + &if realm.is_empty() { realm } else { format!("（{realm}）") };
            logins.push((self.id, Login { origin: text(origin), host, reply: reply.clone() }));
            1
        }
        fn on_render_process_terminated(&self, _browser: Option<&mut Browser>, _status: TerminationStatus,
                                        _code: c_int, _text: Option<&CefString>) {
            self.sink.send(Event::Crashed);
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpan { sink: Sink }
    impl LifeSpanHandler {
        fn on_before_popup(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>, _popup_id: c_int,
                           url: Option<&CefString>, _name: Option<&CefString>, disposition: WindowOpenDisposition,
                           user_gesture: c_int, _features: Option<&PopupFeatures>, _info: Option<&mut WindowInfo>,
                           _client: Option<&mut Option<Client>>, _settings: Option<&mut BrowserSettings>,
                           _extra: Option<&mut Option<DictionaryValue>>, _no_js: Option<&mut c_int>) -> c_int {
            // Pages may open tabs only in answer to a click.
            if user_gesture != 0 {
                self.sink.send(Event::OpenTab {
                    url: text(url),
                    background: disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB,
                });
            }
            1
        }
        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            let n = &self.sink.host.open_browsers;
            n.set(n.get() + 1);
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            let n = &self.sink.host.open_browsers;
            n.set(n.get().saturating_sub(1));
            self.sink.send(Event::Closed);
        }
    }
}

wrap_context_menu_handler! {
    struct Menus { sink: Sink }
    impl ContextMenuHandler {
        fn run_context_menu(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
                            params: Option<&mut ContextMenuParams>, _model: Option<&mut MenuModel>,
                            callback: Option<&mut RunContextMenuCallback>) -> c_int {
            if let Some(p) = params {
                self.sink.send(Event::Menu(ContextMenu {
                    at: (p.xcoord() as f32, p.ycoord() as f32),
                    link: owned(&p.link_url()),
                    image: if p.has_image_contents() != 0 { owned(&p.source_url()) } else { String::new() },
                    selection: owned(&p.selection_text()),
                    editable: p.is_editable() != 0,
                }));
            }
            if let Some(c) = callback { c.cancel(); }
            1
        }
    }
}

wrap_find_handler! {
    struct Find { sink: Sink }
    impl FindHandler {
        fn on_find_result(&self, _browser: Option<&mut Browser>, _id: c_int, count: c_int, _rect: Option<&Rect>,
                          active: c_int, _last: c_int) {
            self.sink.send(Event::Found { count, active });
        }
    }
}

fn permission_names(bits: u32) -> String {
    let known = [
        (PermissionRequestTypes::CAMERA_STREAM, "カメラ"),
        (PermissionRequestTypes::MIC_STREAM, "マイク"),
        (PermissionRequestTypes::GEOLOCATION, "位置情報"),
        (PermissionRequestTypes::NOTIFICATIONS, "通知"),
        (PermissionRequestTypes::CLIPBOARD, "クリップボードの読み取り"),
        (PermissionRequestTypes::MIDI_SYSEX, "MIDI機器"),
    ];
    let names: Vec<&str> = known.iter().filter(|(k, _)| bits & k.get_raw() as u32 != 0).map(|(_, n)| *n).collect();
    if names.is_empty() { "追加の機能".into() } else { names.join("、") }
}

wrap_permission_handler! {
    struct Permissions { sink: Sink }
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
                origin: Option<&CefString>, wanted: u32, callback: Option<&mut MediaAccessCallback>) -> c_int {
            let Some(reply) = callback else { return 0 };
            let on = |k: MediaAccessPermissionTypes| wanted & k.get_raw() as u32 != 0;
            let mut what = Vec::new();
            if on(MediaAccessPermissionTypes::DEVICE_VIDEO_CAPTURE) { what.push("カメラ"); }
            if on(MediaAccessPermissionTypes::DEVICE_AUDIO_CAPTURE) { what.push("マイク"); }
            if on(MediaAccessPermissionTypes::DESKTOP_VIDEO_CAPTURE)
                || on(MediaAccessPermissionTypes::DESKTOP_AUDIO_CAPTURE) { what.push("画面の共有"); }
            let ask = Ask::Media { what: what.join("、"), wanted, reply: reply.clone() };
            self.sink.send(Event::Ask { origin: text(origin), ask });
            1
        }
        fn on_show_permission_prompt(&self, _browser: Option<&mut Browser>, _id: u64, origin: Option<&CefString>,
                wanted: u32, callback: Option<&mut PermissionPromptCallback>) -> c_int {
            let Some(reply) = callback else { return 0 };
            let ask = Ask::Permission { what: permission_names(wanted), reply: reply.clone() };
            self.sink.send(Event::Ask { origin: text(origin), ask });
            1
        }
    }
}

wrap_jsdialog_handler! {
    struct Dialogs { sink: Sink }
    impl JsdialogHandler {
        fn on_jsdialog(&self, _browser: Option<&mut Browser>, origin: Option<&CefString>, kind: JsdialogType,
                       message: Option<&CefString>, default: Option<&CefString>,
                       callback: Option<&mut JsdialogCallback>, _suppress: Option<&mut c_int>) -> c_int {
            let Some(reply) = callback else { return 0 };
            let (reply, text_) = (reply.clone(), text(message));
            let ask = if kind == JsdialogType::PROMPT {
                Ask::Prompt { text: text_, default: text(default), reply }
            } else if kind == JsdialogType::CONFIRM {
                Ask::Confirm { text: text_, reply }
            } else {
                Ask::Alert { text: text_, reply }
            };
            self.sink.send(Event::Ask { origin: text(origin), ask });
            1
        }
        fn on_before_unload_dialog(&self, _browser: Option<&mut Browser>, _message: Option<&CefString>,
                                   _reload: c_int, callback: Option<&mut JsdialogCallback>) -> c_int {
            let Some(reply) = callback else { return 0 };
            self.sink.send(Event::Ask { origin: String::new(), ask: Ask::Leave { reply: reply.clone() } });
            1
        }
        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) {
            self.sink.send(Event::Withdraw);
        }
    }
}

/// A free path in the downloads folder; the name from the site is reduced to a plain file name.
pub fn download_path(dir: PathBuf, suggested: &str) -> PathBuf {
    let name: String = suggested
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let name = if name.is_empty() { "download" } else { name };
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    let mut path = dir.join(name);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

wrap_download_handler! {
    struct Downloads { sink: Sink }
    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>,
                        _method: Option<&CefString>) -> c_int { 1 }
        fn on_before_download(&self, _browser: Option<&mut Browser>, _item: Option<&mut DownloadItem>,
                name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> c_int {
            // Minimal Linux systems configure no downloads folder.
            let dir = dirs::download_dir()
                .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
                .unwrap_or_else(std::env::temp_dir);
            let _ = std::fs::create_dir_all(&dir);
            let path = download_path(dir, &text(name));
            if let Some(c) = callback { c.cont(Some(&path.to_string_lossy().as_ref().into()), 0); }
            1
        }
        fn on_download_updated(&self, _browser: Option<&mut Browser>, item: Option<&mut DownloadItem>,
                               callback: Option<&mut DownloadItemCallback>) {
            let (Some(item), Some(cancel)) = (item, callback) else { return };
            let state = if item.is_complete() != 0 { DownloadState::Done }
                else if item.is_canceled() != 0 || item.is_interrupted() != 0 { DownloadState::Stopped }
                else { DownloadState::Running };
            self.sink.send(Event::Download {
                id: item.id(), path: owned(&item.full_path()), percent: item.percent_complete(), state, cancel: cancel.clone(),
            });
        }
    }
}

wrap_client! {
    struct TabClient {
        render: RenderHandler, display: DisplayHandler, load: LoadHandler, life: LifeSpanHandler,
        menus: ContextMenuHandler, find: FindHandler, permissions: PermissionHandler,
        dialogs: JsdialogHandler, downloads: DownloadHandler, requests: RequestHandler, sink: Sink,
    }
    impl Client {
        fn on_process_message_received(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>,
                                       _from: ProcessId, message: Option<&mut ProcessMessage>) -> c_int {
            let (Some(frame), Some(list)) = (frame, message.and_then(|m| m.argument_list())) else { return 0 };
            self.sink.send(Event::Page {
                url: owned(&frame.url()), main: frame.is_main() == 1, frame: frame.clone(), text: owned(&list.string(0)),
            });
            1
        }
        fn render_handler(&self) -> Option<RenderHandler> { Some(self.render.clone()) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(self.display.clone()) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(self.load.clone()) }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(self.life.clone()) }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> { Some(self.menus.clone()) }
        fn find_handler(&self) -> Option<FindHandler> { Some(self.find.clone()) }
        fn permission_handler(&self) -> Option<PermissionHandler> { Some(self.permissions.clone()) }
        fn jsdialog_handler(&self) -> Option<JsdialogHandler> { Some(self.dialogs.clone()) }
        fn download_handler(&self) -> Option<DownloadHandler> { Some(self.downloads.clone()) }
        fn request_handler(&self) -> Option<RequestHandler> { Some(self.requests.clone()) }
    }
}

wrap_dev_tools_message_observer! {
    struct Messages { sink: Sink }
    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> c_int {
            let Some(m) = message.and_then(|m| serde_json::from_slice::<serde_json::Value>(m).ok()) else { return 1 };
            let word = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
            if m["method"] == "Runtime.bindingCalled" {
                let p = &m["params"];
                self.sink.send(Event::Message {
                    listener: word(&p["name"]), context: p["executionContextId"].as_i64().unwrap_or(-1), text: word(&p["payload"]),
                });
            } else if m["id"].as_i64().is_some_and(|id| id >= LINK as i64) {
                return 1;
            } else if let Some(id) = m["id"].as_i64() {
                let script = m["result"]["identifier"].as_str().map(str::to_owned);
                self.sink.send(Event::Handled { command: id as i32, script, answer: m });
            } else if let Some(begins @ ("Network.requestWillBeSent" | "Network.loadingFinished" | "Network.loadingFailed")) = m["method"].as_str() {
                let begins = begins == "Network.requestWillBeSent";
                // These stay open for as long as the page likes.
                if !begins || !matches!(m["params"]["type"].as_str(), Some("EventSource" | "Media" | "Ping" | "Prefetch")) {
                    self.sink.send(Event::Traffic { request: word(&m["params"]["requestId"]), begins });
                }
            }
            1
        }
    }
}

/// Commands of `Link` count from here, so that nobody takes them for those of `Worlds`.
const LINK: i32 = 1_000_000_000;

wrap_dev_tools_message_observer! {
    struct Answers { sink: Sink }
    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> c_int {
            if let Some(answer) = message.and_then(|m| serde_json::from_slice::<serde_json::Value>(m).ok())
                && let Some(id) = answer["id"].as_i64().filter(|id| *id >= LINK as i64) {
                self.sink.send(Event::Answer { command: id as i32, answer });
            }
            1
        }
    }
}

/// Pages that have a dark version show the one that suits the window.
pub fn set_dark(browser: &BrowserHost, dark: bool) {
    let message = serde_json::json!({ "id": LINK - 1, "method": "Emulation.setEmulatedMedia", "params": {
        "features": [{ "name": "prefers-color-scheme", "value": if dark { "dark" } else { "light" } }] } });
    browser.send_dev_tools_message(Some(message.to_string().as_bytes()));
}

/// Asks Chromium single questions about a tab, without switching anything on in its page.
pub struct Link {
    _registration: Option<Registration>,
    last: Cell<i32>,
}

impl Link {
    pub fn attach(id: TabId, host: &Shared<Host>, pixels: &Shared<Pixels>, browser: &BrowserHost) -> Self {
        let mut observer = Answers::new(Sink { id, host: host.clone(), pixels: pixels.clone() });
        Self { _registration: browser.add_dev_tools_message_observer(Some(&mut observer)), last: Cell::new(LINK) }
    }
    /// Returns the number the answer will carry.
    pub fn ask(&self, browser: &BrowserHost, method: &str, params: serde_json::Value) -> i32 {
        self.last.set(self.last.get() + 1);
        let message = serde_json::json!({ "id": self.last.get(), "method": method, "params": params }).to_string();
        browser.send_dev_tools_message(Some(message.as_bytes()));
        self.last.get()
    }
}

/// Extensions live in worlds of their own: pages cannot see their variables or their link to us.
pub struct Worlds {
    _registration: Option<Registration>,
    /// Scripts added so far, for when the set of extensions changes.
    pub scripts: Vec<String>,
    /// Where each extension runs in the current page.
    pub running: std::collections::HashMap<String, i64>,
    last: Cell<i32>,
    /// The page to load once the code is in place, and the command that has to finish first.
    pub first: Option<(i32, String)>,
    /// The tab still has that empty page in its history.
    pub blank: bool,
}

impl Worlds {
    pub fn attach(id: TabId, host: &Shared<Host>, pixels: &Shared<Pixels>, browser: &BrowserHost) -> Self {
        let mut observer = Messages::new(Sink { id, host: host.clone(), pixels: pixels.clone() });
        let worlds = Self {
            _registration: browser.add_dev_tools_message_observer(Some(&mut observer)),
            scripts: Vec::new(), running: Default::default(), last: Cell::new(0), first: None, blank: false,
        };
        worlds.send(browser, "Page.enable", serde_json::json!({}));
        // Links from pages to us exist only while this is on.
        worlds.send(browser, "Runtime.enable", serde_json::json!({}));
        worlds
    }

    /// Returns the number the answer will carry.
    pub fn send(&self, browser: &BrowserHost, method: &str, params: serde_json::Value) -> i32 {
        self.last.set(self.last.get() + 1);
        let message = serde_json::json!({ "id": self.last.get(), "method": method, "params": params }).to_string();
        browser.send_dev_tools_message(Some(message.as_bytes()));
        self.last.get()
    }

    /// Replaces the extension code; pages get it when they next load.
    pub fn set(&mut self, browser: &BrowserHost, code: &[(String, String, String)]) {
        for old in self.scripts.drain(..).collect::<Vec<_>>() {
            self.send(browser, "Page.removeScriptToEvaluateOnNewDocument", serde_json::json!({ "identifier": old }));
        }
        for (id, listener, source) in code {
            let world = format!("shizuku:{id}");
            self.send(browser, "Runtime.addBinding", serde_json::json!({ "name": listener, "executionContextName": world }));
            self.send(browser, "Page.addScriptToEvaluateOnNewDocument",
                      serde_json::json!({ "source": source, "worldName": world }));
        }
    }

    pub fn load_when_ready(&mut self, url: &str) {
        self.blank = true;
        self.first = Some((self.last.get(), url.to_owned()));
    }

    /// Forgets the empty page a tab starts with, so that "back" does not lead there.
    pub fn forget_blank(&self, browser: &BrowserHost) {
        self.send(browser, "Page.resetNavigationHistory", serde_json::json!({}));
    }

    /// Hands a message to the code of one extension.
    pub fn tell(&self, browser: &BrowserHost, context: i64, text: &str) {
        let expression = format!("__shizukuReceive({})", serde_json::Value::from(text));
        self.send(browser, "Runtime.evaluate", serde_json::json!({ "expression": expression, "contextId": context }));
    }
}

thread_local! {
    /// Further switches for Chromium.
    pub static SWITCHES: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
    /// What later starts of the program asked for; they end at once and leave it to us.
    pub static RELAUNCHES: RefCell<Vec<Option<String>>> = const { RefCell::new(Vec::new()) };
}

wrap_browser_process_handler! {
    struct Process;
    impl BrowserProcessHandler {
        fn on_already_running_app_relaunch(&self, line: Option<&mut CommandLine>, _folder: Option<&CefString>) -> c_int {
            let mut list = CefStringList::new();
            if let Some(line) = line { line.arguments(Some(&mut list)) }
            RELAUNCHES.with_borrow_mut(|r| r.push(list.into_iter().next()));
            1
        }
    }
}

wrap_v8_handler! {
    // The `send` of page.js, in the process of the page.
    struct PageLink { frame: Frame }
    impl V8Handler {
        fn execute(&self, _name: Option<&CefString>, _object: Option<&mut V8Value>, arguments: Option<&[Option<V8Value>]>,
                   _result: Option<&mut Option<V8Value>>, _exception: Option<&mut CefString>) -> c_int {
            let Some(Some(text)) = arguments.and_then(|a| a.first()) else { return 0 };
            let Some(mut message) = process_message_create(Some(&"page".into())) else { return 0 };
            if let Some(list) = message.argument_list() {
                list.set_string(0, Some(&CefString::from(&text.string_value())));
            }
            self.frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
            1
        }
    }
}

wrap_render_process_handler! {
    struct Renderer;
    impl RenderProcessHandler {
        fn on_context_created(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
            let (Some(frame), Some(context)) = (frame, context) else { return };
            let url = owned(&frame.url());
            // The pages of Chrome extensions carry chrome.js themselves and only need the link.
            if url.starts_with("chrome-extension://") {
                let mut send = v8_value_create_function(Some(&"__shizukuSend".into()), Some(&mut PageLink::new(frame.clone())));
                if let Some(global) = context.global() {
                    global.set_value_bykey(Some(&"__shizukuSend".into()), send.as_mut(), V8Propertyattribute::default());
                }
                return;
            }
            if !url.starts_with("http") { return }
            let mut start = None;
            let mut problem = None;
            context.eval(Some(&include_str!("page.js").into()), None, 0, Some(&mut start), Some(&mut problem));
            debug_assert!(problem.is_none(), "page.js does not compile");
            let mut send = v8_value_create_function(Some(&"send".into()), Some(&mut PageLink::new(frame.clone())));
            if let Some(start) = start && start.is_function() == 1 {
                start.execute_function_with_context(Some(context), None, Some(&[send.take()]));
            }
        }
    }
}

wrap_urlrequest_client! {
    struct Fetch { remote: Arc<Remote>, file: &'static str, data: Shared<RefCell<Vec<u8>>> }
    impl UrlrequestClient {
        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let ok = request.is_some_and(|r| r.request_status() == UrlrequestStatus::SUCCESS && r.response().is_some_and(|r| r.status() == 200));
            if ok && let Ok(mut f) = self.remote.fetched.lock() { f.push((self.file, self.data.take())) }
        }
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, length: usize) {
            // SAFETY: Chromium hands over `length` readable bytes for the time of this call.
            self.data.borrow_mut().extend_from_slice(unsafe { std::slice::from_raw_parts(data, length) });
        }
    }
}

wrap_urlrequest_client! {
    struct FetchPackage { remote: Arc<Remote>, id: String, data: Shared<RefCell<Vec<u8>>> }
    impl UrlrequestClient {
        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let ok = request.is_some_and(|r| r.request_status() == UrlrequestStatus::SUCCESS && r.response().is_some_and(|r| r.status() == 200));
            if let Ok(mut p) = self.remote.package.lock() { *p = Some((self.id.clone(), ok.then(|| self.data.take()))) }
        }
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, length: usize) {
            // SAFETY: Chromium hands over `length` readable bytes for the time of this call.
            self.data.borrow_mut().extend_from_slice(unsafe { std::slice::from_raw_parts(data, length) });
        }
    }
}

pub fn fetch_package(id: &str, remote: &Arc<Remote>) {
    let Some(mut request) = request_create() else { return };
    request.set_url(Some(&crate::chrome::store_url(id).as_str().into()));
    urlrequest_create(Some(&mut request), Some(&mut FetchPackage::new(remote.clone(), id.to_owned(), Default::default())), None);
}

pub fn fetch(list: &'static List, remote: &Arc<Remote>) {
    let Some(mut request) = request_create() else { return };
    request.set_url(Some(&list.url.into()));
    urlrequest_create(Some(&mut request), Some(&mut Fetch::new(remote.clone(), list.file, Default::default())), None);
}

/// Chromium's own protections, for the normal and the private context alike.
pub fn protect(context: &RequestContext) {
    // 1: block third-party cookies
    prefer(context, "profile.cookie_controls_mode", |v| v.set_int(1));
    // Extensions loaded from a folder run only in this mode.
    prefer(context, "extensions.ui.developer_mode", |v| v.set_bool(1));
    // Video calls must not reveal addresses inside the home network.
    prefer(context, "webrtc.ip_handling_policy", |v| v.set_string(Some(&"default_public_interface_only".into())));
}

fn prefer(context: &RequestContext, name: &str, fill: impl FnOnce(&Value) -> c_int) -> bool {
    let Some(mut v) = value_create() else { return false };
    fill(&v);
    // CEF does nothing at all unless it has a place for its complaint.
    let mut why = CefString::from("-");
    let done = context.set_preference(Some(&name.into()), Some(&mut v), Some(&mut why)) != 0;
    if !done { eprintln!("cannot set {name}: {why}") }
    done
}

wrap_app! {
    pub struct ShizukuApp;
    impl App {
        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(Renderer::new())
        }
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(Process::new())
        }
        fn on_before_command_line_processing(&self, _type: Option<&CefString>, line: Option<&mut CommandLine>) {
            let Some(line) = line else { return };
            // Unsigned builds would otherwise ask for the login keychain at every start.
            #[cfg(target_os = "macos")]
            line.append_switch(Some(&"use-mock-keychain".into()));
            line.append_switch(Some(&"hide-crash-restore-bubble".into()));
            // Without this, Chromium shows its own window for passwords instead of asking us.
            line.append_switch(Some(&"disable-chrome-login-prompt".into()));
            for (name, value) in SWITCHES.take() {
                if value.is_empty() { line.append_switch(Some(&name.into())) }
                else { line.append_switch_with_value(Some(&name.into()), Some(&value.as_str().into())) }
                // The private pipe for extensions also makes Chromium tell sites that a robot is
                // at work, which is not so.
                line.append_switch_with_value(Some(&"disable-blink-features".into()), Some(&"AutomationControlled".into()));
            }
        }
    }
}

pub fn drag_none() -> DragOperationsMask {
    sys::cef_drag_operations_mask_t::DRAG_OPERATION_NONE.into()
}
pub fn drag_copy() -> DragOperationsMask {
    sys::cef_drag_operations_mask_t::DRAG_OPERATION_COPY.into()
}

/// Private tabs share one context that lives in memory only.
pub fn private_context() -> Option<RequestContext> {
    let context = request_context_create_context(Some(&RequestContextSettings::default()), None);
    if let Some(c) = &context { protect(c) }
    context
}

pub fn open(id: TabId, host: &Shared<Host>, pixels: &Shared<Pixels>, url: &str,
            context: Option<&mut RequestContext>) -> Option<Browser> {
    let s = Sink { id, host: host.clone(), pixels: pixels.clone() };
    let mut client = TabClient::new(
        Render::new(s.clone()), Display::new(s.clone()), Load::new(s.clone()), LifeSpan::new(s.clone()),
        Menus::new(s.clone()), Find::new(s.clone()), Permissions::new(s.clone()), Dialogs::new(s.clone()),
        Downloads::new(s.clone()), Requests::new(s.clone(), id, host.remote.clone()), s,
    );
    let info = WindowInfo {
        windowless_rendering_enabled: 1,
        shared_texture_enabled: host.shared_textures.get() as _,
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    };
    let settings = BrowserSettings {
        windowless_frame_rate: host.frame_rate.get(),
        background_color: 0xFFFF_FFFF,
        ..Default::default()
    };
    browser_host_create_browser_sync(Some(&info), Some(&mut client), Some(&url.into()), Some(&settings), None, context)
}

// The cursor argument has a different type on each system.
#[cfg(target_os = "linux")]
type CursorHandle = std::os::raw::c_ulong;
#[cfg(target_os = "macos")]
type CursorHandle = *mut u8;
#[cfg(windows)]
type CursorHandle = sys::HCURSOR;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_names_stay_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("shizuku-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(download_path(dir.clone(), "../../etc/passwd"), dir.join("passwd"));
        assert_eq!(download_path(dir.clone(), "..\\a:b.exe"), dir.join("a_b.exe"));
        assert_eq!(download_path(dir.clone(), ".."), dir.join("download"));
        std::fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(download_path(dir.clone(), "a.txt"), dir.join("a (1).txt"));
    }
}
