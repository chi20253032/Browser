//! Blocks ads and trackers with Brave's engine and the public EasyList family.
//! The lists are downloaded by each user from their publishers, never shipped with the app.
use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use adblock::request::Request;
use adblock::{Engine, cosmetic_filter_cache::UrlSpecificResources};
use std::{fs, path::{Path, PathBuf}, sync::RwLock, time::{Duration, SystemTime}};

pub struct List {
    pub file: &'static str,
    pub url: &'static str,
}
pub const LISTS: [List; 3] = [
    List { file: "easylist.txt", url: "https://easylist.to/easylist/easylist.txt" },
    List { file: "easyprivacy.txt", url: "https://easylist.to/easylist/easyprivacy.txt" },
    List { file: "japanese.txt", url: "https://filters.adtidy.org/extension/ublock/filters/7.txt" },
];
/// WebKit refuses more in one list.
const MOST_RULES: usize = 150_000;
const MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);
/// Query parameters that only follow people from site to site.
const TRACKING: [&str; 18] = [
    "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "twclid", "ttclid", "igshid",
    "mc_eid", "_hsenc", "_hsmi", "mkt_tok", "vero_id", "oly_enc_id", "oly_anon_id",
];

/// Shared with the network thread.
pub struct Shield {
    dir: PathBuf,
    engine: RwLock<Option<Engine>>,
}

impl Shield {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), engine: RwLock::new(None) }
    }

    /// Lists that are missing or old.
    pub fn wanted(&self) -> Vec<&'static List> {
        let fresh = |l: &&List| {
            fs::metadata(self.dir.join(l.file)).and_then(|m| m.modified()).ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age < MAX_AGE)
        };
        LISTS.iter().filter(|l| !fresh(l)).collect()
    }

    pub fn put(&self, file: &str, text: &str) -> Result<(), String> {
        let known = LISTS.iter().any(|l| l.file == file);
        // A captive portal answers with a web page instead of the list.
        let list = text.trim_start_matches('\u{feff}').starts_with(['[', '!']) && text.lines().count() > 100;
        if !known || !list {
            return Err("広告ブロックのリストではない応答が返りました".into());
        }
        let (path, temp) = (self.dir.join(file), self.dir.join(format!("{file}.tmp")));
        fs::create_dir_all(&self.dir).and_then(|()| fs::write(&temp, text)).and_then(|()| fs::rename(&temp, &path))
            .map_err(|e| format!("リストを保存できません: {e}"))
    }

    fn lists(&self, types: RuleTypes, debug: bool) -> Option<FilterSet> {
        let mut set = FilterSet::new(debug);
        let mut any = false;
        for l in &LISTS {
            if let Ok(text) = fs::read_to_string(self.dir.join(l.file)) {
                set.add_filter_list(text, ParseOptions { rule_types: types, ..Default::default() });
                any = true;
            }
        }
        any.then_some(set)
    }

    /// Reads the lists. Takes a moment, so it belongs on a thread of its own.
    pub fn build(&self) {
        let engine = self.lists(RuleTypes::All, false).map(Engine::new_with_filter_set);
        if let Ok(mut e) = self.engine.write() {
            *e = engine;
        }
    }

    pub fn ready(&self) -> bool {
        self.engine.read().is_ok_and(|e| e.is_some())
    }

    /// `kind` as in filter lists: script, image, stylesheet, xmlhttprequest, sub_frame, ...
    pub fn blocks(&self, url: &str, page: &str, kind: &str) -> bool {
        let Ok(guard) = self.engine.read() else { return false };
        let Some(engine) = guard.as_ref() else { return false };
        Request::new(url, page, kind, "GET").is_ok_and(|r| engine.check_network_request(&r).should_block())
    }

    pub fn cosmetics(&self, url: &str) -> UrlSpecificResources {
        let Ok(guard) = self.engine.read() else { return UrlSpecificResources::empty() };
        guard.as_ref().map_or_else(UrlSpecificResources::empty, |e| e.url_cosmetic_resources(url))
    }

    /// CSS that hides what is left of ads on this page.
    pub fn css(&self, url: &str) -> String {
        hide(self.cosmetics(url).hide_selectors)
    }

    /// The same for class names and ids that turned up in the page.
    pub fn css_for(&self, url: &str, classes: &[String], ids: &[String]) -> String {
        let site = self.cosmetics(url);
        if site.generichide {
            return String::new();
        }
        let Ok(guard) = self.engine.read() else { return String::new() };
        guard.as_ref().map_or_else(String::new, |e| hide(e.hidden_class_id_selectors(classes, ids, &site.exceptions)))
    }

    /// The network rules in the form WebKit compiles itself, one text per list: WebKit limits the size of each.
    pub fn webkit(&self) -> Vec<String> {
        LISTS.iter().filter_map(|l| {
            let text = fs::read_to_string(self.dir.join(l.file)).ok()?;
            let mut set = FilterSet::new(true);
            set.add_filter_list(text, ParseOptions { rule_types: RuleTypes::NetworkOnly, ..Default::default() });
            let (mut rules, _) = set.into_content_blocking().ok()?;
            // The rules that make exceptions come last and must stay.
            let extra = rules.len().saturating_sub(MOST_RULES);
            rules.drain(..extra);
            serde_json::to_string(&rules).ok()
        }).collect()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// One rule for each selector: a single one the browser does not know would void a shared rule.
fn hide(selectors: impl IntoIterator<Item = String>) -> String {
    let mut out = String::new();
    for s in selectors {
        // Lists come from outside; a selector must not be able to open a block of its own.
        if !s.contains(['{', '}', '<']) {
            out.push_str(&s);
            out.push_str("{display:none!important}\n");
        }
    }
    out
}

/// The address without parameters that only identify the visitor, if it had any.
pub fn clean(url: &str) -> Option<String> {
    let (rest, fragment) = url.split_once('#').map_or((url, None), |(r, f)| (r, Some(f)));
    let (base, query) = rest.split_once('?')?;
    let keep: Vec<&str> = query.split('&')
        .filter(|p| !TRACKING.contains(&p.split('=').next().unwrap_or_default().to_ascii_lowercase().as_str()))
        .collect();
    if keep.len() == query.split('&').count() {
        return None;
    }
    let mut out = base.to_owned();
    if !keep.is_empty() {
        out = out + "?" + &keep.join("&");
    }
    if let Some(f) = fragment {
        out = out + "#" + f;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_and_hides() {
        let dir = std::env::temp_dir().join(format!("shizuku-{}-shield", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let s = Shield::new(&dir);
        assert_eq!(s.wanted().len(), 3);
        assert!(s.put("easylist.txt", "<html>login</html>").is_err());
        assert!(s.put("../x", "!").is_err());
        let filler: String = (0..100).map(|i| format!("! {i}\n")).collect();
        s.put("easylist.txt", &format!("[Adblock Plus 2.0]\n{filler}||ads.example^$third-party\n@@||ads.example/ok.js\n##.ad-box\nnews.jp##.promo\nnews.jp#@#.ad-box\n")).unwrap();
        assert_eq!(s.wanted().len(), 2);
        assert!(!s.blocks("https://ads.example/a.js", "https://news.jp/", "script"));
        s.build();
        assert!(s.blocks("https://ads.example/a.js", "https://news.jp/", "script"));
        assert!(!s.blocks("https://ads.example/ok.js", "https://news.jp/", "script"));
        assert!(!s.blocks("https://ads.example/a.js", "https://ads.example/", "script"));
        assert!(s.css("https://news.jp/").contains(".promo{"));
        let classes = ["ad-box".to_owned()];
        assert!(s.css_for("https://blog.jp/", &classes, &[]).contains(".ad-box{"));
        assert_eq!(s.css_for("https://news.jp/", &classes, &[]), "");
        assert!(s.webkit()[0].contains("ads\\\\.example"));
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean("https://a.jp/?x=1&fbclid=Z&y=2#f").as_deref(), Some("https://a.jp/?x=1&y=2#f"));
        assert_eq!(clean("https://a.jp/?gclid=Z").as_deref(), Some("https://a.jp/"));
        assert_eq!(clean("https://a.jp/?q=fbclid"), None);
    }

    /// `SHIZUKU_LISTS=<folder with real lists> cargo test real_lists -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_lists() {
        let s = Shield::new(std::env::var("SHIZUKU_LISTS").unwrap());
        let t = std::time::Instant::now();
        s.build();
        println!("build {:?}", t.elapsed());
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            assert!(s.blocks("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "https://news.example/", "script"));
            assert!(!s.blocks("https://news.example/main.js", "https://news.example/", "script"));
        }
        println!("2000 checks {:?}", t.elapsed());
        println!("webkit {:?}", s.webkit().iter().map(String::len).collect::<Vec<_>>());
    }
}
