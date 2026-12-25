use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
}

impl SearchEngine {
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Google => Self::DuckDuckGo,
            Self::DuckDuckGo => Self::Bing,
            Self::Bing => Self::Google,
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search?q=",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Bing => "https://www.bing.com/search?q=",
        }
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn is_host(host: &str) -> bool {
    if host.starts_with('[') {
        return host.ends_with(']') && host[1..host.len() - 1].parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    let Some(last) = labels.last() else { return false };
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty() && !l.starts_with('-') && !l.ends_with('-')
                && l.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        })
        && last.chars().count() >= 2
        && !last.chars().all(|c| c.is_ascii_digit())
}

/// Splits `host[:port]`; `None` when the port is not a number.
fn host_of(authority: &str) -> Option<&str> {
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        let rest = &authority[end + 1..];
        let port_ok = rest.is_empty() || rest.strip_prefix(':').is_some_and(|p| p.parse::<u16>().is_ok());
        return port_ok.then_some(&authority[..=end]);
    }
    match authority.split_once(':') {
        Some((h, p)) => p.parse::<u16>().ok().map(|_| h),
        None => Some(authority),
    }
}

/// Turns what was typed into a URL, or a search when it is not an address.
/// Script and data URLs are searched for, so a pasted one can never run.
pub fn resolve(input: &str, engine: SearchEngine) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let spaced = text.chars().any(char::is_whitespace);
    if !spaced {
        if ["http://", "https://"].iter().any(|s| lower.strip_prefix(s).is_some_and(|r| !r.is_empty()))
            || lower.starts_with("file:///")
            || lower == "about:blank"
            // Chromium's own pages and those of installed Chrome extensions.
            || lower.starts_with("chrome://")
            || lower.starts_with("chrome-extension://")
        {
            return Some(text.to_owned());
        }
        let authority = text.split(['/', '?', '#']).next().unwrap_or("");
        if !authority.contains('@') && let Some(host) = host_of(authority) && is_host(host) {
            let local = host.eq_ignore_ascii_case("localhost")
                || host.starts_with('[')
                || host.parse::<std::net::Ipv4Addr>().is_ok();
            return Some(format!("{}://{text}", if local { "http" } else { "https" }));
        }
    }
    Some(format!("{}{}", engine.prefix(), encode(text)))
}

/// The part of a URL worth showing in a small bar. User info is dropped,
/// so `https://bank.example@evil.example` shows `evil.example`.
pub fn display_host(url: &str) -> &str {
    let Some((scheme, rest)) = url.split_once("://") else { return url };
    if !scheme.starts_with("http") {
        return url;
    }
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or(rest);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    host.strip_prefix("www.").unwrap_or(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let r = |s| resolve(s, SearchEngine::Google).unwrap();
        assert_eq!(r("example.com"), "https://example.com");
        assert_eq!(r(" example.com:8080/a?b#c "), "https://example.com:8080/a?b#c");
        assert_eq!(r("localhost:3000"), "http://localhost:3000");
        assert_eq!(r("192.168.0.1"), "http://192.168.0.1");
        assert_eq!(r("[::1]:80/x"), "http://[::1]:80/x");
        assert_eq!(r("日本語.jp"), "https://日本語.jp");
        assert_eq!(r("HTTPS://Example.com"), "HTTPS://Example.com");
    }

    #[test]
    fn searches() {
        let r = |s| resolve(s, SearchEngine::Google).unwrap();
        let q = |s: &str| format!("https://www.google.com/search?q={s}");
        assert_eq!(r("rust lang"), q("rust+lang"));
        assert_eq!(r("天気"), q("%E5%A4%A9%E6%B0%97"));
        assert_eq!(r("3.14"), q("3.14"));
        assert_eq!(r("a&b=c"), q("a%26b%3Dc"));
        assert_eq!(r("javascript:alert(1)"), q("javascript%3Aalert%281%29"));
        assert_eq!(r("me@example.com"), q("me%40example.com"));
        assert_eq!(resolve("  ", SearchEngine::Google), None);
    }

    #[test]
    fn hosts() {
        assert_eq!(display_host("https://www.example.com/a"), "example.com");
        assert_eq!(display_host("https://bank.example@evil.example/"), "evil.example");
        assert_eq!(display_host("about:blank"), "about:blank");
    }
}
