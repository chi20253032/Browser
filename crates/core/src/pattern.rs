//! Address patterns such as `*://*.example.com/news/*`, for extensions.
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    /// `None` is both http and https.
    scheme: Option<String>,
    /// `None` is every host.
    host: Option<String>,
    subdomains: bool,
    path: String,
}

/// Scheme, host and path of a web address, without user name and port.
fn split(url: &str) -> Option<(String, String, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let host = authority.rsplit('@').next()?;
    let host = match host.rfind(':') {
        Some(i) if !host[i..].contains(']') => &host[..i],
        _ => host,
    };
    let scheme = scheme.to_ascii_lowercase();
    (scheme == "http" || scheme == "https").then(|| (scheme, host.to_ascii_lowercase(), path))
}

fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        let Some(i) = rest.find(part) else { return false };
        rest = &rest[i + part.len()..];
    }
    rest.ends_with(last)
}

fn escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        if "\\^$.|?*+()[]{}/".contains(c) {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

impl Pattern {
    pub fn parse(text: &str) -> Option<Self> {
        let (scheme, rest) = text.split_once("://")?;
        let scheme = match scheme {
            "*" => None,
            "http" | "https" => Some(scheme.to_owned()),
            _ => return None,
        };
        let (host, path) = rest.split_at(rest.find('/')?);
        let (host, subdomains) = match host.strip_prefix("*.") {
            Some(h) => (h, true),
            None => (host, false),
        };
        let plain = |h: &str| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-_[]".contains(c));
        let host = match host {
            "*" if !subdomains => None,
            h if plain(h) => Some(h.to_ascii_lowercase()),
            _ => return None,
        };
        path.is_ascii().then(|| Self { scheme, host, subdomains, path: path.into() })
    }

    pub fn matches(&self, url: &str) -> bool {
        split(url).is_some_and(|(scheme, host, path)| self.fits(&scheme, &host, path))
    }

    fn fits(&self, scheme: &str, host: &str, path: &str) -> bool {
        self.scheme.as_ref().is_none_or(|s| s == scheme)
            && self.host.as_ref().is_none_or(|h| {
                h == host || self.subdomains && host.strip_suffix(h.as_str()).is_some_and(|rest| rest.ends_with('.'))
            })
            && glob(&self.path, if path.is_empty() { "/" } else { path })
    }

    /// The same rule for JavaScript and for WebKit's content blocker, which knows no `|`.
    pub fn regex(&self) -> String {
        let scheme = self.scheme.as_ref().map_or("https?".into(), |s| s.clone());
        let host = match &self.host {
            None => r"[^\/]+".into(),
            Some(h) if self.subdomains => format!(r"([^\/]+\.)?{}", escape(h)),
            Some(h) => escape(h),
        };
        let path = self.path.split('*').map(escape).collect::<Vec<_>>().join(".*");
        format!(r"^{scheme}:\/\/{host}(:[0-9]+)?{path}$")
    }

    /// Where it applies, in words for the person who decides.
    pub fn site(&self) -> &str {
        self.host.as_deref().unwrap_or("すべてのサイト")
    }
}

/// Many patterns, looked up by host, because this runs for every request.
#[derive(Default)]
pub struct Blocker {
    hosts: HashMap<String, Vec<Pattern>>,
    anywhere: Vec<Pattern>,
}

impl Blocker {
    pub fn new(patterns: impl IntoIterator<Item = Pattern>) -> Self {
        let mut out = Self::default();
        for p in patterns {
            match p.host.clone() {
                Some(h) => out.hosts.entry(h).or_default().push(p),
                None => out.anywhere.push(p),
            }
        }
        out
    }
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty() && self.anywhere.is_empty()
    }
    pub fn blocks(&self, url: &str) -> bool {
        let Some((scheme, host, path)) = split(url) else { return false };
        let mut tail = host.as_str();
        loop {
            if self.hosts.get(tail).is_some_and(|l| l.iter().any(|p| p.fits(&scheme, &host, path))) {
                return true;
            }
            match tail.split_once('.') {
                Some((_, rest)) => tail = rest,
                None => return self.anywhere.iter().any(|p| p.fits(&scheme, &host, path)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching() {
        let hit = |p: &str, u: &str| Pattern::parse(p).unwrap().matches(u);
        assert!(hit("*://*/*", "https://a.jp"));
        assert!(hit("*://*.a.jp/*", "http://x.y.a.jp:8080/z?q"));
        assert!(hit("*://*.a.jp/*", "https://a.jp/"));
        assert!(!hit("*://*.a.jp/*", "https://nota.jp/"));
        assert!(!hit("*://a.jp/*", "https://a.jp@evil.com/"));
        assert!(!hit("*://a.jp/*", "https://evil.com/?https://a.jp/"));
        assert!(!hit("https://a.jp/*", "http://a.jp/"));
        assert!(hit("*://a.jp/*/end", "https://a.jp/x/y/end"));
        assert!(!hit("*://a.jp/one", "https://a.jp/one/two"));
        assert!(!hit("*://*/*", "file:///etc/passwd"));
        for bad in ["a.jp", "ftp://a/*", "*://a*b/*", "*://a.jp", "*://*.*/*", "*://a|b/*"] {
            assert_eq!(Pattern::parse(bad), None, "{bad}");
        }
        assert_eq!(Pattern::parse("*://*.a.jp/x*").unwrap().regex(), r"^https?:\/\/([^\/]+\.)?a\.jp(:[0-9]+)?\/x.*$");
    }

    #[test]
    fn blocking() {
        let b = Blocker::new(["*://*.ads.com/*", "*://a.jp/ad/*"].iter().filter_map(|p| Pattern::parse(p)));
        assert!(b.blocks("https://x.ads.com/1.js"));
        assert!(b.blocks("https://a.jp/ad/1"));
        assert!(!b.blocks("https://a.jp/news"));
        assert!(!b.blocks("https://badads.com/"));
    }
}
