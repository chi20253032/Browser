//! The encrypted way between a computer and the user's phones on the same network.
//!
//! The phone calls the computer, whose key it learned from a QR code; the computer lets in only phones
//! that showed the code from that picture once. Noise (IK) keeps others from reading or joining.
use super::{Call, Desk, Signal, hex, keep, locked, output, random, same, unhex};
use crate::agent::Output;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NOISE: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"shizuku 1";
const PIECE: usize = 60_000;
const MOST: usize = 32 << 20;
const PING: Duration = Duration::from_secs(15);
const SILENCE: Duration = Duration::from_secs(45);
/// How long the QR code works.
pub const CODE: Duration = Duration::from_secs(300);

fn pair() -> Result<(Vec<u8>, Vec<u8>), String> {
    let k = snow::Builder::new(NOISE.parse().map_err(text)?).generate_keypair().map_err(text)?;
    Ok((k.private, k.public))
}
fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn frame(to: &mut TcpStream, body: &[u8]) -> Result<(), String> {
    let mut all = (body.len() as u16).to_be_bytes().to_vec();
    all.extend_from_slice(body);
    to.write_all(&all).map_err(text)
}
fn unframe(from: &mut TcpStream) -> Result<Vec<u8>, String> {
    let mut n = [0; 2];
    from.read_exact(&mut n).map_err(text)?;
    let mut body = vec![0; u16::from_be_bytes(n) as usize];
    from.read_exact(&mut body).map_err(text)?;
    Ok(body)
}

/// Both ends of one connection use this. Reading and writing do not wait for each other.
struct Wire {
    noise: Mutex<snow::TransportState>,
    out: Mutex<TcpStream>,
}

impl Wire {
    fn new(noise: snow::HandshakeState, stream: &TcpStream) -> Result<Arc<Self>, String> {
        stream.set_read_timeout(Some(SILENCE)).map_err(text)?;
        stream.set_write_timeout(Some(Duration::from_secs(20))).map_err(text)?;
        Ok(Arc::new(Self { noise: Mutex::new(noise.into_transport_mode().map_err(text)?), out: Mutex::new(stream.try_clone().map_err(text)?) }))
    }
    fn send(&self, message: &Value) -> Result<(), String> {
        let message = message.to_string();
        // Pieces of different messages must not mix.
        let mut out = locked(&self.out);
        let mut pieces = message.as_bytes().chunks(PIECE).peekable();
        while let Some(p) = pieces.next() {
            let mut plain = vec![pieces.peek().is_some() as u8];
            plain.extend_from_slice(p);
            let mut sealed = vec![0; plain.len() + 16];
            let n = locked(&self.noise).write_message(&plain, &mut sealed).map_err(text)?;
            if let Err(e) = frame(&mut out, &sealed[..n]) { let _ = out.shutdown(Shutdown::Both); return Err(e) }
        }
        Ok(())
    }
    fn receive(&self, from: &mut TcpStream) -> Result<Value, String> {
        let mut all = Vec::new();
        loop {
            let sealed = unframe(from)?;
            let mut plain = vec![0; sealed.len()];
            let n = locked(&self.noise).read_message(&sealed, &mut plain).map_err(text)?;
            if n == 0 || all.len() + n > MOST { return Err("bad message".into()) }
            all.extend_from_slice(&plain[1..n]);
            if plain[0] == 0 { return serde_json::from_slice(&all).map_err(text) }
        }
    }
    fn hang_up(&self) {
        // Not through the lock: a write that is stuck holds it.
        if let Ok(out) = self.out.try_lock() { let _ = out.shutdown(Shutdown::Both); }
    }
}

// ---- What the QR code says ----

#[derive(Clone, Debug, PartialEq)]
pub struct Invitation {
    pub name: String,
    pub key: Vec<u8>,
    pub code: String,
    pub port: u16,
    pub addresses: Vec<String>,
    /// The user's relay, if there is one: address and key.
    pub relay: Option<(String, String)>,
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._:,/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
fn unescape(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.extend(unhex(s.get(i + 1..i + 3)?)?);
            i += 3;
        } else { out.push(b[i]); i += 1 }
    }
    String::from_utf8(out).ok()
}

impl Invitation {
    pub fn text(&self) -> String {
        let mut t = format!("shizuku://pair?k={}&c={}&p={}&a={}&n={}", hex(&self.key), self.code, self.port, escape(&self.addresses.join(",")), escape(&self.name));
        if let Some((url, key)) = &self.relay { t += &format!("&r={}&s={key}", escape(url)) }
        t
    }
    pub fn read(text: &str) -> Result<Self, String> {
        let bad = "ShizukuのQRコードではありません";
        let mut parts = HashMap::new();
        for p in text.trim().strip_prefix("shizuku://pair?").ok_or(bad)?.split('&') {
            let (k, v) = p.split_once('=').ok_or(bad)?;
            parts.insert(k, unescape(v).ok_or(bad)?);
        }
        let mut take = |k| parts.remove(k).filter(|v| !v.is_empty());
        let relay = take("r").zip(take("s"));
        Ok(Self {
            key: take("k").and_then(|k| unhex(&k)).filter(|k| k.len() == 32).ok_or(bad)?, code: take("c").ok_or(bad)?,
            port: take("p").and_then(|p| p.parse().ok()).ok_or(bad)?,
            addresses: take("a").ok_or(bad)?.split(',').take(16).map(str::to_owned).collect(),
            name: crate::agent::short(&take("n").unwrap_or("PC".into()), 40), relay,
        })
    }
}

// ---- The computer ----

#[derive(Clone, Serialize, Deserialize)]
struct Known {
    key: String,
    name: String,
}

struct Line {
    wire: Arc<Wire>,
    waiting: Mutex<HashMap<u64, Sender<Result<Output, String>>>>,
}

struct Inner {
    path: PathBuf,
    name: String,
    secret: Vec<u8>,
    public: Vec<u8>,
    port: u16,
    addresses: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    known: Mutex<Vec<Known>>,
    lines: Mutex<HashMap<String, Arc<Line>>>,
    code: Mutex<Option<(String, Instant)>>,
    last: AtomicUsize,
    guests: AtomicUsize,
    end: Signal,
}

/// Accepts the user's phones until dropped.
pub struct Hub(Arc<Inner>, Option<std::thread::JoinHandle<()>>);

/// Where AIs on this computer find the phones.
#[derive(Clone)]
pub struct Phones(std::sync::Weak<Inner>);

pub struct Seen {
    pub id: String,
    pub name: String,
    pub here: bool,
}

/// Whether an address can only be reached from the same network.
fn near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local() || a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64,
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

impl Hub {
    pub fn start(folder: &std::path::Path, name: String, addresses: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Result<Self, String> {
        let path = folder.join("phones.json");
        let kept: Value = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("phones.json を読めません: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(e) => return Err(format!("phones.json を読めません: {e}")),
        };
        let old = |k: &str| kept[k].as_str().and_then(unhex).filter(|k| k.len() == 32);
        let (secret, public) = match (old("secret"), old("public")) { (Some(s), Some(p)) => (s, p), _ => pair()? };
        let port = kept["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(0);
        // Phones remember the port; another one is taken only if something else stays there.
        let mut listener = TcpListener::bind(("0.0.0.0", port));
        for _ in 0..5 {
            if listener.is_ok() { break }
            std::thread::sleep(Duration::from_millis(100));
            listener = TcpListener::bind(("0.0.0.0", port));
        }
        let listener = listener.or_else(|_| TcpListener::bind(("0.0.0.0", 0))).map_err(|e| format!("スマホとの接続を開始できません: {e}"))?;
        let port = listener.local_addr().map_err(text)?.port();
        let inner = Arc::new(Inner {
            path, name, secret, public, port, addresses: Box::new(addresses),
            known: Mutex::new(serde_json::from_value(kept["phones"].clone()).unwrap_or_default()),
            lines: Default::default(), code: Default::default(), last: Default::default(), guests: Default::default(), end: Default::default(),
        });
        inner.save()?;
        let me = inner.clone();
        let accepting = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if me.end.ended() { break }
                let Ok(stream) = stream else { std::thread::sleep(Duration::from_millis(200)); continue };
                if !stream.peer_addr().is_ok_and(|a| near(a.ip())) || me.guests.load(Ordering::Relaxed) >= 32 { continue }
                me.guests.fetch_add(1, Ordering::Relaxed);
                let me = me.clone();
                std::thread::spawn(move || {
                    let _ = me.welcome(stream);
                    me.guests.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Self(inner, Some(accepting)))
    }

    /// A fresh text for the QR code. The one before stops working.
    pub fn invite(&self, relay: Option<(String, String)>) -> Result<String, String> {
        let code = hex(&random::<16>()?);
        *locked(&self.0.code) = Some((code.clone(), Instant::now()));
        let i = &self.0;
        Ok(Invitation { name: i.name.clone(), key: i.public.clone(), code, port: i.port, addresses: (i.addresses)(), relay }.text())
    }
    pub fn inviting(&self) -> bool {
        locked(&self.0.code).as_ref().is_some_and(|c| c.1.elapsed() < CODE)
    }
    pub fn uninvite(&self) {
        *locked(&self.0.code) = None;
    }
    pub fn phones(&self) -> Phones {
        Phones(Arc::downgrade(&self.0))
    }
    pub fn forget(&self, id: &str) -> Result<(), String> {
        locked(&self.0.known).retain(|k| k.key != id);
        if let Some(l) = locked(&self.0.lines).remove(id) { l.wire.hang_up() }
        self.0.save()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.0.end.end();
        for (_, l) in locked(&self.0.lines).drain() { l.wire.hang_up() }
        // Wakes the listener.
        if TcpStream::connect_timeout(&([127, 0, 0, 1], self.0.port).into(), Duration::from_millis(300)).is_ok() && let Some(t) = self.1.take() {
            // The port must be free again when this returns.
            let _ = t.join();
        }
    }
}

impl Inner {
    fn save(&self) -> Result<(), String> {
        let known = locked(&self.known);
        keep(&self.path, &json!({ "secret": hex(&self.secret), "public": hex(&self.public), "port": self.port, "phones": *known }))
    }

    fn welcome(self: &Arc<Self>, mut stream: TcpStream) -> Result<(), String> {
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(text)?;
        let mut noise = snow::Builder::new(NOISE.parse().map_err(text)?).prologue(PROLOGUE).map_err(text)?
            .local_private_key(&self.secret).map_err(text)?.build_responder().map_err(text)?;
        let first = unframe(&mut stream)?;
        let mut plain = vec![0; first.len()];
        let n = noise.read_message(&first, &mut plain).map_err(text)?;
        let said: Value = serde_json::from_slice(&plain[..n]).map_err(text)?;
        let key = hex(noise.get_remote_static().ok_or("no key")?);
        let name = crate::agent::short(said["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("スマホ"), 40);
        let mut allowed = locked(&self.known).iter().any(|k| k.key == key);
        if !allowed && let Some(code) = said["code"].as_str() {
            let mut now = locked(&self.code);
            if now.as_ref().is_some_and(|c| c.1.elapsed() < CODE && same(c.0.as_bytes(), code.as_bytes())) {
                *now = None;
                allowed = true;
            }
        }
        let answer = if allowed { json!({ "name": self.name, "addresses": (self.addresses)() }) } else { json!({ "no": "refused" }) };
        let mut sealed = vec![0; PIECE];
        let n = noise.write_message(answer.to_string().as_bytes(), &mut sealed).map_err(text)?;
        if allowed {
            {
                let mut known = locked(&self.known);
                known.retain(|k| k.key != key);
                known.push(Known { key: key.clone(), name });
            }
            self.save()?;
        }
        frame(&mut stream, &sealed[..n])?;
        if !allowed { return Ok(()) }
        let wire = Wire::new(noise, &stream)?;
        let line = Arc::new(Line { wire: wire.clone(), waiting: Default::default() });
        if let Some(old) = locked(&self.lines).insert(key.clone(), line.clone()) { old.wire.hang_up() }
        // Switched off, or forgotten, in the meantime.
        if self.end.ended() || !locked(&self.known).iter().any(|k| k.key == key) { wire.hang_up() }
        let (over, waits) = channel::<()>();
        let pinger = wire.clone();
        std::thread::spawn(move || while waits.recv_timeout(PING) == Err(RecvTimeoutError::Timeout) {
            if pinger.send(&json!({ "ping": 1 })).is_err() { pinger.hang_up(); break }
        });
        while let Ok(m) = wire.receive(&mut stream) {
            if let Some(w) = m["done"].as_u64().and_then(|n| locked(&line.waiting).remove(&n)) { let _ = w.send(output(&m)); }
        }
        drop(over);
        wire.hang_up();
        let mut lines = locked(&self.lines);
        if lines.get(&key).is_some_and(|l| Arc::ptr_eq(l, &line)) { lines.remove(&key); }
        drop(lines);
        // Whoever waits learns that nothing will come.
        locked(&line.waiting).clear();
        Ok(())
    }
}

impl Phones {
    pub fn list(&self) -> Vec<Seen> {
        let Some(i) = self.0.upgrade() else { return Vec::new() };
        let lines = locked(&i.lines);
        locked(&i.known).iter().map(|k| Seen { id: k.key.clone(), name: k.name.clone(), here: lines.contains_key(&k.key) }).collect()
    }

    /// Waits for the phone, and for its user if need be.
    pub fn call(&self, id: &str, call: Call) -> Result<Output, String> {
        let away = "スマホがつながっていません。同じWi-FiでスマホのShizukuを開いてください";
        let i = self.0.upgrade().ok_or(away)?;
        let line = locked(&i.lines).get(id).cloned().ok_or(away)?;
        let n = i.last.fetch_add(1, Ordering::Relaxed) as u64;
        drop(i);
        let (done, answer) = channel();
        locked(&line.waiting).insert(n, done);
        let sent = line.wire.send(&json!({ "call": n, "session": call.session, "who": call.who, "tool": call.tool, "args": call.args }));
        let got = if sent.is_ok() { answer.recv_timeout(Duration::from_secs(900)) } else { Err(RecvTimeoutError::Disconnected) };
        locked(&line.waiting).remove(&n);
        got.unwrap_or_else(|e| Err(if e == RecvTimeoutError::Timeout { "スマホから応答がありません" } else { "スマホとの接続が切れました。操作が済んでいるかもしれないので、続ける前に確かめてください" }.into()))
    }

    /// Tells every phone that a conversation is over.
    pub fn leave(&self, session: &str) {
        let Some(i) = self.0.upgrade() else { return };
        let lines: Vec<_> = locked(&i.lines).values().cloned().collect();
        for l in lines { let _ = l.wire.send(&json!({ "leave": session })); }
    }
}

// ---- The phone ----

/// A computer that may use this phone.
#[derive(Clone, Serialize, Deserialize)]
pub struct Computer {
    pub key: String,
    pub name: String,
    pub port: u16,
    pub addresses: Vec<String>,
    /// Until the first meeting.
    #[serde(default)]
    pub code: Option<String>,
    pub on: bool,
}

pub enum Met {
    /// The connection worked, and has ended.
    Before(Computer),
    Refused,
    Never(String),
}

/// Calls the computer and does what it asks until the connection ends.
pub fn visit(mut pc: Computer, secret: &[u8], name: &str, desk: &Desk, end: &Signal, mut met: impl FnMut(&Computer)) -> Met {
    let mut problem = "見つかりません".to_owned();
    for a in pc.addresses.clone() {
        let Ok(places) = (a.as_str(), pc.port).to_socket_addrs() else { continue };
        for place in places.filter(|p| near(p.ip())) {
            if end.ended() { return Met::Never(problem) }
            let Ok(stream) = TcpStream::connect_timeout(&place, Duration::from_secs(2)) else { continue };
            match enter(stream, &pc, secret, name) {
                Ok(None) => return Met::Refused,
                Ok(Some((wire, mut stream, said))) => {
                    pc.code = None;
                    if let Some(n) = said["name"].as_str() { pc.name = crate::agent::short(n, 40) }
                    let new: Vec<String> = said["addresses"].as_array().into_iter().flatten().filter_map(|a| Some(a.as_str()?.to_owned())).take(16).collect();
                    // What worked stays first.
                    pc.addresses = std::iter::once(a.clone()).chain(new.into_iter().filter(|n| *n != a)).collect();
                    met(&pc);
                    let (over, waits) = channel::<()>();
                    let (watcher, end) = (wire.clone(), end.clone());
                    std::thread::spawn(move || loop {
                        if end.ended() { watcher.hang_up(); break }
                        if waits.recv_timeout(Duration::from_millis(500)) != Err(RecvTimeoutError::Timeout) { break }
                    });
                    while let Ok(m) = wire.receive(&mut stream) {
                        if m["ping"] == 1 { if wire.send(&json!({ "pong": 1 })).is_err() { break } continue }
                        let back = wire.clone();
                        desk.hear(&m, move |a| { let _ = back.send(&a); });
                    }
                    drop(over);
                    wire.hang_up();
                    return Met::Before(pc);
                }
                // Another machine may sit at an old address.
                Err(e) => problem = e,
            }
        }
    }
    Met::Never(problem)
}

type Entered = (Arc<Wire>, TcpStream, Value);

fn enter(mut stream: TcpStream, pc: &Computer, secret: &[u8], name: &str) -> Result<Option<Entered>, String> {
    let _ = stream.set_nodelay(true);
    stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(text)?;
    let key = unhex(&pc.key).ok_or("bad key")?;
    let mut noise = snow::Builder::new(NOISE.parse().map_err(text)?).prologue(PROLOGUE).map_err(text)?
        .local_private_key(secret).map_err(text)?.remote_public_key(&key).map_err(text)?.build_initiator().map_err(text)?;
    let mut sealed = vec![0; 4096];
    let n = noise.write_message(json!({ "name": name, "code": pc.code }).to_string().as_bytes(), &mut sealed).map_err(text)?;
    frame(&mut stream, &sealed[..n])?;
    let answer = unframe(&mut stream)?;
    let mut plain = vec![0; answer.len()];
    let n = noise.read_message(&answer, &mut plain).map_err(text)?;
    let said: Value = serde_json::from_slice(&plain[..n]).map_err(text)?;
    if !said["no"].is_null() { return Ok(None) }
    Ok(Some((Wire::new(noise, &stream)?, stream, said)))
}

pub(super) fn identity() -> Result<String, String> {
    Ok(hex(&pair()?.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitations() {
        let i = Invitation {
            name: "居間 & PC".into(), key: vec![7; 32], code: "ab".into(), port: 5, addresses: vec!["10.0.0.2".into(), "pc.local".into()],
            relay: Some(("https://r.example.workers.dev".into(), "ff".into())),
        };
        assert_eq!(Invitation::read(&i.text()).unwrap(), i);
        for bad in ["", "https://a.example/", "shizuku://pair?k=00&c=1&p=1&a=b", "shizuku://pair?k=%é"] { assert!(Invitation::read(bad).is_err(), "{bad}") }
    }

    #[test]
    fn only_near() {
        for (ip, yes) in [("192.168.1.3", true), ("::ffff:10.0.0.1", true), ("fe80::1", true), ("8.8.8.8", false), ("2001:db8::1", false)] {
            assert_eq!(near(ip.parse().unwrap()), yes, "{ip}");
        }
    }
}
