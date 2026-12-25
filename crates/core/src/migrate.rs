//! Reads what other browsers leave behind: Chrome's bookmark file, the HTML file
//! every browser can export, and Chrome's password export.
use crate::store::Entry;
use serde_json::Value;

#[derive(Default, Debug)]
pub struct Moved {
    pub bookmarks: Vec<Entry>,
    pub history: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Password {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// Chrome counts microseconds from 1601.
pub fn chrome_time(t: i64) -> u64 {
    (t / 1_000_000 - 11_644_473_600).max(0) as u64
}

/// The file `Bookmarks` of a Chrome profile (also Edge, Brave, Vivaldi, Opera).
pub fn chrome_bookmarks(json: &str) -> Result<Vec<Entry>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("ブックマークを読み取れません: {e}"))?;
    let mut out = Vec::new();
    fn walk(node: &Value, folder: &str, out: &mut Vec<Entry>) {
        let name = node["name"].as_str().unwrap_or_default();
        if let Some(url) = node["url"].as_str() {
            let time = node["date_added"].as_str().and_then(|t| t.parse().ok()).map_or(0, chrome_time);
            out.push(Entry { url: url.into(), title: name.into(), time, visits: 0, folder: folder.into() });
        }
        for child in node["children"].as_array().into_iter().flatten() {
            let inner = child["children"].is_array().then(|| join(folder, child["name"].as_str().unwrap_or_default()));
            walk(child, inner.as_deref().unwrap_or(folder), out);
        }
    }
    // The bar itself needs no folder; everything on it was at the top already.
    for (key, folder) in [("bookmark_bar", ""), ("other", "その他"), ("synced", "モバイル")] {
        walk(&root["roots"][key], folder, &mut out);
    }
    Ok(out)
}

fn join(folder: &str, name: &str) -> String {
    let name = name.replace('/', "／");
    if folder.is_empty() { name } else { format!("{folder}/{name}") }
}

/// The bookmark file that Chrome, Firefox, Safari and others export.
pub fn html_bookmarks(html: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut next_folder = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let Some(end) = rest.find('>') else { break };
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        let name = tag.split([' ', '\t', '\r', '\n']).next().unwrap_or_default().to_ascii_lowercase();
        let text = || unescape(after[..after.find('<').unwrap_or(after.len())].trim());
        match name.as_str() {
            "h3" => next_folder = if attribute(tag, "personal_toolbar_folder").is_some() { String::new() } else { text() },
            "dl" => folders.push(std::mem::take(&mut next_folder)),
            "/dl" => { folders.pop(); }
            "a" => if let Some(url) = attribute(tag, "href") {
                let time = attribute(tag, "add_date").and_then(|t| t.parse().ok()).unwrap_or(0);
                let folder = folders.iter().filter(|f| !f.is_empty()).fold(String::new(), |a, f| join(&a, f));
                out.push(Entry { url, title: text(), time, visits: 0, folder });
            },
            _ => {}
        }
        rest = after;
    }
    out
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = &tag[at..];
    Some(unescape(&value[..value.find('"')?]))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The CSV file Chrome writes at 設定 → パスワード → エクスポート.
pub fn passwords(csv: &str) -> Result<Vec<Password>, String> {
    let mut rows = rows(csv.trim_start_matches('\u{feff}')).into_iter();
    let head = rows.next().unwrap_or_default();
    let column = |names: &[&str]| head.iter().position(|h| names.contains(&h.trim().to_lowercase().as_str()));
    let (Some(url), Some(user), Some(password)) =
        (column(&["url", "login_uri"]), column(&["username", "login_username"]), column(&["password", "login_password"]))
    else { return Err("パスワードのCSVではないようです（url・username・passwordの列がありません）".into()) };
    Ok(rows.filter_map(|r| Some(Password {
        url: r.get(url)?.clone(), user: r.get(user)?.clone(), password: r.get(password).filter(|p| !p.is_empty())?.clone(),
    })).collect())
}

fn rows(csv: &str) -> Vec<Vec<String>> {
    let (mut out, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = csv.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => { cell.push('"'); chars.next(); }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                out.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        out.push(row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_chrome() {
        let json = r#"{"roots":{"bookmark_bar":{"name":"バー","children":[
            {"type":"url","name":"A","url":"https://a.jp/","date_added":"13300000000000000"},
            {"type":"folder","name":"仕事","children":[{"name":"x/y","children":[{"name":"B","url":"https://b.jp/","date_added":"0"}]}]}]},
            "other":{"name":"o","children":[{"name":"C","url":"https://c.jp/"}]},"synced":{"children":[]}}}"#;
        let got = chrome_bookmarks(json).unwrap();
        let short: Vec<_> = got.iter().map(|e| (e.title.as_str(), e.folder.as_str())).collect();
        assert_eq!(short, [("A", ""), ("B", "仕事/x／y"), ("C", "その他")]);
        assert_eq!(got[0].time, 1_655_526_400);
        assert!(chrome_bookmarks("[").is_err());
    }

    #[test]
    fn from_html() {
        let html = r#"<DL><p><DT><H3 PERSONAL_TOOLBAR_FOLDER="true">バー</H3><DL><p>
            <DT><A HREF="https://a.jp/?x=1&amp;y=2" ADD_DATE="1600000000">A &lt;1&gt;</A>
            <DT><H3>本</H3><DL><p><DT><A HREF="https://b.jp/">B</A></DL><p></DL><p></DL>"#;
        let got = html_bookmarks(html);
        assert_eq!((got[0].url.as_str(), got[0].title.as_str(), got[0].time), ("https://a.jp/?x=1&y=2", "A <1>", 1_600_000_000));
        assert_eq!((got[1].title.as_str(), got[1].folder.as_str()), ("B", "本"));
    }

    #[test]
    fn from_csv() {
        let got = passwords("name,url,username,password,note\r\na,https://a.jp/login,me,\"p,\"\"q\"\"\n2\",\r\nb,https://b.jp/,x,,\r\n").unwrap();
        assert_eq!(got, [Password { url: "https://a.jp/login".into(), user: "me".into(), password: "p,\"q\"\n2".into() }]);
        assert!(passwords("a,b\n1,2").is_err());
    }
}
