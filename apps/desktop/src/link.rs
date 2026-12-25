//! Lets other AI programs on this computer use the browser over MCP. Off until the user turns it on.
//!
//! They start `shizuku --mcp`, which only passes their messages on to the running browser.
use shizuku_core::agent::{self, Driver, Link, Output, RULES, tools};
use shizuku_core::remote::{self, Call, lan::Phones};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;

const SECRET: usize = 64;

fn note(folder: &Path) -> PathBuf {
    folder.join("link.json")
}

/// Accepts connections until dropped.
pub struct Server {
    folder: PathBuf,
    _end: tokio::sync::oneshot::Sender<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(note(&self.folder));
    }
}

impl Server {
    pub fn start(link: Link, folder: PathBuf, phones: Shared) -> Result<Self, String> {
        let bad = |e: std::io::Error| format!("ほかのAIとの接続を開始できません: {e}");
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(bad)?;
        listener.set_nonblocking(true).map_err(bad)?;
        let port = listener.local_addr().map_err(bad)?.port();
        let mut random = [0u8; SECRET / 2];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let secret: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let path = note(&folder);
        let _ = fs::remove_file(&path);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        // Only this user may read it.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&path).and_then(|mut f| f.write_all(json!({ "port": port, "secret": secret }).to_string().as_bytes())).map_err(bad)?;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(bad)?;
        let (end, ended) = tokio::sync::oneshot::channel();
        let home = folder.clone();
        std::thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                let accept = async {
                    loop {
                        let Ok((stream, _)) = listener.accept().await else { break };
                        tokio::spawn(serve(stream, secret.clone(), link.clone(), home.clone(), phones.clone()));
                    }
                };
                tokio::select! { () = accept => {}, _ = ended => {} }
            });
            // Calls that still wait for the user must not hold up the end.
            runtime.shutdown_background();
        });
        Ok(Self { folder, _end: end })
    }
}

async fn serve(mut stream: tokio::net::TcpStream, secret: String, mut link: Link, folder: PathBuf, phones: Shared) {
    link.gone = Default::default();
    let gone = link.gone.clone();
    let mut given = [0u8; SECRET];
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read_exact(&mut given)).await;
    let same = given.iter().zip(secret.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
    if !matches!(read, Ok(Ok(_))) || !same { return }
    let _ = stream.set_nodelay(true);
    let Ok(session) = remote::random::<8>().map(|b| remote::hex(&b)) else { return };
    let hands = Hands { driver: Arc::new(Mutex::new(Driver::new(link, folder, "ほかのAI"))), phones: phones.clone(), session: session.clone() };
    if let Ok(service) = hands.serve(stream).await { let _ = service.waiting().await; }
    gone.store(true, std::sync::atomic::Ordering::Relaxed);
    let phones = seen(&phones);
    let _ = tokio::task::spawn_blocking(move || if let Some(p) = phones { p.leave(&session) }).await;
}

/// The user's phones, while they may be used.
pub type Shared = Arc<Mutex<Option<Phones>>>;

fn seen(phones: &Shared) -> Option<Phones> {
    phones.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The start of a phone's key, enough to tell the user's phones apart.
fn number(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn known(phones: &Phones) -> String {
    let all: Vec<String> = phones.list().iter().map(|p| format!("{} = {}{}", number(&p.id), p.name, if p.here { "" } else { "（つながっていません）" })).collect();
    if all.is_empty() { "なし".into() } else { all.join("、") }
}

struct Hands {
    driver: Arc<Mutex<Driver>>,
    phones: Shared,
    session: String,
}

impl ServerHandler for Hands {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info.name = "shizuku".into();
        info.server_info.version = env!("CARGO_PKG_VERSION").into();
        info.instructions = Some(RULES.into());
        info
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let phones = seen(&self.phones).map(|p| known(&p));
        let list = tools().into_iter().map(|(name, description, schema)| {
            let Value::Object(mut schema) = schema else { unreachable!("schemas are objects") };
            if let Some(all) = &phones {
                schema["properties"]["device"] = json!({ "type": "string", "description":
                    format!("スマホのブラウザを操作するときだけ、その番号。省くとこのPC。タブ番号は機器ごとに別です。スマホ: {all}") });
            }
            Tool::new(name, description, schema)
        }).collect();
        Ok(ListToolsResult::with_all_items(list))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let who = context.peer.peer_info().map(|i| i.client_info.name.clone());
        let (driver, phones, session) = (self.driver.clone(), seen(&self.phones), self.session.clone());
        let done = tokio::task::spawn_blocking(move || {
            let mut args = request.arguments.unwrap_or_default();
            if let Some(device) = args.remove("device").as_ref().and_then(Value::as_str).filter(|d| !d.is_empty()) {
                let phones = phones.ok_or("スマホの操作はオフです")?;
                let id = phones.list().into_iter().map(|p| p.id).find(|id| number(id) == device).ok_or_else(|| format!("そのスマホはありません。スマホ: {}", known(&phones)))?;
                let who = who.map_or_else(|| "PCのAI".into(), |w| format!("{}（PC）", agent::short(&w, 30)));
                return phones.call(&id, Call { session, who, tool: request.name.into_owned(), args: Value::Object(args) });
            }
            let mut driver = driver.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(who) = who { driver.who = agent::short(&who, 40) }
            driver.call(&request.name, &Value::Object(args))
        }).await.map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(match done {
            Ok(Output::Text(t)) => CallToolResult::success(vec![ContentBlock::text(t)]),
            Ok(Output::Picture(p)) => CallToolResult::success(vec![ContentBlock::image(p, "image/png")]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        }.into())
    }
}

/// `shizuku --mcp`: joins standard input and output to the browser.
pub fn bridge(data: &Path) -> Result<(), String> {
    let closed = "Shizukuを起動し、設定の「ほかのAIに操作を許可」をオンにしてください";
    let note: Value = fs::read(note(&data.join("agent"))).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(closed)?;
    let port = note["port"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or(closed)?;
    let mut to = std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|_| closed)?;
    let _ = to.set_nodelay(true);
    to.write_all(note["secret"].as_str().unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    let mut from = to.try_clone().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = pass(&mut std::io::stdin().lock(), &mut to);
        // The other AI has gone.
        let _ = to.shutdown(std::net::Shutdown::Write);
    });
    pass(&mut from, &mut std::io::stdout().lock()).map_err(|e| e.to_string())
}

fn pass(from: &mut impl Read, to: &mut impl Write) -> std::io::Result<()> {
    let mut buffer = [0; 16384];
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 { return Ok(()) }
        to.write_all(&buffer[..n])?;
        to.flush()?;
    }
}

/// What to paste into the settings of another AI.
pub fn setup() -> String {
    let program = std::env::current_exe().map_or_else(|_| "shizuku".into(), |p| p.to_string_lossy().into_owned());
    let text = json!({ "mcpServers": { "shizuku": { "command": program, "args": ["--mcp"] } } });
    serde_json::to_string_pretty(&text).unwrap_or_default()
}
