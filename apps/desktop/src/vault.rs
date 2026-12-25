//! Saved logins. The file is encrypted; its key lives in the system's own key store
//! (Keychain, Windows Credential Manager, Secret Service), never next to the file.
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde_json::{Value, json};
use shizuku_core::migrate::Password;
use std::{fs, path::PathBuf};

const NONCE: usize = 24;

pub struct Vault {
    path: PathBuf,
    key: Option<[u8; 32]>,
    logins: Vec<Password>,
}

/// Scheme, host and port: a login never leaves the site it was saved on.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.to_ascii_lowercase();
    let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|l| host == *l || host.starts_with(&format!("{l}:")));
    (scheme == "https" || scheme == "http" && local).then(|| format!("{scheme}://{host}"))
}

impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Self { path, key: None, logins: Vec::new() }
    }

    /// Asks the system for the key only once a page or the user needs it.
    pub fn unlock(&mut self) -> Result<(), String> {
        if self.key.is_some() {
            return Ok(());
        }
        let sealed = match fs::read(&self.path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("パスワードを読み取れません: {e}")),
        };
        self.open_with(system_key(sealed.is_none())?, sealed)
    }

    fn open_with(&mut self, key: [u8; 32], sealed: Option<Vec<u8>>) -> Result<(), String> {
        if let Some(bytes) = sealed {
            let broken = || "パスワードの保存ファイルを復号できません".to_owned();
            let (nonce, text) = bytes.split_at_checked(NONCE).ok_or_else(broken)?;
            let nonce = XNonce::try_from(nonce).map_err(|_| broken())?;
            let text = XChaCha20Poly1305::new(&Key::from(key)).decrypt(&nonce, text).map_err(|_| broken())?;
            let list: Vec<[String; 3]> = serde_json::from_slice(&text).map_err(|_| broken())?;
            self.logins = list.into_iter().map(|[url, user, password]| Password { url, user, password }).collect();
        }
        self.key = Some(key);
        Ok(())
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }
    pub fn all(&self) -> &[Password] {
        &self.logins
    }
    pub fn for_page(&self, url: &str) -> Option<&Password> {
        let site = origin(url)?;
        self.logins.iter().rev().find(|l| l.url == site)
    }

    /// Returns how many were new or changed.
    pub fn add(&mut self, new: impl IntoIterator<Item = Password>) -> Result<usize, String> {
        self.unlock()?;
        let mut count = 0;
        for mut p in new {
            let Some(site) = origin(&p.url) else { continue };
            p.url = site;
            if self.logins.contains(&p) {
                continue;
            }
            self.logins.retain(|l| l.url != p.url || l.user != p.user);
            self.logins.push(p);
            count += 1;
        }
        self.save()?;
        Ok(count)
    }
    pub fn remove(&mut self, i: usize) -> Result<(), String> {
        if i < self.logins.len() {
            self.logins.remove(i);
        }
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        let key = self.key.ok_or("鍵がありません")?;
        let list: Value = self.logins.iter().map(|l| json!([l.url, l.user, l.password])).collect();
        let mut nonce = [0; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let sealed = XChaCha20Poly1305::new(&Key::from(key))
            .encrypt(&XNonce::from(nonce), list.to_string().as_bytes()).map_err(|_| "暗号化できません")?;
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, [&nonce[..], &sealed].concat()).and_then(|()| fs::rename(&temp, &self.path))
            .map_err(|e| format!("パスワードを保存できません: {e}"))
    }
}

/// A new key is made only when there is no file yet that an older key would open.
fn system_key(create: bool) -> Result<[u8; 32], String> {
    let problem = |e: keyring::Error| format!("この端末の鍵保管庫を使えないため、パスワードは保存できません: {e}");
    let entry = keyring::Entry::new("Shizuku", "passwords").map_err(problem)?;
    match entry.get_secret() {
        Ok(k) => k.try_into().map_err(|_| "鍵保管庫の鍵が壊れています".into()),
        Err(keyring::Error::NoEntry) if create => {
            let mut key = [0; 32];
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            entry.set_secret(&key).map_err(problem)?;
            Ok(key)
        }
        Err(e) => Err(problem(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_its_site_and_is_encrypted() {
        let path = std::env::temp_dir().join(format!("shizuku-{}-vault", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut v = Vault::new(path.clone());
        v.open_with([7; 32], None).unwrap();
        let login = |url: &str, p: &str| Password { url: url.into(), user: "me".into(), password: p.into() };
        assert_eq!(v.add([login("https://a.jp/login?x", "old"), login("http://b.jp/", "x"), login("https://a.jp/", "secret")]), Ok(2));
        assert_eq!(v.all().len(), 1);
        assert_eq!(v.for_page("https://a.jp/other").unwrap().password, "secret");
        assert!(v.for_page("https://a.jp.evil.example/").is_none());
        assert!(v.for_page("https://a.jp@evil.example/").is_none());
        assert!(v.for_page("http://a.jp/").is_none());
        let sealed = fs::read(&path).unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"secret"));
        let mut again = Vault::new(path.clone());
        assert!(again.open_with([8; 32], Some(sealed.clone())).is_err());
        again.open_with([7; 32], Some(sealed)).unwrap();
        assert_eq!(again.all(), v.all());
        let _ = fs::remove_file(path);
    }
}
