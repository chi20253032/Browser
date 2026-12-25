//! The AI inside the phone apps. They ask regularly what it needs and hand back the answers.
use super::talk::{self, Brain, Say};
use crate::remote::phone::Remote;
use super::{Driver, Link, Need, Reply, Request, Way};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;

pub struct Phone {
    pub folder: PathBuf,
    inbox: Receiver<Request>,
    outbox: Sender<Request>,
    stop: Arc<AtomicBool>,
    waiting: HashMap<u32, Reply>,
    last: u32,
    talk: Option<(Brain, Sender<String>)>,
    say: Option<Receiver<Say>>,
    /// "Hand everything over without asking", set by the user alone.
    free: Arc<AtomicBool>,
    working: bool,
    pub steps: Vec<Value>,
    /// AIs elsewhere that may use this phone.
    pub remote: Remote,
}

impl Phone {
    pub fn new(folder: PathBuf) -> Self {
        let (outbox, inbox) = channel();
        Self {
            remote: Remote::open(folder.join("remote.json")),
            free: Arc::new(AtomicBool::new(folder.join("free").exists())),
            folder, inbox, outbox, stop: Default::default(), waiting: HashMap::new(), last: 0, talk: None, say: None, working: false, steps: Vec::new(),
        }
    }

    /// For AIs elsewhere; stopping the work of the built-in one leaves them alone.
    pub fn link(&self) -> Link {
        Link { to: self.outbox.clone(), stop: Default::default(), gone: Default::default(), way: Way::Phone, free: self.free.clone() }
    }

    pub fn free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }
    pub fn set_free(&mut self, on: bool) -> Result<(), String> {
        let path = self.folder.join("free");
        let done = if on { std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(path, "")) } else { std::fs::remove_file(path) };
        self.free.store(on, Ordering::Relaxed);
        done.map_err(|e| format!("設定を保存できません: {e}"))
    }

    fn begin(&mut self) -> Result<Link, String> {
        if self.working { return Err("AIは前の依頼を進めています".into()) }
        std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        if self.stop.load(Ordering::Relaxed) {
            self.stop = Default::default();
            self.talk = None;
        }
        self.steps.clear();
        Ok(Link { to: self.outbox.clone(), stop: self.stop.clone(), gone: Default::default(), way: Way::Phone, free: self.free.clone() })
    }

    pub fn wish(&mut self, text: String, model: String, key: String) -> Result<(), String> {
        let link = self.begin()?;
        let brain = Brain::Claude { model, key };
        if self.talk.as_ref().is_none_or(|t| t.0 != brain) {
            let (wishes, wished) = channel();
            let (say, said) = channel();
            let driver = Driver::new(link, self.folder.clone(), "内蔵AI");
            let mind = brain.clone();
            std::thread::spawn(move || talk::run(mind, driver, wished, say));
            self.talk = Some((brain, wishes));
            self.say = Some(said);
        }
        self.working = self.talk.as_ref().is_some_and(|t| t.1.send(text).is_ok());
        if self.working { Ok(()) } else { self.talk = None; Err("AIを開始できませんでした".into()) }
    }

    pub fn run(&mut self, name: String) -> Result<(), String> {
        let link = self.begin()?;
        let (say, said) = channel();
        let mut driver = Driver::new(link, self.folder.clone(), "保存した手順");
        std::thread::spawn(move || {
            let _ = say.send(driver.replay(&name).map_or_else(Say::Problem, Say::Answer));
            let _ = say.send(Say::Done(Vec::new()));
        });
        self.talk = None;
        self.say = Some(said);
        self.working = true;
        Ok(())
    }

    /// What there is to do and to show since the last time.
    /// `control` does what concerns the store; what it leaves is for the app. It answers with what has changed, too.
    pub fn poll(&mut self, mut control: impl FnMut(&Value) -> Option<Result<(Value, &'static str), String>>) -> Value {
        let mut needs = Vec::new();
        let mut changed = Vec::new();
        while let Ok(Request { need, reply }) = self.inbox.try_recv() {
            let mut n = match need {
                Need::Open { url, own, private } => json!({ "do": "open", "url": url, "own": own, "private": private }),
                Need::Current => json!({ "do": "current" }),
                Need::Look(tab) => json!({ "do": "look", "tab": tab }),
                Need::Go { tab, url } => json!({ "do": "go", "tab": tab, "url": url }),
                Need::Close(tab) => json!({ "do": "close", "tab": tab }),
                Need::Take(tab) => json!({ "do": "take", "tab": tab }),
                Need::Dialog { tab, yes, text } => json!({ "do": "dialog", "tab": tab, "yes": yes, "text": text }),
                Need::Secret { url, card } => json!({ "do": "secret", "url": url, "card": card }),
                Need::File(name) => json!({ "do": "file", "name": name }),
                Need::Control(input) => match control(&input) {
                    Some(done) => {
                        let _ = reply.send(done.map(|(answer, what)| { if !what.is_empty() { changed.push(what) } answer }));
                        continue;
                    }
                    None => json!({ "do": "control", "input": input }),
                },
                Need::Eval { tab, code } => json!({ "do": "eval", "tab": tab, "code": code }),
                Need::Shot(tab) => json!({ "do": "shot", "tab": tab }),
                Need::Fetch { url, method, headers, body } => json!({ "do": "fetch", "url": url, "method": method, "headers": headers, "body": body }),
                Need::Ask { title, text, .. } => json!({ "do": "ask", "title": title, "text": text }),
                Need::Command { .. } => { let _ = reply.send(Err("できません".into())); continue }
            };
            self.last += 1;
            n["id"] = self.last.into();
            self.waiting.insert(self.last, reply);
            needs.push(n);
        }
        let mut says = Vec::new();
        for s in self.say.iter().flat_map(|s| s.try_iter()) {
            says.push(match s {
                Say::Doing(t) => json!({ "kind": "doing", "text": t }),
                Say::Answer(t) => json!({ "kind": "answer", "text": t }),
                Say::Problem(t) => json!({ "kind": "problem", "text": t }),
                Say::Done(steps) => { self.working = false; self.steps = steps; continue }
            });
        }
        json!({ "needs": needs, "says": says, "changed": changed, "free": self.free(), "working": self.working, "savable": !self.steps.is_empty(),
            "remote": self.remote.active(), "busy": self.remote.busy() })
    }

    pub fn reply(&mut self, id: u32, answer: Result<Value, String>) {
        if let Some(r) = self.waiting.remove(&id) { let _ = r.send(answer); }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A made-up page and model: opens a page, reads it, answers.
    #[test]
    fn a_wish_is_carried_out() {
        let dir = std::env::temp_dir().join(format!("shizuku-phone-{}", std::process::id()));
        let mut p = Phone::new(dir.clone());
        p.wish("天気は？".into(), "claude-haiku-5-5".into(), "test".into()).unwrap();
        let (start, mut turns, mut installed, mut answer) = (Instant::now(), 0, false, String::new());
        loop {
            assert!(start.elapsed() < Duration::from_secs(20), "took too long");
            let now = p.poll(|_| None);
            for n in now["needs"].as_array().unwrap() {
                let id = n["id"].as_u64().unwrap() as u32;
                let value = match n["do"].as_str().unwrap() {
                    "fetch" => {
                        assert_eq!(n["url"].as_str().unwrap().split('?').next().unwrap(), "https://api.anthropic.com/v1/messages");
                        assert!(n["headers"].as_array().unwrap().iter().any(|h| h[1].as_str().unwrap().contains("test")), "{}", n["headers"]);
                        turns += 1;
                        let (content, stop) = if turns == 1 {
                            (json!([{ "type": "tool_use", "id": "toolu_1", "name": "browser_open", "input": { "urls": ["https://a.example/"] } }]), "tool_use")
                        } else {
                            assert!(n["body"].as_str().unwrap().contains("晴れです"));
                            (json!([{ "type": "text", "text": "晴れ" }]), "end_turn")
                        };
                        let body = json!({ "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-haiku-5-5", "content": content,
                            "stop_reason": stop, "stop_sequence": null, "usage": { "input_tokens": 1, "output_tokens": 1 } });
                        json!({ "status": 200, "headers": [["content-type", "application/json"]], "body": body.to_string() })
                    }
                    "open" => json!(7),
                    "look" => json!({ "url": "https://a.example/", "loading": false, "error": null, "blank": false, "busy": 0, "opened": [] }),
                    "eval" => {
                        let code = n["code"].as_str().unwrap();
                        if code.contains("WeakMap") || code.len() > 3000 { installed = true; json!("null") }
                        else if !installed { json!("\"none\"") }
                        else if code.contains("state()") { json!(json!({ "ready": true, "quiet": 900, "age": 9000 }).to_string()) }
                        else { json!(json!({ "title": "天気", "url": "https://a.example/", "lines": ["晴れです"] }).to_string()) }
                    }
                    other => panic!("{other}"),
                };
                p.reply(id, Ok(value));
            }
            for s in now["says"].as_array().unwrap() {
                assert_ne!(s["kind"], "problem", "{s}");
                if s["kind"] == "answer" { answer = s["text"].as_str().unwrap().into() }
            }
            if now["working"] == false { break }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(answer, "晴れ");
        assert_eq!(p.steps.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
