//! Lets AIs that run elsewhere use this browser: from a computer on the same network (`lan`), or
//! through a relay that belongs to the user (`relay`). Everything here is off until the user turns it on.
pub mod lan;
pub mod phone;
pub mod relay;

use crate::agent::{Driver, Link, Output, RULES, short, tools};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// An AI that has been quiet for this long starts afresh, without the permissions it was given.
const IDLE: Duration = Duration::from_secs(30 * 60);
/// Conversations at the same time.
const SEATS: usize = 16;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) { return None }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

/// Writes a file that holds secrets, whole or not at all.
fn keep(path: &std::path::Path, value: &Value) -> Result<(), String> {
    use std::io::Write;
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&new).and_then(|mut f| f.write_all(value.to_string().as_bytes()))
        .and_then(|()| std::fs::rename(&new, path)).map_err(|e| format!("保存できませんでした: {e}"))
}

/// Tells threads to end, and wakes those that wait to try again.
#[derive(Clone, Default)]
pub struct Signal(Arc<(Mutex<(bool, u32)>, Condvar)>);

impl Signal {
    pub fn end(&self) {
        locked(&self.0.0).0 = true;
        self.0.1.notify_all();
    }
    pub fn wake(&self) {
        locked(&self.0.0).1 += 1;
        self.0.1.notify_all();
    }
    pub fn ended(&self) -> bool {
        locked(&self.0.0).0
    }
    fn sleep(&self, time: Duration) {
        let now = locked(&self.0.0);
        let before = now.1;
        drop(self.0.1.wait_timeout_while(now, time, |s| !s.0 && s.1 == before));
    }
}

/// Something an AI elsewhere wants done here.
#[derive(Clone, Debug)]
pub struct Call {
    /// Its conversation.
    pub session: String,
    pub who: String,
    pub tool: String,
    pub args: Value,
}

type Done = Box<dyn FnOnce(Result<Output, String>) + Send>;

struct Seat {
    to: Sender<(Call, Done)>,
    gone: Arc<AtomicBool>,
}

/// Gives every conversation a driver on a thread of its own.
#[derive(Clone)]
pub struct Desk {
    link: Link,
    folder: PathBuf,
    seats: Arc<Mutex<HashMap<String, Seat>>>,
    busy: Arc<AtomicUsize>,
}

impl Desk {
    /// `busy` counts the calls under way.
    pub fn new(link: Link, folder: PathBuf, busy: Arc<AtomicUsize>) -> Self {
        Self { link, folder, seats: Default::default(), busy }
    }

    pub fn call(&self, call: Call, done: Done) {
        let mut seats = locked(&self.seats);
        if !seats.contains_key(&call.session) {
            if seats.len() >= SEATS { drop(seats); return done(Err("同時に操作しているAIが多すぎます".into())) }
            seats.insert(call.session.clone(), self.seat(&call));
        }
        self.busy.fetch_add(1, Ordering::Relaxed);
        if let Err(e) = seats[&call.session].to.send((call, done)) {
            self.busy.fetch_sub(1, Ordering::Relaxed);
            drop(seats);
            e.0.1(Err("AIの操作を続けられません".into()));
        }
    }

    fn seat(&self, first: &Call) -> Seat {
        let (to, calls) = channel::<(Call, Done)>();
        let gone = Arc::new(AtomicBool::new(false));
        let mut driver = Driver::new(Link { gone: gone.clone(), ..self.link.clone() }, self.folder.clone(), &first.who);
        let (seats, busy, name, left) = (self.seats.clone(), self.busy.clone(), first.session.clone(), gone.clone());
        std::thread::spawn(move || loop {
            let next = calls.recv_timeout(IDLE).or_else(|e| {
                if e == RecvTimeoutError::Disconnected { return Err(e) }
                // Nothing can be sent while the seats are locked.
                let mut seats = locked(&seats);
                calls.try_recv().map_err(|_| {
                    if seats.get(&name).is_some_and(|s| Arc::ptr_eq(&s.gone, &left)) { seats.remove(&name); }
                    e
                })
            });
            let Ok((call, done)) = next else { break };
            driver.who = short(&call.who, 40);
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| driver.call(&call.tool, &call.args)));
            busy.fetch_sub(1, Ordering::Relaxed);
            done(answer.unwrap_or_else(|_| Err("ブラウザの中で問題が起きました".into())));
        });
        Seat { to, gone }
    }

    /// The conversation is over.
    pub fn leave(&self, session: &str) {
        if let Some(s) = locked(&self.seats).remove(session) { s.gone.store(true, Ordering::Relaxed) }
    }

    pub fn close(&self) {
        for (_, s) in locked(&self.seats).drain() { s.gone.store(true, Ordering::Relaxed) }
    }

    /// Does what a message from afar asks for. `send` may be called later, from another thread.
    fn hear(&self, message: &Value, send: impl FnOnce(Value) + Send + 'static) {
        let text = |k: &str| message[k].as_str().unwrap_or_default().to_owned();
        if let Some(session) = message["leave"].as_str() { return self.leave(session) }
        let Some(n) = message["call"].as_u64() else { return };
        let call = Call { session: text("session"), who: text("who"), tool: text("tool"), args: message["args"].clone() };
        self.call(call, Box::new(move |a| send(match a {
            Ok(Output::Text(t)) => json!({ "done": n, "text": t }),
            Ok(Output::Picture(p)) => json!({ "done": n, "picture": p }),
            Err(e) => json!({ "done": n, "error": e }),
        })));
    }
}

fn output(message: &Value) -> Result<Output, String> {
    if let Some(t) = message["text"].as_str() { return Ok(Output::Text(t.into())) }
    if let Some(p) = message["picture"].as_str() { return Ok(Output::Picture(p.into())) }
    Err(message["error"].as_str().unwrap_or("失敗しました").into())
}

/// How a browser introduces itself to the relay.
fn hello(id: &str, name: &str) -> Value {
    let tools: Vec<Value> = tools().into_iter().map(|(n, d, s)| json!({ "name": n, "description": d, "inputSchema": s })).collect();
    json!({ "hello": { "id": id, "name": name, "rules": RULES, "tools": tools } })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::agent::{Need, Request, Way};

    /// A desk whose browser has one tab in front.
    pub fn desk(yes: bool) -> (Desk, Arc<AtomicUsize>) {
        let (to, needs) = channel::<Request>();
        std::thread::spawn(move || {
            while let Ok(Request { need, reply }) = needs.recv() {
                let _ = reply.send(match need {
                    Need::Close(_) => Ok(Value::Null),
                    Need::Open { .. } => Ok(json!(7)),
                    Need::Look(_) => Ok(json!({ "url": "https://a.example/", "loading": false, "error": null, "blank": false, "busy": 0, "opened": [] })),
                    Need::Eval { code, .. } => Ok(if code.contains("state()") { json!(json!({ "ready": true, "quiet": 900, "age": 9000 }).to_string()) }
                        else { json!(json!({ "title": "天気", "url": "https://a.example/", "lines": ["晴れです"] }).to_string()) }),
                    // Longer than one piece on the wire.
                    Need::Shot(_) => Ok(json!("A".repeat(200_000))),
                    Need::Ask { .. } => Ok(yes.into()),
                    _ => Err("できません".into()),
                });
            }
        });
        let folder = std::env::temp_dir().join(format!("shizuku-desk-{}-{}", std::process::id(), hex(&random::<4>().unwrap())));
        std::fs::create_dir_all(&folder).unwrap();
        let busy = Arc::new(AtomicUsize::new(0));
        (Desk::new(Link { to, stop: Default::default(), gone: Default::default(), way: Way::Phone, free: Default::default() }, folder, busy.clone()), busy)
    }

    pub fn call(session: &str, tool: &str, args: Value) -> Call {
        Call { session: session.into(), who: "テスト".into(), tool: tool.into(), args }
    }

    #[test]
    fn conversations_are_apart() {
        let (desk, busy) = desk(true);
        let run = |c: Call| {
            let (tx, rx) = channel();
            desk.call(c, Box::new(move |a| { let _ = tx.send(a.map(|o| if let Output::Text(t) = o { t } else { "絵".into() })); }));
            rx.recv_timeout(Duration::from_secs(20)).unwrap()
        };
        assert!(run(call("a", "browser_open", json!({ "urls": ["https://a.example/"] }))).unwrap().contains("晴れです"));
        assert!(run(call("a", "browser_look", json!({ "tab": 7 }))).is_ok());
        // Another conversation knows nothing of that tab.
        assert!(run(call("b", "browser_look", json!({ "tab": 7 }))).is_err());
        desk.leave("a");
        assert!(run(call("a", "browser_look", json!({ "tab": 7 }))).is_err());
        assert_eq!(busy.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn hex_and_back() {
        assert_eq!(unhex(&hex(&[0, 255, 16])).unwrap(), [0, 255, 16]);
        assert!(unhex("é1").is_none() && unhex("abc").is_none());
    }
}
