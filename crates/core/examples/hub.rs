//! Stands in for the computer in tests with real phones and emulators.
//!
//! `hub ADDRESS`: prints the text of a QR code that leads to ADDRESS, waits for a phone, then calls a tool for
//! every line of input (the last picture goes to look.b64), such as `browser_open {"urls":["https://example.com"]}`.
use shizuku_core::agent::Output;
use shizuku_core::remote::{Call, lan::Hub};
use std::io::BufRead;
use std::time::{Duration, Instant};

fn main() -> Result<(), String> {
    let address = std::env::args().nth(1).ok_or("give an address")?;
    let folder = std::env::temp_dir().join(format!("shizuku-hub-{}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let hub = Hub::start(&folder, "試験用PC".into(), move || vec![address.clone()])?;
    println!("{}", hub.invite(None)?);
    let start = Instant::now();
    let phones = hub.phones();
    let phone = loop {
        if let Some(p) = phones.list().into_iter().find(|p| p.here) { break p }
        if start.elapsed() > Duration::from_secs(120) { return Err("no phone came".into()) }
        std::thread::sleep(Duration::from_millis(50));
    };
    println!("phone: {}", phone.name);
    let mut failed = false;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let (tool, args) = line.split_once(' ').ok_or("tool and arguments")?;
        let call = Call { session: "test".into(), who: "試験".into(), tool: tool.into(), args: serde_json::from_str(args).map_err(|e| e.to_string())? };
        let start = Instant::now();
        let answer = phones.call(&phone.id, call);
        failed |= answer.is_err();
        let text = match answer { Ok(Output::Text(t)) => t.replace('\n', " / "), Ok(Output::Picture(p)) => { let _ = std::fs::write("look.b64", &p); format!("picture {}", p.len()) }, Err(e) => format!("ERROR {e}") };
        println!("{tool} {} ms: {text}", start.elapsed().as_millis());
    }
    drop(hub);
    let _ = std::fs::remove_dir_all(folder);
    if failed { Err("a call failed".into()) } else { Ok(()) }
}
