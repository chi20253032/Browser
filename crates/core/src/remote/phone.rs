//! What a phone keeps about the computers and the relay that may use it, and the threads that stay in touch.
use super::lan::{Computer, Invitation, Met, identity, visit};
use super::relay::{Relay, address};
use super::{Desk, Signal, hex, keep, locked, random, unhex};
use crate::agent::Link;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    secret: String,
    id: String,
    name: String,
    computers: Vec<Computer>,
    relay: String,
    relay_key: String,
    relay_on: bool,
}

struct Shared {
    path: PathBuf,
    kept: Mutex<Kept>,
    /// What each connection is doing.
    states: Mutex<HashMap<String, &'static str>>,
}

impl Shared {
    fn save(&self) -> Result<(), String> {
        let v = json!(*locked(&self.kept));
        keep(&self.path, &v)
    }
}

pub struct Remote {
    shared: Arc<Shared>,
    running: HashMap<String, Signal>,
    relay: Option<Relay>,
    pub busy: Arc<AtomicUsize>,
    problem: Option<String>,
}

impl Remote {
    pub fn open(path: PathBuf) -> Self {
        let mut problem = None;
        let kept = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| { problem = Some(format!("接続の設定を読めません: {e}")); Kept::default() }),
            Err(_) => Kept::default(),
        };
        let shared = Arc::new(Shared { path, kept: Mutex::new(kept), states: Default::default() });
        Self { shared, running: HashMap::new(), relay: None, busy: Default::default(), problem }
    }

    fn folder(&self) -> PathBuf {
        self.shared.path.parent().map(PathBuf::from).unwrap_or_default()
    }

    /// Makes what is missing: this phone's own key and number.
    fn prepare(&self) -> Result<(), String> {
        let mut k = locked(&self.shared.kept);
        if unhex(&k.secret).is_none_or(|s| s.len() != 32) { k.secret = identity()? }
        if k.id.is_empty() { k.id = hex(&random::<8>()?) }
        Ok(())
    }

    /// Begins with everything that is switched on. `link` leads to the app.
    pub fn start(&mut self, link: &Link, name: &str) -> Result<(), String> {
        if !name.is_empty() { locked(&self.shared.kept).name = crate::agent::short(name, 40) }
        self.prepare()?;
        std::fs::create_dir_all(self.folder()).map_err(|e| e.to_string())?;
        let on: Vec<Computer> = locked(&self.shared.kept).computers.iter().filter(|c| c.on).cloned().collect();
        for c in on { self.run(link, c) }
        self.run_relay(link);
        Ok(())
    }

    fn run(&mut self, link: &Link, pc: Computer) {
        if self.running.contains_key(&pc.key) { return }
        let end = Signal::default();
        self.running.insert(pc.key.clone(), end.clone());
        let (secret, name) = { let k = locked(&self.shared.kept); (unhex(&k.secret).unwrap_or_default(), k.name.clone()) };
        let desk = Desk::new(link.clone(), self.folder(), self.busy.clone());
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let (key, mut pause, mut pc) = (pc.key.clone(), 1, pc);
            let state = |s| { if !end.ended() { locked(&shared.states).insert(key.clone(), s); } };
            state("探しています");
            while !end.ended() {
                let met = visit(pc.clone(), &secret, &name, &desk, &end, |new| {
                    state("接続中");
                    if let Some(c) = locked(&shared.kept).computers.iter_mut().find(|c| c.key == key) { *c = Computer { on: c.on, ..new.clone() } }
                    if let Err(e) = shared.save() { eprintln!("{e}") }
                });
                match met {
                    Met::Before(new) => { pc = new; pause = 1; state("探しています") }
                    Met::Refused => { state("PCで許可されていません。QRコードを読み直してください"); break }
                    Met::Never(_) => { state("PCが見つかりません"); pause = (pause * 2).min(30) }
                }
                end.sleep(Duration::from_secs(pause));
            }
            desk.close();
        });
    }

    fn run_relay(&mut self, link: &Link) {
        let k = locked(&self.shared.kept);
        if self.relay.is_some() || !k.relay_on || k.relay.is_empty() || k.relay_key.is_empty() { return }
        let desk = Desk::new(link.clone(), self.folder(), self.busy.clone());
        self.relay = Some(Relay::start(k.relay.clone(), k.relay_key.clone(), k.id.clone(), k.name.clone(), desk, self.busy.clone()));
    }

    /// Adds the computer of a QR code, once the user has agreed.
    pub fn accept(&mut self, link: &Link, text: &str) -> Result<(), String> {
        let i = Invitation::read(text)?;
        self.prepare()?;
        let pc = Computer { key: hex(&i.key), name: i.name, port: i.port, addresses: i.addresses, code: Some(i.code), on: true };
        self.halt(&pc.key);
        {
            let mut k = locked(&self.shared.kept);
            k.computers.retain(|c| c.key != pc.key);
            k.computers.push(pc.clone());
            // Offered with it, but switched on separately.
            if let Some((url, key)) = i.relay && k.relay.is_empty() && let Ok(url) = address(&url) { k.relay = url; k.relay_key = key }
        }
        self.shared.save()?;
        self.run(link, pc);
        Ok(())
    }

    fn halt(&mut self, key: &str) {
        if let Some(s) = self.running.remove(key) { s.end() }
        locked(&self.shared.states).remove(key);
    }

    pub fn set(&mut self, link: &Link, key: &str, on: bool) -> Result<(), String> {
        self.halt(key);
        let pc = locked(&self.shared.kept).computers.iter_mut().find(|c| c.key == key).map(|c| { c.on = on; c.clone() });
        self.shared.save()?;
        if let Some(pc) = pc.filter(|c| c.on) { self.run(link, pc) }
        Ok(())
    }

    pub fn forget(&mut self, key: &str) -> Result<(), String> {
        self.halt(key);
        locked(&self.shared.kept).computers.retain(|c| c.key != key);
        self.shared.save()
    }

    /// The key to give to a new relay.
    pub fn relay_key(&mut self) -> Result<String, String> {
        let mut k = locked(&self.shared.kept);
        if k.relay_key.is_empty() { k.relay_key = hex(&random::<32>()?) }
        let key = k.relay_key.clone();
        drop(k);
        self.shared.save()?;
        Ok(key)
    }

    /// An empty address forgets the relay and its key. A key after the address replaces ours, for an app installed anew.
    pub fn relay_at(&mut self, link: &Link, text: &str) -> Result<(), String> {
        let (text, key) = text.trim().split_once(char::is_whitespace).map_or((text, None), |(a, k)| (a, Some(k.trim())));
        if key.is_some_and(|k| unhex(k).is_none_or(|k| k.len() != 32)) { return Err("アドレスのあとの鍵が正しくありません".into()) }
        let url = if text.trim().is_empty() { String::new() } else { address(text)? };
        if let Some(k) = key { locked(&self.shared.kept).relay_key = k.to_owned() }
        if !url.is_empty() { self.relay_key()?; }
        self.relay = None;
        {
            let mut k = locked(&self.shared.kept);
            k.relay_on = !url.is_empty();
            if url.is_empty() { k.relay_key.clear() }
            k.relay = url;
        }
        self.prepare()?;
        self.shared.save()?;
        self.run_relay(link);
        Ok(())
    }

    pub fn relay_on(&mut self, link: &Link, on: bool) -> Result<(), String> {
        self.relay = None;
        locked(&self.shared.kept).relay_on = on;
        self.prepare()?;
        self.shared.save()?;
        self.run_relay(link);
        Ok(())
    }

    pub fn login(&self) -> Result<String, String> {
        self.relay.as_ref().filter(|r| r.here()).ok_or("中継につながっていません")?.login()
    }
    pub fn revoke(&self) -> Result<(), String> {
        self.relay.as_ref().ok_or("中継につながっていません")?.revoke()
    }

    /// The app is back in front, or the network has changed.
    pub fn wake(&self) {
        for s in self.running.values() { s.wake() }
        if let Some(r) = &self.relay { r.signal.wake() }
    }

    /// Ends every connection; the settings stay as they are.
    pub fn stop(&mut self) {
        for (_, s) in self.running.drain() { s.end() }
        locked(&self.shared.states).clear();
        self.relay = None;
    }

    pub fn active(&self) -> bool {
        !self.running.is_empty() || self.relay.is_some()
    }
    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed) > 0
    }

    pub fn state(&self) -> Value {
        let k = locked(&self.shared.kept);
        let states = locked(&self.shared.states);
        let computers: Vec<Value> = k.computers.iter().map(|c| json!({
            "id": c.key, "name": c.name, "on": c.on, "state": if c.on { states.get(&c.key).unwrap_or(&"停止中") } else { "オフ" },
        })).collect();
        let relay = match &self.relay {
            Some(r) if r.here() => "接続中".to_owned(),
            Some(r) => r.problem().unwrap_or("接続しています".into()),
            None => "オフ".into(),
        };
        json!({
            "computers": computers, "active": self.active(), "problem": self.problem,
            "relay": { "url": k.relay, "on": k.relay_on, "state": relay, "here": self.relay.as_ref().is_some_and(Relay::here) },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::lan::Hub;
    use super::super::tests::{call, desk};
    use super::*;
    use crate::agent::{Output, Way};
    use std::time::Instant;

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() { assert!(start.elapsed() < Duration::from_secs(20), "{what}"); std::thread::sleep(Duration::from_millis(20)) }
    }

    /// A computer and a phone meet by QR code, work, part and meet again.
    #[test]
    fn a_computer_uses_a_phone() {
        let folder = |n: &str| { let f = std::env::temp_dir().join(format!("shizuku-remote-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&f); std::fs::create_dir_all(&f).unwrap(); f };
        let (here, there) = (folder("pc"), folder("phone"));
        let hub = |f: &std::path::Path| Hub::start(f, "居間のPC".into(), || vec!["127.0.0.1".into()]).unwrap();
        let mut pc = hub(&here);
        // The stand-in app behind the phone.
        let (made, _) = desk(false);
        let link = Link { way: Way::Phone, ..made.link.clone() };
        let mut phone = Remote::open(there.join("remote.json"));
        phone.start(&link, "テスト機").unwrap();
        assert!(!phone.active());

        let old = pc.invite(None).unwrap();
        let text = pc.invite(Some(("https://r.example.dev".into(), "ab".into()))).unwrap();
        phone.accept(&link, &old).unwrap();
        until("refused", || phone.state()["computers"][0]["state"].as_str().unwrap().contains("許可されていません"));
        assert!(pc.phones().list().is_empty());
        phone.accept(&link, &text).unwrap();
        until("paired", || pc.phones().list().iter().any(|p| p.here && p.name == "テスト機"));
        assert!(!pc.inviting(), "a code works once");
        assert_eq!(phone.state()["relay"]["url"], "https://r.example.dev");
        assert_eq!(phone.state()["relay"]["on"], false);

        let phones = pc.phones();
        let id = phones.list()[0].id.clone();
        let Ok(Output::Text(t)) = phones.call(&id, call("a", "browser_open", json!({ "urls": ["https://a.example/"] }))) else { panic!() };
        assert!(t.contains("晴れです"), "{t}");
        let Ok(Output::Picture(p)) = phones.call(&id, call("a", "browser_look", json!({ "tab": 7 }))) else { panic!() };
        assert_eq!(p.len(), 200_000);
        // The person at the phone says no.
        assert!(phones.call(&id, call("a", "browser_open", json!({ "urls": ["https://b.example/"], "as_user": true }))).is_err());

        // The computer restarts; nobody has to scan anything again, and the conversation goes on.
        drop(pc);
        pc = hub(&here);
        until("back", || pc.phones().list().iter().any(|p| p.here));
        assert!(pc.phones().call(&id, call("a", "browser_look", json!({ "tab": 7 }))).is_ok());

        // Switched off on the phone.
        phone.set(&link, phone.state()["computers"][0]["id"].as_str().unwrap(), false).unwrap();
        until("gone", || pc.phones().list().iter().all(|p| !p.here));
        assert!(pc.phones().call(&id, call("a", "browser_look", json!({ "tab": 7 }))).is_err());
        phone.set(&link, phone.state()["computers"][0]["id"].as_str().unwrap(), true).unwrap();
        until("on again", || pc.phones().list().iter().any(|p| p.here));
        // Revoked on the computer.
        pc.forget(&id).unwrap();
        until("revoked", || phone.state()["computers"][0]["state"].as_str().unwrap().contains("許可されていません"));
        assert!(pc.phones().list().is_empty());
        for f in [here, there] { let _ = std::fs::remove_dir_all(f); }
    }
}
