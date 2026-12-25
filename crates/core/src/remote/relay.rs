//! The way to the relay in the user's own account, where AI apps on phones can reach this browser.
//! The browser calls the relay and stays on the line; nothing on the home router has to be opened.
use super::{Desk, Signal, hello, locked, random, same};
use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, client::IntoClientRequest, http, stream::MaybeTlsStream};

const PING: Duration = Duration::from_secs(30);
/// How long a number for logging in works, and how many guesses it stands.
pub const CODE: Duration = Duration::from_secs(600);
const TRIES: u8 = 5;

/// The address of a relay as the user may type it; only encrypted ones, except on this computer.
pub fn address(text: &str) -> Result<String, String> {
    let t = text.trim().trim_end_matches('/').trim_end_matches("/mcp").trim_end_matches('/');
    let t = if t.contains("://") { t.to_owned() } else { format!("https://{t}") };
    let uri: http::Uri = t.parse().map_err(|_| "中継のアドレスが正しくありません")?;
    let host = uri.host().unwrap_or_default();
    let fine = uri.scheme_str() == Some("https") && host.contains('.') || uri.scheme_str() == Some("http") && ["localhost", "127.0.0.1"].contains(&host);
    if !fine || uri.path() != "/" || uri.query().is_some() || t.contains('@') { return Err("中継のアドレスが正しくありません（例: https://shizuku-relay.○○.workers.dev）".into()) }
    Ok(t)
}

struct Login {
    code: String,
    born: Instant,
    tries: u8,
}

#[derive(Default)]
struct Now {
    here: bool,
    problem: Option<String>,
    login: Option<Login>,
}

/// Stays on the line until dropped.
pub struct Relay {
    pub url: String,
    now: Arc<Mutex<Now>>,
    say: Sender<Value>,
    pub signal: Signal,
}

impl Relay {
    pub fn start(url: String, key: String, id: String, name: String, desk: Desk, busy: Arc<AtomicUsize>) -> Self {
        let (now, signal): (Arc<Mutex<Now>>, Signal) = Default::default();
        let (say, said) = channel();
        let (state, end, back, to) = (now.clone(), signal.clone(), say.clone(), url.clone());
        std::thread::spawn(move || {
            let mut pause = 1;
            while !end.ended() {
                match connect(&to, &key) {
                    Ok(mut socket) => {
                        pause = 1;
                        // Answers to questions from before nobody waits for any more.
                        while said.try_recv().is_ok() {}
                        {
                            let mut s = locked(&state);
                            s.here = true;
                            s.problem = None;
                        }
                        let problem = talk(&mut socket, &desk, &busy, &state, &end, &back, &said, hello(&id, &name));
                        let mut s = locked(&state);
                        s.here = false;
                        s.problem = problem.err();
                    }
                    Err(e) => locked(&state).problem = Some(e),
                }
                end.sleep(Duration::from_secs(pause));
                pause = (pause * 2).min(60);
            }
            desk.close();
        });
        Self { url, now, say, signal }
    }

    pub fn here(&self) -> bool {
        locked(&self.now).here
    }
    pub fn problem(&self) -> Option<String> {
        locked(&self.now).problem.clone()
    }

    /// A number that lets one AI app log in at the relay.
    pub fn login(&self) -> Result<String, String> {
        // Even among all numbers: bigger draws are drawn again.
        let code = loop {
            let n = u32::from_be_bytes(random::<4>()?);
            if n < 4_200_000_000 { break format!("{:08}", n % 100_000_000) }
        };
        locked(&self.now).login = Some(Login { code: code.clone(), born: Instant::now(), tries: TRIES });
        Ok(code)
    }

    /// Whether the number still works.
    pub fn logging_in(&self) -> bool {
        locked(&self.now).login.as_ref().is_some_and(|l| l.born.elapsed() < CODE)
    }

    /// Every AI app has to log in again.
    pub fn revoke(&self) -> Result<(), String> {
        if !self.here() { return Err("中継につながっていません".into()) }
        self.say.send(json!({ "revoke": true })).map_err(|e| e.to_string())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.signal.end();
    }
}

fn check(now: &Mutex<Now>, given: &str) -> bool {
    let mut now = locked(now);
    let Some(l) = &mut now.login else { return false };
    let given: String = given.chars().filter(char::is_ascii_digit).collect();
    let right = l.born.elapsed() < CODE && same(l.code.as_bytes(), given.as_bytes());
    l.tries -= 1;
    if right || l.tries == 0 { now.login = None }
    right
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect(url: &str, key: &str) -> Result<Socket, String> {
    let away = |e: &dyn std::fmt::Display| format!("中継につながりません: {e}");
    let uri: http::Uri = url.parse().map_err(|e| away(&e))?;
    let (host, secure) = (uri.host().unwrap_or_default().to_owned(), uri.scheme_str() == Some("https"));
    let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
    let mut stream = Err("アドレスが見つかりません".to_owned());
    for a in (host.as_str(), port).to_socket_addrs().map_err(|e| away(&e))? {
        stream = TcpStream::connect_timeout(&a, Duration::from_secs(8)).map_err(|e| e.to_string());
        if stream.is_ok() { break }
    }
    let stream = stream.map_err(|e| away(&e))?;
    let _ = stream.set_nodelay(true);
    let limit = Some(Duration::from_secs(20));
    stream.set_read_timeout(limit).and_then(|()| stream.set_write_timeout(limit)).map_err(|e| away(&e))?;
    let stream = if secure {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        // The other provider needs a C++ toolchain for every kind of phone.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions().map_err(|e| away(&e))?.with_root_certificates(roots).with_no_client_auth();
        let server = ServerName::try_from(host).map_err(|e| away(&e))?;
        let session = rustls::ClientConnection::new(Arc::new(config), server).map_err(|e| away(&e))?;
        MaybeTlsStream::Rustls(rustls::StreamOwned::new(session, stream))
    } else {
        MaybeTlsStream::Plain(stream)
    };
    let mut request = format!("{}/device", url.replacen("http", "ws", 1)).into_client_request().map_err(|e| away(&e))?;
    request.headers_mut().insert("authorization", format!("Bearer {key}").parse().map_err(|_| "中継の鍵が正しくありません")?);
    match tungstenite::client(request, stream) {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r))) if r.status() == 401 =>
            Err("中継の鍵が違います。中継の DEVICE_KEY に、この画面でコピーした鍵を入れてください。中継のアドレスをブラウザで開くと、鍵が入っているか分かります".into()),
        Err(e) => Err(away(&e)),
    }
}

fn wait(socket: &Socket, time: Duration) -> Result<(), String> {
    let s = match socket.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => &s.sock,
        _ => return Ok(()),
    };
    s.set_read_timeout(Some(time)).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn talk(
    socket: &mut Socket, desk: &Desk, busy: &AtomicUsize, now: &Mutex<Now>, end: &Signal, back: &Sender<Value>, said: &Receiver<Value>, hello: Value,
) -> Result<(), String> {
    let lost = |e: tungstenite::Error| format!("中継との接続が切れました: {e}");
    socket.send(Message::text(hello.to_string())).map_err(lost)?;
    let (mut pinged, mut heard, mut under_way) = (Instant::now(), Instant::now(), 0);
    loop {
        if end.ended() { let _ = socket.close(None); let _ = socket.flush(); return Ok(()) }
        while let Ok(m) = said.try_recv() {
            if !m["done"].is_null() { under_way -= 1 }
            socket.send(Message::text(m.to_string())).map_err(lost)?;
        }
        if pinged.elapsed() > PING {
            // Answered without waking the relay's program.
            socket.send(Message::text("ping")).map_err(lost)?;
            pinged = Instant::now();
        }
        if heard.elapsed() > PING * 3 { return Err("中継から応答がありません".into()) }
        // Answers come from other threads, and only while something is under way.
        wait(socket, Duration::from_millis(if under_way > 0 || busy.load(Ordering::Relaxed) > 0 { 10 } else { 1000 }))?;
        let message = match socket.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(lost(e)),
        };
        heard = Instant::now();
        let Message::Text(t) = message else { continue };
        let Ok(m) = serde_json::from_str::<Value>(&t) else { continue };
        if let (Some(n), Some(code)) = (m["login"].as_u64(), m["code"].as_str()) {
            socket.send(Message::text(json!({ "done": n, "ok": check(now, code) }).to_string())).map_err(lost)?;
            continue;
        }
        if m["call"].is_u64() { under_way += 1 }
        let back = back.clone();
        desk.hear(&m, move |a| { let _ = back.send(a); });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address(" shizuku-relay.me.workers.dev/mcp ").unwrap(), "https://shizuku-relay.me.workers.dev");
        assert_eq!(address("http://localhost:8787").unwrap(), "http://localhost:8787");
        for bad in ["http://a.example", "https://a.example/x", "ftp://a.example", "https://u@a.example", "", "https://localhost.evil@x.example"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    /// A stand-in relay: asks for a page and a login, drops the line, and is found again.
    #[test]
    fn stays_on_the_line() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (desk, busy) = super::super::tests::desk(true);
        let relay = Relay::start(url, "k".repeat(64), "aa".into(), "PC".into(), desk, busy);
        let meet = || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
            let mut s = tungstenite::accept(stream).unwrap();
            let hello: Value = serde_json::from_str(s.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(hello["hello"]["name"], "PC");
            assert!(hello["hello"]["tools"].as_array().unwrap().len() > 5);
            s
        };
        let ask = |s: &mut WebSocket<TcpStream>, m: Value| -> Value {
            s.send(Message::text(m.to_string())).unwrap();
            serde_json::from_str(s.read().unwrap().to_text().unwrap()).unwrap()
        };
        let mut s = meet();
        assert!(relay.here());
        let a = ask(&mut s, json!({ "call": 1, "session": "x", "who": "w", "tool": "browser_open", "args": { "urls": ["https://a.example/"] } }));
        assert!(a["done"] == 1 && a["text"].as_str().unwrap().contains("晴れです"), "{a}");
        let code = relay.login().unwrap();
        assert_eq!(ask(&mut s, json!({ "login": 2, "code": "1" }))["ok"], false);
        assert_eq!(ask(&mut s, json!({ "login": 3, "code": code }))["ok"], true);
        assert!(!relay.logging_in());
        assert_eq!(ask(&mut s, json!({ "login": 4, "code": code }))["ok"], false);
        drop(s);
        let mut s = meet();
        // The same conversation goes on.
        let a = ask(&mut s, json!({ "call": 5, "session": "x", "who": "w", "tool": "browser_look", "args": { "tab": 7 } }));
        assert_eq!(a["picture"].as_str().unwrap().len(), 200_000);
        relay.revoke().unwrap();
        assert_eq!(serde_json::from_str::<Value>(s.read().unwrap().to_text().unwrap()).unwrap()["revoke"], true);
        drop(relay);
        assert!(s.read().map_or(true, |m| m.is_close()));
    }

    #[test]
    fn numbers_stand_few_guesses() {
        let now = Mutex::new(Now::default());
        let set = || locked(&now).login = Some(Login { code: "00123456".into(), born: Instant::now(), tries: TRIES });
        assert!(!check(&now, ""));
        set();
        assert!(check(&now, "0012 3456"));
        assert!(!check(&now, "00123456"), "works once");
        set();
        for _ in 0..TRIES { assert!(!check(&now, "1")) }
        assert!(!check(&now, "00123456"));
    }
}
